//! Feetech STS packets for the Waveshare ST3215, little endian, unicast only.
//! https://docs.waveshare.com/Servo_Communication_Protocol
//! https://docs.waveshare.com/Memory_Map_Explanation/ST_Servo_Memory_Map_Explanation
//!
//! Checked against those pages (2026-12-24): 1 Mbps 8N1; frame FF FF ID LEN INSTR
//! PARAMS CHK with LEN = params + 2 and CHK = !(ID + LEN + INSTR + params) low byte;
//! reply carries the error byte after LEN; PING 0x01, READ 0x02, WRITE 0x03.
//! Addresses: 5 ID, 8 ack level, 9/11 angle limits, 33 mode, 40 torque,
//! 55 EEPROM lock (0 unlocked, 1 locked), 56 position, 62 voltage (0.1 V),
//! 63 temperature (°C), 65 status, 66 moving.
use std::io::{Read, Write};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};

pub const PAN: u8 = 1;
pub const TILT: u8 = 2;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Feedback {
    pub position: u16,
    /// Sign-magnitude decoded. The speed unit depends on the servo's phase setting.
    pub speed: i16,
    pub load_tenths_percent: i16,
    pub voltage_tenths: u8,
    pub temperature_c: u8,
    pub moving: bool,
}

fn signed(raw: u16, sign: u16) -> i16 {
    let magnitude = (raw & (sign - 1)) as i16;
    if raw & sign != 0 {
        -magnitude
    } else {
        magnitude
    }
}

pub struct Sts<T>(pub(crate) T);

/// A byte link to the bus that can drop unread input.
pub trait Link: Read + Write {
    /// Discard bytes received but not yet read. Called before every request so
    /// a late or partial reply can never be taken for the next one.
    fn clear_input(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(feature = "serial")]
impl Link for Box<dyn serialport::SerialPort> {
    fn clear_input(&mut self) -> std::io::Result<()> {
        self.clear(serialport::ClearBuffer::Input)?;
        Ok(())
    }
}

fn checksum(bytes: &[u8]) -> u8 {
    !bytes.iter().copied().fold(0u8, u8::wrapping_add)
}

/// Highest unicast ID. 254 is broadcast and is never sent.
pub const MAX_ID: u8 = 253;

fn packet(id: u8, instruction: u8, params: &[u8]) -> Result<Vec<u8>> {
    ensure!(id <= MAX_ID, "unsupported servo ID {id}");
    let length = u8::try_from(params.len() + 2)?;
    let mut bytes = vec![0xff, 0xff, id, length, instruction];
    bytes.extend_from_slice(params);
    bytes.push(checksum(&bytes[2..]));
    Ok(bytes)
}

impl<T: Link> Sts<T> {
    fn exchange<const N: usize>(&mut self, id: u8, op: u8, params: &[u8]) -> Result<[u8; N]> {
        let reply = self.transact(id, op, params, N)?;
        Ok(reply[5..5 + N].try_into()?)
    }

    /// Expect exactly one response of `n` data bytes and return the whole frame.
    /// Unread input is dropped first. A timeout, echo, corrupt frame, wrong ID,
    /// wrong length or servo fault aborts the transaction instead of retrying.
    fn transact(&mut self, id: u8, op: u8, params: &[u8], n: usize) -> Result<Vec<u8>> {
        let request = packet(id, op, params)?;
        self.0
            .clear_input()
            .context("clearing serial input before a request")?;
        self.0.write_all(&request)?;
        let mut reply = vec![0; n + 6];
        self.0
            .read_exact(&mut reply)
            .with_context(|| format!("reading STS reply from ID {id}"))?;
        ensure!(
            reply[..2] == [0xff, 0xff]
                // After an ID write the acknowledgement may come from the new ID.
                && (reply[2] == id || (op == 3 && params.len() == 2 && params[0] == 5 && reply[2] == params[1]))
                && usize::from(reply[3]) == n + 2,
            "wrong STS response header for ID {id}: {}",
            hex(&reply)
        );
        ensure!(
            reply[n + 5] == checksum(&reply[2..n + 5]),
            "bad checksum from ID {id}: {}",
            hex(&reply)
        );
        ensure!(reply[4] == 0, "servo {id} reported fault {:#04x}", reply[4]);
        Ok(reply)
    }

    fn read<const N: usize>(&mut self, id: u8, address: u8) -> Result<[u8; N]> {
        self.exchange(id, 2, &[address, u8::try_from(N)?])
    }

    fn write(&mut self, id: u8, params: &[u8]) -> Result<()> {
        self.exchange::<0>(id, 3, params)?;
        Ok(())
    }

    pub fn feedback(&mut self, id: u8) -> Result<Feedback> {
        Ok(self.feedback_raw(id)?.0)
    }

    /// Feedback plus the complete reply frame it was decoded from.
    pub fn feedback_raw(&mut self, id: u8) -> Result<(Feedback, Vec<u8>)> {
        let frame = self.transact(id, 2, &[56, 11], 11)?;
        Ok((decode_feedback(id, &frame[5..16])?, frame))
    }

    pub fn powered_feedback_raw(&mut self, id: u8) -> Result<(Feedback, Vec<u8>)> {
        ensure!(
            self.read::<1>(id, 33)? == [0] && self.read::<1>(id, 40)? == [1],
            "ID {id}: position mode or torque state changed"
        );
        self.feedback_raw(id)
    }
}

/// Reply bytes as hex, for logs.
pub fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn decode_feedback(id: u8, data: &[u8]) -> Result<Feedback> {
    ensure!(data[9] == 0, "servo {id} status fault {:#04x}", data[9]);
    let word = |i: usize| u16::from_le_bytes([data[i], data[i + 1]]);
    let position = word(0);
    ensure!(position < 4096, "servo {id} is outside a single turn");
    Ok(Feedback {
        position,
        speed: signed(word(2), 0x8000),
        load_tenths_percent: signed(word(4), 0x400),
        voltage_tenths: data[6],
        temperature_c: data[7],
        moving: data[10] != 0,
    })
}

impl<T: Link> Sts<T> {
    /// `Ok(false)` when nothing answers before the port timeout.
    pub fn ping(&mut self, id: u8) -> Result<bool> {
        match self.exchange::<0>(id, 1, &[]) {
            Ok(_) => Ok(true),
            Err(e)
                if e.root_cause()
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|io| {
                        matches!(
                            io.kind(),
                            std::io::ErrorKind::TimedOut | std::io::ErrorKind::UnexpectedEof
                        )
                    }) =>
            {
                Ok(false)
            }
            Err(e) => Err(e),
        }
    }

    /// Only for one isolated servo on the bus. No broadcast, no torque or
    /// position writes: EEPROM unlock, ID write, relock, then read back.
    #[cfg(any(feature = "provision", test))]
    pub fn change_id(&mut self, from: u8, to: u8) -> Result<()> {
        ensure!(
            from <= MAX_ID && to <= MAX_ID && from != to,
            "ID change {from} -> {to} is not a unicast change"
        );
        ensure!(
            self.read::<1>(from, 5)? == [from] && self.read::<1>(from, 8)? == [1],
            "expected ID {from} with write acknowledgements"
        );
        ensure!(
            self.read::<1>(from, 40)? == [0] && self.read::<1>(from, 55)? == [1],
            "start with torque off and EEPROM locked"
        );
        ensure!(!self.ping(to)?, "ID {to} already answers on this bus");
        let change = (|| -> Result<()> {
            self.write(from, &[55, 0])?;
            self.write(from, &[5, to])?;
            self.write(to, &[55, 1])?;
            ensure!(
                self.read::<1>(to, 5)? == [to] && self.read::<1>(to, 55)? == [1],
                "could not verify new ID and lock"
            );
            Ok(())
        })();
        if change.is_err() {
            // An acknowledgement may be lost at either side of the ID change.
            // Never repeat the EEPROM change automatically.
            let _ = self.write(to, &[55, 1]);
            let _ = self.write(from, &[55, 1]);
        }
        change.context(
            "ID change incomplete, keep the servo isolated and verify its ID and EEPROM lock",
        )
    }

    /// Only for an isolated, unmounted factory-ID tilt servo. No broadcast.
    #[cfg(feature = "provision")]
    pub fn assign_isolated_tilt(&mut self) -> Result<()> {
        self.change_id(PAN, TILT)
    }

    /// Torque switch (address 40): 0 off, 1 on; any other value is unexpected.
    pub fn torque_enabled(&mut self, id: u8) -> Result<bool> {
        match self.read::<1>(id, 40)? {
            [0] => Ok(false),
            [1] => Ok(true),
            [other] => anyhow::bail!("ID {id}: torque switch reads {other}"),
        }
    }

    /// Position offset register (address 31, EEPROM): raw value and signed steps.
    pub fn offset(&mut self, id: u8) -> Result<(u16, i16)> {
        let raw = u16::from_le_bytes(self.read::<2>(id, 31)?);
        Ok((raw, decode_offset(raw)))
    }

    /// Sample the position `samples` times, `interval` apart. Accept only if
    /// the spread stays within `STABLE_STEPS`. Reads only.
    pub fn stable_feedback(
        &mut self,
        id: u8,
        samples: usize,
        interval: Duration,
    ) -> Result<Stable> {
        ensure!(samples >= 2, "stability needs at least two samples");
        let (mut min, mut max) = (u16::MAX, 0);
        let mut last = None;
        let mut watch = Watch::default();
        let mut bad_reads = vec![];
        let mut good = 0;
        for i in 0..samples {
            if i > 0 {
                std::thread::sleep(interval);
            }
            let (f, raw) = self.feedback_raw(id)?;
            // The head may be held by hand: judge temperature only.
            let f = match watch.sample(id, f, raw, Instant::now(), None)? {
                Sample::Good(f) => f,
                Sample::Bad(bad) => {
                    bad_reads.push(bad);
                    continue;
                }
            };
            good += 1;
            min = min.min(f.position);
            max = max.max(f.position);
            last = Some(f);
        }
        ensure!(good >= 2, "ID {id}: only {good} good samples of {samples}");
        ensure!(
            max - min <= STABLE_STEPS,
            "ID {id}: position not stable, {min}..{max} over {samples} samples (limit {STABLE_STEPS} steps)"
        );
        Ok(Stable {
            feedback: last.expect("at least two samples"),
            min,
            max,
            bad_reads,
        })
    }

    /// Waveshare/Feetech one-step middle calibration: write 128 to the torque
    /// switch (address 40) so the current position reads 2048. Refuses unless
    /// torque is off, the EEPROM is locked and the position is stable. Checks
    /// that torque is still off and the position reads 2048 within
    /// `STABLE_STEPS` afterwards.
    #[cfg(any(feature = "provision", test))]
    pub fn calibrate_middle(
        &mut self,
        id: u8,
        samples: usize,
        interval: Duration,
    ) -> Result<Calibration> {
        ensure!(
            matches!(id, PAN | TILT),
            "calibration only on the neck axes (IDs 1 and 2)"
        );
        ensure!(
            self.read::<1>(id, 40)? == [0],
            "ID {id}: torque must be off"
        );
        ensure!(
            self.read::<1>(id, 55)? == [1],
            "ID {id}: EEPROM must be locked"
        );
        let before = self.stable_feedback(id, samples, interval)?;
        let offset_before = self.offset(id)?;
        self.write(id, &[40, 128])?;
        std::thread::sleep(interval);
        let torque = self.read::<1>(id, 40)?[0];
        if torque != 0 {
            let _ = self.torque(id, false);
            anyhow::bail!(
                "ID {id}: torque switch reads {torque} after calibration; torque off requested"
            );
        }
        let after = self.stable_feedback(id, samples, interval)?;
        let offset_after = self.offset(id)?;
        let lock = self.read::<1>(id, 55)?[0];
        let calibration = Calibration {
            position_before: before.feedback.position,
            offset_before,
            position_after: after.feedback.position,
            offset_after,
            lock_after: lock,
        };
        ensure!(
            after.feedback.position.abs_diff(2048) <= STABLE_STEPS,
            "ID {id}: reads {} after calibration, expected 2048 ± {STABLE_STEPS}: {calibration:?}",
            after.feedback.position
        );
        Ok(calibration)
    }

    /// Arm one neck axis and send it to `target` with capped speed and
    /// acceleration. Every argument is checked before the first packet; the
    /// servo must pass preflight (position mode, locked EEPROM, torque off,
    /// target inside its angle limits). Holds the current position before
    /// switching torque on, then sets the goal. Torque stays on afterwards.
    pub fn start_move(&mut self, id: u8, target: u16, speed: u16, accel: u8) -> Result<Feedback> {
        check_motion(id, target, speed, accel)?;
        let start = self.preflight(id, (target, target))?;
        let armed = (|| -> Result<()> {
            self.goal_with(id, start.position, speed, accel)?;
            self.torque(id, true)?;
            self.goal_with(id, target, speed, accel)
        })();
        if armed.is_err() {
            let _ = self.torque(id, false);
        }
        armed.with_context(|| format!("ID {id}: move not started, torque off requested"))?;
        Ok(start)
    }

    /// Move one neck axis to `target`. Starts from torque off through
    /// `start_move`; if torque is already on, checks the same settings
    /// (ID, acknowledgements, angle limits, position mode, EEPROM lock) and
    /// only sets the new goal. Arguments are checked before the first packet.
    /// Any later failure requests torque off on this axis only.
    pub fn move_to(&mut self, id: u8, target: u16, speed: u16, accel: u8) -> Result<Feedback> {
        check_motion(id, target, speed, accel)?;
        let moved = (|| -> Result<Feedback> {
            if self.read::<1>(id, 40)? == [0] {
                return self.start_move(id, target, speed, accel);
            }
            self.check_settings(id, (target, target))?;
            ensure!(
                self.read::<1>(id, 40)? == [1],
                "ID {id}: torque state changed"
            );
            let start = self.feedback(id)?;
            self.goal_with(id, target, speed, accel)?;
            Ok(start)
        })();
        if moved.is_err() {
            let _ = self.torque(id, false);
        }
        moved.with_context(|| format!("ID {id}: move failed, torque off requested"))
    }

    pub(crate) fn preflight(&mut self, id: u8, range: (u16, u16)) -> Result<Feedback> {
        Ok(self.preflight_raw(id, range)?.0)
    }

    /// [`Sts::preflight`] plus the raw feedback reply, for [`Watch`].
    pub(crate) fn preflight_raw(
        &mut self,
        id: u8,
        range: (u16, u16),
    ) -> Result<(Feedback, Vec<u8>)> {
        self.check_settings(id, range)?;
        ensure!(
            self.read::<1>(id, 40)? == [0],
            "ID {id}: start with torque off"
        );
        let (feedback, raw) = self.feedback_raw(id)?;
        ensure!(!feedback.moving, "ID {id} is already moving");
        Ok((feedback, raw))
    }

    fn check_settings(&mut self, id: u8, (lo, hi): (u16, u16)) -> Result<()> {
        let settings = self.read::<8>(id, 5)?;
        ensure!(
            settings[0] == id && settings[3] == 1,
            "ID {id}: expected matching ID and write acknowledgements"
        );
        let min = u16::from_le_bytes([settings[4], settings[5]]);
        let max = u16::from_le_bytes([settings[6], settings[7]]);
        ensure!(
            min <= lo && hi <= max && max <= 4095,
            "ID {id}: servo limits incompatible with calibrated single-turn travel"
        );
        ensure!(
            self.read::<1>(id, 33)? == [0],
            "ID {id}: position mode required"
        );
        ensure!(
            self.read::<1>(id, 55)? == [1],
            "ID {id}: EEPROM must be locked"
        );
        Ok(())
    }

    pub fn torque(&mut self, id: u8, on: bool) -> Result<()> {
        ensure!(matches!(id, PAN | TILT), "torque only on the neck axes");
        self.write(id, &[40, u8::from(on)])
    }

    pub(crate) fn goal_with(&mut self, id: u8, position: u16, speed: u16, accel: u8) -> Result<()> {
        check_motion(id, position, speed, accel)?;
        let [lo, hi] = position.to_le_bytes();
        let [slo, shi] = speed.to_le_bytes();
        // 41 acceleration, 42 target, 44 PWM speed (unused in position mode,
        // 0 as in Waveshare's own example frame), 46 speed.
        self.write(id, &[41, accel, lo, hi, 0, 0, slo, shi])
    }
}

/// Speed cap in steps/s: about 10 % of the ST3215's documented maximum of ~3073.
pub const SPEED_CAP: u16 = 300;
/// Acceleration cap in units of 100 steps/s² (8.7 °/s²): about 10 % of the 254 maximum.
pub const ACCEL_CAP: u8 = 25;

/// Largest spread of position samples that counts as a stable reading.
pub const STABLE_STEPS: u16 = 5;

#[derive(Clone, Debug, PartialEq)]
pub struct Stable {
    pub feedback: Feedback,
    pub min: u16,
    pub max: u16,
    /// Impossible samples seen while sampling (skipped), with raw frames.
    pub bad_reads: Vec<BadRead>,
}

/// Temperature is decided on the median of this many latest readings.
pub const TEMP_MEDIAN_OF: usize = 5;
/// Position slack on top of what the commanded speed allows: encoder noise
/// and sampling-time jitter.
pub const POSITION_SLACK_STEPS: u32 = 10;
/// Bad reads (position jumps) in a row that abort.
pub const MAX_BAD_READS: u8 = 3;

/// What made a reply impossible.
#[derive(Clone, Debug, PartialEq)]
pub enum Suspect {
    /// Further than the commanded speed allows since the last good sample.
    Position {
        previous: u16,
        now: u16,
        allowed: u32,
    },
}

/// A validated reply (header, ID, length, checksum and error byte all fine)
/// whose values are impossible next to the last good sample. The sample is
/// skipped; both raw frames are kept for the log.
#[derive(Clone, Debug, PartialEq)]
pub struct BadRead {
    pub id: u8,
    pub suspect: Suspect,
    /// Bad reads in a row, this one included.
    pub in_a_row: u8,
    /// The last good reply and this one.
    pub previous_raw: Vec<u8>,
    pub now_raw: Vec<u8>,
    /// Other fields of either reply holding the suspect value, which would
    /// point to a framing or offset error.
    pub matches: Vec<String>,
}

impl std::fmt::Display for BadRead {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let what = match self.suspect {
            Suspect::Position {
                previous,
                now,
                allowed,
            } => format!(
                "POSITION JUMP {previous} -> {now} ({} steps, at most {allowed} allowed)",
                previous.abs_diff(now)
            ),
        };
        let matches = if self.matches.is_empty() {
            "no other field holds that value".to_string()
        } else {
            format!("same value in {}", self.matches.join(", "))
        };
        write!(
            f,
            "BAD READ ID {}: {what}, sample skipped ({} in a row); {matches}; previous reply [{}], this reply [{}]",
            self.id,
            self.in_a_row,
            hex(&self.previous_raw),
            hex(&self.now_raw)
        )
    }
}

/// Field names of a 17-byte feedback reply (read of 11 bytes at address 56).
const FEEDBACK_FIELDS: [&str; 17] = [
    "header",
    "header",
    "id",
    "length",
    "error",
    "position lo",
    "position hi",
    "speed lo",
    "speed hi",
    "load lo",
    "load hi",
    "voltage",
    "temperature",
    "address 64",
    "status",
    "moving",
    "checksum",
];

/// Where else `value` appears in `raw`: every byte equal to it (when it fits
/// a byte) and every little-endian pair equal to it, except `skip` (the
/// suspect field itself in the suspect reply).
fn field_matches(value: u16, raw: &[u8], reply: &str, skip: &[usize]) -> Vec<String> {
    let name = |i: usize| FEEDBACK_FIELDS.get(i).copied().unwrap_or("byte");
    let mut found = vec![];
    if let Ok(byte) = u8::try_from(value) {
        for (i, &b) in raw.iter().enumerate() {
            if b == byte && !skip.contains(&i) {
                found.push(format!("{reply} {} (byte {i})", name(i)));
            }
        }
    }
    if value > 0xff {
        for i in 0..raw.len().saturating_sub(1) {
            if u16::from_le_bytes([raw[i], raw[i + 1]]) == value && !skip.contains(&i) {
                found.push(format!(
                    "{reply} bytes {i}-{} ({}..{})",
                    i + 1,
                    name(i),
                    name(i + 1)
                ));
            }
        }
    }
    found
}

/// The judgement on one sample.
#[derive(Clone, Debug, PartialEq)]
pub enum Sample {
    Good(Feedback),
    /// Skip it. Already counted; the caller logs it.
    Bad(BadRead),
}

/// Judges consecutive feedback samples of one axis.
///
/// - Temperature never makes a sample bad. It is decided only on the median
///   of the last `TEMP_MEDIAN_OF` readings: a median at or above
///   `MAX_TEMPERATURE_C` aborts. Single spikes, seen only while the motor is
///   driven, cannot move the median.
/// - A sample is bad when its position moved further than `max_speed`
///   allows since the last good sample. Bad samples are skipped, and
///   `MAX_BAD_READS` in a row abort. Failed reads are errors at once.
#[derive(Debug, Default)]
pub struct Watch {
    last: Option<(Feedback, Vec<u8>, Instant)>,
    bad: u8,
    temps: std::collections::VecDeque<u8>,
}

impl Watch {
    /// `max_speed` is the highest speed (steps/s) commanded to this axis, or
    /// `None` when it may be moved by hand (torque off): then position is not
    /// judged.
    pub fn sample(
        &mut self,
        id: u8,
        f: Feedback,
        raw: Vec<u8>,
        now: Instant,
        max_speed: Option<u16>,
    ) -> Result<Sample> {
        if self.temps.len() == TEMP_MEDIAN_OF {
            self.temps.pop_front();
        }
        self.temps.push_back(f.temperature_c);
        if let Some(median) = self.temperature_c() {
            ensure!(
                median < MAX_TEMPERATURE_C,
                "ID {id}: median temperature {median} C of the last {TEMP_MEDIAN_OF} readings {:?} at or above {MAX_TEMPERATURE_C} C; this reply [{}]",
                self.temps,
                hex(&raw)
            );
        }
        let suspect = self.last.as_ref().and_then(|(last, _, at)| {
            let speed = max_speed?;
            let dt = now.saturating_duration_since(*at).as_secs_f64();
            // 1.5 x the commanded speed over the elapsed time, plus slack.
            let allowed = (f64::from(speed) * dt * 1.5) as u32 + POSITION_SLACK_STEPS;
            (u32::from(last.position.abs_diff(f.position)) > allowed).then_some(Suspect::Position {
                previous: last.position,
                now: f.position,
                allowed,
            })
        });
        let Some(suspect) = suspect else {
            self.bad = 0;
            self.last = Some((f, raw, now));
            return Ok(Sample::Good(f));
        };
        self.bad += 1;
        let previous_raw = self.last.as_ref().map(|l| l.1.clone()).unwrap_or_default();
        let Suspect::Position { now: value, .. } = suspect;
        let mut matches = field_matches(value, &raw, "this reply", &[5]);
        matches.extend(field_matches(value, &previous_raw, "previous reply", &[]));
        let bad = BadRead {
            id,
            suspect,
            in_a_row: self.bad,
            previous_raw,
            now_raw: raw,
            matches,
        };
        ensure!(
            self.bad < MAX_BAD_READS,
            "{bad}; aborting after {MAX_BAD_READS} bad reads in a row"
        );
        Ok(Sample::Bad(bad))
    }

    /// Median of the last `TEMP_MEDIAN_OF` readings, once there are that many.
    pub fn temperature_c(&self) -> Option<u8> {
        if self.temps.len() < TEMP_MEDIAN_OF {
            return None;
        }
        let mut sorted: Vec<u8> = self.temps.iter().copied().collect();
        sorted.sort_unstable();
        Some(sorted[TEMP_MEDIAN_OF / 2])
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Calibration {
    pub position_before: u16,
    /// Raw register value and signed steps.
    pub offset_before: (u16, i16),
    pub position_after: u16,
    pub offset_after: (u16, i16),
    pub lock_after: u8,
}

/// Address 31: bit 11 is the sign, bits 0–10 the magnitude, bit 12 adds 2048.
/// 0–2047 → 0..2047, 2048–4095 → 0..−2047, 4096–6143 → 2048..4095,
/// 6144–8191 → −2048..−4095 (Waveshare memory map).
pub fn decode_offset(raw: u16) -> i16 {
    let magnitude = (raw & 0x7ff) as i16 + if raw & 0x1000 != 0 { 2048 } else { 0 };
    if raw & 0x800 != 0 {
        -magnitude
    } else {
        magnitude
    }
}

/// Steps (0.087 ° each) from the target that count as arrived.
pub const ARRIVED_STEPS: u16 = 5;
/// By this time after the goal is set the axis must be within
/// `SETTLE_MAX_ERROR`: the shortest deadline, for short moves. Long moves get
/// more time from [`settle_deadline`].
pub const SETTLE_DEADLINE: Duration = Duration::from_secs(3);
pub const SETTLE_MAX_ERROR: u16 = 20;
/// Hard stop for a move that is close but never reports arrival.
pub const MOVE_TIMEOUT: Duration = Duration::from_secs(15);
pub const MIN_VOLTAGE_TENTHS: u8 = 110;
/// A median of the last `TEMP_MEDIAN_OF` readings at or above this aborts.
pub const MAX_TEMPERATURE_C: u8 = 60;

/// The arrival deadline for a move of `distance` steps at `speed` steps/s and
/// `accel` x100 steps/s²: 1.5 times the expected travel time (distance / speed,
/// plus one speed ramp) plus 1 s, at least [`SETTLE_DEADLINE`] and at most
/// [`MOVE_TIMEOUT`], which stays the hard stop.
pub fn settle_deadline(distance: u16, speed: u16, accel: u8) -> Duration {
    let speed = f64::from(speed.max(1));
    let travel = f64::from(distance) / speed + speed / (f64::from(accel.max(1)) * 100.0);
    Duration::from_secs_f64(travel * 1.5 + 1.0).clamp(SETTLE_DEADLINE, MOVE_TIMEOUT)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Progress {
    Arrived,
    Moving,
}

/// Judge one feedback sample taken `elapsed` after the goal was set. By
/// `deadline` (see [`settle_deadline`]) the axis must be within
/// `SETTLE_MAX_ERROR`. An error means the caller must switch torque off on
/// this axis. Temperature is judged across samples by `Watch`.
pub fn progress(
    f: &Feedback,
    target: u16,
    elapsed: Duration,
    deadline: Duration,
) -> Result<Progress> {
    ensure!(
        f.voltage_tenths >= MIN_VOLTAGE_TENTHS,
        "voltage {:.1} V below {:.1} V",
        f64::from(f.voltage_tenths) / 10.0,
        f64::from(MIN_VOLTAGE_TENTHS) / 10.0
    );
    let error = f.position.abs_diff(target);
    if error <= ARRIVED_STEPS && !f.moving {
        return Ok(Progress::Arrived);
    }
    ensure!(
        elapsed < deadline || error <= SETTLE_MAX_ERROR,
        "{error} steps from target {target} after {} ms (limit {SETTLE_MAX_ERROR} steps at {:.1} s)",
        elapsed.as_millis(),
        deadline.as_secs_f64()
    );
    ensure!(
        elapsed < MOVE_TIMEOUT,
        "did not settle within {} s ({error} steps from target)",
        MOVE_TIMEOUT.as_secs()
    );
    Ok(Progress::Moving)
}

/// Zero speed or acceleration means "maximum" on this servo, so both must be nonzero.
fn check_motion(id: u8, position: u16, speed: u16, accel: u8) -> Result<()> {
    ensure!(
        matches!(id, PAN | TILT),
        "motion only on the neck axes (IDs 1 and 2)"
    );
    ensure!(position < 4096, "invalid encoder goal {position}");
    ensure!(
        (1..=SPEED_CAP).contains(&speed),
        "speed {speed} outside 1..={SPEED_CAP}"
    );
    ensure!(
        (1..=ACCEL_CAP).contains(&accel),
        "acceleration {accel} outside 1..={ACCEL_CAP}"
    );
    Ok(())
}

#[cfg(feature = "serial")]
pub fn open(device: &str) -> Result<Sts<Box<dyn serialport::SerialPort>>> {
    use serialport::{ClearBuffer, DataBits, FlowControl, Parity, StopBits};
    let port = serialport::new(device, 1_000_000)
        .data_bits(DataBits::Eight)
        .parity(Parity::None)
        .stop_bits(StopBits::One)
        .flow_control(FlowControl::None)
        .exclusive(true)
        .timeout(std::time::Duration::from_millis(50))
        .open()
        .with_context(|| format!("opening STS adapter {device}"))?;
    port.clear(ClearBuffer::Input)?;
    Ok(Sts(port))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    /// One scripted reply per written packet; `None` is a silent servo, which
    /// times out like the real serial port.
    struct Scripted {
        script: VecDeque<Option<Vec<u8>>>,
        pending: std::io::Cursor<Vec<u8>>,
        sent: Vec<Vec<u8>>,
        clears: usize,
    }

    impl Scripted {
        fn new(script: impl IntoIterator<Item = Option<(u8, &'static [u8])>>) -> Sts<Self> {
            Sts(Self {
                script: script
                    .into_iter()
                    .map(|r| r.map(|(id, data)| packet(id, 0, data).unwrap()))
                    .collect(),
                pending: std::io::Cursor::new(vec![]),
                clears: 0,
                sent: vec![],
            })
        }
    }

    impl Read for Scripted {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            match self.pending.read(out)? {
                0 => Err(std::io::ErrorKind::TimedOut.into()),
                n => Ok(n),
            }
        }
    }

    impl Write for Scripted {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.sent.push(bytes.to_vec());
            let reply = self
                .script
                .pop_front()
                .expect("unscripted packet")
                .unwrap_or_default();
            // Like a real port: new bytes queue behind anything still unread.
            let pos = self.pending.position() as usize;
            let mut queued = self.pending.get_ref()[pos..].to_vec();
            queued.extend(reply);
            self.pending = std::io::Cursor::new(queued);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Link for Scripted {
        fn clear_input(&mut self) -> std::io::Result<()> {
            self.clears += 1;
            self.pending = std::io::Cursor::new(vec![]);
            Ok(())
        }
    }

    #[test]
    fn published_waveshare_frames() {
        assert_eq!(packet(1, 1, &[]).unwrap(), [255, 255, 1, 2, 1, 0xfb]);
        assert_eq!(
            packet(1, 2, &[0x38, 2]).unwrap(),
            [255, 255, 1, 4, 2, 0x38, 2, 0xbe]
        );
        assert_eq!(
            packet(1, 3, &[0x2a, 0, 8, 0, 0, 0xe8, 3]).unwrap(),
            [255, 255, 1, 9, 3, 0x2a, 0, 8, 0, 0, 0xe8, 3, 0xd5]
        );
        assert_eq!(
            packet(1, 3, &[40, 0]).unwrap(),
            [255, 255, 1, 4, 3, 40, 0, 0xcf]
        );
        assert_eq!(packet(1, 0x0a, &[]).unwrap(), [255, 255, 1, 2, 0x0a, 0xf2]);
        assert_eq!(packet(253, 1, &[]).unwrap(), [255, 255, 253, 2, 1, 0xff]);
        assert!(packet(254, 3, &[40, 1]).is_err());
        assert!(packet(255, 1, &[]).is_err());
    }

    #[test]
    fn checksum_matches_published_replies() {
        // Ping reply FF FF 01 02 00 FC and position reply FF FF 01 04 00 18 05 DD.
        assert_eq!(checksum(&[1, 2, 0]), 0xfc);
        assert_eq!(checksum(&[1, 4, 0, 0x18, 0x05]), 0xdd);
        // The sum wraps to its low byte before inversion.
        assert_eq!(checksum(&[0xff, 0xff, 0x03]), !0x01);
    }

    #[test]
    fn ping_reports_presence_and_silence() {
        let mut port = Scripted::new([Some((1, &[][..])), None]);
        assert!(port.ping(1).unwrap());
        assert!(!port.ping(2).unwrap());
        assert_eq!(port.0.sent[1], [255, 255, 2, 2, 1, 0xfa]);
    }

    #[test]
    fn ping_rejects_corrupt_reply() {
        let mut port = Sts(Scripted {
            script: [Some(vec![255, 255, 1, 2, 0, 0x00])].into(),
            pending: std::io::Cursor::new(vec![]),
            clears: 0,
            sent: vec![],
        });
        assert!(port.ping(1).is_err());
    }

    #[test]
    fn feedback_decodes_position_voltage_temperature() {
        // Position 0x0518, speed -5, load +3, 12.1 V, 31 °C, status 0, not moving.
        let data: &'static [u8] = &[0x18, 0x05, 5, 0x80, 3, 0, 121, 31, 0, 0, 0];
        let mut port = Scripted::new([Some((2, data))]);
        let f = port.feedback(2).unwrap();
        assert_eq!(port.0.sent[0], packet(2, 2, &[56, 11]).unwrap());
        assert_eq!(
            f,
            Feedback {
                position: 1304,
                speed: -5,
                load_tenths_percent: 3,
                voltage_tenths: 121,
                temperature_c: 31,
                moving: false,
            }
        );
    }

    #[test]
    fn change_id_unlocks_writes_relocks_and_never_moves() {
        for ack_id in [1, 2] {
            let mut port = Scripted::new([
                Some((1, &[1][..])), // ID
                Some((1, &[1])),     // ack level
                Some((1, &[0])),     // torque off
                Some((1, &[1])),     // locked
                None,                // ID 2 silent
                Some((1, &[])),      // unlock
                Some((ack_id, &[])), // ID write ack from either side
                Some((2, &[])),      // relock
                Some((2, &[2])),     // read back ID
                Some((2, &[1])),     // read back lock
            ]);
            port.change_id(1, 2).unwrap();
            let writes: Vec<_> = port.0.sent.iter().filter(|p| p[4] == 3).cloned().collect();
            assert_eq!(
                writes,
                vec![
                    vec![255, 255, 1, 4, 3, 55, 0, 0xc0],
                    vec![255, 255, 1, 4, 3, 5, 2, 0xf0],
                    vec![255, 255, 2, 4, 3, 55, 1, 0xbe],
                ]
            );
            assert!(port.0.sent.iter().all(|p| p[2] != 254));
            assert!(
                port.0
                    .sent
                    .iter()
                    .filter(|p| p[4] == 3)
                    .all(|p| matches!(p[5], 5 | 55))
            );
        }
    }

    #[test]
    fn change_id_refuses_occupied_target_without_writing() {
        let mut port = Scripted::new([
            Some((1, &[1][..])),
            Some((1, &[1])),
            Some((1, &[0])),
            Some((1, &[1])),
            Some((2, &[])), // ID 2 answers
        ]);
        assert!(port.change_id(1, 2).is_err());
        assert!(port.0.sent.iter().all(|p| p[4] != 3));
    }

    #[test]
    fn change_id_refuses_torque_on_and_bad_ids() {
        let mut port = Scripted::new([Some((1, &[1][..])), Some((1, &[1])), Some((1, &[1]))]);
        assert!(port.change_id(1, 2).is_err());
        assert!(port.0.sent.iter().all(|p| p[4] != 3));
        let mut port = Scripted::new([]);
        assert!(port.change_id(1, 1).is_err());
        assert!(port.change_id(1, 254).is_err());
        assert!(port.0.sent.is_empty());
    }

    #[test]
    fn motion_writes_stay_on_neck_axes() {
        let mut port = Scripted::new([]);
        assert!(port.torque(3, true).is_err());
        assert!(port.goal_with(7, 2048, 120, 8).is_err());
        assert!(port.0.sent.is_empty());
    }

    /// Preflight replies for a pan servo at `position`, limits 0..=4095.
    fn preflight_ok(position: &'static [u8]) -> Vec<Option<(u8, &'static [u8])>> {
        let mut feedback: Vec<u8> = position.to_vec();
        feedback.extend_from_slice(&[0, 0, 0, 0, 120, 30, 0, 0, 0]);
        vec![
            Some((1, &[1, 0, 0, 1, 0, 0, 0xff, 0x0f][..])), // ID, baud, delay, ack, min, max
            Some((1, &[0])),                                // position mode
            Some((1, &[1])),                                // EEPROM locked
            Some((1, &[0])),                                // torque off
            Some((1, feedback.leak())),
        ]
    }

    #[test]
    fn start_move_holds_then_arms_then_goes() {
        let mut script = preflight_ok(&[0x0b, 0x08]); // 2059
        script.extend([Some((1, &[][..])), Some((1, &[])), Some((1, &[]))]);
        let mut port = Scripted::new(script);
        let start = port.start_move(1, 2048, 300, 25).unwrap();
        assert_eq!(start.position, 2059);
        let writes: Vec<_> = port.0.sent.iter().filter(|p| p[4] == 3).cloned().collect();
        assert_eq!(
            writes,
            vec![
                packet(1, 3, &[41, 25, 0x0b, 0x08, 0, 0, 0x2c, 0x01]).unwrap(),
                packet(1, 3, &[40, 1]).unwrap(),
                packet(1, 3, &[41, 25, 0x00, 0x08, 0, 0, 0x2c, 0x01]).unwrap(),
            ]
        );
    }

    #[test]
    fn start_move_releases_torque_when_goal_fails() {
        let mut script = preflight_ok(&[0x0b, 0x08]);
        // Hold acknowledged, torque on acknowledged, goal silent, release acknowledged.
        script.extend([Some((1, &[][..])), Some((1, &[])), None, Some((1, &[]))]);
        let mut port = Scripted::new(script);
        assert!(port.start_move(1, 2048, 300, 25).is_err());
        assert_eq!(
            port.0.sent.last().unwrap(),
            &packet(1, 3, &[40, 0]).unwrap()
        );
    }

    #[test]
    fn start_move_rejects_unsafe_arguments_before_sending() {
        let mut port = Scripted::new([]);
        for (id, target, speed, accel) in [
            (3, 2048, 300, 25), // not a neck axis
            (0, 2048, 300, 25), // not a neck axis
            (1, 4096, 300, 25), // out of range
            (1, 2048, 0, 25),   // zero speed means maximum
            (1, 2048, 301, 25), // above speed cap
            (1, 2048, 300, 0),  // zero acceleration means maximum
            (1, 2048, 300, 26), // above acceleration cap
        ] {
            assert!(port.start_move(id, target, speed, accel).is_err());
        }
        assert!(port.0.sent.is_empty());
    }

    #[test]
    fn start_move_refuses_target_outside_servo_limits() {
        let mut port = Scripted::new([Some((1, &[1, 0, 0, 1, 0, 0, 0x00, 0x04][..]))]); // max 1024
        assert!(port.start_move(1, 2048, 300, 25).is_err());
        assert!(port.0.sent.iter().all(|p| p[4] != 3));
    }

    #[test]
    fn start_move_refuses_when_torque_already_on() {
        let mut script = preflight_ok(&[0x0b, 0x08]);
        script[3] = Some((1, &[1]));
        script.truncate(4);
        let mut port = Scripted::new(script);
        assert!(port.start_move(1, 2048, 300, 25).is_err());
        assert!(port.0.sent.iter().all(|p| p[4] != 3));
    }

    /// Replies for the torque-on retarget path of `move_to` on the pan servo.
    fn retarget_ok(position: &'static [u8]) -> Vec<Option<(u8, &'static [u8])>> {
        let mut feedback: Vec<u8> = position.to_vec();
        feedback.extend_from_slice(&[0, 0, 0, 0, 120, 30, 0, 0, 0]);
        vec![
            Some((1, &[1][..])),                        // torque on
            Some((1, &[1, 0, 0, 1, 0, 0, 0xff, 0x0f])), // settings
            Some((1, &[0])),                            // position mode
            Some((1, &[1])),                            // EEPROM locked
            Some((1, &[1])),                            // torque still on
            Some((1, feedback.leak())),
        ]
    }

    #[test]
    fn move_to_from_torque_off_arms_like_start_move() {
        let mut script = vec![Some((1, &[0][..]))]; // torque off
        script.extend(preflight_ok(&[0x00, 0x08])); // 2048
        script.extend([Some((1, &[][..])), Some((1, &[])), Some((1, &[]))]);
        let mut port = Scripted::new(script);
        assert_eq!(port.move_to(1, 2162, 100, 10).unwrap().position, 2048);
        let writes: Vec<_> = port.0.sent.iter().filter(|p| p[4] == 3).cloned().collect();
        assert_eq!(
            writes,
            vec![
                packet(1, 3, &[41, 10, 0x00, 0x08, 0, 0, 100, 0]).unwrap(),
                packet(1, 3, &[40, 1]).unwrap(),
                packet(1, 3, &[41, 10, 0x72, 0x08, 0, 0, 100, 0]).unwrap(),
            ]
        );
    }

    #[test]
    fn move_to_with_torque_on_only_sets_the_goal() {
        let mut script = retarget_ok(&[0x72, 0x08]); // 2162
        script.push(Some((1, &[])));
        let mut port = Scripted::new(script);
        assert_eq!(port.move_to(1, 1934, 100, 10).unwrap().position, 2162);
        let writes: Vec<_> = port.0.sent.iter().filter(|p| p[4] == 3).cloned().collect();
        assert_eq!(
            writes,
            vec![packet(1, 3, &[41, 10, 0x8e, 0x07, 0, 0, 100, 0]).unwrap()]
        );
        assert!(port.0.sent.iter().all(|p| p[2] == 1));
    }

    #[test]
    fn move_to_failure_releases_only_the_moved_axis() {
        // Goal write unacknowledged.
        let mut script = retarget_ok(&[0x72, 0x08]);
        script.extend([None, Some((1, &[][..]))]);
        let mut port = Scripted::new(script);
        assert!(port.move_to(1, 1934, 100, 10).is_err());
        assert_eq!(
            port.0.sent.last().unwrap(),
            &packet(1, 3, &[40, 0]).unwrap()
        );
        assert!(port.0.sent.iter().all(|p| p[2] == 1));

        // A failed read also releases the axis.
        let mut port = Scripted::new([Some((1, &[1][..])), None, Some((1, &[]))]);
        assert!(port.move_to(1, 1934, 100, 10).is_err());
        assert_eq!(
            port.0.sent.last().unwrap(),
            &packet(1, 3, &[40, 0]).unwrap()
        );
        assert!(port.0.sent.iter().all(|p| p[2] == 1));
    }

    #[test]
    fn move_to_rejects_unsafe_arguments_before_sending() {
        let mut port = Scripted::new([]);
        for (id, target, speed, accel) in [
            (3, 2048, 100, 10),
            (254, 2048, 100, 10),
            (1, 4096, 100, 10),
            (1, 2048, 0, 10),
            (1, 2048, 301, 10),
            (1, 2048, 100, 0),
            (1, 2048, 100, 26),
        ] {
            assert!(port.move_to(id, target, speed, accel).is_err());
        }
        assert!(port.0.sent.is_empty());
    }

    #[test]
    fn move_to_refuses_target_outside_limits_and_releases() {
        let mut port = Scripted::new([
            Some((1, &[1][..])),
            Some((1, &[1, 0, 0, 1, 0, 0, 0x00, 0x04])), // max 1024
            Some((1, &[])),
        ]);
        assert!(port.move_to(1, 2048, 100, 10).is_err());
        let writes: Vec<_> = port.0.sent.iter().filter(|p| p[4] == 3).cloned().collect();
        assert_eq!(writes, vec![packet(1, 3, &[40, 0]).unwrap()]);
    }

    fn sample(position: u16, moving: bool, voltage_tenths: u8, temperature_c: u8) -> Feedback {
        Feedback {
            position,
            speed: 0,
            load_tenths_percent: 0,
            voltage_tenths,
            temperature_c,
            moving,
        }
    }

    #[test]
    fn progress_arrival_deadline_and_limits() {
        let ms = Duration::from_millis;
        let three = SETTLE_DEADLINE;
        let ok = |p, m, t| progress(&sample(p, m, 120, 35), 2162, t, three);
        assert_eq!(ok(2160, false, ms(400)).unwrap(), Progress::Arrived);
        assert_eq!(ok(2165, false, ms(400)).unwrap(), Progress::Arrived);
        // A stopped servo within 5 steps has arrived (seen: stopped 4 short).
        assert_eq!(ok(2158, false, ms(400)).unwrap(), Progress::Arrived);
        assert_eq!(ok(2167, false, ms(400)).unwrap(), Progress::Arrived);
        assert_eq!(ok(2156, false, ms(400)).unwrap(), Progress::Moving);
        assert_eq!(ok(2168, false, ms(400)).unwrap(), Progress::Moving);
        // Within the window but still moving is not arrived.
        assert_eq!(ok(2161, true, ms(400)).unwrap(), Progress::Moving);
        // Far away is fine before the deadline.
        assert_eq!(ok(2048, true, ms(2900)).unwrap(), Progress::Moving);
        // At the deadline more than 20 steps away aborts; 20 is still allowed.
        assert!(ok(2141, true, ms(3000)).is_err());
        assert_eq!(ok(2142, true, ms(3000)).unwrap(), Progress::Moving);
        // Close but never arriving stops at the hard timeout.
        assert!(ok(2150, true, ms(15_000)).is_err());
        // The supply limit applies at any time, even when arrived.
        assert!(progress(&sample(2162, false, 109, 35), 2162, ms(100), three).is_err());
        assert!(progress(&sample(2162, false, 110, 35), 2162, ms(100), three).is_ok());
        // Temperature is judged across samples by Watch, not by one sample.
        assert!(progress(&sample(2162, false, 120, 61), 2162, ms(100), three).is_ok());
    }

    #[test]
    fn long_moves_get_a_longer_arrival_deadline() {
        // Short moves keep the 3 s deadline.
        assert_eq!(settle_deadline(0, 60, 5), SETTLE_DEADLINE);
        assert_eq!(settle_deadline(60, 60, 5), SETTLE_DEADLINE);
        // The tilt move that tripped: 260 steps at 60 steps/s, accel 5.
        let d = settle_deadline(260, 60, 5);
        let expected = 1.5 * (260.0 / 60.0 + 0.12) + 1.0;
        assert!((d.as_secs_f64() - expected).abs() < 1e-6, "{d:?}");
        // At the old 3 s check it was 82 steps away and still moving.
        let f = sample(1718, true, 120, 35);
        let at = Duration::from_millis(3042);
        assert!(progress(&f, 1800, at, SETTLE_DEADLINE).is_err());
        assert_eq!(progress(&f, 1800, at, d).unwrap(), Progress::Moving);
        assert!(progress(&f, 1800, d, d).is_err());
        // Never past the 15 s hard stop.
        assert_eq!(settle_deadline(2048, 60, 5), MOVE_TIMEOUT);
        assert!(progress(&f, 1800, MOVE_TIMEOUT, MOVE_TIMEOUT).is_err());
    }

    /// A 17-byte feedback reply as the servo sends it.
    fn frame(position: u16, voltage: u8, temperature: u8) -> Vec<u8> {
        let [lo, hi] = position.to_le_bytes();
        let mut f = vec![
            0xff,
            0xff,
            1,
            13,
            0,
            lo,
            hi,
            0,
            0,
            0,
            0,
            voltage,
            temperature,
            0,
            0,
            0,
        ];
        f.push(checksum(&f[2..]));
        f
    }

    fn judge(
        w: &mut Watch,
        position: u16,
        t: u8,
        at_ms: u64,
        speed: Option<u16>,
    ) -> Result<Sample> {
        let start = *START.get_or_init(Instant::now);
        w.sample(
            1,
            sample(position, false, 120, t),
            frame(position, 120, t),
            start + Duration::from_millis(at_ms),
            speed,
        )
    }

    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

    fn is_bad(s: &Sample) -> bool {
        matches!(s, Sample::Bad(_))
    }

    #[test]
    fn temperature_spikes_are_never_bad_reads() {
        // The spikes seen in the follow runs: none is a bad read, and a run of
        // them cannot abort while the median stays at the real temperature.
        let mut w = Watch::default();
        for (i, t) in [42, 48, 42, 92, 42, 42, 77, 42, 42, 63, 42, 60, 42, 42]
            .into_iter()
            .enumerate()
        {
            let s = judge(&mut w, 2048, t, i as u64 * 100, Some(150)).unwrap();
            assert!(!is_bad(&s), "{t} C");
        }
        assert_eq!(w.temperature_c(), Some(42));
        // The case that tripped: a reference walked up to 48 C, then real
        // 42 C readings. Nothing is judged against a single earlier reading.
        let mut w = Watch::default();
        for (i, t) in [42, 46, 48, 42, 42, 42, 42].into_iter().enumerate() {
            assert!(!is_bad(
                &judge(&mut w, 2048, t, i as u64 * 100, None).unwrap()
            ));
        }
        assert_eq!(w.temperature_c(), Some(42));
    }

    #[test]
    fn median_of_five_at_60_c_or_more_aborts() {
        let mut w = Watch::default();
        // No decision before five readings.
        for (i, t) in [61, 61, 61, 61].into_iter().enumerate() {
            judge(&mut w, 2048, t, i as u64 * 100, None).unwrap();
            assert_eq!(w.temperature_c(), None);
        }
        let e = judge(&mut w, 2048, 61, 400, None).unwrap_err().to_string();
        assert!(
            e.contains("median temperature 61 C") && e.contains("this reply ["),
            "{e}"
        );
        // Two of five hot: median below 60, fine. Three of five: abort, and
        // exactly 60 counts.
        let mut w = Watch::default();
        for (i, t) in [59, 70, 59, 70, 59].into_iter().enumerate() {
            judge(&mut w, 2048, t, i as u64 * 100, None).unwrap();
        }
        assert_eq!(w.temperature_c(), Some(59));
        assert!(
            judge(&mut w, 2048, 60, 500, None).is_err(),
            "70, 59, 70, 59, 60"
        );
    }

    #[test]
    fn three_position_jumps_in_a_row_abort() {
        let mut w = Watch::default();
        judge(&mut w, 2048, 40, 0, Some(150)).unwrap();
        // 150 steps/s for 100 ms allows 32 steps.
        assert!(is_bad(&judge(&mut w, 2200, 40, 100, Some(150)).unwrap()));
        assert!(is_bad(&judge(&mut w, 2200, 40, 110, Some(150)).unwrap()));
        let e = judge(&mut w, 2200, 40, 120, Some(150))
            .unwrap_err()
            .to_string();
        assert!(
            e.contains("3 bad reads in a row") && e.contains("POSITION JUMP"),
            "{e}"
        );
        // A good read in between restarts the count.
        let mut w = Watch::default();
        judge(&mut w, 2048, 40, 0, Some(150)).unwrap();
        for at in [100, 300] {
            assert!(is_bad(&judge(&mut w, 2300, 40, at, Some(150)).unwrap()));
            assert!(is_bad(
                &judge(&mut w, 2300, 40, at + 10, Some(150)).unwrap()
            ));
            assert!(!is_bad(
                &judge(&mut w, 2048, 40, at + 20, Some(150)).unwrap()
            ));
        }
    }

    #[test]
    fn position_jumps_beyond_the_commanded_speed_are_bad_reads() {
        // 150 steps/s for 100 ms: 15 steps, x1.5 = 22, + 10 slack = 32 allowed.
        let mut w = Watch::default();
        judge(&mut w, 2048, 40, 0, Some(150)).unwrap();
        assert!(!is_bad(&judge(&mut w, 2080, 40, 100, Some(150)).unwrap()));
        let Sample::Bad(bad) = judge(&mut w, 2113, 40, 200, Some(150)).unwrap() else {
            panic!("33 steps in 100 ms is too far");
        };
        assert_eq!(
            bad.suspect,
            Suspect::Position {
                previous: 2080,
                now: 2113,
                allowed: 32
            }
        );
        assert!(
            bad.to_string()
                .contains("POSITION JUMP 2080 -> 2113 (33 steps, at most 32 allowed)")
        );
        // Judged against the last good sample over the time since it.
        assert!(!is_bad(&judge(&mut w, 2113, 40, 300, Some(150)).unwrap()));
        // Torque off (no commanded speed): position is not judged.
        let mut w = Watch::default();
        judge(&mut w, 2048, 40, 0, None).unwrap();
        assert!(!is_bad(&judge(&mut w, 3000, 40, 100, None).unwrap()));
        // A position equal to another field is reported: 0x0c78 = 3192
        // would be voltage 120 (0x78) followed by temperature 12 (0x0c).
        let mut w = Watch::default();
        w.sample(
            1,
            sample(2048, false, 120, 12),
            frame(2048, 120, 12),
            *START.get_or_init(Instant::now),
            Some(150),
        )
        .unwrap();
        let Sample::Bad(bad) = w
            .sample(
                1,
                sample(3192, false, 120, 12),
                frame(3192, 120, 12),
                *START.get_or_init(Instant::now) + Duration::from_millis(100),
                Some(150),
            )
            .unwrap()
        else {
            panic!("a 1144-step jump is a bad read");
        };
        assert!(
            bad.matches
                .contains(&"this reply bytes 11-12 (voltage..temperature)".to_string()),
            "{:?}",
            bad.matches
        );
    }

    #[test]
    fn input_is_cleared_before_every_request() {
        // A late extra byte after the first reply would corrupt the second
        // reply if the input were not cleared before the next request.
        let mut first = packet(1, 0, &[]).unwrap();
        first.push(0xaa);
        let mut port = Sts(Scripted {
            script: [Some(first), Some(packet(1, 0, &[]).unwrap())].into(),
            pending: std::io::Cursor::new(vec![]),
            sent: vec![],
            clears: 0,
        });
        assert!(port.ping(1).unwrap());
        assert!(port.ping(1).unwrap());
        assert_eq!(port.0.clears, 2);
    }

    #[test]
    fn replies_with_wrong_id_or_length_are_rejected() {
        // Reply from ID 2 to a request for ID 1.
        let mut port = Scripted::new([at_id(2, 2048)]);
        assert!(port.feedback(1).is_err());
        // Right ID, but 2 data bytes where 11 were requested; the short frame
        // times out or fails the header check, never decodes.
        let mut port = Scripted::new([Some((1, &[0x00, 0x08][..]))]);
        assert!(port.feedback(1).is_err());
        // Right ID and length, one corrupted temperature byte: checksum fails.
        let [lo, hi] = 2048u16.to_le_bytes();
        let mut frame = packet(1, 0, &[lo, hi, 0, 0, 0, 0, 120, 39, 0, 0, 0]).unwrap();
        frame[12] = 59;
        let mut port = Sts(Scripted {
            script: [Some(frame)].into(),
            pending: std::io::Cursor::new(vec![]),
            sent: vec![],
            clears: 0,
        });
        let error = port.feedback(1).unwrap_err().to_string();
        assert!(error.contains("bad checksum"), "{error}");
        assert!(error.contains("3b"), "raw bytes are in the error: {error}");
    }

    #[test]
    fn feedback_raw_returns_the_whole_frame() {
        let mut port = Scripted::new([at(2048)]);
        let (f, raw) = port.feedback_raw(1).unwrap();
        assert_eq!(f.position, 2048);
        assert_eq!(raw.len(), 17);
        assert_eq!(raw[..5], [0xff, 0xff, 1, 13, 0]);
        assert_eq!(raw[12], 35);
    }

    /// One `feedback` reply at `position`: 12.0 V, 35 °C, not moving.
    fn at(position: u16) -> Option<(u8, &'static [u8])> {
        at_id(1, position)
    }

    fn at_id(id: u8, position: u16) -> Option<(u8, &'static [u8])> {
        let [lo, hi] = position.to_le_bytes();
        let data: Vec<u8> = vec![lo, hi, 0, 0, 0, 0, 120, 35, 0, 0, 0];
        Some((id, data.leak()))
    }

    #[test]
    fn offset_decoding_matches_memory_map() {
        for (raw, steps) in [
            (0, 0),
            (1018, 1018),
            (2047, 2047),
            (2048, 0),
            (2048 + 1018, -1018),
            (4095, -2047),
            (4096, 2048),
            (6143, 4095),
            (6144, -2048),
            (8191, -4095),
        ] {
            assert_eq!(decode_offset(raw), steps, "raw {raw}");
        }
        let mut port = Scripted::new([Some((1, &[0xfa, 0x0b][..]))]);
        assert_eq!(port.offset(1).unwrap(), (3066, -1018));
        assert_eq!(port.0.sent[0], packet(1, 2, &[31, 2]).unwrap());
    }

    #[test]
    fn stable_feedback_accepts_five_steps_rejects_six() {
        let mut port = Scripted::new([at(1000), at(1005), at(1002)]);
        let s = port.stable_feedback(1, 3, Duration::ZERO).unwrap();
        assert_eq!((s.min, s.max, s.feedback.position), (1000, 1005, 1002));
        let mut port = Scripted::new([at(1000), at(1006), at(1002)]);
        assert!(port.stable_feedback(1, 3, Duration::ZERO).is_err());
        assert!(port.0.sent.iter().all(|p| p[4] == 2));
    }

    #[test]
    fn stable_feedback_ignores_a_temperature_spike() {
        let spike: Vec<u8> = vec![0xe9, 0x03, 0, 0, 0, 0, 120, 59, 0, 0, 0];
        let mut port = Scripted::new([at(1000), Some((1, spike.leak())), at(1001)]);
        let s = port.stable_feedback(1, 3, Duration::ZERO).unwrap();
        assert_eq!((s.min, s.max), (1000, 1001));
        assert!(s.bad_reads.is_empty());
    }

    #[test]
    fn calibrate_middle_writes_only_128_and_verifies() {
        let mut port = Scripted::new([
            Some((2, &[0][..])), // torque off
            Some((2, &[1])),     // locked
            at_id(2, 265),
            at_id(2, 266),
            at_id(2, 265),
            Some((2, &[0, 0])), // offset before
            Some((2, &[])),     // write 128
            Some((2, &[0])),    // torque still off
            at_id(2, 2048),
            at_id(2, 2048),
            at_id(2, 2047),
            Some((2, &[0xd9, 0x06])), // offset after: 1753
            Some((2, &[1])),          // still locked
        ]);
        let c = port.calibrate_middle(2, 3, Duration::ZERO).unwrap();
        assert_eq!(
            c,
            Calibration {
                position_before: 265,
                offset_before: (0, 0),
                position_after: 2047,
                offset_after: (1753, 1753),
                lock_after: 1,
            }
        );
        let writes: Vec<_> = port.0.sent.iter().filter(|p| p[4] == 3).cloned().collect();
        assert_eq!(writes, vec![packet(2, 3, &[40, 128]).unwrap()]);
        assert!(port.0.sent.iter().all(|p| p[2] == 2));
    }

    #[test]
    fn calibrate_middle_refuses_torque_on_unlocked_unstable_or_other_ids() {
        let mut port = Scripted::new([Some((1, &[1][..]))]);
        assert!(port.calibrate_middle(1, 3, Duration::ZERO).is_err());
        let mut port = Scripted::new([Some((1, &[0][..])), Some((1, &[0]))]);
        assert!(port.calibrate_middle(1, 3, Duration::ZERO).is_err());
        let mut port = Scripted::new([
            Some((1, &[0][..])),
            Some((1, &[1])),
            at(1024),
            at(1040),
            at(1024),
        ]);
        assert!(port.calibrate_middle(1, 3, Duration::ZERO).is_err());
        assert!(port.0.sent.iter().all(|p| p[4] != 3));
        let mut port = Scripted::new([]);
        assert!(port.calibrate_middle(3, 3, Duration::ZERO).is_err());
        assert!(port.0.sent.is_empty());
    }

    #[test]
    fn calibrate_middle_reports_wrong_result_and_releases_unexpected_torque() {
        // Reads 1500 after: error, nothing written but the 128.
        let mut port = Scripted::new([
            Some((1, &[0][..])),
            Some((1, &[1])),
            at(1024),
            at(1024),
            Some((1, &[0, 0])),
            Some((1, &[])),
            Some((1, &[0])),
            at(1500),
            at(1500),
            Some((1, &[0, 0])),
            Some((1, &[1])),
        ]);
        assert!(port.calibrate_middle(1, 2, Duration::ZERO).is_err());
        let writes: Vec<_> = port.0.sent.iter().filter(|p| p[4] == 3).cloned().collect();
        assert_eq!(writes, vec![packet(1, 3, &[40, 128]).unwrap()]);

        // Torque reads on after the command: switch it off and fail.
        let mut port = Scripted::new([
            Some((1, &[0][..])),
            Some((1, &[1])),
            at(1024),
            at(1024),
            Some((1, &[0, 0])),
            Some((1, &[])),
            Some((1, &[1])),
            Some((1, &[])),
        ]);
        assert!(port.calibrate_middle(1, 2, Duration::ZERO).is_err());
        assert_eq!(
            port.0.sent.last().unwrap(),
            &packet(1, 3, &[40, 0]).unwrap()
        );
    }

    #[test]
    fn torque_enabled_reads_switch_only() {
        let mut port = Scripted::new([Some((2, &[0][..])), Some((2, &[1])), Some((2, &[128]))]);
        assert!(!port.torque_enabled(2).unwrap());
        assert!(port.torque_enabled(2).unwrap());
        assert!(port.torque_enabled(2).is_err());
        assert!(
            port.0
                .sent
                .iter()
                .all(|p| p == &packet(2, 2, &[40, 1]).unwrap())
        );
    }
}
