//! Run both real ONNX exports on the exact same still images using the CPU.
mod common;
use std::time::Instant;

use anyhow::{Context, Result, ensure};
use eyes::{
    detector::{Detector, QUERIES},
    remove_duplicates,
};
use kepler_core::{DetectorKind, EyesConfig};
use ort::{session::Session, value::TensorRef};

fn main() -> Result<()> {
    let paths = std::env::args_os().skip(1).collect::<Vec<_>>();
    ensure!(!paths.is_empty(), "pass one or more JPEG or PNG paths");
    let mut config = if std::path::Path::new("config/kepler.toml").exists() {
        kepler_core::Config::load("config/kepler.toml")?.eyes
    } else {
        EyesConfig::default()
    };
    for kind in [DetectorKind::DfineS, DetectorKind::RfDetrSmall] {
        config.detector = kind;
        let detector = Detector(kind);
        let side = detector.side();
        let mut session = Session::builder()?
            .with_intra_threads(4)?
            .commit_from_memory(&detector.fixed_onnx(config.model_path())?)?;
        let mut input = vec![0.0; 3 * side * side];
        let warmup = TensorRef::from_array_view(([1, 3, side, side], input.as_slice()))?;
        session.run(ort::inputs!["pixel_values" => warmup])?;
        println!(
            "{} ({side}x{side}, CPU, threshold {})",
            kind.name(),
            config.min_confidence
        );
        common::replay(&paths, |frame| {
            let (w, h) = frame.dimensions();
            detector.preprocess(frame.as_raw(), w, h, &mut input)?;
            let tensor = TensorRef::from_array_view(([1, 3, side, side], input.as_slice()))?;
            let start = Instant::now();
            let outputs = session.run(ort::inputs!["pixel_values" => tensor])?;
            let elapsed = start.elapsed();
            let (scores, logits) = outputs
                .get("logits")
                .context("missing logits")?
                .try_extract_tensor::<f32>()?;
            let (coords, boxes) = outputs
                .get("pred_boxes")
                .context("missing pred_boxes")?
                .try_extract_tensor::<f32>()?;
            ensure!(
                **scores == [1, QUERIES as i64, detector.classes() as i64]
                    && **coords == [1, QUERIES as i64, 4],
                "unexpected outputs: {scores:?}, {coords:?}"
            );
            let objects =
                remove_duplicates(detector.decode(logits, boxes, w, h, config.min_confidence)?);
            Ok((elapsed, objects))
        })?;
    }
    Ok(())
}
