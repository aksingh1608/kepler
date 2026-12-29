//! Live voice conversation with OpenAI GPT-Live over WebSocket.
//!
//! ```text
//! cargo run --release -p kepler --features silero --example live_test -- run [seconds]
//! cargo run --release -p kepler --features silero --example live_test -- probe
//! ```
//!
//! - The conversation itself (wake phrase, session, muting, closing) is in
//!   `shared/voice.rs`, which `companion_test` uses too. `run` ends after
//!   `seconds` (default 180).
//! - Each answer prints the time from the end of the user's sentence to the
//!   first audio handed to the speaker; the end prints an approximate cost.
//! - `probe` opens one session, sends 2 s of silence and lists the events.
//!
//! Uses `config/kepler.toml` and `OPENAI_API_KEY` from the environment or
//! `.env`. The key is never printed.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use ears::FRAME_BYTES;
use kepler_core::Config;
use kepler_openai::live::{self, LiveEvent};
use voice::{BYTES_PER_SEC, Player, SEND_FRAMES, SILENT_RMS, rms};

#[path = "shared/voice.rs"]
mod voice;

const CONFIG_PATH: &str = "config/kepler.toml";

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut config = Config::load(CONFIG_PATH).with_context(|| format!("loading {CONFIG_PATH}"))?;
    // Audio-only example, including probe and file modes.
    config.live.look = false;
    let instructions = if config.live.instructions.trim().is_empty() {
        voice::default_instructions(&config.name)
    } else {
        config.live.instructions.clone()
    };
    match args.first().map(String::as_str) {
        Some("probe") => probe(&config, &instructions).await,
        Some("file") if args.len() >= 2 => {
            let silence = args
                .get(2)
                .map_or(Ok(12), |n| n.parse())
                .context("seconds")?;
            file(&config, &instructions, &args[1], silence).await
        }
        Some("run") => {
            let secs = args
                .get(1)
                .map_or(Ok(180), |n| n.parse())
                .context("seconds")?;
            run(&config, &instructions, Duration::from_secs(secs)).await
        }
        _ => bail!("usage: live_test run [seconds] | probe | file <wav> [silence seconds]"),
    }
}

async fn probe(config: &Config, instructions: &str) -> Result<()> {
    let start = Instant::now();
    let (mut tx, mut rx) = live::connect(&config.live, instructions).await?;
    println!(
        "session started after {:.2} s ({}, voice {})",
        start.elapsed().as_secs_f64(),
        config.live.model,
        config.live.voice
    );
    for _ in 0..20 {
        tx.audio(&[0; FRAME_BYTES * SEND_FRAMES]).await?;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    tx.close().await?;
    let mut kinds = BTreeMap::<String, usize>::new();
    let deadline = tokio::time::sleep(Duration::from_secs(8));
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            () = &mut deadline => { println!("no session.closed within 8 s"); break }
            event = rx.next() => match event {
                None => { println!("connection ended"); break }
                Some(Err(e)) => { println!("error: {e:#}"); break }
                Some(Ok(LiveEvent::Closed(usage))) => { println!("session.closed, usage {usage}"); break }
                Some(Ok(LiveEvent::Error(e))) => println!("error event: {}", e.summary()),
                Some(Ok(e)) => *kinds.entry(kind(&e)).or_default() += 1,
            }
        }
    }
    println!("events: {kinds:?}");
    Ok(())
}

fn kind(event: &LiveEvent) -> String {
    match event {
        LiveEvent::Audio(_) => "session.output_audio.delta".into(),
        LiveEvent::UserText(_) => "session.input_transcript.delta".into(),
        LiveEvent::ModelText(_) => "session.output_transcript.delta".into(),
        LiveEvent::Closed(_) => "session.closed".into(),
        LiveEvent::Error(_) => "error".into(),
        LiveEvent::Backend(kind, _) => format!("response.event:{kind}"),
        LiveEvent::Function { .. }
        | LiveEvent::Delegated(_)
        | LiveEvent::ReminderAccepted(_)
        | LiveEvent::ContextAccepted(_)
        | LiveEvent::ContextRejected(_) => "delegation".into(),
        LiveEvent::Other(kind) => kind.clone(),
    }
}

async fn run(config: &Config, instructions: &str, time: Duration) -> Result<()> {
    println!(
        "Live test for {} s: {} voice {}, barge_in {}, idle close {} s. Say \"Hey {}\" or \"{}\".",
        time.as_secs(),
        config.live.model,
        config.live.voice,
        config.live.barge_in,
        config.live.idle_secs,
        config.name,
        config.name
    );
    let mut stats = voice::Stats::default();
    let result = voice::listen(
        config,
        instructions,
        Some(time),
        voice::Extras::default(),
        &mut stats,
    )
    .await;
    stats.print(config);
    result
}

/// Stream a 16-bit mono WAV (16 kHz, or 24 kHz resampled) as if it were the
/// microphone, in real time, then `silence` seconds of silence; print every
/// event with its time and play the answer.
async fn file(config: &Config, instructions: &str, path: &str, silence: u64) -> Result<()> {
    let wav = std::fs::read(path).with_context(|| format!("reading {path}"))?;
    anyhow::ensure!(wav.len() > 44 && &wav[..4] == b"RIFF", "not a WAV file");
    let rate = u32::from_le_bytes(wav[24..28].try_into()?);
    let samples: Vec<i16> = wav[44..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| i16::from_le_bytes(*p))
        .collect();
    let samples: Vec<i16> = match rate {
        16_000 => samples,
        24_000 => (0..samples.len() * 2 / 3)
            .map(|i| {
                let x = i as f32 * 1.5;
                let (j, t) = (x as usize, x.fract());
                let b = *samples.get(j + 1).unwrap_or(&samples[j]);
                (f32::from(samples[j]) * (1.0 - t) + f32::from(b) * t) as i16
            })
            .collect(),
        other => bail!("{other} Hz is not supported"),
    };
    let mut pcm: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
    let speech_secs = pcm.len() as f64 / BYTES_PER_SEC;
    pcm.resize(pcm.len() + silence as usize * BYTES_PER_SEC as usize, 0);
    let player = Player::start(&config.mouth)?;
    let start = Instant::now();
    let t = || start.elapsed().as_secs_f64();
    let (mut tx, mut rx) = live::connect(&config.live, instructions).await?;
    println!(
        "[{:5.2} s] session started; streaming {speech_secs:.1} s of speech, then {silence} s of silence",
        t()
    );
    let streaming = Instant::now();
    let mut chunks = pcm.chunks(FRAME_BYTES * SEND_FRAMES);
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    let mut first_audio = None;
    let (mut user_text, mut model_text) = (String::new(), String::new());
    let mut closing = None;
    let mut last = String::new();
    loop {
        tokio::select! {
            _ = tick.tick() => {
                match chunks.next() {
                    Some(chunk) => tx.audio(chunk).await?,
                    None if closing.is_none() && !player.busy() => {
                        tx.close().await?;
                        closing = Some(Instant::now());
                    }
                    None => {}
                }
                if closing.is_some_and(|c| c.elapsed() > Duration::from_secs(5)) {
                    println!("no session.closed within 5 s");
                    break;
                }
            }
            event = rx.next() => {
                let Some(event) = event else { println!("[{:5.2} s] connection ended", t()); break };
                let event = event?;
                if matches!(&event, LiveEvent::Audio(a) if rms(a) < SILENT_RMS) {
                    continue;
                }
                let name = kind(&event);
                if name != last {
                    println!("[{:5.2} s] {name}", t());
                    last = name;
                }
                match event {
                    LiveEvent::Audio(audio) => {
                        if first_audio.is_none() {
                            let after = streaming.elapsed().as_secs_f64() - speech_secs;
                            println!("          first answer audio {after:.2} s after the end of the speech");
                            first_audio = Some(after);
                        }
                        player.play(audio);
                    }
                    LiveEvent::UserText(text) => user_text.push_str(&text),
                    LiveEvent::ModelText(text) => model_text.push_str(&text),
                    LiveEvent::Closed(usage) => { println!("          usage {usage}"); break }
                    LiveEvent::Error(e) => println!("          error: {}", e.summary()),
                    LiveEvent::Other(_) | LiveEvent::Backend(..) | LiveEvent::Function { .. } | LiveEvent::Delegated(_) | LiveEvent::ReminderAccepted(_) | LiveEvent::ContextAccepted(_) | LiveEvent::ContextRejected(_) => {}
                }
            }
        }
    }
    println!("heard: {}\nkepler: {}", user_text.trim(), model_text.trim());
    Ok(())
}
