//! First voice tests on the Jetson: hear, speak and talk, without the camera
//! or the neck.
//!
//! ```text
//! cargo run --release -p kepler --example voice_test -- voices marin coral nova
//! cargo run --release -p kepler --example voice_test -- hear [count] [--save]
//! cargo run --release -p kepler --example voice_test -- transcribe <wav>
//! cargo run --release -p kepler --example voice_test -- speak
//! cargo run --release -p kepler --example voice_test -- talk [seconds]
//! ```
//!
//! With `[ears] detector = "silero"` add `--features silero` to each command.
//!
//! - `voices` says the same English and German sentence in each named
//!   OpenAI voice.
//! - `hear` records from `[ears]` (on the ReSpeaker: 6 channels, channel 0 is
//!   the processed signal), transcribes `count` sentences and prints them.
//! - `speak` says one English and one German sentence through `[mouth]`.
//! - `talk` answers sentences that start with "Hey Kepler" for `seconds`
//!   (default 180). "Hey Kepler" alone opens an 8 s window for the next
//!   sentence. The microphone is ignored while Kepler speaks. Each turn
//!   prints the time from the end of the sentence to the start of the answer;
//!   the end prints an approximate API cost.
//!
//! Every detected sentence is sent to OpenAI for transcription, with or
//! without the wake phrase. Uses `config/kepler.toml` and `OPENAI_API_KEY`
//! from the environment or `.env`. The key is never printed.

use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use kepler_core::{
    Bus, Config, OpenAiConfig, Speech, Transcription, VoiceEvent, commands, voice_channel,
};
use kepler_openai::Client;
use tokio::sync::{mpsc, watch};

const CONFIG_PATH: &str = "config/kepler.toml";
const EN: &str = "Hello, I'm Kepler. It's nice to talk to you. How was your day?";
const DE: &str = "Hallo, ich bin Kepler. Schön, mit dir zu sprechen. Wie war dein Tag?";
/// After "Hey Kepler" alone, the next sentence within this window is the question.
const AWAKE: Duration = Duration::from_secs(8);
const STYLE: &str = "Warm, friendly and calm, with a light touch of humour. Keep every answer to one or two short spoken sentences.";

// Standard prices from the OpenAI pricing page, 2026-12-24.
/// Transcription price per minute of audio by model (estimates for the
/// token-priced models).
fn transcribe_per_min(model: &str) -> f64 {
    match model {
        "gpt-4o-mini-transcribe" => 0.003,
        "gpt-transcribe" => 0.0045,
        _ => 0.006, // gpt-4o-transcribe, whisper-1
    }
}
const CHAT_IN_PER_TOKEN: f64 = 0.40e-6;
const CHAT_OUT_PER_TOKEN: f64 = 1.60e-6;
const TTS_TEXT_PER_TOKEN: f64 = 0.60e-6;
/// Audio output: $12 per 1M tokens; OpenAI's estimate is about $0.015/minute.
const TTS_AUDIO_PER_MIN: f64 = 0.015;

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let config = Config::load(CONFIG_PATH).with_context(|| format!("loading {CONFIG_PATH}"))?;
    let client = Client::from_env(config.openai.clone())?;
    match args.first().map(String::as_str) {
        Some("voices") if args.len() > 1 => voices(&config, &args[1..]).await,
        Some("hear") => {
            let save = args.iter().any(|a| a == "--save");
            // --models a,b,c: transcribe each clip with every model listed.
            let models: Vec<String> = args
                .iter()
                .position(|a| a == "--models")
                .and_then(|i| args.get(i + 1))
                .map(|m| m.split(',').map(str::to_owned).collect())
                .unwrap_or_default();
            let count = args
                .get(1)
                .filter(|a| !a.starts_with("--"))
                .map_or(Ok(2), |n| n.parse())
                .context("count")?;
            hear(&config, &client, count, save, &models).await
        }
        Some("transcribe") if args.len() == 2 => {
            let wav = std::fs::read(&args[1]).with_context(|| format!("reading {}", args[1]))?;
            println!("{}", client.transcribe(wav).await?);
            Ok(())
        }
        Some("speak") => speak(&config, &client).await,
        Some("talk") => {
            let secs = args
                .get(1)
                .map_or(Ok(180), |n| n.parse())
                .context("seconds")?;
            talk(&config, client, Duration::from_secs(secs)).await
        }
        _ => bail!(
            "usage: voice_test voices <voice>... | hear [count] [--save] [--models a,b] | transcribe <wav> | speak | talk [seconds]"
        ),
    }
}

/// Seconds of audio in a 16-bit WAV with a 44-byte header.
fn wav_secs(wav: &[u8], rate: f64) -> f64 {
    wav.len().saturating_sub(44) as f64 / 2.0 / rate
}

/// RMS and peak of a 16-bit WAV with a 44-byte header.
fn level(wav: &[u8]) -> (f64, i32) {
    let samples = wav.get(44..).unwrap_or_default().as_chunks::<2>().0;
    let (sum, peak) = samples.iter().fold((0.0, 0), |(s, p), b| {
        let v = i32::from(i16::from_le_bytes(*b));
        (s + f64::from(v * v), p.max(v.abs()))
    });
    ((sum / samples.len().max(1) as f64).sqrt(), peak)
}

/// Sample rate from a WAV header.
fn wav_rate(wav: &[u8]) -> f64 {
    wav.get(24..28).map_or(24_000.0, |b| {
        f64::from(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    })
}

async fn say(config: &Config, client: &Client, text: &str) -> Result<Duration> {
    let start = Instant::now();
    let wav = client.speech(text).await?;
    let ready = start.elapsed();
    mouth::play(&wav, &config.mouth).await?;
    Ok(ready)
}

async fn voices(config: &Config, names: &[String]) -> Result<()> {
    println!("Volume {} on {}", config.mouth.volume, config.mouth.device);
    for (i, name) in names.iter().enumerate() {
        let client = Client::from_env(OpenAiConfig {
            voice: name.clone(),
            ..config.openai.clone()
        })?;
        println!("{}. voice \"{name}\": English, then German", i + 1);
        for text in [EN, DE] {
            say(config, &client, text).await?;
        }
        tokio::time::sleep(Duration::from_millis(1200)).await;
    }
    Ok(())
}

async fn speak(config: &Config, client: &Client) -> Result<()> {
    println!(
        "Voice \"{}\", volume {} on {}",
        config.openai.voice, config.mouth.volume, config.mouth.device
    );
    for text in [EN, DE] {
        println!("Saying: {text}");
        let ready = say(config, client, text).await?;
        println!("  speech ready after {:.2} s", ready.as_secs_f64());
    }
    Ok(())
}

/// Starts the microphone. Utterances arrive with the time their end was
/// detected (after `silence_ms` of quiet). Dropping the guard stops it.
struct Mic {
    rx: mpsc::UnboundedReceiver<(Vec<u8>, Instant)>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}

impl Drop for Mic {
    fn drop(&mut self) {
        self.tasks.iter().for_each(|t| t.abort());
    }
}

fn start_mic(config: &Config, playing: watch::Receiver<bool>) -> Mic {
    let (input, mut events) = voice_channel();
    let (tx, rx) = mpsc::unbounded_channel();
    let ears_config = config.ears.clone();
    let bus = Bus::new(config.bus_capacity);
    let ears = tokio::spawn(async move {
        if let Err(e) = ears::run(bus, ears_config, input, playing).await {
            eprintln!("microphone stopped: {e:#}");
        }
    });
    // Drain continuously so capture never waits on a busy consumer.
    let forward = tokio::spawn(async move {
        while let Some(event) = events.recv().await {
            if let VoiceEvent::Utterance(wav) = event
                && tx.send((wav, Instant::now())).is_err()
            {
                break;
            }
        }
    });
    Mic {
        rx,
        tasks: vec![ears, forward],
    }
}

async fn hear(
    config: &Config,
    client: &Client,
    count: usize,
    save: bool,
    models: &[String],
) -> Result<()> {
    let (_playing_tx, playing) = watch::channel(false);
    let mut mic = start_mic(config, playing);
    println!(
        "Listening on {} (channel {} of {}, gain {}, detector {:?}, pre-roll {} ms, end after {} ms quiet, min speech {} ms). Say {count} sentences, pausing after each.",
        config.ears.device,
        config.ears.channel,
        config.ears.channels,
        config.ears.gain,
        config.ears.detector,
        config.ears.pre_roll_ms,
        config.ears.silence_ms,
        config.ears.min_speech_ms
    );
    for n in 1..=count {
        let (wav, _) = tokio::time::timeout(Duration::from_secs(60), mic.rx.recv())
            .await
            .context("no speech within 60 s")?
            .context("microphone stopped")?;
        let secs = wav_secs(&wav, 16_000.0);
        let (rms, peak) = level(&wav);
        if save {
            // Diagnosis only: delete these files after use.
            let path = format!("/tmp/voice_test_{n}.wav");
            std::fs::write(&path, &wav)?;
            println!("   saved {path}");
        }
        if !models.is_empty() {
            println!("{n}. ({secs:.1} s of audio, rms {rms:.0}, peak {peak})");
            for model in models {
                let other = Client::from_env(OpenAiConfig {
                    transcription_model: model.clone(),
                    ..config.openai.clone()
                })?;
                let start = Instant::now();
                let text = other.transcribe(wav.clone()).await?;
                println!(
                    "   {model} ({:.2} s): {text}",
                    start.elapsed().as_secs_f64()
                );
            }
            continue;
        }
        let start = Instant::now();
        let text = client.transcribe(wav).await?;
        println!(
            "{n}. ({secs:.1} s of audio, rms {rms:.0}, peak {peak}, transcribed in {:.2} s): {text}",
            start.elapsed().as_secs_f64()
        );
    }
    Ok(())
}

#[derive(Default)]
struct Cost {
    audio_in_secs: f64,
    chat_in_chars: usize,
    chat_out_chars: usize,
    tts_chars: usize,
    audio_out_secs: f64,
}

impl Cost {
    fn dollars(&self, transcription_model: &str) -> [f64; 3] {
        let tokens = |chars: usize| chars as f64 / 4.0;
        [
            self.audio_in_secs / 60.0 * transcribe_per_min(transcription_model),
            tokens(self.chat_in_chars) * CHAT_IN_PER_TOKEN
                + tokens(self.chat_out_chars) * CHAT_OUT_PER_TOKEN,
            tokens(self.tts_chars) * TTS_TEXT_PER_TOKEN
                + self.audio_out_secs / 60.0 * TTS_AUDIO_PER_MIN,
        ]
    }
}

async fn talk(config: &Config, client: Client, time: Duration) -> Result<()> {
    let name = config.name.clone();
    let style = config
        .assistant
        .personality
        .as_deref()
        .map_or(STYLE.to_owned(), |p| {
            format!("{p} Keep every answer to one or two short spoken sentences.")
        });
    let (ask, questions) = commands();
    let assistant = brain::Assistant::new(Default::default(), None, None, Some(style), true);
    let brain = tokio::spawn(brain::run_assistant(
        Bus::new(config.bus_capacity),
        name.clone(),
        client.clone(),
        questions,
        assistant,
    ));
    let (playing_tx, playing) = watch::channel(false);
    let mut mic = start_mic(config, playing);
    let silence = Duration::from_millis(u64::from(config.ears.silence_ms));
    println!(
        "Talking for {} s. Say \"Hey {name}\" and a sentence. Voice \"{}\", volume {}.",
        time.as_secs(),
        config.openai.voice,
        config.mouth.volume
    );
    let start = Instant::now();
    let mut cost = Cost::default();
    let mut awake_until: Option<Instant> = None;
    let mut turns = vec![];
    while let Some(left) = time.checked_sub(start.elapsed()) {
        let Ok(Some((wav, detected))) = tokio::time::timeout(left, mic.rx.recv()).await else {
            break;
        };
        let spoken_end = detected.checked_sub(silence).unwrap_or(detected);
        cost.audio_in_secs += wav_secs(&wav, 16_000.0);
        let t0 = Instant::now();
        let text = match client.transcribe(wav).await {
            Ok(t) => t,
            Err(e) => {
                eprintln!("transcription failed: {e:#}");
                continue;
            }
        };
        let transcribe = t0.elapsed();
        let question = match brain::after_wake_phrase(&text, &name) {
            Some(rest) if rest.is_empty() => {
                println!("[{:5.1} s] heard: {text}  -> awake for 8 s", secs(start));
                awake_until = Some(Instant::now() + AWAKE);
                continue;
            }
            Some(rest) => rest,
            None if awake_until.is_some_and(|t| detected <= t) => text.clone(),
            None => {
                println!("[{:5.1} s] ignored (no wake phrase): {text}", secs(start));
                continue;
            }
        };
        awake_until = None;
        println!("[{:5.1} s] you: {question}", secs(start));
        let t1 = Instant::now();
        let reply = match ask.request(question.clone()).await {
            Ok(r) => r,
            Err(e) => {
                eprintln!("reply failed: {e:#}");
                continue;
            }
        };
        let chat = t1.elapsed();
        // Instructions plus up to six earlier exchanges go with each question.
        cost.chat_in_chars += 900 + question.len() + turns.len().min(6) * 200;
        cost.chat_out_chars += reply.len();
        let t2 = Instant::now();
        let wav = match client.speech(&reply).await {
            Ok(w) => w,
            Err(e) => {
                eprintln!("speech failed: {e:#}");
                continue;
            }
        };
        let speech = t2.elapsed();
        cost.tts_chars += reply.len();
        cost.audio_out_secs += wav_secs(&wav, wav_rate(&wav));
        playing_tx.send_replace(true);
        let latency = spoken_end.elapsed();
        println!(
            "[{:5.1} s] kepler: {reply}\n          end of your sentence -> answer starts: {:.2} s (wait for silence {:.2}, transcribe {:.2}, chat {:.2}, speech {:.2})",
            secs(start),
            latency.as_secs_f64(),
            silence.as_secs_f64(),
            transcribe.as_secs_f64(),
            chat.as_secs_f64(),
            speech.as_secs_f64()
        );
        let played = mouth::play(&wav, &config.mouth).await;
        playing_tx.send_replace(false);
        played?;
        // Anything heard before or during the answer is stale.
        while mic.rx.try_recv().is_ok() {}
        turns.push(latency);
    }
    brain.abort();
    println!("\n{} turns in {:.0} s", turns.len(), secs(start));
    if !turns.is_empty() {
        let mut sorted: Vec<f64> = turns.iter().map(Duration::as_secs_f64).collect();
        sorted.sort_by(f64::total_cmp);
        let mean = sorted.iter().sum::<f64>() / sorted.len() as f64;
        println!(
            "Latency end of sentence -> answer: min {:.2} s, mean {mean:.2} s, max {:.2} s",
            sorted[0],
            sorted[sorted.len() - 1]
        );
    }
    let [stt, chat, tts] = cost.dollars(&config.openai.transcription_model);
    println!(
        "Approximate API cost: transcription ${stt:.4} ({:.0} s of audio), chat ${chat:.4}, speech ${tts:.4} ({:.0} s of audio), total ${:.4}",
        cost.audio_in_secs,
        cost.audio_out_secs,
        stt + chat + tts
    );
    Ok(())
}

fn secs(start: Instant) -> f64 {
    start.elapsed().as_secs_f64()
}
