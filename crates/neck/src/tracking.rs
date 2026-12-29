//! Follow one person with the two neck axes.
//!
//! The target comes from `kepler_core::Room` as an angle from the camera's
//! optical axis, in degrees, computed with the camera intrinsics. Each update
//! moves an axis by half the error, at most 5 degrees, relative to the position
//! read back (never accumulated), and only when the error is at least 3
//! degrees. Every goal is clamped to the calibrated soft limits.
use std::time::{Duration, Instant};

use crate::sts::{Feedback, Link, PAN, Sample, Sts, TILT, Watch};
use anyhow::{Result, ensure};
use kepler_core::{AxisConfig, Bus, FollowTarget, NeckConfig, unix_ms};

const MAX_AGE_MS: u64 = 250;
/// No move while the aim error is under this.
pub const DEADBAND_DEG: f32 = 3.0;
/// The same for a target marked `fine`: aiming, never following.
pub const FINE_DEADBAND_DEG: f32 = 0.5;
/// Share of the error moved per update.
pub const GAIN: f32 = 0.5;
/// Largest move per update.
pub const MAX_STEP_DEG: f32 = 5.0;
/// Goal speed (steps/s) and acceleration (x100 steps/s²) for follow moves.
pub const FOLLOW_SPEED: u16 = 150;
pub const FOLLOW_ACCEL: u8 = 10;
/// At most five updates per second.
pub const MIN_UPDATE: Duration = Duration::from_millis(200);
/// Abort when either axis reads more load than this (tenths of a percent)...
const LOAD_LIMIT_TENTHS: u16 = 400;
/// ...for longer than this.
const LOAD_LIMIT_TIME: Duration = Duration::from_secs(1);
/// Park speeds: the calibration speeds, slow.
const PARK: [(u16, u8); 2] = [(100, 10), (60, 5)];
const PARK_TIMEOUT: Duration = Duration::from_secs(20);
const PARKED_STEPS: u16 = 5;
/// A run starts at most this far from the centre, 3 degrees.
const START_STEPS: u16 = 34;
const STEPS_PER_DEG: f32 = 4096.0 / 360.0;

fn fresh(target: Option<FollowTarget>, now: u64) -> Option<FollowTarget> {
    target.filter(|t| {
        t.captured_at_ms <= now
            && now - t.captured_at_ms <= MAX_AGE_MS
            && (0.0..=1.0).contains(&t.x)
            && (0.0..=1.0).contains(&t.y)
    })
}

/// The goal for one axis at `position` with the target `error_deg` away
/// (positive is right for pan, up for tilt): half the error, at most 5
/// degrees, none under 3 degrees, inside the soft limits.
fn goal(axis: AxisConfig, position: u16, error_deg: f32, deadband: f32) -> Result<u16> {
    if error_deg.abs() < deadband {
        let (lo, hi) = axis.bounds()?;
        ensure!(
            (lo..=hi).contains(&position),
            "position outside calibrated travel"
        );
        return Ok(position);
    }
    // Servo feedback is immediate, so a small aiming error is closed in one
    // step. Half steps would get stuck below what the servo can resolve.
    if deadband < DEADBAND_DEG && error_deg.abs() < DEADBAND_DEG {
        return step(axis, position, error_deg / GAIN);
    }
    step(axis, position, error_deg)
}

/// Like [`goal`] but without the dead band, for the sign check.
fn step(axis: AxisConfig, position: u16, error_deg: f32) -> Result<u16> {
    let (lo, hi) = axis.bounds()?;
    ensure!(
        (lo..=hi).contains(&position),
        "position outside calibrated travel"
    );
    ensure!(error_deg.is_finite(), "aim error is not a number");
    let step_deg = (error_deg * GAIN).clamp(-MAX_STEP_DEG, MAX_STEP_DEG);
    // Toward zero, so a step never exceeds MAX_STEP_DEG.
    let delta = (step_deg * STEPS_PER_DEG).trunc() as i32;
    let direction = if axis.reversed { -1 } else { 1 };
    Ok((i32::from(position) + direction * delta).clamp(lo.into(), hi.into()) as u16)
}

/// `slack` steps outside the travel are accepted: a head that was released at
/// a limit can settle a little beyond it.
fn check(id: u8, axis: AxisConfig, f: Feedback, slack: u16) -> Result<()> {
    let (lo, hi) = axis.bounds()?;
    ensure!(
        (lo.saturating_sub(slack)..=hi.saturating_add(slack)).contains(&f.position),
        "servo {id}: position {} outside [{lo}, {hi}]",
        f.position
    );
    // Conservative software trips for this 12 V assembly. The load register
    // measures duty cycle, not motor current or torque.
    ensure!(
        (110..=126).contains(&f.voltage_tenths),
        "servo {id}: supply {:.1} V outside 11.0–12.6 V",
        f32::from(f.voltage_tenths) / 10.0
    );
    // Temperature is judged by `Watch` on the median of the last 5
    // readings: 60 C or more aborts.
    ensure!(
        f.load_tenths_percent.unsigned_abs() < 700,
        "servo {id}: load trip"
    );
    Ok(())
}

/// Trips when an axis stays above 40 % load for more than one second.
#[derive(Default)]
struct LoadWatch {
    since: [Option<Instant>; 2],
}

impl LoadWatch {
    fn check(&mut self, axis: usize, id: u8, load_tenths: i16, now: Instant) -> Result<()> {
        if load_tenths.unsigned_abs() <= LOAD_LIMIT_TENTHS {
            self.since[axis] = None;
            return Ok(());
        }
        let since = *self.since[axis].get_or_insert(now);
        ensure!(
            now.duration_since(since) <= LOAD_LIMIT_TIME,
            "servo {id}: load {:.1} % above 40 % for more than 1 s",
            f32::from(load_tenths) / 10.0
        );
        Ok(())
    }
}

/// What one update saw and did.
#[derive(Clone, Copy, Debug)]
pub struct Report {
    /// Pan, tilt: the last good samples.
    pub feedback: [Feedback; 2],
    /// This update skipped a bad read, so it held and moved nothing.
    pub skipped: bool,
    /// Bad reads since the head was created.
    pub bad_reads: u32,
    /// Last goal written to each axis, if any.
    pub commanded: [Option<u16>; 2],
    /// Aim error of the fresh target, `[pan, tilt]` in degrees, if there is one.
    pub error_deg: Option<[f32; 2]>,
}

pub struct Head<T: Link> {
    port: Sts<T>,
    config: NeckConfig,
    armed: bool,
    release_failed: bool,
    /// Coming back from any position inside the travel, before a run.
    centring: bool,
    last_frame: Option<u64>,
    last_update: Option<Instant>,
    commanded: [Option<u16>; 2],
    load: LoadWatch,
    watch: [Watch; 2],
    last_good: Option<[Feedback; 2]>,
    bad_reads: u32,
}

impl<T: Link> Head<T> {
    pub fn new(port: Sts<T>, config: NeckConfig) -> Result<Self> {
        config.validate()?;
        Ok(Self {
            port,
            config,
            armed: false,
            release_failed: false,
            centring: false,
            last_frame: None,
            last_update: None,
            commanded: [None; 2],
            load: LoadWatch::default(),
            watch: [Watch::default(), Watch::default()],
            last_good: None,
            bad_reads: 0,
        })
    }

    pub fn armed(&self) -> bool {
        self.armed
    }

    fn axes(&self) -> [(u8, AxisConfig); 2] {
        [(PAN, self.config.pan), (TILT, self.config.tilt)]
    }

    /// Check both axes before the first write. Do not home or recenter the head.
    pub fn check_start(&mut self) -> Result<[Feedback; 2]> {
        ensure!(!self.armed, "the head is already armed");
        // Enough readings for the temperature median, so a hot servo fails
        // here, before the first write.
        for _ in 1..crate::sts::TEMP_MEDIAN_OF {
            self.read_good(Instant::now())?;
        }
        self.read_good(Instant::now())
    }

    /// For the start of a run: a safety stop leaves the head wherever it was.
    /// Move it back at the slow park speed, switch torque off again, then do
    /// the normal start check. Does not move a head that is centred already.
    pub fn centre_and_check(&mut self, stop: impl Fn() -> bool) -> Result<[Feedback; 2]> {
        ensure!(!self.armed, "the head is already armed");
        self.centring = true;
        let result = self.centre(&stop);
        // Also after an error in the middle of the move.
        let released = self.release();
        self.centring = false;
        released?;
        result?;
        self.check_start()
    }

    fn centre(&mut self, stop: &dyn Fn() -> bool) -> Result<()> {
        // The temperature median needs all readings before the first write.
        let mut f = self.read_good(Instant::now())?;
        for _ in 1..crate::sts::TEMP_MEDIAN_OF {
            f = self.read_good(Instant::now())?;
        }
        let away = |(axis, f): (AxisConfig, Feedback)| f.position.abs_diff(axis.center);
        let far = [(self.config.pan, f[0]), (self.config.tilt, f[1])].map(away);
        if far.iter().all(|d| *d <= START_STEPS) {
            return Ok(());
        }
        println!(
            "Head centring slowly from pan {} tilt {}.",
            f[0].position, f[1].position
        );
        ensure!(!stop(), "stopped");
        self.begin_arm()?;
        for (i, (id, axis)) in self.axes().into_iter().enumerate() {
            let (lo, hi) = axis.bounds()?;
            self.command(id, f[i].position.clamp(lo, hi))?;
        }
        for id in [PAN, TILT] {
            ensure!(!stop(), "stopped");
            self.port.torque(id, true)?;
        }
        self.park_inner(Instant::now() + PARK_TIMEOUT, stop)?;
        println!("Head centred.");
        Ok(())
    }

    /// Reads both axes through the validated STS read (input flush, ID,
    /// length, checksum, error byte) and judges each sample with [`Watch`].
    /// Good samples get every safety check. A bad read on either axis is
    /// logged and the reading is skipped: `None`. `Watch` aborts after three
    /// bad reads in a row or a temperature median of 60 C or more.
    fn read(&mut self, now: Instant) -> Result<Option<[Feedback; 2]>> {
        let mut good = [None; 2];
        for (i, (id, axis)) in self.axes().into_iter().enumerate() {
            let (f, raw) = if self.armed {
                self.port.powered_feedback_raw(id)?
            } else {
                self.port.preflight_raw(id, axis.bounds()?)?
            };
            // Unarmed, the head may be moved by hand: judge temperature only.
            let speed = self.armed.then_some(FOLLOW_SPEED);
            match self.watch[i].sample(id, f, raw, now, speed)? {
                Sample::Good(f) => {
                    check(id, axis, f, if self.centring { START_STEPS } else { 0 })?;
                    if !self.armed && !self.centring {
                        ensure!(
                            f.position.abs_diff(axis.center) <= START_STEPS,
                            "servo {id}: start within 3 degrees of calibrated centre"
                        );
                    }
                    self.load.check(i, id, f.load_tenths_percent, now)?;
                    good[i] = Some(f);
                }
                Sample::Bad(bad) => {
                    tracing::warn!("{bad}");
                    self.bad_reads += 1;
                }
            }
        }
        let [Some(pan), Some(tilt)] = good else {
            return Ok(None);
        };
        self.last_good = Some([pan, tilt]);
        Ok(Some([pan, tilt]))
    }

    /// Reads until both axes give a good sample. `Watch` ends the retries
    /// with an error after three bad reads in a row.
    fn read_good(&mut self, mut now: Instant) -> Result<[Feedback; 2]> {
        loop {
            if let Some(feedback) = self.read(now)? {
                return Ok(feedback);
            }
            std::thread::sleep(Duration::from_millis(20));
            now = Instant::now();
        }
    }

    /// One follow update: read and check both axes, then, at most five times a
    /// second and only for a fresh single-person target, move toward it.
    /// Without a fresh target, or after a bad read, the previous goals hold.
    pub fn step(&mut self, bus: &Bus, now: Instant) -> Result<Report> {
        let feedback = match (self.read(now)?, self.last_good) {
            (Some(feedback), _) => feedback,
            (None, Some(last)) => {
                return Ok(Report {
                    feedback: last,
                    skipped: true,
                    bad_reads: self.bad_reads,
                    commanded: self.commanded,
                    error_deg: None,
                });
            }
            (None, None) => self.read_good(Instant::now())?,
        };
        let mut report = Report {
            feedback,
            skipped: false,
            bad_reads: self.bad_reads,
            commanded: self.commanded,
            error_deg: None,
        };
        let Some(t) = fresh(bus.target(), unix_ms()) else {
            return Ok(report);
        };
        let Some(error) = t.error_deg else {
            return Ok(report);
        };
        report.error_deg = Some(error);
        if bus.motion_inhibited()
            || self.last_frame.is_some_and(|last| last >= t.captured_at_ms)
            || self
                .last_update
                .is_some_and(|last| now.duration_since(last) < MIN_UPDATE)
        {
            return Ok(report);
        }
        self.last_frame = Some(t.captured_at_ms);
        self.last_update = Some(now);
        let [pan, tilt] = feedback;
        if !self.armed {
            // Treat even an unacknowledged first write as potentially energized.
            self.begin_arm()?;
            if bus.motion_inhibited() {
                self.release()?;
                return Ok(report);
            }
            self.command(PAN, pan.position)?;
            if bus.motion_inhibited() {
                self.release()?;
                return Ok(report);
            }
            self.command(TILT, tilt.position)?;
            for id in [PAN, TILT] {
                if bus.motion_inhibited() || fresh(bus.target(), unix_ms()).is_none() {
                    self.release()?;
                    return Ok(report);
                }
                self.port.torque(id, true)?;
            }
            report.commanded = self.commanded;
            return Ok(report);
        }
        let deadband = if t.fine {
            FINE_DEADBAND_DEG
        } else {
            DEADBAND_DEG
        };
        for (i, (id, axis)) in self.axes().into_iter().enumerate() {
            let pos = feedback[i].position;
            let next = goal(axis, pos, error[i], deadband)?;
            if next != pos
                && !bus.motion_inhibited()
                && fresh(Some(t), unix_ms()).is_some()
                && fresh(bus.target(), unix_ms()).is_some()
            {
                self.command(id, next)?;
            }
        }
        report.commanded = self.commanded;
        Ok(report)
    }

    /// Reads and checks both axes without moving them.
    pub fn feedback(&mut self, now: Instant) -> Result<[Feedback; 2]> {
        self.read_good(now)
    }

    /// Switches torque on with both goals at the positions read back, so
    /// nothing moves. Does nothing when already armed.
    pub fn arm(&mut self, now: Instant) -> Result<[Feedback; 2]> {
        self.arm_checked(now, || Ok(()))
    }

    fn begin_arm(&mut self) -> Result<()> {
        // Both follow and calibration can arm. Record the attempt before any
        // write, including the first goal that may fail without acknowledgement.
        use std::io::Write;
        writeln!(std::io::stdout().lock(), "HEAD arm attempt")?;
        self.armed = true;
        Ok(())
    }

    /// Recheck the caller's interlock after feedback and before torque writes.
    pub fn arm_checked(
        &mut self,
        now: Instant,
        mut check: impl FnMut() -> Result<()>,
    ) -> Result<[Feedback; 2]> {
        let feedback = self.read_good(now)?;
        if self.armed {
            return Ok(feedback);
        }
        check()?;
        self.begin_arm()?;
        self.command(PAN, feedback[0].position)?;
        self.command(TILT, feedback[1].position)?;
        check()?;
        self.port.torque(PAN, true)?;
        check()?;
        self.port.torque(TILT, true)?;
        Ok(feedback)
    }

    /// For the sign check: one move of `id` by half of `error_deg` (at most
    /// 5 degrees), ignoring the dead band. The head must be armed.
    pub fn nudge(&mut self, id: u8, error_deg: f32, now: Instant) -> Result<u16> {
        ensure!(self.armed, "arm the head before a sign check move");
        let feedback = self.read_good(now)?;
        let (i, axis) = match id {
            PAN => (0, self.config.pan),
            TILT => (1, self.config.tilt),
            _ => anyhow::bail!("ID {id} is not a neck axis"),
        };
        let next = step(axis, feedback[i].position, error_deg)?;
        self.command(id, next)?;
        Ok(next)
    }

    fn command(&mut self, id: u8, position: u16) -> Result<()> {
        let i = usize::from(id == TILT);
        let axis = self.axes()[i].1;
        let (lo, hi) = axis.bounds()?;
        ensure!(
            (lo..=hi).contains(&position),
            "servo {id}: goal {position} outside soft limits {lo}..={hi}"
        );
        self.port
            .goal_with(id, position, FOLLOW_SPEED, FOLLOW_ACCEL)?;
        self.commanded[i] = Some(position);
        Ok(())
    }

    /// Moves both axes slowly back to their calibrated centres, waits until
    /// they arrive, then switches torque off. Any failure switches torque off
    /// at once. Does nothing but release when the head was never armed.
    pub fn park(&mut self) -> Result<[Feedback; 2]> {
        self.park_before(Instant::now() + PARK_TIMEOUT)
    }

    fn park_before(&mut self, deadline: Instant) -> Result<[Feedback; 2]> {
        ensure!(!self.release_failed, "torque off remains unconfirmed");
        let parked = self.park_inner(deadline, &|| false);
        let released = self.release();
        released?;
        parked
    }

    fn park_inner(&mut self, deadline: Instant, stop: &dyn Fn() -> bool) -> Result<[Feedback; 2]> {
        if !self.armed {
            return self.read_good(Instant::now());
        }
        // A stop can race the last feedback cycle. Do not send even the
        // first centring goal without a fresh, checked pair of readings.
        ensure!(Instant::now() < deadline, "parking timed out");
        ensure!(
            self.read(Instant::now())?.is_some(),
            "parking refused without safe feedback"
        );
        for (i, (id, axis)) in self.axes().into_iter().enumerate() {
            ensure!(Instant::now() < deadline, "parking timed out");
            ensure!(!stop(), "stopped");
            let (speed, accel) = PARK[i];
            self.port.goal_with(id, axis.center, speed, accel)?;
            self.commanded[i] = Some(axis.center);
        }
        loop {
            std::thread::sleep(Duration::from_millis(100));
            ensure!(!stop(), "stopped");
            ensure!(
                Instant::now() < deadline,
                "parking did not arrive within {} s",
                PARK_TIMEOUT.as_secs()
            );
            // A bad read is skipped; Watch aborts after three in a row.
            let Some(feedback) = self.read(Instant::now())? else {
                continue;
            };
            let arrived = self.axes().iter().zip(feedback).all(|((_, axis), f)| {
                f.position.abs_diff(axis.center) <= PARKED_STEPS && !f.moving
            });
            if arrived {
                return Ok(feedback);
            }
            ensure!(
                Instant::now() < deadline,
                "parking did not arrive within {} s: pan {}, tilt {}",
                PARK_TIMEOUT.as_secs(),
                feedback[0].position,
                feedback[1].position
            );
        }
    }

    pub fn release(&mut self) -> Result<()> {
        if !self.armed {
            return Ok(());
        }
        ensure!(!self.release_failed, "torque off remains unconfirmed");
        for _ in 0..3 {
            // A lost write acknowledgement is inconclusive. Always check both axes.
            let _ = self.port.torque(PAN, false);
            let _ = self.port.torque(TILT, false);
            let pan = self.port.torque_enabled(PAN);
            let tilt = self.port.torque_enabled(TILT);
            if matches!((pan, tilt), (Ok(false), Ok(false))) {
                self.armed = false;
                // Includes automatic rollback during a cancelled first step.
                use std::io::Write;
                let _ = writeln!(std::io::stdout().lock(), "HEAD release verified");
                return Ok(());
            }
        }
        self.release_failed = true;
        use std::io::Write;
        let _ = writeln!(
            std::io::stderr(),
            "NECK: torque off unconfirmed. Switch the 12 V off by hand NOW."
        );
        anyhow::bail!("torque off unconfirmed after three attempts")
    }
}

impl<T: Link> Drop for Head<T> {
    fn drop(&mut self) {
        let _ = self.release();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kepler_core::Event;
    use std::collections::VecDeque;
    use std::io::{self, Read, Write};

    /// Two address spaces with an independently generated status packet for
    /// every instruction. Fragment reads to exercise serial receive boundaries.
    struct Sim {
        registers: [[u8; 68]; 2],
        replies: VecDeque<u8>,
        writes: Vec<(u8, Vec<u8>)>,
        corrupt: Option<usize>,
        missing: Option<u8>,
        lost_ack: [bool; 2],
        lost_read: [bool; 2],
        stuck: [bool; 2],
        readback: Option<std::sync::Arc<std::sync::atomic::AtomicU8>>,
    }
    impl Sim {
        fn new() -> Self {
            let mut registers = [[0; 68]; 2];
            for (i, s) in registers.iter_mut().enumerate() {
                s[5] = i as u8 + 1;
                s[8] = 1;
                s[11..13].copy_from_slice(&4095u16.to_le_bytes());
                s[55] = 1;
                s[57] = 8;
                s[62] = 120;
                s[63] = 28;
            }
            Self {
                registers,
                replies: VecDeque::new(),
                writes: vec![],
                corrupt: None,
                missing: None,
                lost_ack: [false; 2],
                lost_read: [false; 2],
                stuck: [false; 2],
                readback: None,
            }
        }
    }

    impl Read for Sim {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            if self.replies.is_empty() {
                return Err(io::ErrorKind::TimedOut.into());
            }
            let n = 2.min(out.len()).min(self.replies.len());
            for value in &mut out[..n] {
                *value = self.replies.pop_front().unwrap();
            }
            Ok(n)
        }
    }

    impl Link for Sim {}

    impl Write for Sim {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            assert_eq!(bytes[..2], [255, 255]);
            assert_eq!(bytes.len(), bytes[3] as usize + 4);
            assert_eq!(
                bytes[2..].iter().map(|&x| usize::from(x)).sum::<usize>() % 256,
                255
            );
            let id = bytes[2];
            if self.missing == Some(id) {
                return Ok(bytes.len());
            }
            let reg = &mut self.registers[usize::from(id) - 1];
            let addr = bytes[5] as usize;
            if bytes[4] == 2 && addr == 40 && self.lost_read[usize::from(id) - 1] {
                return Ok(bytes.len());
            }
            if bytes[4] == 2
                && addr == 40
                && reg[40] == 0
                && let Some(bits) = &self.readback
            {
                bits.fetch_or(1 << (id - 1), std::sync::atomic::Ordering::Relaxed);
            }
            let data = match bytes[4] {
                2 => &reg[addr..addr + bytes[6] as usize],
                3 => {
                    assert!(matches!(addr, 40 | 41));
                    let values = &bytes[6..bytes.len() - 1];
                    let axis = usize::from(id) - 1;
                    if addr == 40 && values == [0] && self.stuck[axis] {
                        return Ok(bytes.len());
                    }
                    reg[addr..addr + values.len()].copy_from_slice(values);
                    self.writes.push((id, bytes[5..bytes.len() - 1].to_vec()));
                    if addr == 40 && values == [0] && self.lost_ack[axis] {
                        return Ok(bytes.len());
                    }
                    &[][..]
                }
                _ => panic!("unexpected instruction"),
            };
            let mut reply = vec![255, 255, id, data.len() as u8 + 2, 0];
            reply.extend_from_slice(data);
            let sum = reply[2..].iter().map(|&x| usize::from(x)).sum::<usize>();
            reply.push(255 - (sum % 256) as u8);
            if let Some(i) = self.corrupt.take() {
                reply[i] ^= 1;
            }
            self.replies.extend(reply);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn calibration() -> NeckConfig {
        let pan = AxisConfig {
            center: 2048,
            min_deg: -170,
            max_deg: 170,
            reversed: false,
        };
        NeckConfig {
            device: "/dev/fake".into(),
            pan,
            tilt: AxisConfig {
                min_deg: -35,
                max_deg: 50,
                reversed: true,
                ..pan
            },
        }
    }

    fn target(age: u64) -> Event {
        Event::FollowTarget(Some(FollowTarget {
            x: 0.9,
            y: 0.1,
            error_deg: Some([20.0, 10.0]),
            distance_mm: None,
            captured_at_ms: unix_ms() - age,
            fine: false,
        }))
    }

    #[test]
    fn signed_telemetry_and_invalid_packets() {
        let mut sim = Sim::new();
        sim.registers[0][58..62].copy_from_slice(&[42, 128, 100, 4]);
        let mut port = Sts(sim);
        let f = port.feedback(1).unwrap();
        assert_eq!(
            (f.position, f.speed, f.load_tenths_percent, f.voltage_tenths),
            (2048, -42, -100, 120)
        );
        for offset in [0, 2, 3, 4, 16] {
            port.0.corrupt = Some(offset);
            assert!(port.feedback(1).is_err());
        }
        port.0.registers[0][65] = 1;
        assert!(port.feedback(1).is_err());
    }

    #[test]
    fn failure_on_second_axis_cannot_start_first_axis() {
        for address in [5, 8, 33, 40, 55, 57, 62, 63, 65, 66] {
            let mut sim = Sim::new();
            sim.registers[1][address] = 99;
            let mut head = Head::new(Sts(sim), calibration()).unwrap();
            assert!(head.check_start().is_err(), "register {address}");
            assert!(head.port.0.writes.is_empty());
        }
        let mut sim = Sim::new();
        sim.missing = Some(TILT);
        let mut head = Head::new(Sts(sim), calibration()).unwrap();
        assert!(head.check_start().is_err());
        assert!(head.port.0.writes.is_empty());
    }

    fn turned(pan: u16, tilt: u16) -> Head<Sim> {
        let mut sim = Sim::new();
        for (i, at) in [pan, tilt].into_iter().enumerate() {
            sim.registers[i][56..58].copy_from_slice(&at.to_le_bytes());
        }
        Head::new(Sts(sim), calibration()).unwrap()
    }

    #[test]
    fn a_turned_head_is_centred_slowly_before_a_run() {
        // Centred already: checked, not moved.
        let mut head = turned(2050, 2046);
        head.centre_and_check(|| false).unwrap();
        assert!(head.port.0.writes.is_empty() && !head.armed());

        // The simulated servos never arrive, so stop after some readings.
        let mut head = turned(1102, 2195);
        let polls = std::cell::Cell::new(0);
        let error = head
            .centre_and_check(|| {
                polls.set(polls.get() + 1);
                polls.get() > 8
            })
            .unwrap_err();
        assert!(error.to_string().contains("stopped"), "{error:#}");
        let goals = head.port.0.writes.iter().filter(|w| w.1[0] == 41);
        let goals = goals.cloned().collect::<Vec<_>>();
        assert_eq!(
            goals,
            [
                (PAN, goal_write(1102, FOLLOW_SPEED, FOLLOW_ACCEL)),
                (TILT, goal_write(2195, FOLLOW_SPEED, FOLLOW_ACCEL)),
                (PAN, goal_write(2048, 100, 10)),
                (TILT, goal_write(2048, 60, 5)),
            ]
        );
        // Torque is off again and a normal run is still refused.
        assert!(!head.armed());
        assert!((0..2).all(|i| head.port.0.registers[i][40] == 0));
        assert!(head.check_start().is_err());

        // Unsafe before the first write: nothing is moved.
        let mut head = turned(1102, 2048);
        head.port.0.registers[1][62] = 99;
        assert!(head.centre_and_check(|| false).is_err());
        assert!(head.port.0.writes.is_empty());
    }

    fn aim(error_deg: [f32; 2]) -> Event {
        Event::FollowTarget(Some(FollowTarget {
            x: 0.5,
            y: 0.5,
            error_deg: Some(error_deg),
            distance_mm: None,
            captured_at_ms: unix_ms(),
            fine: false,
        }))
    }

    /// Goal write: acceleration, position, unused PWM, speed.
    fn goal_write(position: u16, speed: u16, accel: u8) -> Vec<u8> {
        let [lo, hi] = position.to_le_bytes();
        let [slo, shi] = speed.to_le_bytes();
        vec![41, accel, lo, hi, 0, 0, slo, shi]
    }

    fn sleep_ms(ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }

    #[test]
    fn no_replay_stale_rate_limited_and_bounded_goals() {
        let bus = Bus::new(1);
        let mut head = Head::new(Sts(Sim::new()), calibration()).unwrap();
        let t0 = Instant::now();
        bus.publish(target(500));
        head.step(&bus, t0).unwrap();
        assert!(head.port.0.writes.is_empty());

        // The first fresh target arms both axes where they stand.
        bus.publish(target(100));
        let report = head.step(&bus, t0).unwrap();
        assert!(head.armed());
        assert_eq!(report.error_deg, Some([20.0, 10.0]));
        assert_eq!(report.commanded, [Some(2048), Some(2048)]);
        assert_eq!(report.feedback[0].voltage_tenths, 120);
        let w = &head.port.0.writes;
        assert_eq!(w.len(), 4);
        assert_eq!(w[0], (PAN, goal_write(2048, 150, 10)));
        assert_eq!(w[1], (TILT, goal_write(2048, 150, 10)));
        assert_eq!(w[2..], [(PAN, vec![40, 1]), (TILT, vec![40, 1])]);

        // At most five updates per second.
        sleep_ms(2);
        bus.publish(target(0));
        head.step(&bus, t0 + Duration::from_millis(100)).unwrap();
        assert_eq!(head.port.0.writes.len(), 4);

        // 20 deg right and 10 deg up: half the error, capped at 5 deg (56
        // steps). Tilt is reversed, so up is lower numbers.
        let report = head.step(&bus, t0 + MIN_UPDATE).unwrap();
        assert_eq!(report.commanded, [Some(2104), Some(1992)]);
        assert_eq!(head.port.0.writes[4], (PAN, goal_write(2104, 150, 10)));
        assert_eq!(head.port.0.writes[5], (TILT, goal_write(1992, 150, 10)));

        // The same frame is never replayed; no target holds.
        head.step(&bus, t0 + 2 * MIN_UPDATE).unwrap();
        bus.publish(Event::FollowTarget(None));
        let report = head.step(&bus, t0 + 3 * MIN_UPDATE).unwrap();
        assert_eq!(report.error_deg, None);
        assert_eq!(head.port.0.writes.len(), 6);

        // Inside the dead band: hold.
        sleep_ms(2);
        bus.publish(aim([2.9, -2.9]));
        head.step(&bus, t0 + 4 * MIN_UPDATE).unwrap();
        assert_eq!(head.port.0.writes.len(), 6);

        // A target without intrinsics holds too.
        sleep_ms(2);
        bus.publish(Event::FollowTarget(Some(FollowTarget {
            error_deg: None,
            ..match aim([0.0; 2]) {
                Event::FollowTarget(Some(t)) => t,
                _ => unreachable!(),
            }
        })));
        head.step(&bus, t0 + 5 * MIN_UPDATE).unwrap();
        assert_eq!(head.port.0.writes.len(), 6);

        head.port.0.registers[0][61] = 3;
        assert!(head.step(&bus, t0 + 6 * MIN_UPDATE).is_err());
        head.port.0.missing = Some(PAN);
        assert!(head.release().is_err());
        assert_eq!(head.port.0.writes.last(), Some(&(TILT, vec![40, 0])));
    }

    #[test]
    fn goals_halve_the_error_cap_at_5_degrees_and_stay_inside_limits() {
        for mut axis in [calibration().pan, calibration().tilt] {
            for reversed in [true, false] {
                axis.reversed = reversed;
                let (lo, hi) = axis.bounds().unwrap();
                for pos in lo..=hi {
                    for err in [-90., -10., -6., -3., -2.99, 0., 2.99, 3., 6., 10., 90.] {
                        let next = goal(axis, pos, err, DEADBAND_DEG).unwrap();
                        assert!((lo..=hi).contains(&next));
                        assert!(pos.abs_diff(next) <= 56, "{pos} {err} {next}");
                        if err.abs() < DEADBAND_DEG {
                            assert_eq!(next, pos);
                        }
                    }
                }
                // 6 deg off: move 3 deg (34 steps) toward it.
                let toward = if reversed { 2048 - 34 } else { 2048 + 34 };
                assert_eq!(goal(axis, 2048, 6.0, DEADBAND_DEG).unwrap(), toward);
                assert_eq!(
                    goal(axis, 2048, 3.0, DEADBAND_DEG).unwrap().abs_diff(2048),
                    17
                );
                assert!(goal(axis, 0, 10., DEADBAND_DEG).is_err());
                assert!(goal(axis, 2048, f32::NAN, DEADBAND_DEG).is_err());
                // Aiming keeps correcting below the follow dead band.
                assert_eq!(
                    goal(axis, 2048, 1.0, FINE_DEADBAND_DEG)
                        .unwrap()
                        .abs_diff(2048),
                    11
                );
                assert_eq!(goal(axis, 2048, 0.4, FINE_DEADBAND_DEG).unwrap(), 2048);
                // The sign check move ignores the dead band.
                assert_eq!(step(axis, 2048, 2.0).unwrap().abs_diff(2048), 11);
            }
        }
    }

    #[test]
    fn sustained_load_over_40_percent_trips_after_one_second() {
        let mut watch = LoadWatch::default();
        let t0 = Instant::now();
        watch.check(0, PAN, 450, t0).unwrap();
        watch
            .check(0, PAN, -450, t0 + Duration::from_millis(900))
            .unwrap();
        watch
            .check(1, TILT, 450, t0 + Duration::from_millis(900))
            .unwrap();
        assert!(
            watch
                .check(0, PAN, 450, t0 + Duration::from_millis(1100))
                .is_err()
        );
        // Dropping back under 40 % restarts the clock.
        let mut watch = LoadWatch::default();
        watch.check(0, PAN, 450, t0).unwrap();
        watch
            .check(0, PAN, 400, t0 + Duration::from_millis(500))
            .unwrap();
        watch
            .check(0, PAN, 450, t0 + Duration::from_millis(1000))
            .unwrap();
        watch
            .check(0, PAN, 450, t0 + Duration::from_millis(1900))
            .unwrap();
    }

    #[test]
    fn low_voltage_and_sustained_load_abort_a_step() {
        let bus = Bus::new(1);
        let mut head = Head::new(Sts(Sim::new()), calibration()).unwrap();
        let t0 = Instant::now();
        head.step(&bus, t0).unwrap();
        head.port.0.registers[1][62] = 109;
        assert!(head.step(&bus, t0).is_err());
        head.port.0.registers[1][62] = 120;
        // 45 % load on pan.
        head.port.0.registers[0][60..62].copy_from_slice(&450u16.to_le_bytes());
        head.step(&bus, t0).unwrap();
        head.step(&bus, t0 + Duration::from_millis(900)).unwrap();
        assert!(head.step(&bus, t0 + Duration::from_millis(1100)).is_err());
    }

    #[test]
    fn bad_reads_are_skipped_and_three_in_a_row_abort() {
        let bus = Bus::new(1);
        let mut head = Head::new(Sts(Sim::new()), calibration()).unwrap();
        let t0 = Instant::now();
        bus.publish(target(0));
        head.step(&bus, t0).unwrap();
        assert!(head.armed());
        let n = head.port.0.writes.len();
        // A pan temperature spike is not a bad read: the update goes ahead.
        sleep_ms(2);
        bus.publish(target(0));
        head.port.0.registers[0][63] = 92;
        let r = head.step(&bus, t0 + MIN_UPDATE).unwrap();
        assert!(!r.skipped);
        assert_eq!(r.bad_reads, 0);
        assert_eq!(head.port.0.writes.len(), n + 2);
        head.port.0.registers[0][63] = 28;
        // A pan position jump: skipped, nothing moves.
        let n = head.port.0.writes.len();
        sleep_ms(2);
        bus.publish(target(0));
        head.port.0.registers[0][56..58].copy_from_slice(&2448u16.to_le_bytes());
        let r = head.step(&bus, t0 + 2 * MIN_UPDATE).unwrap();
        assert!(r.skipped);
        assert_eq!(r.bad_reads, 1);
        assert_eq!(r.feedback[0].position, 2048, "the last good sample");
        assert_eq!(head.port.0.writes.len(), n);
        // Back to normal: the same fresh target is followed.
        head.port.0.registers[0][56..58].copy_from_slice(&2048u16.to_le_bytes());
        let r = head.step(&bus, t0 + 3 * MIN_UPDATE).unwrap();
        assert!(!r.skipped);
        assert_eq!(head.port.0.writes.len(), n + 2);
        // Tilt 200 steps away 1 ms later: faster than 150 steps/s allows.
        head.port.0.registers[1][56..58].copy_from_slice(&2248u16.to_le_bytes());
        let t = t0 + 3 * MIN_UPDATE;
        for ms in [1, 2] {
            let r = head.step(&bus, t + Duration::from_millis(ms)).unwrap();
            assert!(r.skipped);
        }
        let e = head.step(&bus, t + Duration::from_millis(3)).unwrap_err();
        assert!(e.to_string().contains("3 bad reads in a row"), "{e}");
    }

    #[test]
    fn guard_refuses_before_writes_and_during_arming() {
        for refusal in 1..=3 {
            let mut head = Head::new(Sts(Sim::new()), calibration()).unwrap();
            let mut count = 0;
            assert!(
                head.arm_checked(Instant::now(), || {
                    count += 1;
                    ensure!(count != refusal, "blocked");
                    Ok(())
                })
                .is_err()
            );
            if refusal == 1 {
                assert!(head.port.0.writes.is_empty());
            }
            assert_eq!(head.armed(), refusal != 1);
            head.release().unwrap();
            assert!(!head.armed());
        }
    }

    #[test]
    fn armed_unwind_attempts_both_releases_and_reads_back() {
        let bits = std::sync::Arc::new(std::sync::atomic::AtomicU8::new(0));
        let mut sim = Sim::new();
        sim.readback = Some(bits.clone());
        let outcome = std::panic::catch_unwind(move || {
            let mut head = Head::new(Sts(sim), calibration()).unwrap();
            head.arm(Instant::now()).unwrap();
            head.port.0.lost_ack = [true, true];
            panic!("simulated motion panic");
        });
        assert!(outcome.is_err());
        assert_eq!(bits.load(std::sync::atomic::Ordering::Relaxed), 3);
    }

    #[test]
    fn arm_holds_where_it_stands() {
        let mut head = Head::new(Sts(Sim::new()), calibration()).unwrap();
        head.arm(Instant::now()).unwrap();
        assert!(head.armed());
        let w = head.port.0.writes.clone();
        assert_eq!(w[0], (PAN, goal_write(2048, 150, 10)));
        assert_eq!(w[1], (TILT, goal_write(2048, 150, 10)));
        assert_eq!(w[2..], [(PAN, vec![40, 1]), (TILT, vec![40, 1])]);
        head.arm(Instant::now()).unwrap();
        assert_eq!(head.port.0.writes.len(), 4);
    }

    #[test]
    fn nudge_and_park_then_torque_off() {
        let bus = Bus::new(1);
        let mut head = Head::new(Sts(Sim::new()), calibration()).unwrap();
        // Never armed: parking only releases, with no writes.
        head.park().unwrap();
        assert!(head.port.0.writes.is_empty());
        assert!(head.nudge(PAN, 10.0, Instant::now()).is_err());
        let f = head.feedback(Instant::now()).unwrap();
        assert_eq!((f[0].position, f[1].position), (2048, 2048));
        assert!(head.port.0.writes.is_empty());

        bus.publish(target(0));
        head.step(&bus, Instant::now()).unwrap();
        assert!(head.armed());
        // 2 deg to the left: one degree (11 steps) left, despite the dead band.
        assert_eq!(head.nudge(PAN, -2.0, Instant::now()).unwrap(), 2037);
        // Tilt 2 deg up: reversed, so lower numbers.
        assert_eq!(head.nudge(TILT, 2.0, Instant::now()).unwrap(), 2037);
        let n = head.port.0.writes.len();
        head.park().unwrap();
        assert!(!head.armed());
        let w = &head.port.0.writes[n..];
        assert_eq!(w[0], (PAN, goal_write(2048, 100, 10)));
        assert_eq!(w[1], (TILT, goal_write(2048, 60, 5)));
        assert_eq!(w[2..], [(PAN, vec![40, 0]), (TILT, vec![40, 0])]);
    }
    #[test]
    fn readback_missing_even_after_successful_writes_is_sticky() {
        for lost in [[true, false], [false, true], [true, true]] {
            let mut h = Head::new(Sts(Sim::new()), calibration()).unwrap();
            h.arm(Instant::now()).unwrap();
            h.port.0.lost_read = lost;
            assert!(h.release().is_err() && h.armed());
            for id in [PAN, TILT] {
                assert_eq!(
                    h.port
                        .0
                        .writes
                        .iter()
                        .filter(|(i, b)| *i == id && b == &[40, 0])
                        .count(),
                    3
                );
            }
            h.port.0.lost_read = [false; 2];
            assert!(h.release().is_err() && h.park().is_err() && h.armed());
        }
    }

    #[test]
    fn deadline_or_park_error_still_verifies_both_and_duplicate_is_inert() {
        for timeout in [true, false] {
            let mut h = Head::new(Sts(Sim::new()), calibration()).unwrap();
            h.arm(Instant::now()).unwrap();
            let writes = h.port.0.writes.len();
            if timeout {
                assert!(h.park_before(Instant::now()).is_err());
            } else {
                h.port.0.corrupt = Some(5);
                assert!(h.park().is_err());
            }
            assert!(h.port.0.writes[writes..].iter().all(|(_, b)| b == &[40, 0]));
            assert!(!h.armed());
            assert!(h.port.0.registers.iter().all(|r| r[40] == 0));
            let n = h.port.0.writes.len();
            h.release().unwrap();
            assert_eq!(h.port.0.writes.len(), n);
        }
    }
    #[test]
    fn inhibited_motion_refuses_late_targets_and_never_arms() {
        let bus = Bus::new(1);
        bus.publish(target(0));
        bus.inhibit_motion();
        bus.publish(target(0));
        let mut h = Head::new(Sts(Sim::new()), calibration()).unwrap();
        h.step(&bus, Instant::now()).unwrap();
        assert!(h.port.0.writes.is_empty() && !h.armed());
    }

    fn lost_ack(axes: [bool; 2]) {
        let mut head = Head::new(Sts(Sim::new()), calibration()).unwrap();
        head.arm(Instant::now()).unwrap();
        head.port.0.lost_ack = axes;
        head.release().unwrap();
        assert!(!head.armed());
        assert!(head.port.0.registers.iter().all(|r| r[40] == 0));

        head.arm(Instant::now()).unwrap();
        head.port.0.stuck = axes;
        assert!(head.release().is_err());
        assert!(head.armed());
        head.port.0.stuck = [false; 2];
        assert!(head.release().is_err());
        assert!(head.armed());
    }

    #[test]
    fn lost_pan_ack() {
        lost_ack([true, false]);
    }
    #[test]
    fn lost_tilt_ack() {
        lost_ack([false, true]);
    }
    #[test]
    fn lost_both_acks() {
        lost_ack([true, true]);
    }
}
