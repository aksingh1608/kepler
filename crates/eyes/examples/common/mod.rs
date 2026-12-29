//! Identical still-image comparison and output formatting for CPU and Jetson.
use std::ffi::OsString;
use std::time::Duration;

use anyhow::{Context, Result};
use image::RgbImage;
use kepler_core::Detection;

pub fn replay(
    paths: &[OsString],
    mut infer: impl FnMut(&RgbImage) -> Result<(Duration, Vec<Detection>)>,
) -> Result<()> {
    let mut times = Vec::new();
    for path in paths {
        let frame = image::open(path)
            .with_context(|| format!("opening {path:?}"))?
            .into_rgb8();
        let (elapsed, objects) = infer(&frame)?;
        let ms = elapsed.as_secs_f64() * 1000.;
        times.push(ms);
        println!("  {path:?} {ms:.1} ms, {} detections", objects.len());
        for object in objects {
            let b = object.bbox;
            println!(
                "    {} {:.3} [{:.0}, {:.0}, {:.0}, {:.0}]",
                object.label, object.confidence, b.x0, b.y0, b.x1, b.y1
            );
        }
    }
    times.sort_by(f64::total_cmp);
    let count = times.len();
    if count > 0 {
        println!(
            "Inference over {count} images: mean {:.1} ms, p95 {:.1} ms",
            times.iter().sum::<f64>() / count as f64,
            times[(count * 95).div_ceil(100) - 1]
        );
    }
    Ok(())
}
