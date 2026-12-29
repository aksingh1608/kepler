//! Exercise the live camera and detector on the Jetson, with per-stage timings.
//! Pass dfine_s or rf_detr_small to override the configured detector.
mod common;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail, ensure};
use eyes::{
    camera::{Camera, distance_mm},
    remove_duplicates,
    tensorrt::{Model, load_engine},
};
use font8x8::{BASIC_FONTS, UnicodeFonts};
use image::{Rgb, RgbImage};
use kepler_core::{Config, Detection, DetectorKind, EyesConfig};
use orbbec::{DepthFrame, FrameType};

const RUN_TIME: Duration = Duration::from_secs(20);
const OUT_DIR: &str = "captures";

/// Jetson GPU load in tenths of a percent.
const GPU_LOAD: &str = "/sys/devices/platform/gpu.0/load";
/// Fail if the GPU averages less than this while inferring (tenths of a percent).
const MIN_GPU_LOAD: f64 = 50.0;

fn main() -> Result<()> {
    let mut config = if Path::new("config/kepler.toml").exists() {
        Config::load("config/kepler.toml")?.eyes
    } else {
        EyesConfig::default()
    };
    let mut args = std::env::args_os().skip(1);
    config.detector = match args.next() {
        None => config.detector,
        Some(arg) if arg == "dfine_s" => DetectorKind::DfineS,
        Some(arg) if arg == "rf_detr_small" => DetectorKind::RfDetrSmall,
        _ => bail!("expected dfine_s or rf_detr_small"),
    };
    println!("Device:      {}", device_model());
    println!(
        "Detector:    {} (FP16, confidence > {})",
        config.detector.name(),
        config.min_confidence
    );
    println!("Model:       {}", config.model_path().display());
    let engine = load_engine(&config, &AtomicBool::new(false))?;
    let mut model = Model::new(&engine, config.detector)?;
    let warm_up = Instant::now();
    for _ in 0..5 {
        model.infer()?;
    }
    println!(
        "Warm-up:     5 inferences in {:.0} ms",
        warm_up.elapsed().as_secs_f64() * 1000.
    );
    let images: Vec<_> = args.collect();
    if !images.is_empty() {
        return common::replay(&images, |frame| {
            let (w, h) = frame.dimensions();
            model.set_input(frame.as_raw(), w, h)?;
            let start = Instant::now();
            model.infer()?;
            let elapsed = start.elapsed();
            let objects = remove_duplicates(model.detections(w, h, config.min_confidence)?);
            Ok((elapsed, objects))
        });
    }
    let camera = Camera::start(&config)?;
    let framesets = &camera.framesets;

    let gpu_stop = Arc::new(AtomicBool::new(false));
    let gpu_sampler = {
        let stop = Arc::clone(&gpu_stop);
        thread::spawn(move || sample_gpu_load(&stop))
    };

    println!("Running for {} s...", RUN_TIME.as_secs());
    let start = Instant::now();
    let mut stats = Stats::default();
    let mut next_print = Duration::from_secs(1);
    let mut snapshot: Option<(RgbImage, Vec<Detection>)> = None;

    while start.elapsed() < RUN_TIME {
        let t0 = Instant::now();
        let mut frameset = match framesets.recv_timeout(Duration::from_secs(2)) {
            Ok(frameset) => frameset,
            Err(RecvTimeoutError::Timeout) => bail!("no frames for 2 s"),
            Err(RecvTimeoutError::Disconnected) => bail!("capture stopped"),
        };
        // Skip to the newest frames so we never fall behind the camera.
        while let Ok(newer) = framesets.try_recv() {
            frameset = newer;
            stats.dropped += 1;
        }
        let Some(frameset) = camera.aligned(frameset)? else {
            continue;
        };
        let (Some(colour), Some(depth)) = (
            frameset.frame(FrameType::Color),
            frameset
                .frame(FrameType::Depth)
                .and_then(DepthFrame::try_new),
        ) else {
            continue;
        };
        let (w, h) = (colour.width(), colour.height());
        let t1 = Instant::now();

        model.set_input(colour.data(), w, h)?;
        let t2 = Instant::now();
        model.infer()?;
        let t3 = Instant::now();
        let mut detections = remove_duplicates(model.detections(w, h, config.min_confidence)?);
        for d in &mut detections {
            d.distance_mm = distance_mm(&depth, d, w, h);
        }
        let t4 = Instant::now();
        stats.add(t1 - t0, t2 - t1, t3 - t2, t4 - t3);

        let elapsed = start.elapsed();
        if elapsed >= next_print {
            println!(
                "  t={:>2} s  {} object(s)",
                next_print.as_secs(),
                detections.len()
            );
            for d in &detections {
                let distance = match d.distance_mm {
                    Some(mm) => format!("{mm} mm"),
                    None => "no depth".to_string(),
                };
                println!("      {:<14} {:.2}  {distance}", d.label, d.confidence);
            }
            // Keep the busiest frame for the saved picture.
            if snapshot
                .as_ref()
                .is_none_or(|(_, s)| detections.len() >= s.len())
            {
                let image = RgbImage::from_raw(w, h, colour.data().to_vec())
                    .context("colour frame has the wrong size")?;
                snapshot = Some((image, detections));
            }
            next_print += Duration::from_secs(1);
        }
    }
    let secs = start.elapsed().as_secs_f64();
    drop(camera);
    gpu_stop.store(true, Ordering::Relaxed);
    let gpu = gpu_sampler.join().expect("GPU sampler panicked")?;

    stats.report(secs);
    let gpu_mean = gpu.iter().map(|&l| f64::from(l)).sum::<f64>() / gpu.len().max(1) as f64;
    let gpu_max = gpu.iter().copied().max().unwrap_or(0);
    println!(
        "GPU load:    mean {:.1}%, max {:.1}% ({} samples)",
        gpu_mean / 10.0,
        f64::from(gpu_max) / 10.0,
        gpu.len()
    );
    ensure!(
        gpu_mean >= MIN_GPU_LOAD,
        "GPU load averaged only {:.1}%: inference is not running on the GPU",
        gpu_mean / 10.0
    );

    let (mut image, detections) = snapshot.context("no frames processed")?;
    for d in &detections {
        draw_box(&mut image, d);
    }
    // Most confident last, so its label ends up on top.
    for d in detections.iter().rev() {
        draw_label(&mut image, d);
    }
    fs::create_dir_all(OUT_DIR)?;
    let out = Path::new(OUT_DIR).join(format!("detect_{}.png", config.detector.name()));
    image.save(&out)?;
    println!(
        "Saved {} with {} object(s)",
        out.display(),
        detections.len()
    );
    Ok(())
}

/// Per-frame timings.
#[derive(Default)]
struct Stats {
    wait: Vec<f64>,
    pre: Vec<f64>,
    infer: Vec<f64>,
    post: Vec<f64>,
    dropped: u32,
}

impl Stats {
    fn add(&mut self, wait: Duration, pre: Duration, infer: Duration, post: Duration) {
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        self.wait.push(ms(wait));
        self.pre.push(ms(pre));
        self.infer.push(ms(infer));
        self.post.push(ms(post));
    }

    fn report(&self, secs: f64) {
        let frames = self.infer.len();
        let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len().max(1) as f64;
        let mut sorted = self.infer.clone();
        sorted.sort_by(f64::total_cmp);
        let p95 = sorted.get(frames * 95 / 100).copied().unwrap_or(0.0);
        println!(
            "Inference:   mean {:.1} ms, p95 {p95:.1} ms (upload + TensorRT + download)",
            mean(&self.infer)
        );
        println!(
            "End to end:  {frames} frames in {secs:.1} s = {:.1} fps ({} older frames skipped)",
            frames as f64 / secs,
            self.dropped
        );
        println!(
            "Per frame:   wait for camera {:.1} ms, preprocess {:.1} ms, inference {:.1} ms, boxes + depth {:.1} ms",
            mean(&self.wait),
            mean(&self.pre),
            mean(&self.infer),
            mean(&self.post)
        );
    }
}

fn device_model() -> String {
    fs::read_to_string("/proc/device-tree/model")
        .map(|m| m.trim_end_matches('\0').trim().to_string())
        .unwrap_or_else(|_| "unknown".to_string())
}

/// Samples the GPU load every 20 ms until `stop` is set.
fn sample_gpu_load(stop: &AtomicBool) -> Result<Vec<u32>> {
    let mut samples = Vec::new();
    while !stop.load(Ordering::Relaxed) {
        let text = fs::read_to_string(GPU_LOAD).with_context(|| format!("reading {GPU_LOAD}"))?;
        samples.push(text.trim().parse()?);
        thread::sleep(Duration::from_millis(20));
    }
    Ok(samples)
}

fn class_colour(label: &str) -> Rgb<u8> {
    let class = label.bytes().map(usize::from).sum::<usize>();
    const PALETTE: [[u8; 3]; 6] = [
        [255, 64, 64],
        [64, 200, 64],
        [64, 128, 255],
        [255, 200, 0],
        [255, 64, 255],
        [0, 220, 220],
    ];
    Rgb(PALETTE[class % PALETTE.len()])
}

/// Draws the outline of a detection's box.
fn draw_box(image: &mut RgbImage, d: &Detection) {
    let colour = class_colour(&d.label);
    let (x0, y0, x1, y1) = (
        d.bbox.x0 as u32,
        d.bbox.y0 as u32,
        d.bbox.x1 as u32,
        d.bbox.y1 as u32,
    );
    for t in 0..3 {
        fill_rect(image, x0, y0 + t, x1, y0 + t + 1, colour);
        fill_rect(
            image,
            x0,
            y1.saturating_sub(t),
            x1,
            y1.saturating_sub(t) + 1,
            colour,
        );
        fill_rect(image, x0 + t, y0, x0 + t + 1, y1, colour);
        fill_rect(
            image,
            x1.saturating_sub(t),
            y0,
            x1.saturating_sub(t) + 1,
            y1,
            colour,
        );
    }
}

/// Draws a "label confidence distance" tag above a detection's box.
fn draw_label(image: &mut RgbImage, d: &Detection) {
    let colour = class_colour(&d.label);
    let (x0, y0) = (d.bbox.x0 as u32, d.bbox.y0 as u32);
    let distance = d
        .distance_mm
        .map_or("? mm".to_string(), |mm| format!("{mm} mm"));
    let text = format!("{} {:.2} {distance}", d.label, d.confidence);
    const SCALE: u32 = 2;
    let (tw, th) = (text.len() as u32 * 8 * SCALE + 4, 8 * SCALE + 4);
    let ty = if y0 >= th { y0 - th } else { y0 };
    fill_rect(image, x0, ty, x0 + tw, ty + th, colour);
    for (i, ch) in text.chars().enumerate() {
        let Some(glyph) = BASIC_FONTS.get(ch) else {
            continue;
        };
        for (row, bits) in glyph.iter().enumerate() {
            for col in 0..8 {
                if bits & (1 << col) != 0 {
                    let px = x0 + 2 + (i as u32 * 8 + col) * SCALE;
                    let py = ty + 2 + row as u32 * SCALE;
                    fill_rect(image, px, py, px + SCALE, py + SCALE, Rgb([0, 0, 0]));
                }
            }
        }
    }
}

/// Fills the rectangle from (x0, y0) inclusive to (x1, y1) exclusive, clipped
/// to the image.
fn fill_rect(image: &mut RgbImage, x0: u32, y0: u32, x1: u32, y1: u32, colour: Rgb<u8>) {
    for y in y0..y1.min(image.height()) {
        for x in x0..x1.min(image.width()) {
            image.put_pixel(x, y, colour);
        }
    }
}
