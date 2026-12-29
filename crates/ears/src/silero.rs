//! Silero VAD (github.com/snakers4/silero-vad, MIT) on the CPU through ONNX
//! Runtime, loaded at run time from `[ears] onnxruntime`.
use anyhow::{Context, Result, ensure};
use kepler_core::{EarsConfig, VoiceEvent};
use ort::session::Session;
use ort::value::TensorRef;

use crate::{FRAME_BYTES, Segmenter};

/// Samples per model call at 16 kHz (32 ms).
pub const CHUNK: usize = 512;
/// Samples of the previous chunk the model sees before each new one.
const CONTEXT: usize = 64;
/// Recurrent state: 2 × batch 1 × 128.
const STATE: usize = 2 * 128;
/// Speech continues while the probability stays above the threshold minus this.
const HYSTERESIS: f32 = 0.15;

/// The Silero model with its recurrent state.
pub struct Vad {
    session: Session,
    state: Vec<f32>,
    context: [f32; CONTEXT],
}

impl Vad {
    pub fn load(config: &EarsConfig) -> Result<Self> {
        if !config.onnxruntime.is_empty() {
            ort::init_from(&config.onnxruntime)
                .with_context(|| format!("loading ONNX Runtime {}", config.onnxruntime))?
                .commit();
        }
        let session = Session::builder()?
            .with_intra_threads(1)?
            .commit_from_file(&config.vad_model)
            .with_context(|| format!("loading Silero VAD {}", config.vad_model))?;
        let inputs: Vec<&str> = session.inputs().iter().map(|i| i.name()).collect();
        let outputs: Vec<&str> = session.outputs().iter().map(|o| o.name()).collect();
        ensure!(
            inputs == ["input", "state", "sr"] && outputs == ["output", "stateN"],
            "unexpected Silero VAD model: inputs {inputs:?}, outputs {outputs:?}"
        );
        Ok(Self {
            session,
            state: vec![0.0; STATE],
            context: [0.0; CONTEXT],
        })
    }

    pub fn reset(&mut self) {
        self.state.fill(0.0);
        self.context = [0.0; CONTEXT];
    }

    /// Speech probability, 0–1, of the next 512 samples at 16 kHz.
    pub fn probability(&mut self, samples: &[i16]) -> Result<f32> {
        ensure!(samples.len() == CHUNK, "Silero VAD takes {CHUNK} samples");
        let mut input = [0.0f32; CONTEXT + CHUNK];
        input[..CONTEXT].copy_from_slice(&self.context);
        for (x, &s) in input[CONTEXT..].iter_mut().zip(samples) {
            *x = f32::from(s) / 32768.0;
        }
        self.context.copy_from_slice(&input[CHUNK..]);
        let rate = [16_000i64];
        let outputs = self.session.run(ort::inputs![
            "input" => TensorRef::from_array_view(([1usize, CONTEXT + CHUNK], &input[..]))?,
            "state" => TensorRef::from_array_view(([2usize, 1, 128], &self.state[..]))?,
            "sr" => TensorRef::from_array_view(([0usize; 0], &rate[..]))?,
        ])?;
        let (_, p) = outputs["output"].try_extract_tensor::<f32>()?;
        let (_, state) = outputs["stateN"].try_extract_tensor::<f32>()?;
        ensure!(
            p.len() == 1 && state.len() == STATE,
            "unexpected Silero VAD output sizes"
        );
        self.state.copy_from_slice(state);
        Ok(p[0])
    }
}

/// Silero decisions on 32 ms chunks, fed to the shared segmenter.
pub(crate) struct Listener {
    vad: Vad,
    segmenter: Segmenter,
    pending: Vec<i16>,
}

impl Listener {
    pub(crate) fn new(config: &EarsConfig) -> Result<Self> {
        Ok(Self {
            vad: Vad::load(config)?,
            segmenter: Segmenter::default(),
            pending: Vec::with_capacity(CHUNK + FRAME_BYTES / 2),
        })
    }

    pub(crate) fn reset(&mut self) {
        self.vad.reset();
        self.segmenter = Segmenter::default();
        self.pending.clear();
    }

    pub(crate) fn push(
        &mut self,
        config: &EarsConfig,
        frame: &[u8; FRAME_BYTES],
    ) -> Result<Option<VoiceEvent>> {
        self.pending.extend(
            frame
                .as_chunks::<2>()
                .0
                .iter()
                .map(|p| i16::from_le_bytes(*p)),
        );
        // 320 new samples per frame: at most one model call per frame.
        if self.pending.len() < CHUNK {
            return Ok(None);
        }
        let chunk: Vec<i16> = self.pending.drain(..CHUNK).collect();
        let p = self.vad.probability(&chunk)?;
        let bytes: Vec<u8> = chunk.iter().flat_map(|s| s.to_le_bytes()).collect();
        let start = p >= config.vad_threshold;
        let keep = p >= config.vad_threshold - HYSTERESIS;
        Ok(self.segmenter.push(config, &bytes, start, keep, 0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs only where the model and ONNX Runtime are available:
    /// `ORT_DYLIB_PATH=/path/to/libonnxruntime.so cargo test -p ears --features silero`.
    fn vad() -> Option<Vad> {
        let model = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../models/silero_vad/silero_vad.onnx"
        );
        if std::env::var_os("ORT_DYLIB_PATH").is_none() || !std::path::Path::new(model).exists() {
            eprintln!("skipped: needs ORT_DYLIB_PATH and {model}");
            return None;
        }
        let config = EarsConfig {
            vad_model: model.into(),
            ..EarsConfig::default()
        };
        Some(Vad::load(&config).unwrap())
    }

    #[test]
    fn silence_and_a_steady_tone_are_not_speech() {
        let Some(mut vad) = vad() else { return };
        for _ in 0..30 {
            assert!(vad.probability(&[0; CHUNK]).unwrap() < 0.1);
        }
        let tone: Vec<i16> = (0..CHUNK * 30)
            .map(|i| (8000.0 * (i as f32 * 440.0 * std::f32::consts::TAU / 16_000.0).sin()) as i16)
            .collect();
        let last = tone
            .chunks(CHUNK)
            .map(|c| vad.probability(c).unwrap())
            .last()
            .unwrap();
        assert!(last < 0.5, "tone probability {last}");
        assert!(vad.probability(&[0; 100]).is_err());
    }
}
