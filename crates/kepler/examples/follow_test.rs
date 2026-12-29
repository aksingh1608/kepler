//! First follow-me runs on the Jetson, without the voice conversation.
//!
//! Runs the real pieces: the eyes (camera and detector), `kepler_core::Room`
//! (one person -> follow target in degrees from the camera intrinsics) and
//! `neck::Head` (the follow controller with its safety stops).
//!
//! ```text
//! cargo run --release -p kepler --features jetson --example follow_test -- sign
//! cargo run --release -p kepler --features jetson --example follow_test -- run 60
//! ```
//!
//! `sign` arms the head where it stands, then makes one small pan move and one
//! small tilt move toward the person and checks that each error got smaller.
//! `run` follows for the given seconds and logs once per second.
//!
//! On the end of a run, Ctrl-C, SIGTERM, SIGHUP or any other error, both axes
//! move slowly back to their centres, then torque goes off. A safety stop
//! (read failure, voltage under 11 V, load over 40 % for more than 1 s, three
//! bad reads in a row, a median of the last 5 temperatures at 60 C or more,
//! and the neck crate's other trips) switches torque off at once instead. A
//! single bad read (a position jump the speed cannot explain) is logged with
//! both raw replies and skipped. Temperature spikes are never bad reads.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use kepler_core::{Bus, Config, NeckConfig, Room, Sight, SightReceiver, Supervisor, sight_channel};
use neck::{Head, PAN, Report, TILT};

const CONFIG_PATH: &str = "config/kepler.toml";
const TICK: Duration = Duration::from_millis(50);
const WAIT_FOR_PERSON: Duration = Duration::from_secs(30);
/// The sign check needs at least this much error on an axis.
const SIGN_MIN_ERROR_DEG: f32 = 4.0;
const SIGN_WAIT: Duration = Duration::from_secs(20);
const SIGN_SAMPLE: Duration = Duration::from_millis(600);
const SIGN_SETTLE: Duration = Duration::from_millis(1500);

enum Mode {
    Sign,
    Run(Duration),
}

/// Why the motion stopped: safety stops switch torque off at once, anything
/// else parks first.
enum Stop {
    Safety(anyhow::Error),
    Other(anyhow::Error),
}

impl From<anyhow::Error> for Stop {
    fn from(e: anyhow::Error) -> Self {
        Stop::Other(e)
    }
}

fn safety<T>(r: Result<T>) -> Result<T, Stop> {
    r.map_err(Stop::Safety)
}

#[tokio::main]
async fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let mode = match args.next().as_deref() {
        Some("sign") => Mode::Sign,
        Some("run") => {
            let secs = args
                .next()
                .map_or(Ok(60), |s| s.parse())
                .context("seconds")?;
            Mode::Run(Duration::from_secs(secs))
        }
        _ => bail!("usage: follow_test sign | run [seconds]"),
    };
    tracing_subscriber::fmt().with_target(false).init();
    let config = Config::load(CONFIG_PATH).with_context(|| format!("loading {CONFIG_PATH}"))?;
    let neck = config
        .neck
        .clone()
        .context("follow_test needs the measured [neck] calibration")?;
    let config = Arc::new(config);

    let bus = Bus::new(config.bus_capacity);
    let (sight_tx, sight_rx) = sight_channel();
    let stop = Arc::new(AtomicBool::new(false));
    tokio::spawn(watch_signals(Arc::clone(&stop)));

    let mut parts = Supervisor::new(bus.clone());
    parts.spawn(eyes::NAME, eyes::run(bus.clone(), config.clone(), sight_tx));
    parts.spawn("room", room(bus.clone(), sight_rx.clone()));

    // Motion runs on its own thread so it can park slowly after the camera
    // and room parts have shut down.
    let (done_tx, done_rx) = tokio::sync::oneshot::channel();
    let motion = {
        let bus = bus.clone();
        thread::spawn(move || {
            let result = follow(&mode, neck, &bus, &sight_rx, &stop);
            let _ = done_tx.send(());
            result
        })
    };
    let parts_result = parts
        .run(async {
            let _ = done_rx.await;
            Ok(())
        })
        .await;
    let motion_result = motion
        .join()
        .map_err(|_| anyhow!("motion thread panicked"))?;
    motion_result.and(parts_result)
}

async fn watch_signals(stop: Arc<AtomicBool>) {
    use tokio::signal::unix::{SignalKind, signal};
    let (Ok(mut term), Ok(mut hup)) = (
        signal(SignalKind::terminate()),
        signal(SignalKind::hangup()),
    ) else {
        tracing::error!("could not listen for SIGTERM/SIGHUP");
        return;
    };
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = term.recv() => {}
        _ = hup.recv() => {}
    }
    eprintln!("signal received: parking the head");
    stop.store(true, Ordering::Relaxed);
}

/// Keeps the follow target on the bus up to date.
async fn room(bus: Bus, mut sight: SightReceiver) -> Result<()> {
    let mut room = Room::default();
    while !bus.is_stopped() {
        let active = room.wait_for_change(&bus, &mut sight).await?;
        tracing::info!(
            "room: one person {}",
            if active { "in view" } else { "gone" }
        );
    }
    Ok(())
}

fn follow(
    mode: &Mode,
    neck: NeckConfig,
    bus: &Bus,
    sight: &SightReceiver,
    stop: &AtomicBool,
) -> Result<()> {
    let port = neck::open(&neck.device)?;
    let mut head = Head::new(port, neck)?;
    let start = head.check_start()?;
    println!(
        "Start: pan {} tilt {}, {:.1} V, both within 3 deg of centre",
        start[0].position,
        start[1].position,
        f32::from(start[0].voltage_tenths) / 10.0
    );
    let ctx = Ctx { bus, sight, stop };
    let result = match mode {
        Mode::Sign => sign_check(&mut head, &ctx),
        Mode::Run(time) => run(&mut head, &ctx, *time),
    };
    match result {
        Err(Stop::Safety(e)) => {
            let off = head.release();
            println!("SAFETY STOP: {e:#}");
            off?;
            println!("Torque off confirmed on both servos.");
            Err(e)
        }
        other => {
            println!("Parking: both axes slowly back to centre, then torque off...");
            match head.park() {
                Ok(f) => println!(
                    "Parked: pan {} tilt {}, torque off on both servos.",
                    f[0].position, f[1].position
                ),
                Err(e) => return Err(e),
            }
            match other {
                Err(Stop::Other(e)) => Err(e),
                _ => Ok(()),
            }
        }
    }
}

struct Ctx<'a> {
    bus: &'a Bus,
    sight: &'a SightReceiver,
    stop: &'a AtomicBool,
}

impl Ctx<'_> {
    fn interrupted(&self) -> Result<(), Stop> {
        if self.stop.load(Ordering::Relaxed) || self.bus.is_stopped() {
            return Err(Stop::Other(anyhow!("interrupted")));
        }
        Ok(())
    }

    fn fps(&self) -> f32 {
        match &*self.sight.borrow() {
            Sight::Frame(f) => f.fps,
            Sight::NoPicture(_) => 0.0,
        }
    }
}

/// Mean aim error over `time` while holding still, with safety checks every
/// tick. `None` if fewer than five fresh targets came in.
fn sample_error(
    head: &mut Head<impl neck::Link>,
    ctx: &Ctx,
    time: Duration,
) -> Result<Option<[f32; 2]>, Stop> {
    let start = Instant::now();
    let mut sum = [0.0; 2];
    let mut n = 0;
    let mut last = None;
    while start.elapsed() < time {
        ctx.interrupted()?;
        safety(head.feedback(Instant::now()))?;
        if let Some(t) = ctx.bus.target()
            && last != Some(t.captured_at_ms)
            && kepler_core::unix_ms().saturating_sub(t.captured_at_ms) <= 250
            && let Some(e) = t.error_deg
        {
            last = Some(t.captured_at_ms);
            sum[0] += e[0];
            sum[1] += e[1];
            n += 1;
        }
        thread::sleep(TICK);
    }
    Ok((n >= 5).then(|| [sum[0] / n as f32, sum[1] / n as f32]))
}

fn sign_check(head: &mut Head<impl neck::Link>, ctx: &Ctx) -> Result<(), Stop> {
    let f = safety(head.arm(Instant::now()))?;
    println!(
        "Armed where it stands: pan {} tilt {}. Holding.",
        f[0].position, f[1].position
    );
    for (name, i, id) in [("pan", 0, PAN), ("tilt", 1, TILT)] {
        let start = Instant::now();
        let before = loop {
            match sample_error(head, ctx, SIGN_SAMPLE)? {
                Some(e) if e[i].abs() >= SIGN_MIN_ERROR_DEG => break e[i],
                Some(e) => println!(
                    "  {name}: error {:+.1} deg, need at least {SIGN_MIN_ERROR_DEG} deg off centre",
                    e[i]
                ),
                None => println!("  {name}: no single person in view"),
            }
            if start.elapsed() > SIGN_WAIT {
                return Err(Stop::Other(anyhow!(
                    "{name}: no person at least {SIGN_MIN_ERROR_DEG} deg off centre within {} s",
                    SIGN_WAIT.as_secs()
                )));
            }
        };
        let from = safety(head.feedback(Instant::now()))?[i].position;
        let goal = safety(head.nudge(id, before, Instant::now()))?;
        let settle = Instant::now();
        while settle.elapsed() < SIGN_SETTLE {
            ctx.interrupted()?;
            safety(head.feedback(Instant::now()))?;
            thread::sleep(TICK);
        }
        let read = safety(head.feedback(Instant::now()))?;
        let after = sample_error(head, ctx, SIGN_SAMPLE)?
            .ok_or_else(|| anyhow!("{name}: person lost during the sign check"))?[i];
        println!(
            "  {name}: error {before:+.1} deg -> {after:+.1} deg after a move {from} -> {goal} (read {}, load {:+.1} %)",
            read[i].position,
            f32::from(read[i].load_tenths_percent) / 10.0
        );
        if after.abs() >= before.abs() {
            return Err(Stop::Other(anyhow!(
                "SIGN CHECK FAILED on {name}: the error grew from {before:+.1} to {after:+.1} deg"
            )));
        }
        println!("  {name}: sign OK, the error got smaller");
    }
    println!("SIGN CHECK PASSED on pan and tilt");
    Ok(())
}

#[derive(Default)]
struct Stats {
    errors: kepler_core::FollowErrors,
    lost: Duration,
    longest_lost: Duration,
    lost_now: Duration,
    max_load: [i16; 2],
    bad_reads: u32,
    /// Error sign reversals outside the dead band, per axis: a sign of
    /// overshoot or oscillation.
    flips: [u32; 2],
    last_sign: [f32; 2],
}

impl Stats {
    fn add(&mut self, r: &Report, dt: Duration) {
        self.bad_reads = r.bad_reads;
        if r.skipped {
            // A bad read: the person was not looked for in this update.
            return;
        }
        for (m, f) in self.max_load.iter_mut().zip(r.feedback) {
            *m = (*m).max(f.load_tenths_percent.abs());
        }
        match r.error_deg {
            Some(e) => {
                for i in 0..2 {
                    if e[i].abs() >= neck::DEADBAND_DEG {
                        let sign = e[i].signum();
                        if self.last_sign[i] != 0.0 && sign != self.last_sign[i] {
                            self.flips[i] += 1;
                        }
                        self.last_sign[i] = sign;
                    }
                }
                self.errors.record(e);
                self.lost_now = Duration::ZERO;
            }
            None => {
                self.lost += dt;
                self.lost_now += dt;
                self.longest_lost = self.longest_lost.max(self.lost_now);
            }
        }
    }

    fn report(&self, secs: f64) {
        if let Some(summary) = self.errors.summary() {
            for (name, (mean, worst)) in ["pan", "tilt"].into_iter().zip(summary) {
                println!("Error {name:<4}  mean {mean:.1} deg, worst {worst:.1} deg");
            }
        } else {
            println!("No tracking error samples.");
        }
        println!(
            "Lost:       {:.1} s of {secs:.1} s, longest {:.1} s",
            self.lost.as_secs_f64(),
            self.longest_lost.as_secs_f64()
        );
        println!(
            "Max load:   pan {:.1} %, tilt {:.1} %",
            f32::from(self.max_load[0]) / 10.0,
            f32::from(self.max_load[1]) / 10.0
        );
        println!(
            "Bad reads:  {} (logged with raw replies, skipped)",
            self.bad_reads
        );
        println!(
            "Sign flips: pan {}, tilt {} (error crossed over by {} deg or more)",
            self.flips[0],
            self.flips[1],
            neck::DEADBAND_DEG
        );
    }
}

fn run(head: &mut Head<impl neck::Link>, ctx: &Ctx, time: Duration) -> Result<(), Stop> {
    // Arms on the first fresh single-person target.
    let wait = Instant::now();
    while !head.armed() {
        ctx.interrupted()?;
        if wait.elapsed() > WAIT_FOR_PERSON {
            return Err(Stop::Other(anyhow!(
                "no single person in view within {} s",
                WAIT_FOR_PERSON.as_secs()
            )));
        }
        safety(head.step(ctx.bus, Instant::now()))?;
        thread::sleep(TICK);
    }
    println!(
        "Following for {} s: gain {}, dead band {} deg, at most {} deg and {} updates/s, speed {}, acceleration {}, holds when lost.",
        time.as_secs(),
        neck::GAIN,
        neck::DEADBAND_DEG,
        neck::MAX_STEP_DEG,
        1000 / neck::MIN_UPDATE.as_millis(),
        neck::FOLLOW_SPEED,
        neck::FOLLOW_ACCEL
    );
    println!(
        "   t   err pan  err tilt   cmd pan/tilt   read pan/tilt   load pan/tilt     fps  bad"
    );
    let start = Instant::now();
    let mut stats = Stats::default();
    let mut last = start;
    let mut next_print = Duration::from_secs(1);
    while start.elapsed() < time {
        ctx.interrupted()?;
        let now = Instant::now();
        let r = safety(head.step(ctx.bus, now))?;
        stats.add(&r, now - last);
        last = now;
        if start.elapsed() >= next_print {
            let err = r.error_deg.map_or("     lost          ".to_string(), |e| {
                format!("{:+7.1}   {:+7.1}  ", e[0], e[1])
            });
            let cmd = |c: Option<u16>| c.map_or("-".to_string(), |v| v.to_string());
            println!(
                "  {:>2}  {err}  {:>5}/{:<5}     {:>4}/{:<4}     {:+5.1}/{:+5.1} %  {:5.1}  {:>3}",
                next_print.as_secs(),
                cmd(r.commanded[0]),
                cmd(r.commanded[1]),
                r.feedback[0].position,
                r.feedback[1].position,
                f32::from(r.feedback[0].load_tenths_percent) / 10.0,
                f32::from(r.feedback[1].load_tenths_percent) / 10.0,
                ctx.fps(),
                r.bad_reads
            );
            next_print += Duration::from_secs(1);
        }
        thread::sleep(TICK);
    }
    stats.report(start.elapsed().as_secs_f64());
    Ok(())
}
