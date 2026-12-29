//! Speak one reply at a time through the system ALSA player.
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use kepler_core::{Bus, Inbox, MouthConfig, Speech, Worker};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::sync::watch;

pub const NAME: &str = "mouth";

/// Play a WAV through `config.device` at `config.volume`.
pub async fn play(wav: &[u8], config: &MouthConfig) -> Result<()> {
    let wav = scale(wav, config.volume * config.gain)?;
    let mut player = Command::new("aplay")
        .args(["-q", "-D", &config.device])
        .env_remove("OPENAI_API_KEY")
        .stdin(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .context("could not launch aplay (install alsa-utils)")?;
    player
        .stdin
        .take()
        .context("no audio input pipe")?
        .write_all(&wav)
        .await?;
    ensure!(player.wait().await?.success(), "aplay failed");
    Ok(())
}

/// Multiply raw 16-bit little-endian PCM samples by `factor`, clipping at
/// full scale.
pub fn amplify(pcm: &mut [u8], factor: f32) {
    if factor == 1.0 {
        return;
    }
    for s in pcm.as_chunks_mut::<2>().0 {
        let v = f32::from(i16::from_le_bytes(*s)) * factor;
        *s = (v.round().clamp(-32768.0, 32767.0) as i16).to_le_bytes();
    }
}

/// Software volume and gain for outputs without a mixer: scale the 16-bit PCM
/// samples of the WAV's `data` chunk by `volume`, 0–8, clipping at full
/// scale. 1.0 returns the audio unchanged.
pub fn scale(wav: &[u8], volume: f32) -> Result<Vec<u8>> {
    ensure!(
        (0.0..=8.0).contains(&volume),
        "volume {volume} outside 0.0–8.0"
    );
    ensure!(
        wav.len() >= 12 && &wav[..4] == b"RIFF" && &wav[8..12] == b"WAVE",
        "not a WAV file"
    );
    let mut out = wav.to_vec();
    if volume == 1.0 {
        return Ok(out);
    }
    let mut at = 12;
    let mut bits = None;
    while at + 8 <= out.len() {
        let id = &out[at..at + 4];
        let size = u32::from_le_bytes(out[at + 4..at + 8].try_into()?) as usize;
        let body = at + 8;
        if id == b"fmt " && size >= 16 && body + 16 <= out.len() {
            let format = u16::from_le_bytes([out[body], out[body + 1]]);
            bits = Some((format, u16::from_le_bytes([out[body + 14], out[body + 15]])));
        }
        if id == b"data" {
            ensure!(bits == Some((1, 16)), "volume needs 16-bit PCM WAV");
            // Streamed WAVs may carry a placeholder size: scale to the end.
            let end = body.saturating_add(size).min(out.len());
            amplify(&mut out[body..end], volume);
            return Ok(out);
        }
        at = body.saturating_add(size + size % 2);
    }
    anyhow::bail!("WAV has no data chunk")
}

struct Speaker<S, P> {
    client: S,
    playing: watch::Sender<bool>,
    player: P,
}

/// Dropping an interrupted playback future must always release the microphone.
struct Playing<'a>(&'a watch::Sender<bool>);

impl Drop for Playing<'_> {
    fn drop(&mut self) {
        self.0.send_replace(false);
    }
}

impl<S, P, F> Worker<()> for Speaker<S, P>
where
    S: Speech,
    P: FnMut(Vec<u8>) -> F + Send,
    F: Future<Output = Result<()>> + Send,
{
    async fn handle(&mut self, text: String) -> Result<()> {
        let wav = self.client.speech(&text).await?;
        self.playing.send_replace(true);
        let _active = Playing(&self.playing);
        tokio::time::timeout(Duration::from_secs(180), (self.player)(wav))
            .await
            .context("audio playback timed out")?
    }
}

pub async fn run(
    bus: Bus,
    client: impl Speech,
    inbox: Inbox<()>,
    playing: watch::Sender<bool>,
    config: MouthConfig,
) -> Result<()> {
    run_with_player(bus, client, inbox, playing, move |wav| {
        let config = config.clone();
        async move { play(&wav, &config).await }
    })
    .await
}

/// Allows headless playback and deterministic interruption tests.
pub async fn run_with_player<F: Future<Output = Result<()>> + Send>(
    bus: Bus,
    client: impl Speech,
    inbox: Inbox<()>,
    playing: watch::Sender<bool>,
    player: impl FnMut(Vec<u8>) -> F + Send,
) -> Result<()> {
    inbox
        .serve(
            bus,
            Speaker {
                client,
                playing,
                player,
            },
        )
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(samples: &[i16]) -> Vec<u8> {
        let mut w = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        w.extend_from_slice(&16u32.to_le_bytes());
        w.extend_from_slice(&1u16.to_le_bytes()); // PCM
        w.extend_from_slice(&1u16.to_le_bytes()); // mono
        w.extend_from_slice(&24_000u32.to_le_bytes());
        w.extend_from_slice(&48_000u32.to_le_bytes());
        w.extend_from_slice(&2u16.to_le_bytes());
        w.extend_from_slice(&16u16.to_le_bytes());
        w.extend_from_slice(b"LIST");
        w.extend_from_slice(&3u32.to_le_bytes());
        w.extend_from_slice(&[1, 2, 3, 0]); // odd chunk, padded
        w.extend_from_slice(b"data");
        w.extend_from_slice(&((samples.len() * 2) as u32).to_le_bytes());
        for s in samples {
            w.extend_from_slice(&s.to_le_bytes());
        }
        w
    }

    #[test]
    fn volume_scales_only_the_samples() {
        let input = wav(&[1000, -1000, 32767, -32768, 0]);
        assert_eq!(scale(&input, 1.0).unwrap(), input);
        let half = scale(&input, 0.5).unwrap();
        assert_eq!(half.len(), input.len());
        let header = input.len() - 10;
        assert_eq!(half[..header], input[..header]);
        let samples: Vec<i16> = half[header..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| i16::from_le_bytes(*p))
            .collect();
        assert_eq!(samples, [500, -500, 16384, -16384, 0]);
        // A streamed WAV with a placeholder data size is scaled to the end.
        let mut streamed = input.clone();
        let size_at = header - 4;
        streamed[size_at..header].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(scale(&streamed, 0.5).unwrap()[header..], half[header..]);
        assert!(scale(b"not audio", 0.5).is_err());
        assert!(scale(&input, 9.0).is_err());
        // Gain above 1 clips at full scale.
        let louder = scale(&input, 2.0).unwrap();
        let samples: Vec<i16> = louder[header..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| i16::from_le_bytes(*p))
            .collect();
        assert_eq!(samples, [2000, -2000, 32767, -32768, 0]);
    }
}
