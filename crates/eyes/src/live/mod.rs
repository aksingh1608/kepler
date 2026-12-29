//! The camera and detector running for real. Jetson only (`detect` feature).
//!
//! The Orbbec SDK and TensorRT calls block, so they run on their own thread.
//! That thread talks to the async side through channels whose send side
//! never blocks: detections go on the bus (a tokio broadcast channel) and the
//! newest frame replaces the old one in the sight watch channel. The async
//! side stops the thread by setting a flag and waits for it on a oneshot.

pub mod camera;
pub mod detector;

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};
use kepler_core::{
    Bus, Config, Detections, Event, EyesConfig, Frame, Sight, SightSender, unix_ms, unix_ms_of,
};
use orbbec::{DepthFrame, FrameType};
use tokio::sync::oneshot;

use crate::NAME;
use crate::dedupe::remove_duplicates;
use camera::Camera;
use detector::Model;

/// How long to wait for a frameset before checking the stop flag again.
const POLL: Duration = Duration::from_millis(100);
/// Give up if the camera sends nothing for this long.
const NO_FRAMES_LIMIT: Duration = Duration::from_secs(5);
/// How often to log a summary.
const REPORT_EVERY: Duration = Duration::from_secs(30);

pub async fn run(bus: Bus, config: Arc<Config>, sight: SightSender) -> Result<()> {
    run_mode(bus, config, sight, true).await
}
/// Use the existing engine without ever invoking trtexec.
pub async fn preview(bus: Bus, config: Arc<Config>, sight: SightSender) -> Result<()> {
    run_mode(bus, config, sight, false).await
}
async fn run_mode(
    bus: Bus,
    config: Arc<Config>,
    sight: SightSender,
    allow_build: bool,
) -> Result<()> {
    sight.send_replace(Sight::NoPicture("starting the camera and detector".into()));
    let stop = Arc::new(AtomicBool::new(false));
    let (done_tx, mut done_rx) = oneshot::channel();
    std::thread::Builder::new()
        .name("eyes".into())
        .spawn({
            let (bus, config, sight, stop) = (
                bus.clone(),
                config.eyes.clone(),
                sight.clone(),
                stop.clone(),
            );
            move || {
                let result = see(&config, &bus, &sight, &stop, allow_build);
                if let Err(e) = &result {
                    sight.send_replace(Sight::NoPicture(format!("camera stopped: {e:#}")));
                }
                let _ = done_tx.send(result);
            }
        })
        .context("starting the eyes thread")?;
    tracing::info!("{NAME} started");

    let result = tokio::select! {
        () = bus.stopped() => {
            stop.store(true, Ordering::Relaxed);
            done_rx.await.unwrap_or_else(|_| bail!("the eyes thread panicked"))
        }
        result = &mut done_rx => result.unwrap_or_else(|_| bail!("the eyes thread panicked")),
    };
    // On an error the thread has already put the reason on the page.
    if result.is_ok() {
        sight.send_replace(Sight::NoPicture("camera stopped".into()));
    }
    tracing::info!("{NAME} stopped");
    result
}

/// The eyes thread: loads the detector, starts the camera and processes
/// frames until `stop` is set.
fn see(
    config: &EyesConfig,
    bus: &Bus,
    sight: &SightSender,
    stop: &AtomicBool,
    allow_build: bool,
) -> Result<()> {
    let engine = detector::load(config, stop, allow_build)?;
    let mut model = Model::new(&engine, config.detector)?;
    // The first run sets TensorRT up and is much slower; do it before the camera starts.
    model.infer()?;
    if stop.load(Ordering::Relaxed) {
        return Ok(());
    }
    let camera = Camera::start(config)?;

    let mut frame_no = 0u64;
    let mut previous = None::<u64>;
    let mut last_frameset = Instant::now();
    let mut recent = VecDeque::new();
    let mut timings = Timings::default();
    // Colour intrinsics for the current frame size, read from the SDK once.
    let mut intrinsics: Option<((u32, u32), Option<kepler_core::Intrinsics>)> = None;
    while !stop.load(Ordering::Relaxed) {
        let t0 = Instant::now();
        let mut frameset = match camera.framesets.recv_timeout(POLL) {
            Ok(frameset) => frameset,
            Err(RecvTimeoutError::Timeout) if last_frameset.elapsed() < NO_FRAMES_LIMIT => {
                continue;
            }
            Err(RecvTimeoutError::Timeout) => {
                bail!(
                    "no frames from the camera for {} s",
                    NO_FRAMES_LIMIT.as_secs()
                )
            }
            Err(RecvTimeoutError::Disconnected) => bail!("the camera stopped sending frames"),
        };
        // Skip to the newest frames so we never fall behind the camera.
        while let Ok(newer) = camera.framesets.try_recv() {
            frameset = newer;
        }
        let Some(frameset) = camera.aligned(frameset)? else {
            if last_frameset.elapsed() >= NO_FRAMES_LIMIT {
                bail!("camera is missing colour or depth frames");
            }
            continue;
        };
        let (Some(colour), Some(depth)) = (
            frameset.frame(FrameType::Color),
            frameset
                .frame(FrameType::Depth)
                .and_then(DepthFrame::try_new),
        ) else {
            if last_frameset.elapsed() >= NO_FRAMES_LIMIT {
                bail!("camera is missing colour or depth frames");
            }
            continue;
        };
        last_frameset = Instant::now();
        let captured_at = camera::capture_time(colour.system_timestamp_us());
        let (w, h) = (colour.width(), colour.height());
        let index = colour.index();
        if let Some(old) = previous.replace(index) {
            kepler_core::rates::capture(index.saturating_sub(old).max(1));
        } else {
            kepler_core::rates::capture(1);
        }
        let t1 = Instant::now();
        if intrinsics.is_none_or(|(size, _)| size != (w, h)) {
            let k = match camera.colour_intrinsics(w, h) {
                Ok(k) => {
                    tracing::info!("camera: colour intrinsics {k:?} for {w}x{h}");
                    Some(k)
                }
                Err(e) => {
                    tracing::warn!(
                        "camera: no colour intrinsics, follow targets get no angles: {e:#}"
                    );
                    None
                }
            };
            intrinsics = Some(((w, h), k));
        }

        model.set_input(colour.data(), w, h)?;
        model.infer()?;
        let t2 = Instant::now();
        let mut objects = remove_duplicates(model.detections(w, h, config.min_confidence)?);
        for d in &mut objects {
            d.distance_mm = camera::distance_mm(&depth, d, w, h);
        }
        let detections = Detections {
            frame: frame_no,
            captured_at_ms: unix_ms_of(captured_at),
            objects,
        };
        kepler_core::rates::detected();
        frame_no += 1;
        bus.publish(Event::Detections(detections.clone()));

        let now = Instant::now();
        recent.push_back(now);
        while recent
            .front()
            .is_some_and(|&t| now - t > Duration::from_secs(1))
        {
            recent.pop_front();
        }
        sight.send_replace(Sight::Frame(Arc::new(Frame {
            width: w,
            height: h,
            rgb: colour.data().to_vec(),
            detections,
            processed_at_ms: unix_ms(),
            fps: recent.len() as f32,
            calibration_depth: camera::calibration_depth(&depth, w, h),
            centre_mm: camera::centre_mm(&depth),
            intrinsics: intrinsics.and_then(|(_, k)| k),
        })));
        timings.add(t1 - t0, t2 - t1, Instant::now() - t2);
        if timings.since.elapsed() >= REPORT_EVERY {
            timings.report();
            timings = Timings::default();
        }
    }
    Ok(())
}

/// Per-frame timings for the periodic log line.
struct Timings {
    since: Instant,
    frames: u32,
    wait: Duration,
    detect: Duration,
    publish: Duration,
}

impl Default for Timings {
    fn default() -> Self {
        Self {
            since: Instant::now(),
            frames: 0,
            wait: Duration::ZERO,
            detect: Duration::ZERO,
            publish: Duration::ZERO,
        }
    }
}

impl Timings {
    fn add(&mut self, wait: Duration, detect: Duration, publish: Duration) {
        self.frames += 1;
        self.wait += wait;
        self.detect += detect;
        self.publish += publish;
    }

    fn report(&self) {
        let n = self.frames.max(1);
        let ms = |d: Duration| d.as_secs_f64() * 1000.0 / f64::from(n);
        tracing::info!(
            "{NAME}: {:.1} fps; per frame: wait for camera {:.1} ms, resize + inference {:.1} ms, boxes + depth + publish {:.1} ms",
            f64::from(self.frames) / self.since.elapsed().as_secs_f64(),
            ms(self.wait),
            ms(self.detect),
            ms(self.publish),
        );
    }
}
