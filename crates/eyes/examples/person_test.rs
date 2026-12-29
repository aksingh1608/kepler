//! Person detection on the live camera, for follow-me. Jetson only, no servos.
//!
//! Streams colour with depth aligned to it (depth-to-colour in the SDK), runs
//! the configured detector, and once per second prints the number of people,
//! the largest person's box, its centre as a fraction of the picture, the
//! depth there and the frame rate. Saves three frames with the boxes drawn in
//! to `captures/person_1.png` .. `person_3.png`.
//!
//! ```text
//! cargo run --release -p eyes --features detect --example person_test -- [seconds]
//! ```
//!
//! Run from the repository root so `config/kepler.toml` and the model path in
//! it resolve. The default run time is 30 s.

use std::fs;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};
use eyes::{
    camera::{Camera, distance_mm},
    person::{centre_fraction, count_people, largest_person},
    remove_duplicates,
    tensorrt::{Model, load_engine},
};
use font8x8::{BASIC_FONTS, UnicodeFonts};
use image::{Rgb, RgbImage};
use kepler_core::{Config, Detection, EyesConfig};
use orbbec::{DepthFrame, FrameType};

const DEFAULT_SECONDS: u64 = 30;
const OUT_DIR: &str = "captures";
const SNAPSHOTS: u64 = 3;

const LARGEST: Rgb<u8> = Rgb([255, 64, 64]);
const OTHER: Rgb<u8> = Rgb([255, 200, 0]);

fn main() -> Result<()> {
    tracing_subscriber::fmt().with_target(false).init();
    let seconds = match std::env::args().nth(1) {
        None => DEFAULT_SECONDS,
        Some(s) => s.parse().context("run time must be whole seconds")?,
    };
    let run_time = Duration::from_secs(seconds);
    let config = if Path::new("config/kepler.toml").exists() {
        Config::load("config/kepler.toml")?.eyes
    } else {
        EyesConfig::default()
    };
    println!(
        "Detector: {} (FP16), confidence > {}, model {}",
        config.detector.name(),
        config.min_confidence,
        config.model_path().display()
    );
    let engine = load_engine(&config, &AtomicBool::new(false))?;
    let mut model = Model::new(&engine, config.detector)?;
    for _ in 0..5 {
        model.infer()?;
    }

    let camera = Camera::start(&config)?;
    let framesets = &camera.framesets;
    println!("Running for {seconds} s...");
    println!("   t  people  largest box (x0,y0)-(x1,y1) px    centre x,y   depth    fps");

    let start = Instant::now();
    let mut next_print = Duration::from_secs(1);
    let mut frames = 0u32;
    let mut frames_this_second = 0u32;
    let mut frames_with_person = 0u32;
    let mut seconds_with_person = 0u32;
    let mut seconds_logged = 0u32;
    let mut person_this_second = false;
    let mut depths = Vec::new();
    let mut printed_sizes = false;
    let mut align_ms = Vec::new();
    let snapshot_every = run_time / (SNAPSHOTS as u32 + 1);
    let mut next_snapshot = 1;
    fs::create_dir_all(OUT_DIR)?;
    let mut saved = Vec::new();

    while start.elapsed() < run_time {
        let mut frameset = match framesets.recv_timeout(Duration::from_secs(2)) {
            Ok(frameset) => frameset,
            Err(RecvTimeoutError::Timeout) => bail!("no frames for 2 s"),
            Err(RecvTimeoutError::Disconnected) => bail!("capture stopped"),
        };
        // Skip to the newest frames so we never fall behind the camera.
        while let Ok(newer) = framesets.try_recv() {
            frameset = newer;
        }
        let t_align = Instant::now();
        let Some(frameset) = camera.aligned(frameset)? else {
            continue;
        };
        align_ms.push(t_align.elapsed().as_secs_f64() * 1000.0);
        let (Some(colour), Some(depth)) = (
            frameset.frame(FrameType::Color),
            frameset
                .frame(FrameType::Depth)
                .and_then(DepthFrame::try_new),
        ) else {
            continue;
        };
        let (w, h) = (colour.width(), colour.height());
        if !printed_sizes {
            println!(
                "Colour {w}x{h}, depth after alignment {}x{}",
                depth.width(),
                depth.height()
            );
            printed_sizes = true;
        }
        model.set_input(colour.data(), w, h)?;
        model.infer()?;
        let mut detections = remove_duplicates(model.detections(w, h, config.min_confidence)?);
        detections.retain(|d| d.label == eyes::person::PERSON);
        for d in &mut detections {
            d.distance_mm = distance_mm(&depth, d, w, h);
        }
        frames += 1;
        frames_this_second += 1;
        let largest = largest_person(&detections).cloned();
        if let Some(p) = &largest {
            frames_with_person += 1;
            person_this_second = true;
            if let Some(mm) = p.distance_mm {
                depths.push(mm);
            }
        }

        // Save the first frame with a person after each snapshot mark.
        if next_snapshot <= SNAPSHOTS
            && start.elapsed() >= snapshot_every * next_snapshot as u32
            && largest.is_some()
        {
            let mut image = RgbImage::from_raw(w, h, colour.data().to_vec())
                .context("colour frame has the wrong size")?;
            draw(&mut image, &detections, largest.as_ref());
            let out = Path::new(OUT_DIR).join(format!("person_{next_snapshot}.png"));
            image.save(&out)?;
            saved.push(format!(
                "{} at t={:.1} s",
                out.display(),
                start.elapsed().as_secs_f64()
            ));
            next_snapshot += 1;
        }

        let elapsed = start.elapsed();
        if elapsed >= next_print {
            let line = match &largest {
                Some(p) => {
                    let b = &p.bbox;
                    let (cx, cy) = centre_fraction(p, w, h);
                    let depth = p
                        .distance_mm
                        .map_or("no depth".to_string(), |mm| format!("{mm} mm"));
                    format!(
                        "({:>4.0},{:>3.0})-({:>4.0},{:>3.0})       {cx:.2},{cy:.2}    {depth:>8}",
                        b.x0, b.y0, b.x1, b.y1
                    )
                }
                None => format!("{:<34}{:>13}{:>12}", "-", "-", "-"),
            };
            println!(
                "  {:>2}  {:>4}    {line}  {:>5.1}",
                next_print.as_secs(),
                count_people(&detections),
                f64::from(frames_this_second)
                    / (elapsed - (next_print - Duration::from_secs(1))).as_secs_f64(),
            );
            seconds_logged += 1;
            if person_this_second {
                seconds_with_person += 1;
            }
            person_this_second = false;
            frames_this_second = 0;
            next_print += Duration::from_secs(1);
        }
    }
    let secs = start.elapsed().as_secs_f64();
    drop(camera);

    println!(
        "Frames:   {frames} in {secs:.1} s = {:.1} fps",
        f64::from(frames) / secs
    );
    println!(
        "Person:   in {frames_with_person} of {frames} frames ({:.0} %), in {seconds_with_person} of {seconds_logged} seconds",
        100.0 * f64::from(frames_with_person) / f64::from(frames.max(1))
    );
    if depths.is_empty() {
        println!("Depth:    no reading at any person centre");
    } else {
        depths.sort_unstable();
        println!(
            "Depth:    at the largest person's centre min {} mm, median {} mm, max {} mm ({} readings)",
            depths[0],
            depths[depths.len() / 2],
            depths[depths.len() - 1],
            depths.len()
        );
    }
    let align_mean = align_ms.iter().sum::<f64>() / align_ms.len().max(1) as f64;
    println!("Align:    mean {align_mean:.1} ms per frame (depth to colour)");
    for s in &saved {
        println!("Saved:    {s}");
    }
    if saved.len() < SNAPSHOTS as usize {
        println!(
            "Saved only {} of {SNAPSHOTS} frames: no person after the later marks",
            saved.len()
        );
    }
    Ok(())
}

/// Draws every person's box, the largest in red with its centre marked.
fn draw(image: &mut RgbImage, people: &[Detection], largest: Option<&Detection>) {
    for d in people {
        let is_largest = largest.is_some_and(|l| l.bbox == d.bbox);
        let colour = if is_largest { LARGEST } else { OTHER };
        let b = &d.bbox;
        let (x0, y0, x1, y1) = (b.x0 as u32, b.y0 as u32, b.x1 as u32, b.y1 as u32);
        let thick = if is_largest { 4 } else { 2 };
        fill_rect(image, x0, y0, x1, y0 + thick, colour);
        fill_rect(image, x0, y1.saturating_sub(thick), x1, y1, colour);
        fill_rect(image, x0, y0, x0 + thick, y1, colour);
        fill_rect(image, x1.saturating_sub(thick), y0, x1, y1, colour);
        let distance = d
            .distance_mm
            .map_or("? mm".to_string(), |mm| format!("{mm} mm"));
        label(
            image,
            x0,
            y0,
            &format!("person {:.2} {distance}", d.confidence),
            colour,
        );
        if is_largest {
            let cx = ((b.x0 + b.x1) / 2.0) as u32;
            let cy = ((b.y0 + b.y1) / 2.0) as u32;
            fill_rect(
                image,
                cx.saturating_sub(15),
                cy.saturating_sub(1),
                cx + 15,
                cy + 2,
                colour,
            );
            fill_rect(
                image,
                cx.saturating_sub(1),
                cy.saturating_sub(15),
                cx + 2,
                cy + 15,
                colour,
            );
        }
    }
}

/// Draws black text on a coloured tag above (x0, y0).
fn label(image: &mut RgbImage, x0: u32, y0: u32, text: &str, colour: Rgb<u8>) {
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

/// Fills (x0, y0) inclusive to (x1, y1) exclusive, clipped to the image.
fn fill_rect(image: &mut RgbImage, x0: u32, y0: u32, x1: u32, y1: u32, colour: Rgb<u8>) {
    for y in y0..y1.min(image.height()) {
        for x in x0..x1.min(image.width()) {
            image.put_pixel(x, y, colour);
        }
    }
}
