//! Local microphone capture and speech segmentation. No network or audio files.
//!
//! Speech is found either by frame loudness or, with the `silero` feature,
//! by Silero VAD on the CPU (`[ears] detector`). Both feed one segmenter that
//! keeps `pre_roll_ms` of audio before speech, ends a clip after
//! `silence_ms` without speech and drops clips with less than
//! `min_speech_ms` of speech.
use std::collections::VecDeque;
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, Result};
use kepler_core::{Bus, EarsConfig, SpeechDetector, VoiceEvent, VoiceInput};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;
use tokio::sync::watch;

pub mod direction;
#[cfg(feature = "silero")]
pub mod silero;

pub const NAME: &str = "ears";
const RATE: u32 = 16_000;
const FRAME_MS: usize = 20;
/// Bytes in one 20 ms mono frame at 16 kHz.
pub const FRAME_BYTES: usize = RATE as usize * FRAME_MS / 1000 * 2;
/// Loud frames in a row that start speech for the loudness detector.
const ONSET_MS: usize = 120;
const MAX_MS: usize = 20_000;
const MAX_FRAMES: usize = MAX_MS / FRAME_MS;

pub async fn run(
    bus: Bus,
    config: EarsConfig,
    input: VoiceInput,
    playing: watch::Receiver<bool>,
) -> Result<()> {
    // Fail before starting the recorder if the detector cannot load.
    let listener = Listener::new(&config)?;
    let mut recorder = arecord(&config)?;
    let audio = recorder.stdout.take().context("no microphone pipe")?;
    tokio::select! {
        biased;
        () = bus.stopped() => Ok(()),
        result = listen(audio, &config, listener, input, playing) => result,
    }
}

fn arecord(config: &EarsConfig) -> Result<tokio::process::Child> {
    Command::new("arecord")
        .args([
            "-q",
            "-t",
            "raw",
            "-f",
            "S16_LE",
            "-r",
            &RATE.to_string(),
            "-c",
            &config.channels.to_string(),
            "-D",
            &config.device,
        ])
        .env_remove("OPENAI_API_KEY")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .context("could not launch arecord (install alsa-utils)")
}

/// The configured microphone channel as 20 ms mono frames (16 kHz, 16-bit,
/// `gain` applied), for callers that stream audio themselves.
pub struct Microphone {
    _recorder: tokio::process::Child,
    audio: tokio::process::ChildStdout,
    raw: Vec<u8>,
    channels: usize,
    channel: usize,
    gain: f32,
}

impl Microphone {
    pub fn open(config: &EarsConfig) -> Result<Self> {
        let mut recorder = arecord(config)?;
        let audio = recorder.stdout.take().context("no microphone pipe")?;
        let channels = usize::from(config.channels.max(1));
        Ok(Self {
            _recorder: recorder,
            audio,
            raw: vec![0; FRAME_BYTES * channels],
            channels,
            channel: usize::from(config.channel),
            gain: config.gain,
        })
    }

    /// All channels of the frame returned last.
    pub fn raw(&self) -> &[u8] {
        &self.raw
    }

    /// The next frame; waits for the device.
    pub async fn frame(&mut self) -> Result<[u8; FRAME_BYTES]> {
        tokio::time::timeout(Duration::from_secs(5), self.audio.read_exact(&mut self.raw))
            .await
            .context("microphone timed out")?
            .context("microphone stream ended")?;
        Ok(amplify(
            pick_channel(&self.raw, self.channels, self.channel),
            self.gain,
        ))
    }
}

/// The configured speech detector and segmenter, fed frame by frame:
/// `Interrupt` when speech starts, `Utterance` with the clip when it ends.
pub struct SpeechFinder(Listener);

impl SpeechFinder {
    pub fn new(config: &EarsConfig) -> Result<Self> {
        Ok(Self(Listener::new(config)?))
    }

    pub fn push(
        &mut self,
        config: &EarsConfig,
        frame: [u8; FRAME_BYTES],
    ) -> Result<Option<VoiceEvent>> {
        self.0.push(config, frame)
    }

    /// Drop any half-heard speech.
    pub fn reset(&mut self) {
        self.0.reset();
    }
}

/// Read raw signed little-endian PCM with `config.channels` interleaved
/// channels, keep `config.channel`, including from a simulated microphone.
pub async fn capture(
    audio: impl AsyncRead + Unpin,
    config: &EarsConfig,
    input: VoiceInput,
    playing: watch::Receiver<bool>,
) -> Result<()> {
    listen(audio, config, Listener::new(config)?, input, playing).await
}

async fn listen(
    mut audio: impl AsyncRead + Unpin,
    config: &EarsConfig,
    mut listener: Listener,
    input: VoiceInput,
    playing: watch::Receiver<bool>,
) -> Result<()> {
    let channels = usize::from(config.channels.max(1));
    let mut raw = vec![0; FRAME_BYTES * channels];
    let mut tail = 0;
    loop {
        tokio::time::timeout(Duration::from_secs(5), audio.read_exact(&mut raw))
            .await
            .context("microphone timed out")?
            .context("microphone stream ended")?;
        let frame = amplify(
            pick_channel(&raw, channels, usize::from(config.channel)),
            config.gain,
        );
        if !config.barge_in && *playing.borrow() {
            listener.reset();
            tail = 300 / FRAME_MS;
            continue;
        }
        if tail > 0 {
            tail -= 1;
            continue;
        }
        if let Some(event) = listener.push(config, frame)? {
            input
                .send(event)
                .await
                .map_err(|_| anyhow::anyhow!("voice session closed"))?;
        }
    }
}

/// The configured speech detector with its segmenter.
enum Listener {
    Loudness(Detector),
    #[cfg(feature = "silero")]
    Silero(Box<silero::Listener>),
}

impl Listener {
    fn new(config: &EarsConfig) -> Result<Self> {
        match config.detector {
            SpeechDetector::Loudness => Ok(Self::Loudness(Detector::default())),
            #[cfg(feature = "silero")]
            SpeechDetector::Silero => Ok(Self::Silero(Box::new(silero::Listener::new(config)?))),
            #[cfg(not(feature = "silero"))]
            SpeechDetector::Silero => {
                anyhow::bail!("[ears] detector = \"silero\" needs the ears `silero` cargo feature")
            }
        }
    }

    fn push(
        &mut self,
        config: &EarsConfig,
        frame: [u8; FRAME_BYTES],
    ) -> Result<Option<VoiceEvent>> {
        match self {
            Self::Loudness(d) => Ok(d.push(config, frame)),
            #[cfg(feature = "silero")]
            Self::Silero(s) => s.push(config, &frame),
        }
    }

    /// Drop any half-heard speech, e.g. while Kepler speaks.
    fn reset(&mut self) {
        match self {
            // Keep the background estimate.
            Self::Loudness(d) => d.segmenter = Segmenter::default(),
            #[cfg(feature = "silero")]
            Self::Silero(s) => s.reset(),
        }
    }
}

/// One channel of interleaved 16-bit frames, as a mono frame.
fn pick_channel(raw: &[u8], channels: usize, channel: usize) -> [u8; FRAME_BYTES] {
    let mut frame = [0; FRAME_BYTES];
    for (i, sample) in frame.as_chunks_mut::<2>().0.iter_mut().enumerate() {
        let at = (i * channels + channel) * 2;
        sample.copy_from_slice(&raw[at..at + 2]);
    }
    frame
}

/// Multiply 16-bit samples by `gain`, clipping at full scale.
fn amplify(mut frame: [u8; FRAME_BYTES], gain: f32) -> [u8; FRAME_BYTES] {
    if gain != 1.0 {
        for s in frame.as_chunks_mut::<2>().0 {
            let v = f32::from(i16::from_le_bytes(*s)) * gain;
            *s = (v.round().clamp(-32768.0, 32767.0) as i16).to_le_bytes();
        }
    }
    frame
}

/// Turns per-chunk speech decisions into clips.
#[derive(Default)]
struct Segmenter {
    /// Chunks before speech: `pre_roll_ms` plus the onset.
    recent: VecDeque<Vec<u8>>,
    pcm: Vec<u8>,
    /// Consecutive chunks that could start speech.
    onset: usize,
    quiet_ms: usize,
    /// Time from the first onset chunk to the end of the last speech chunk.
    clip_ms: usize,
    speech_ms: usize,
    wait_for_quiet: bool,
}

fn chunk_ms(chunk: &[u8]) -> usize {
    chunk.len() / 2 * 1000 / RATE as usize
}

impl Segmenter {
    /// `start`: this chunk could start speech. `keep`: it continues speech.
    /// Speech starts after `onset_ms` of `start` chunks in a row (at least one).
    fn push(
        &mut self,
        config: &EarsConfig,
        chunk: &[u8],
        start: bool,
        keep: bool,
        onset_ms: usize,
    ) -> Option<VoiceEvent> {
        let ms = chunk_ms(chunk).max(1);
        let end = usize::from(config.silence_ms);
        self.quiet_ms = if keep {
            0
        } else {
            (self.quiet_ms + ms).min(end)
        };
        if self.wait_for_quiet {
            self.wait_for_quiet = self.quiet_ms < end;
            return None;
        }
        let onset_chunks = onset_ms.div_ceil(ms).max(1);
        if self.pcm.is_empty() {
            let keep_chunks = usize::from(config.pre_roll_ms).div_ceil(ms) + onset_chunks;
            while self.recent.len() >= keep_chunks {
                self.recent.pop_front();
            }
            self.recent.push_back(chunk.to_vec());
            self.onset = if start { self.onset + 1 } else { 0 };
            if self.onset < onset_chunks {
                return None;
            }
            self.onset = 0;
            for c in self.recent.drain(..) {
                self.pcm.extend_from_slice(&c);
            }
            self.clip_ms = onset_chunks * ms;
            self.speech_ms = self.clip_ms;
            return Some(VoiceEvent::Interrupt);
        }

        self.pcm.extend_from_slice(chunk);
        self.clip_ms += ms;
        if keep {
            self.speech_ms = self.clip_ms;
        }
        let full = self.pcm.len() >= MAX_FRAMES * FRAME_BYTES;
        if self.quiet_ms < end && !full {
            return None;
        }
        // A continuous loud source must go quiet before another paid turn.
        self.wait_for_quiet = self.quiet_ms < end;
        let pcm = std::mem::take(&mut self.pcm);
        (self.speech_ms >= usize::from(config.min_speech_ms))
            .then(|| VoiceEvent::Utterance(wav(&pcm)))
    }
}

/// Loudness speech detector on 20 ms frames.
#[derive(Default)]
struct Detector {
    segmenter: Segmenter,
    /// Background level (frame RMS): falls quickly, rises slowly.
    floor: f64,
}

/// Per 20 ms frame: the background estimate falls within about 0.2 s and
/// rises within about 10 s, so speech barely lifts it but a new steady
/// noise (a fan switched on) is learned.
const FLOOR_DOWN: f64 = 0.1;
const FLOOR_UP: f64 = 0.002;

impl Detector {
    fn push(&mut self, config: &EarsConfig, frame: [u8; FRAME_BYTES]) -> Option<VoiceEvent> {
        let power: i64 = frame
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| i64::from(i16::from_le_bytes(*pair)).pow(2))
            .sum();
        let rms = (power as f64 / (FRAME_BYTES / 2) as f64).sqrt();
        let above_background =
            config.noise_ratio == 0.0 || rms >= self.floor * f64::from(config.noise_ratio);
        let voiced = rms >= f64::from(config.threshold) && above_background;
        if config.noise_ratio > 0.0 {
            self.floor = if self.floor == 0.0 {
                rms
            } else {
                let rate = if rms < self.floor {
                    FLOOR_DOWN
                } else {
                    FLOOR_UP
                };
                self.floor + (rms - self.floor) * rate
            };
        }
        self.segmenter
            .push(config, &frame, voiced, voiced, ONSET_MS)
    }
}

fn wav(pcm: &[u8]) -> Vec<u8> {
    let len = pcm.len() as u32;
    let mut bytes = Vec::with_capacity(44 + pcm.len());
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + len).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes()); // format chunk size
    bytes.extend_from_slice(&1u16.to_le_bytes()); // linear PCM
    bytes.extend_from_slice(&1u16.to_le_bytes()); // mono
    bytes.extend_from_slice(&RATE.to_le_bytes());
    bytes.extend_from_slice(&(RATE * 2).to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes()); // block alignment
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&len.to_le_bytes());
    bytes.extend_from_slice(pcm);
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;
    use kepler_core::voice_channel;

    const LOUD: [u8; FRAME_BYTES] = [32; FRAME_BYTES];
    const SILENT: [u8; FRAME_BYTES] = [0; FRAME_BYTES];

    const ONSET: usize = ONSET_MS / FRAME_MS;

    /// Feeds `loud` frames of speech after enough quiet to fill the pre-roll,
    /// then quiet until the clip ends. Returns the clip, if one was kept.
    fn speak(config: &EarsConfig, loud: usize) -> Option<Vec<u8>> {
        let mut detector = Detector::default();
        for frame in [LOUD, LOUD, SILENT].into_iter().chain([SILENT; 20]) {
            assert!(detector.push(config, frame).is_none());
        }
        for _ in 1..ONSET {
            assert!(detector.push(config, LOUD).is_none());
        }
        assert!(matches!(
            detector.push(config, LOUD),
            Some(VoiceEvent::Interrupt)
        ));
        for _ in ONSET..loud {
            assert!(detector.push(config, LOUD).is_none());
        }
        let end = usize::from(config.silence_ms) / FRAME_MS;
        for _ in 1..end {
            assert!(detector.push(config, SILENT).is_none());
        }
        match detector.push(config, SILENT) {
            Some(VoiceEvent::Utterance(data)) => Some(data),
            None => None,
            Some(_) => panic!("unexpected interrupt"),
        }
    }

    #[test]
    fn ignores_short_noise_and_keeps_the_pre_roll() {
        let config = EarsConfig {
            min_speech_ms: 0,
            ..EarsConfig::default()
        };
        // 300 ms of pre-roll (15 frames) before the 120 ms onset, then 700 ms
        // of quiet; the two early loud frames are too short to start speech.
        let data = speak(&config, ONSET).expect("clip");
        assert_eq!(data.len(), 44 + (15 + ONSET + 35) * FRAME_BYTES);
        assert_eq!(&data[44..44 + 15 * FRAME_BYTES], &[0; 15 * FRAME_BYTES][..]);
        assert_eq!(&data[44 + 15 * FRAME_BYTES..][..FRAME_BYTES], &LOUD);
    }

    #[test]
    fn segment_settings_pre_roll_end_silence_and_minimum_speech() {
        // Default: at least 400 ms of speech, so a 120 ms burst is dropped
        // and 400 ms is kept.
        let config = EarsConfig::default();
        assert!(speak(&config, ONSET).is_none());
        let data = speak(&config, 20).expect("400 ms of speech");
        assert_eq!(data.len(), 44 + (15 + 20 + 35) * FRAME_BYTES);
        // 100 ms pre-roll and 800 ms end silence.
        let config = EarsConfig {
            pre_roll_ms: 100,
            silence_ms: 800,
            ..EarsConfig::default()
        };
        let data = speak(&config, 25).expect("500 ms of speech");
        assert_eq!(data.len(), 44 + (5 + 25 + 40) * FRAME_BYTES);
    }

    #[test]
    fn sustained_noise_yields_one_bounded_clip_until_quiet() {
        let mut detector = Detector::default();
        let config = EarsConfig::default();
        let mut clips = 0;
        for _ in 0..MAX_FRAMES * 2 {
            if let Some(VoiceEvent::Utterance(data)) = detector.push(&config, LOUD) {
                clips += 1;
                assert_eq!(data.len(), 44 + FRAME_BYTES * MAX_FRAMES);
            }
        }
        assert_eq!(clips, 1);
        for _ in 0..35 {
            detector.push(&config, SILENT);
        }
        assert!(
            (0..ONSET).any(|_| matches!(detector.push(&config, LOUD), Some(VoiceEvent::Interrupt)))
        );
    }

    #[test]
    fn keeps_only_the_configured_channel() {
        // Six interleaved channels; sample i of channel c is i * 10 + c.
        let mut raw = vec![];
        for i in 0..FRAME_BYTES / 2 {
            for c in 0..6 {
                raw.extend_from_slice(&((i * 10 + c) as i16).to_le_bytes());
            }
        }
        for c in [0, 3] {
            let frame = pick_channel(&raw, 6, c);
            let samples: Vec<i16> = frame
                .as_chunks::<2>()
                .0
                .iter()
                .map(|p| i16::from_le_bytes(*p))
                .collect();
            assert_eq!(samples.len(), FRAME_BYTES / 2);
            assert!(
                samples
                    .iter()
                    .enumerate()
                    .all(|(i, &s)| s == (i * 10 + c) as i16)
            );
        }
        assert_eq!(pick_channel(&LOUD, 1, 0), LOUD);
    }

    fn frame_of(level: i16) -> [u8; FRAME_BYTES] {
        let mut f = [0; FRAME_BYTES];
        for (i, s) in f.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            *s = if i % 2 == 0 { level } else { -level }.to_le_bytes();
        }
        f
    }

    #[test]
    fn adaptive_threshold_ignores_steady_background_and_hears_speech() {
        let config = EarsConfig {
            threshold: 800,
            noise_ratio: 2.5,
            ..EarsConfig::default()
        };
        let mut d = Detector::default();
        // A steady 1000 RMS background is above the fixed threshold, but it
        // is the background: no speech.
        for _ in 0..500 {
            assert!(d.push(&config, frame_of(1000)).is_none());
        }
        assert!((d.floor - 1000.0).abs() < 1.0);
        // Speech at 3000 RMS (3x the background) starts and ends a clip.
        let mut onset = false;
        for _ in 0..50 {
            onset |= matches!(d.push(&config, frame_of(3000)), Some(VoiceEvent::Interrupt));
        }
        assert!(onset);
        assert!(
            d.floor < 1200.0,
            "one second of speech barely moves it: {}",
            d.floor
        );
        let clip = (0..40).find_map(|_| match d.push(&config, frame_of(1000)) {
            Some(VoiceEvent::Utterance(w)) => Some(w),
            _ => None,
        });
        assert!(clip.is_some(), "700 ms of background ends the clip");
        // 2x the background is not speech.
        for _ in 0..50 {
            assert!(d.push(&config, frame_of(2000)).is_none());
        }
        // Disabled: the fixed threshold alone, as before.
        let fixed = EarsConfig {
            threshold: 800,
            ..EarsConfig::default()
        };
        let mut d = Detector::default();
        let heard = (0..ONSET * 2).any(|_| d.push(&fixed, frame_of(1000)).is_some());
        assert!(heard);
    }

    #[test]
    fn gain_amplifies_and_clips() {
        let mut frame = [0; FRAME_BYTES];
        for (s, v) in frame
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .zip([100i16, -100, 2000, -2000])
        {
            *s = v.to_le_bytes();
        }
        let out = amplify(frame, 20.0);
        let v: Vec<i16> = out.as_chunks::<2>().0[..4]
            .iter()
            .map(|p| i16::from_le_bytes(*p))
            .collect();
        assert_eq!(v, [2000, -2000, 32767, -32768]);
        assert_eq!(amplify(frame, 1.0), frame);
    }

    #[tokio::test]
    async fn six_channel_capture_detects_speech_on_channel_0_only() {
        let config = EarsConfig {
            channels: 6,
            channel: 0,
            ..EarsConfig::default()
        };
        // Loud on channel 1 only (a raw mic): no speech on channel 0.
        let mut quiet0 = vec![];
        for _ in 0..FRAME_BYTES / 2 * 20 {
            for c in 0..6 {
                let v: i16 = if c == 1 { 8000 } else { 0 };
                quiet0.extend_from_slice(&v.to_le_bytes());
            }
        }
        let (input, mut events) = voice_channel();
        let (_, playing) = watch::channel(false);
        let result = capture(&quiet0[..], &config, input, playing).await;
        assert!(result.unwrap_err().to_string().contains("stream ended"));
        assert!(events.recv().await.is_none());
        // Loud on channel 0: speech onset.
        let loud0: Vec<u8> = quiet0
            .as_chunks::<12>()
            .0
            .iter()
            .flat_map(|f| {
                let mut f = *f;
                f[0..2].copy_from_slice(&8000i16.to_le_bytes());
                f
            })
            .collect();
        let (input, mut events) = voice_channel();
        let (_, playing) = watch::channel(false);
        let _ = capture(&loud0[..], &config, input, playing).await;
        assert!(matches!(events.recv().await, Some(VoiceEvent::Interrupt)));
    }

    #[tokio::test]
    async fn playback_audio_is_discarded_by_default() {
        let (input, mut events) = voice_channel();
        let (_, playing) = watch::channel(true);
        let audio = LOUD.repeat(20);
        let result = capture(&audio[..], &EarsConfig::default(), input, playing).await;
        assert!(result.unwrap_err().to_string().contains("stream ended"));
        assert!(events.recv().await.is_none());
    }
}
