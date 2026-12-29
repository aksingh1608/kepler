//! Print Silero VAD speech probabilities for a 16-bit mono WAV file
//! (16 kHz, or 24 kHz resampled linearly), one line per 32 ms chunk.
//!
//! ```text
//! ORT_DYLIB_PATH=/path/to/libonnxruntime.so \
//!   cargo run -p ears --features silero --example vad_check -- clip.wav
//! ```
use anyhow::{Context, Result, ensure};
use ears::silero::{CHUNK, Vad};
use kepler_core::EarsConfig;

fn main() -> Result<()> {
    let path = std::env::args().nth(1).context("pass a WAV file")?;
    let wav = std::fs::read(&path)?;
    ensure!(wav.len() > 44 && &wav[..4] == b"RIFF", "not a WAV file");
    let rate = u32::from_le_bytes(wav[24..28].try_into()?);
    let samples: Vec<i16> = wav[44..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| i16::from_le_bytes(*p))
        .collect();
    let samples = match rate {
        16_000 => samples,
        24_000 => (0..samples.len() * 2 / 3)
            .map(|i| {
                let x = i as f32 * 1.5;
                let (j, t) = (x as usize, x.fract());
                let b = *samples.get(j + 1).unwrap_or(&samples[j]);
                (f32::from(samples[j]) * (1.0 - t) + f32::from(b) * t) as i16
            })
            .collect(),
        other => anyhow::bail!("{other} Hz is not supported"),
    };
    let mut vad = Vad::load(&EarsConfig::default())?;
    for (i, chunk) in samples.as_chunks::<CHUNK>().0.iter().enumerate() {
        let p = vad.probability(chunk)?;
        let bar = "#".repeat((p * 40.0) as usize);
        println!("{:6.2} s  {p:.2}  {bar}", i as f32 * 0.032);
    }
    Ok(())
}
