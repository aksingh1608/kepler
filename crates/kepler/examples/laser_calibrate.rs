//! Measure where the laser dot appears at several distances and save it.
//!
//! The head visits up to 14 views. In each one the light is on for 0.8 s and
//! only while nobody and no animal is in the picture. A view with a person,
//! without depth or without a clear dot is skipped. No cloud.
use anyhow::{Context, Result, bail, ensure};
use kepler::view;
use kepler_core::{
    Bus, Config, Event, FollowTarget, Frame, Sight, SightReceiver, Supervisor, sight_channel,
    unix_ms,
};
use laser::{
    Device, Wire,
    calibration::{self, Sample},
    safety,
};
use neck::Head;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use tokio::signal::unix::{SignalKind, signal};

const PATH: &str = "config/kepler.toml";
const PULSE: Duration = Duration::from_millis(800);
/// Pan and tilt of the views, the likely good ones first. Looking down
/// usually finds something near, straight ahead something far.
const VIEWS: [[f32; 2]; 14] = [
    [0., 0.],
    [-30., -12.],
    [30., 10.],
    [-60., 0.],
    [60., -12.],
    [0., -12.],
    [-30., 15.],
    [30., -12.],
    [-60., -12.],
    [60., 15.],
    [-85., 0.],
    [85., 0.],
    [-85., -12.],
    [85., -12.],
];

struct Bench<'a, T: neck::Link> {
    head: &'a mut Head<T>,
    cfg: &'a kepler_core::NeckConfig,
    bus: &'a Bus,
    sight: &'a SightReceiver,
    stop: &'a AtomicBool,
}

/// Why one view gave no measurement. Everything else ends the calibration.
type View = std::result::Result<(Sample, u32, u32), String>;

fn snapshot(sight: &SightReceiver) -> Option<Arc<Frame>> {
    match sight.borrow().clone() {
        Sight::Frame(f) => Some(f),
        _ => None,
    }
}

async fn preview(config: Arc<Config>) -> Result<()> {
    let bus = Bus::new(config.bus_capacity);
    let (tx, mut rx) = sight_channel();
    let mut parts = Supervisor::new(bus.clone());
    parts.spawn(eyes::NAME, eyes::preview(bus, config, tx));
    parts
        .run(async move {
            tokio::time::timeout(
                Duration::from_secs(60),
                rx.wait_for(|s| matches!(s, Sight::Frame(_))),
            )
            .await
            .context("detector startup timed out")??;
            let start = Instant::now();
            let mut next = Duration::ZERO;
            let mut seen = false;
            let mut last_person = false;
            let mut tick = tokio::time::interval(Duration::from_millis(100));
            while start.elapsed() < Duration::from_secs(5) {
                tokio::select! {
                    result=rx.changed()=>result.context("camera closed")?,
                    _=tick.tick()=>(),
                }
                let f = snapshot(&rx).context("detector lost the camera")?;
                let person = f
                    .detections
                    .objects
                    .iter()
                    .any(|d| d.label.eq_ignore_ascii_case("person"));
                let now = unix_ms();
                if start.elapsed() >= next || (person && !last_person) {
                    println!("Detector: {}", view::describe(&f, now, true));
                    next = start.elapsed() + Duration::from_millis(500);
                }
                seen |= person;
                last_person = person;
            }
            println!("Detector preview ended. Person seen: {seen}.");
            Ok(())
        })
        .await
}

impl<T: neck::Link> Bench<'_, T> {
    fn stopped(&self) -> bool {
        self.bus.is_stopped()
            || self.stop.load(Ordering::Acquire)
            || self.sight.has_changed().is_err()
    }

    fn frame(&self) -> Result<Arc<Frame>> {
        ensure!(!self.stopped(), "stopped");
        let f = snapshot(self.sight).context("camera lost")?;
        ensure!(
            unix_ms().abs_diff(f.detections.captured_at_ms) < 500,
            "stale camera picture"
        );
        Ok(f)
    }

    /// One neck update: is the head at the goal and still?
    fn check(&mut self, goal: [f32; 2], move_head: bool) -> Result<bool> {
        let f = self.frame()?;
        let r = self.head.step(self.bus, Instant::now())?;
        if r.skipped {
            return Ok(false);
        }
        let mut error = [0.; 2];
        for (i, axis) in [self.cfg.pan, self.cfg.tilt].into_iter().enumerate() {
            let steps = f32::from(r.feedback[i].position) - f32::from(axis.center);
            let sign = if axis.reversed { -1. } else { 1. };
            error[i] = goal[i] - steps * sign * 360. / 4096.;
        }
        let ready = error.iter().all(|e| e.abs() < neck::DEADBAND_DEG)
            && r.feedback.iter().all(|s| !s.moving);
        if move_head {
            self.bus
                .publish(Event::FollowTarget((!ready).then_some(FollowTarget {
                    x: 0.5,
                    y: 0.5,
                    distance_mm: None,
                    captured_at_ms: f.detections.captured_at_ms,
                    error_deg: Some(error),
                    fine: false,
                })));
        }
        Ok(ready)
    }

    fn turn(&mut self, goal: [f32; 2]) -> Result<()> {
        let start = Instant::now();
        let mut stable = 0;
        while stable < 5 {
            ensure!(start.elapsed() < Duration::from_secs(25), "turn timed out");
            stable = if self.check(goal, true)? {
                stable + 1
            } else {
                0
            };
            thread::sleep(Duration::from_millis(50));
        }
        self.bus.publish(Event::FollowTarget(None));
        Ok(())
    }

    /// `count` new pictures without light.
    fn dark(&mut self, count: usize) -> Result<Vec<Arc<Frame>>> {
        let start = Instant::now();
        let after = unix_ms() + 120;
        let mut out: Vec<Arc<Frame>> = Vec::new();
        while out.len() < count {
            ensure!(
                start.elapsed() < Duration::from_secs(3),
                "no fresh camera pictures"
            );
            let f = self.frame()?;
            let at = f.detections.captured_at_ms;
            if at > after && out.last().is_none_or(|l| at > l.detections.captured_at_ms) {
                out.push(f);
            }
            thread::sleep(Duration::from_millis(5));
        }
        Ok(out)
    }

    fn measure(&mut self, goal: [f32; 2], device: &mut Device<impl Wire>) -> Result<View> {
        println!("Moving to pan {:.0}, tilt {:.0}.", goal[0], goal[1]);
        self.turn(goal)?;
        // Give a passing person a moment to leave the view.
        let start = Instant::now();
        while !safety::clear(&*self.frame()?, unix_ms()) {
            if start.elapsed() > Duration::from_secs(4) {
                return Ok(Err(view::describe(&*self.frame()?, unix_ms(), false)));
            }
            thread::sleep(Duration::from_millis(50));
        }
        let mut dark = self.dark(4)?;
        let mut last = dark[3].clone();
        let mut on: Vec<Arc<Frame>> = Vec::new();
        let mut checked = Instant::now();
        let lit = std::cell::Cell::new(None);
        let mut skip = None;
        let mut fault = None;
        let pulse = device.pulse(
            PULSE,
            || {
                if self.stopped() {
                    return false;
                }
                if checked.elapsed() >= Duration::from_millis(40) {
                    checked = Instant::now();
                    match self.check(goal, false) {
                        Ok(true) => {}
                        Ok(false) => {
                            skip = Some("the head moved".to_owned());
                            return false;
                        }
                        Err(e) => {
                            fault = Some(e);
                            return false;
                        }
                    }
                }
                let f = match self.frame() {
                    Ok(f) => f,
                    Err(e) => {
                        skip = Some(e.to_string());
                        return false;
                    }
                };
                if !safety::clear(&f, unix_ms()) {
                    skip = Some(view::describe(&f, unix_ms(), false));
                    return false;
                }
                let at = f.detections.captured_at_ms;
                if at.abs_diff(last.detections.captured_at_ms) > 300 {
                    skip = Some("camera pictures were missing".into());
                    return false;
                }
                if at > last.detections.captured_at_ms {
                    if lit.get().is_some_and(|t| at > t) {
                        on.push(f.clone());
                    }
                    last = f;
                }
                true
            },
            // Exposure and transport take a moment after the light is on.
            || lit.set(Some(unix_ms() + 150)),
        );
        if let Some(e) = fault {
            return Err(e);
        }
        if let Err(e) = pulse {
            // The light is off again unless the controller itself failed.
            if device.faulted() || skip.is_none() {
                return Err(e);
            }
            return Ok(Err(skip.unwrap_or_default()));
        }
        dark.extend(self.dark(3)?);
        let dark = dark.iter().map(|f| &**f).collect::<Vec<_>>();
        let on = on.iter().map(|f| &**f).collect::<Vec<_>>();
        match calibration::sample(&dark, &on) {
            Ok((s, dot)) => {
                println!(
                    "DOT at {:.1},{:.1} px, {} mm, strength {:.0}, next best {:.0}, {} lit pictures",
                    dot.at[0],
                    dot.at[1],
                    s.mm,
                    dot.peak,
                    dot.other,
                    on.len()
                );
                Ok(Ok((s, on[0].width, on[0].height)))
            }
            Err(e) => {
                if let Some(last) = on.last() {
                    keep(goal, "off", dark[0]);
                    keep(goal, "on", last);
                }
                Ok(Err(format!("{e:#} ({} lit pictures)", on.len())))
            }
        }
    }
}

/// Pictures of a failed view, without people, stay in the private run folder.
fn keep(goal: [f32; 2], name: &str, f: &Frame) {
    let Some(dir) = std::env::var_os("KEPLER_RUN_DIR") else {
        return;
    };
    let file = format!("dot_{:.0}_{:.0}_{name}.ppm", goal[0], goal[1]);
    let mut data = format!("P6\n{} {}\n255\n", f.width, f.height).into_bytes();
    data.extend(&f.rgb);
    if let Err(e) = std::fs::write(std::path::PathBuf::from(dir).join(file), data) {
        println!("Picture not saved: {e}");
    }
}

fn calibrate(
    config: &Config,
    bus: &Bus,
    sight: &SightReceiver,
    stop: &AtomicBool,
    cap: i16,
) -> Result<()> {
    let mut cfg = config.neck.clone().context("missing neck calibration")?;
    cfg.pan.min_deg = cfg.pan.min_deg.max(-cap);
    cfg.pan.max_deg = cfg.pan.max_deg.min(cap);
    cfg.validate()?;
    ensure!(kepler_core::by_id(&cfg.device), "neck must use by-id");
    println!("LASER connection attempt");
    let mut laser = laser::connect(config)?;
    laser.off()?;
    let mut head = Head::new(neck::open(&cfg.device)?, cfg.clone())?;
    head.centre_and_check(|| stop.load(Ordering::Acquire) || bus.is_stopped())?;
    let mut bench = Bench {
        head: &mut head,
        cfg: &cfg,
        bus,
        sight,
        stop,
    };
    let result = (|| -> Result<Result<calibration::Fit>> {
        let start = Instant::now();
        while bench.frame().is_err() {
            ensure!(!bench.stopped(), "stopped");
            ensure!(
                start.elapsed() < Duration::from_secs(60),
                "no camera picture"
            );
            thread::sleep(Duration::from_millis(50));
        }
        bench.head.arm_checked(Instant::now(), || {
            ensure!(
                !stop.load(Ordering::Acquire) && !bus.is_stopped(),
                "stopped"
            );
            Ok(())
        })?;
        let mut samples: Vec<Sample> = Vec::new();
        let mut size = (0, 0);
        let mut fit = Err(anyhow::anyhow!("no usable dot"));
        for goal in VIEWS {
            let inside = |v: f32, a: kepler_core::AxisConfig| {
                (f32::from(a.min_deg)..=f32::from(a.max_deg)).contains(&v)
            };
            if !inside(goal[0], cfg.pan) || !inside(goal[1], cfg.tilt) {
                continue;
            }
            match bench.measure(goal, &mut laser)? {
                Ok((s, w, h)) => {
                    ensure!(samples.is_empty() || size == (w, h), "resolution changed");
                    size = (w, h);
                    samples.push(s);
                }
                Err(why) => {
                    println!("VIEW skipped: {why}");
                    continue;
                }
            }
            fit = calibration::fit(size.0, size.1, &samples);
            match &fit {
                Ok((_, error)) => {
                    println!(
                        "Fit from {} dots, largest error {error:.1} px, spread {:.2}",
                        samples.len(),
                        calibration::spread(&samples)
                    );
                    break;
                }
                Err(e) => println!("Not enough yet: {e}"),
            }
        }
        Ok(fit)
    })();
    let off = laser.off();
    if off.is_ok() {
        println!("LASER controller verified OFF");
    }
    let stopped = stop.load(Ordering::Acquire) || bus.is_stopped();
    if off.is_err() || (result.is_err() && !stopped) {
        if head.armed() {
            head.release()?;
            println!("Torque off confirmed on both servos.");
        }
        off?;
        result??;
        bail!("interrupted")
    }
    if head.armed() {
        let f = head.park()?;
        println!(
            "Parked: pan {} tilt {}, torque off on both servos.",
            f[0].position, f[1].position
        );
    }
    ensure!(!stopped, "stopped");
    let (calibration, _) = result?.inspect_err(|reason| {
        println!("CALIBRATION safe fallback: {reason:#}, laser off, head parked")
    })?;
    calibration::save(std::path::Path::new(PATH), calibration, config)?;
    if let Some(dir) = std::env::var_os("KEPLER_RUN_DIR") {
        std::fs::write(
            std::path::PathBuf::from(dir).join("calibrated"),
            format!("{calibration:?}"),
        )?;
    }
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    if kepler_core::report_build() {
        return Ok(());
    }
    if std::env::args().skip(1).eq(["--check-view"]) {
        return preview(Arc::new(Config::load(PATH)?)).await;
    }
    let mut args = std::env::args().skip(1);
    ensure!(
        args.next().as_deref() == Some("--watch-wires"),
        "operator required: laser_calibrate --watch-wires [--pan-deg N]"
    );
    let cap = match args.next().as_deref() {
        None => 90,
        Some("--pan-deg") => args.next().context("missing pan")?.parse::<i16>()?,
        _ => bail!("unknown option"),
    };
    ensure!(
        (10..=90).contains(&cap) && args.next().is_none(),
        "invalid pan"
    );
    eyes::camera::enable_calibration_depth();
    let config = Arc::new(Config::load(PATH)?);
    if std::env::var_os("KEPLER_RUN_DIR").is_none() {
        laser::require_enabled(&config.laser)?;
    }
    laser::check_physical_command("ON")?;
    let mut term = signal(SignalKind::terminate())?;
    let mut hup = signal(SignalKind::hangup())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    let stop = Arc::new(AtomicBool::new(false));
    let cancel = stop.clone();
    tokio::spawn(async move {
        tokio::select! {_=interrupt.recv()=>(),_=term.recv()=>(),_=hup.recv()=>()}
        cancel.store(true, Ordering::Release);
    });
    let bus = Bus::new(config.bus_capacity);
    let (tx, rx) = sight_channel();
    let mut parts = Supervisor::new(bus.clone());
    parts.spawn(eyes::NAME, eyes::preview(bus.clone(), config.clone(), tx));
    let mut task = tokio::task::spawn_blocking(move || calibrate(&config, &bus, &rx, &stop, cap));
    let mut joined = false;
    let result = parts
        .run(async {
            let r = (&mut task).await;
            joined = true;
            r?
        })
        .await;
    if !joined {
        task.await??;
    }
    result
}
