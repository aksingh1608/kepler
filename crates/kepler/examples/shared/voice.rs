//! The live voice conversation shared by `live_test` and `companion_test`:
//! wake phrase, GPT-Live session, paced microphone input, playback.
//!
//! - Idle: nothing is streamed. `[ears]` (Silero VAD) cuts speech into clips,
//!   each clip is transcribed, and a clip with the name among its first three
//!   words ("Kepler …", "Hey Kepler …", "Hallo Kepler …") opens a live
//!   session. That clip is sent first, so it is not repeated.
//! - In a session the microphone channel streams to the model as 16 kHz PCM
//!   and its speech plays as it arrives. With `[live] barge_in = false` the
//!   microphone is muted (silence is sent) while Kepler speaks. With
//!   `barge_in = true` it stays open, and speech heard during playback
//!   stops playback.
//! - A session closes after `[live] idle_secs` without speech, after
//!   "goodbye" or "tschüss", when the time is up or when asked to stop.
//! - Optional camera notes go into a running session as background context
//!   (`session.thinking.append`) after 1.5 s of stability, at most once per 5 s.

// Each example uses a different part of this module.
#![allow(dead_code)]

#[path = "challenge.rs"]
pub mod challenge;
#[cfg(feature = "companion-video")]
#[path = "../video/codec.rs"]
mod codec;
#[cfg(feature = "companion-video")]
#[path = "../video/peer.rs"]
mod peer;
use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use ears::{FRAME_BYTES, Microphone, SpeechFinder};
use kepler::agent::tools::{NO_PICTURE, reason};
use kepler::trace::Trace;
use kepler_core::{Config, MouthConfig, Transcription, VoiceEvent};
use kepler_openai::Client;
use kepler_openai::live::Eyes;
use kepler_openai::live::{self, LiveEvent};
use kepler_openai::tools::{Admission, Budget};
use serde_json::Value;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::sync::{mpsc, watch};

/// GPT-Live active session price, per minute (2026-12-24).
pub const LIVE_PER_MIN: f64 = 0.05;
/// After playback ends, the microphone stays muted this long (room echo).
const MUTE_TAIL: Duration = Duration::from_millis(300);
/// Audio written to the player ahead of real time.
const LEAD: Duration = Duration::from_millis(250);
/// Microphone frames per message: 100 ms.
pub const SEND_FRAMES: usize = 5;
/// GPT-Live drops input faster than 1.2× real time or in bursts over 5 s.
const PACE: f64 = 1.1;
const BURST_SECS: f64 = 4.0;
/// GPT-Live streams output all the time; chunks below this RMS are the
/// digital silence between answers and are not played.
pub const SILENT_RMS: f64 = 5.0;
/// Speech is far louder than this. Fainter noise between answers is not played,
/// because the microphone is muted while something plays.
const SPEECH_RMS: f64 = 100.0;
/// Bytes per second of 16 kHz mono PCM.
pub const BYTES_PER_SEC: f64 = 32_000.0;
/// The name must be among this many first words to wake Kepler.
const WAKE_WORDS: usize = 3;
const GOODBYE: [&str; 7] = [
    "bye",
    "goodbye",
    "tschüss",
    "tschüs",
    "wiedersehen",
    "ciao",
    "tschau",
];

type Frames = mpsc::Receiver<([u8; FRAME_BYTES], Instant)>;
type Heard = Arc<Mutex<ears::direction::Direction>>;

/// Default instructions when `[live] instructions` is empty.
pub fn default_instructions(name: &str) -> String {
    format!(
        "You are {name}, a home companion. You hear the user through a microphone and speak \
         through a speaker. Keep answers short and spoken, one or two sentences. Answer in the \
         language the user speaks, English or German, and switch when they switch. When the user \
         speaks German and makes a real grammar or word mistake, give one short correction, then \
         continue. Never correct pronunciation or accent, and say nothing about correctness when \
         the sentence was correct."
    )
}

/// What the companion adds on top of the plain conversation. All optional.
#[derive(Default)]
pub struct Extras {
    pub sight: Option<kepler_core::SightReceiver>,
    pub agent: Option<kepler::agent::Agent>,
    /// Only present for a companion with live.look enabled.
    pub camera: Option<kepler_openai::look::LookCamera>,
    /// Set on Ctrl-C or SIGTERM: close the session and return.
    pub stop: Option<Arc<AtomicBool>>,
    /// The latest camera note, such as "One person in view." Empty: none yet.
    pub note: Option<watch::Receiver<live::CameraNote>>,
    /// Unix milliseconds when the head last moved, to tag clips heard while
    /// it moved.
    pub head_moved_ms: Option<Arc<AtomicU64>>,
    pub trace: Trace,
    /// Set while a list of challenges runs.
    pub test: Option<Arc<Test>>,
}

/// Between the test runner and the session it talks to.
#[derive(Default)]
pub struct Test {
    pub open: AtomicBool,
    pub done: AtomicBool,
    /// A tool runs or its result was not spoken yet.
    pub busy: AtomicBool,
}

impl Extras {
    fn watch(
        &self,
        narrator: &kepler::scene::Narrator,
        client: &Client,
        config: &Config,
    ) -> Option<tokio::task::JoinSet<()>> {
        Some(narrator.start(
            client.clone(),
            self.sight.clone()?,
            self.agent.as_ref()?.awareness.clone(),
            config.live.watch_max_usd_per_hour,
            self.stop.clone()?,
        ))
    }
    fn stopped(&self) -> bool {
        self.stop
            .as_ref()
            .is_some_and(|s| s.load(Ordering::Relaxed))
    }

    /// Log where a sentence came from and let the head use it.
    fn heard(&self, heard: &Heard, config: &Config, end: Instant, secs: f64) {
        let Some(agent) = &self.agent else { return };
        let from = end
            .checked_sub(Duration::from_secs_f64(secs))
            .unwrap_or(end);
        let Some((raw, strength)) = heard.lock().unwrap().between(from, end) else {
            return;
        };
        let show = |v: Option<f32>| v.map_or("unknown".into(), |v| format!("{v:.0}"));
        println!(
            "VOICE direction raw {raw:.0} strength {strength:.1} pan {} person {}",
            show(agent.pan()),
            show(agent.person_bearing())
        );
        if let Some(mount) = config.ears.voice_direction {
            agent.heard_from(mount.bearing(raw), mount.on_head);
        }
    }

    /// The head moved during the last `secs` seconds.
    fn head_moved_within(&self, secs: f64) -> bool {
        self.head_moved_ms.as_ref().is_some_and(|m| {
            let last = m.load(Ordering::Relaxed);
            last > 0 && kepler_core::unix_ms().saturating_sub(last) <= (secs * 1000.0) as u64 + 200
        })
    }
}

/// RMS of 16-bit PCM.
pub fn rms(pcm: &[u8]) -> f64 {
    let samples = pcm.as_chunks::<2>().0;
    let sum: f64 = samples
        .iter()
        .map(|p| f64::from(i16::from_le_bytes(*p)).powi(2))
        .sum();
    (sum / samples.len().max(1) as f64).sqrt()
}

/// Transcription price per minute of audio by model.
pub fn transcribe_per_min(model: &str) -> f64 {
    match model {
        "gpt-4o-mini-transcribe" => 0.003,
        "gpt-transcribe" => 0.0045,
        _ => 0.006, // gpt-4o-transcribe, whisper-1
    }
}

/// The name among the first three words ("Kepler …", "Hey Kepler …",
/// "Hallo Kepler …", "Okay, Kepler …"): the rest of the sentence after it.
pub fn wake(text: &str, name: &str) -> Option<String> {
    let name = name.to_lowercase();
    let is_word = |c: char| c.is_alphanumeric() || c == '\'' || c == '’';
    let mut rest = text;
    for _ in 0..WAKE_WORDS {
        let start = rest.find(is_word)?;
        let word_len = rest[start..]
            .find(|c: char| !is_word(c))
            .unwrap_or(rest.len() - start);
        let word = &rest[start..start + word_len];
        rest = &rest[start + word_len..];
        if word.to_lowercase() == name {
            return Some(rest.trim_start_matches(|c: char| !is_word(c)).to_owned());
        }
    }
    None
}

pub fn said_goodbye(text: &str) -> bool {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .any(|w| GOODBYE.contains(&w))
}

#[derive(Default)]
pub struct Stats {
    pub narrator: kepler::scene::Narrator,
    pub answers: usize,
    /// End of the sentence to the first sound, without and with a hand-off.
    pub latencies: Vec<f64>,
    pub action_latencies: Vec<f64>,
    /// End of the sentence to the result of a tool.
    pub results: Vec<(String, f64)>,
    pub early: usize,
    pub interruptions: usize,
    pub sessions: usize,
    pub live_secs: f64,
    pub video_secs: f64,
    /// The video link was lost at least once.
    pub video_failed: bool,
    /// Losses in a row, and when video may be tried again.
    video_losses: u32,
    video_after: Option<Instant>,
    video_started: Option<Instant>,
    gemini: bool,
    /// Sentence end to the local "Okay" when work starts.
    acks: Vec<f64>,
    pub wake_audio_secs: f64,
    /// Idle clips without the wake phrase.
    pub ignored: usize,
    pub ignored_while_moving: usize,
    pub wakes_while_moving: usize,
    pub notes_sent: usize,
    /// Keep the cooldown across session restarts.
    last_note_at: Option<Instant>,
    /// Questions the live model handed to the backend.
    pub handoffs: usize,
    /// Hand-off to completed backend response, seconds.
    pub backend_secs: Vec<f64>,
    /// Backend tokens, as reported by completed responses.
    pub backend_input: u64,
    pub backend_output: u64,
}

impl Stats {
    /// This conversation goes on without video. The next one tries again, after
    /// repeated losses only five minutes later.
    fn video_lost(&mut self) {
        self.video_failed = true;
        self.video_losses += 1;
        let pause = if self.video_losses > 1 { 300 } else { 15 };
        self.video_after = Some(Instant::now() + Duration::from_secs(pause));
    }

    fn video_allowed(&self) -> bool {
        self.video_after.is_none_or(|t| Instant::now() >= t)
    }

    pub fn print(&self, config: &Config) {
        let wake_cost =
            self.wake_audio_secs / 60.0 * transcribe_per_min(&config.openai.transcription_model);
        let (live_rate, video_rate) = if self.gemini {
            let rate = kepler_openai::gemini::PER_MIN;
            (rate, rate)
        } else {
            (LIVE_PER_MIN, kepler_openai::video::VIDEO_PER_MIN)
        };
        let live_cost = (self.live_secs * live_rate + self.video_secs * video_rate) / 60.;
        println!(
            "Video seconds {:.1}, fallback {}",
            self.video_secs, self.video_failed
        );
        println!(
            "\n{} sessions, {} answers ({} started before the end of the sentence was detected), {} interruptions",
            self.sessions, self.answers, self.early, self.interruptions
        );
        for (name, values) in [
            ("Talk", &self.latencies),
            ("Action", &self.action_latencies),
        ] {
            if values.is_empty() {
                continue;
            }
            let mut l = values.clone();
            l.sort_by(f64::total_cmp);
            println!(
                "{name}: end of sentence -> first sound n={} min={:.2}s p50={:.2}s p95={:.2}s max={:.2}s",
                l.len(),
                l[0],
                l[(l.len() - 1) / 2],
                l[(95 * l.len()).div_ceil(100) - 1],
                l[l.len() - 1]
            );
        }
        for (name, secs) in &self.results {
            println!("Result: {name} {secs:.2} s after the end of the sentence");
        }
        if self.handoffs > 0 {
            if config.live.delegate_model == "gpt-6-luna" {
                println!(
                    "Delegation estimate ${:.5} at uncached rates",
                    (self.backend_input as f64 * 0.10 + self.backend_output as f64 * 0.50) / 1e6
                );
            }
            let max = self.backend_secs.iter().copied().fold(0.0, f64::max);
            println!(
                "Hand-offs to the backend: {}, {} answered, slowest {max:.2} s; {} input and {} output tokens reported",
                self.handoffs,
                self.backend_secs.len(),
                self.backend_input,
                self.backend_output
            );
        }
        println!(
            "Approximate cost: live ${live_cost:.4} ({:.0} s), wake and consent transcription ${wake_cost:.4} ({:.0} s of audio), subtotal ${:.4} before tool and delegation tokens",
            self.live_secs + self.video_secs,
            self.wake_audio_secs,
            live_cost + wake_cost
        );
    }
}

/// Listen for the wake phrase and hold sessions until `time` is up (or for
/// ever) or `extras.stop` is set.
pub async fn listen(
    config: &Config,
    instructions: &str,
    time: Option<Duration>,
    mut extras: Extras,
    stats: &mut Stats,
) -> Result<()> {
    let client = Client::from_env(config.openai.clone())?;
    let mut finder = SpeechFinder::new(&config.ears)?;
    let heard = Heard::default();
    let mut mic = start_mic(config, extras.stop.clone(), heard.clone())?;
    let player = Player::start(&config.mouth)?;
    let word = ready_word(&client).await;
    println!("Live voice ready.");
    println!("FEATURE voice start 0 awaiting-wake");
    let silence = Duration::from_millis(u64::from(config.ears.silence_ms));
    let start = Instant::now();
    // Without a time limit: ten years.
    let deadline = start + time.unwrap_or(Duration::from_secs(10 * 365 * 24 * 3600));
    while Instant::now() < deadline && !extras.stopped() {
        let left = deadline.saturating_duration_since(Instant::now());
        let Ok(next) = tokio::time::timeout(left.min(Duration::from_millis(250)), mic.recv()).await
        else {
            continue;
        };
        if extras.stopped() {
            break;
        }
        let (frame, at) = next.context("microphone stopped")?;
        let Some(VoiceEvent::Utterance(wav)) = finder.push(&config.ears, frame)? else {
            continue;
        };
        let clip_secs = (wav.len() - 44) as f64 / BYTES_PER_SEC;
        stats.wake_audio_secs += clip_secs;
        let moved = extras.head_moved_within(clip_secs + silence.as_secs_f64());
        let tag = if moved { "  [head moving]" } else { "" };
        let text = match client.transcribe(wav.clone()).await {
            Ok(t) => t,
            Err(e) => {
                eprintln!("transcription failed: {e:#}");
                continue;
            }
        };
        if wake(&text, &config.name).is_none() {
            stats.ignored += 1;
            stats.ignored_while_moving += usize::from(moved);
            continue;
        }
        stats.wakes_while_moving += usize::from(moved);
        println!(
            "[{:5.1} s] wake detected{tag}",
            start.elapsed().as_secs_f64()
        );
        let user_end = at.checked_sub(silence).unwrap_or(at);
        player.play(chime(true));
        extras.heard(&heard, config, user_end, clip_secs);
        if let Some(agent) = &extras.agent {
            agent.called();
        }
        let session = Session {
            word: word.as_deref(),
            heard: &heard,
            client: &client,
            config,
            instructions,
            player: &player,
            start,
            deadline,
        };
        let mut wake_audio = &wav[44..];
        let mut reconnects = 0;
        loop {
            let began = Instant::now();
            let result = session
                .run(
                    wake_audio,
                    user_end,
                    &mut mic,
                    &mut finder,
                    &mut extras,
                    stats,
                )
                .await;
            if let Some(start) = stats.video_started.take() {
                stats.video_secs += start.elapsed().as_secs_f64();
                if extras.stopped() {
                    break;
                }
                stats.video_lost();
                println!(
                    "FEATURE video failed {} transport-lost cost-estimated",
                    start.elapsed().as_millis()
                );
                if !extras.stopped() && Instant::now() < deadline {
                    // Lost before anything was answered: the same again. Later a
                    // question may already have caused a side effect. Never replay it.
                    if start.elapsed() < Duration::from_secs(2) && stats.video_losses == 1 {
                        stats.video_after = None;
                        println!("FEATURE video start 0 second-try");
                        continue;
                    }
                    wake_audio = &[];
                    player.flush();
                    println!("FEATURE fallback start 0 fresh-audio-session");
                    continue;
                }
            }
            if let Err(e) = result
                && !extras.stopped()
            {
                eprintln!("FEATURE voice failed 0 session-ended: {}", reason(&e));
                // A lost connection must not end the conversation.
                if reconnects < 2
                    && began.elapsed() > Duration::from_secs(10)
                    && Instant::now() < deadline
                {
                    reconnects += 1;
                    wake_audio = &[];
                    player.flush();
                    println!("FEATURE reconnect ok 0 fresh-audio-session");
                    continue;
                }
            }
            break;
        }
        finder.reset();
        // Speech heard while the session ran is stale for the idle listener.
        while mic.try_recv().is_ok() {}
    }
    Ok(())
}

/// Without it the voice is asked for a word as before.
async fn ready_word(client: &Client) -> Option<Vec<u8>> {
    use kepler_core::Speech;
    let speech = tokio::time::timeout(Duration::from_secs(8), client.speech("Okay.")).await;
    let word = speech.ok()?.and_then(|wav| challenge::pcm16(&wav));
    if word.is_err() {
        println!("FEATURE ready_word failed 0 no-speech");
    }
    word.ok()
}

/// Reads the microphone continuously so no audio is lost while the main loop
/// waits on the network.
fn start_mic(config: &Config, stop: Option<Arc<AtomicBool>>, heard: Heard) -> Result<Frames> {
    let mut microphone = Microphone::open(&config.ears)?;
    // Holds what is said while the wake clip is checked and a session opens.
    let (tx, rx) = mpsc::channel(1000);
    tokio::spawn(async move {
        loop {
            match microphone.frame().await {
                Ok(frame) => {
                    heard.lock().unwrap().push(microphone.raw(), Instant::now());
                    if matches!(
                        tx.try_send((frame, Instant::now())),
                        Err(mpsc::error::TrySendError::Closed(_))
                    ) {
                        break;
                    }
                }
                Err(e) => {
                    // ALSA may see a process-group signal just before Tokio.
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    if stop.as_ref().is_some_and(|s| s.load(Ordering::Acquire)) {
                        break;
                    }
                    eprintln!("microphone: {e:#}");
                    break;
                }
            }
        }
    });
    Ok(rx)
}

/// Work that moves the head and takes longer than a sentence. It runs beside
/// the conversation and its result is spoken when it is there.
fn background(name: &str) -> bool {
    matches!(
        name,
        "look_at" | "find_me" | "scan_room" | "point_at" | "where_is" | "task"
    )
}

struct Session<'a> {
    /// "Okay" in Kepler's voice, ready to play when work starts.
    word: Option<&'a [u8]>,
    heard: &'a Heard,
    client: &'a Client,
    config: &'a Config,
    instructions: &'a str,
    player: &'a Player,
    start: Instant,
    deadline: Instant,
}

impl Session<'_> {
    fn t(&self) -> f64 {
        self.start.elapsed().as_secs_f64()
    }

    async fn run(
        &self,
        clip: &[u8],
        clip_end: Instant,
        mic: &mut Frames,
        finder: &mut SpeechFinder,
        extras: &mut Extras,
        stats: &mut Stats,
    ) -> Result<()> {
        let config = self.config;
        let silence = Duration::from_millis(u64::from(config.ears.silence_ms));
        let idle = Duration::from_secs(u64::from(config.live.idle_secs));
        let opened = Instant::now();
        let clock = kepler::agent::berlin(kepler_core::unix_ms())?;
        // Includes network errors, task cancellation, normal close and early returns.
        let _tasks = extras.agent.as_ref().map(|a| a.conversation());
        let _identity = extras.agent.as_ref().map(|a| a.faces.session());
        let mut consent = None;
        let mut speech_checks = tokio::task::JoinSet::new();
        let _laser_guard = extras.agent.as_ref().map(|agent| agent.cancel_on_drop());
        let gemini = config.live.backend == kepler_core::LiveBackend::Gemini;
        let talk_starts = extras.trace.mark();
        let start_message = |eyes: Eyes| {
            if let Some(agent) = &extras.agent {
                let known = agent.lessons.context(kepler_core::unix_ms());
                live::companion_tools(
                    &config.live,
                    &format!("{}{known}", self.instructions),
                    &clock,
                    agent.has_pointer(),
                    agent.motion_range().as_deref(),
                    eyes,
                )
            } else {
                live::start_message(
                    &config.live,
                    &format!("{} Session start: {clock}.", self.instructions),
                )
            }
        };
        let message = start_message(Eyes::Notes);
        let offered = live::offered_tools(&message);
        let mut connection: Option<(live::LiveSender, live::LiveReceiver)> = None;
        if gemini {
            // No silent change to the other backend: a comparison would be wrong.
            let sight = extras.sight.clone().filter(|_| config.live.video);
            connection = Some(
                kepler_openai::gemini::open(
                    &config.live,
                    &start_message(Eyes::VideoAndTools),
                    sight,
                )
                .await?,
            );
            stats.gemini = true;
            println!(
                "FEATURE gemini ok {} connected",
                opened.elapsed().as_millis()
            );
        }
        #[cfg(feature = "companion-video")]
        if !gemini
            && config.live.video
            && stats.video_allowed()
            && let Some(sight) = extras.sight.clone()
            && let Some(stop) = extras.stop.clone()
        {
            println!("FEATURE video start 0 negotiated-transport");
            match peer::bridge::open(self.client, start_message(Eyes::Video), sight, stop).await {
                Ok(pair) => {
                    stats.video_started = Some(Instant::now());
                    println!(
                        "FEATURE video ok {} connected",
                        opened.elapsed().as_millis()
                    );
                    connection = Some(pair);
                }
                Err(_) => {
                    stats.video_lost();
                    println!(
                        "FEATURE video failed {} startup",
                        opened.elapsed().as_millis()
                    );
                    println!("FEATURE fallback start 0 startup");
                }
            }
        }
        let (mut tx, mut rx) = match connection.take() {
            Some(pair) => pair,
            None => {
                let pair = live::connect_session(message).await?;
                if config.live.video {
                    println!(
                        "FEATURE fallback ok {} pictures",
                        opened.elapsed().as_millis()
                    );
                }
                pair
            }
        };
        let video = tx.video();
        let mut narrator = if config.live.watch == kepler_core::WatchMode::Session {
            extras.watch(&stats.narrator, self.client, config)
        } else {
            None
        };
        // One short note at a time, and only when something changed.
        let mut view = live::CameraNote::default();
        let mut view_sent = String::new();
        let mut view_at = None::<Instant>;
        let mut pending_note = None::<(String, Instant)>;
        let mut cue_after = kepler_core::unix_ms();
        stats.sessions += 1;
        println!(
            "[{:5.1} s] session open after {:.2} s",
            self.t(),
            opened.elapsed().as_secs_f64()
        );
        println!(
            "          handing over {:.1} s of wake audio and {:.1} s heard since",
            clip.len() as f64 / BYTES_PER_SEC,
            mic.len() as f64 * 0.02
        );
        let trace = extras.trace.clone();
        let test = extras.test.clone();
        if let Some(t) = &test {
            t.open.store(true, Ordering::Release);
        }
        // A new conversation needs the current stable note, subject to the same limit.
        let mut note_sent = String::new();
        let mut pacer = Pacer::new();
        let mut live = LiveQueue::new(Instant::now());
        if video {
            live.wake(clip);
        } else {
            pacer.push(clip);
        }
        finder.reset();
        // The user's last sentence end, until an answer starts.
        let mut user_end = Some(clip_end);
        // An answer that started while the user still seemed to speak.
        let mut answer_start: Option<Instant> = None;
        let mut speaking = false;
        let mut last_speech = Instant::now();
        // Recognised words, or a result. Noise does not keep a session open.
        let mut last_words = Instant::now();
        let mut gate = Gate::default();
        let mut user_text = String::new();
        let mut goodbye: Option<Instant> = None;
        let mut closing: Option<(Instant, &str)> = None;
        let mut batch = Vec::with_capacity(FRAME_BYTES * SEND_FRAMES);
        let mut kinds = BTreeMap::<String, usize>::new();
        let mut usage = Value::Null;
        let mut handoff: Option<Instant> = None;
        // A result was handed over and nothing was said about it yet.
        let mut owed: Option<Instant> = None;
        let mut failed_picture: Option<Instant> = None;
        // Keep microphone and playback responsive. Dropping the session cancels any look.
        let mut jobs = tokio::task::JoinSet::new();
        // One longer piece of work at a time. A new one replaces it.
        let mut acts = tokio::task::JoinSet::new();
        // Its result, until it can be spoken.
        let mut finished: Option<((u64, String, String), Instant)> = None;
        // Builds the map from new views while nothing else needs the head.
        let mut learner = tokio::task::JoinSet::new();
        if let (Some(agent), Some(camera)) = (extras.agent.clone(), extras.camera.clone()) {
            let client = self.client.clone();
            learner.spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    if agent.learn_due()
                        && let Err(e) = agent.learn(&camera, client.clone()).await
                    {
                        println!("MAP view skipped: {}", reason(&e));
                    }
                }
            });
        }
        // Its name and the sentence that asked for it.
        let mut running: Option<(String, Option<Instant>)> = None;
        // End of the sentence the current work belongs to.
        let mut asked: Option<Instant> = Some(clip_end);
        let mut delegated = false;
        let mut cue: Option<Instant> = None;
        // The sentence that was already told that the work goes on.
        let mut still_told: Option<Instant> = None;
        let mut result_number = 0;
        // Kept until the next one, in case the server refuses it.
        let mut last_result = (String::new(), String::new());
        let mut budget = Budget::default();
        let mut reminder: Option<(String, memory::Reminder)> = None;
        let mut reminder_number = 0;
        let tick = tokio::time::interval(Duration::from_millis(100));
        tokio::pin!(tick);
        loop {
            if let Some((at, _)) = closing {
                if at.elapsed() > Duration::from_secs(15) {
                    println!("[{:5.1} s] no session.closed within 15 s", self.t());
                    break;
                }
            } else {
                let quiet = !self.player.busy() && self.player.idle_for() > Duration::from_secs(1);
                let reason = if extras.stopped() {
                    Some("stopped")
                } else if test
                    .as_ref()
                    .is_some_and(|t| t.done.load(Ordering::Acquire))
                {
                    Some("challenge done")
                } else if Instant::now() >= self.deadline {
                    Some("time is up")
                } else if quiet
                    && test.is_none()
                    && jobs.is_empty()
                    && acts.is_empty()
                    && finished.is_none()
                    && !(speaking && last_speech.elapsed() < Duration::from_secs(15))
                    && over(
                        opened.elapsed(),
                        last_words.elapsed(),
                        self.player.idle_for(),
                        idle,
                    )
                {
                    Some("no speech")
                } else if quiet && goodbye.is_some_and(|g| g.elapsed() > Duration::from_secs(2)) {
                    Some("goodbye")
                } else {
                    None
                };
                if let Some(reason) = reason {
                    acts.abort_all();
                    if let Some(agent) = &extras.agent {
                        agent.cancel_request(false);
                        agent.faces.cancel();
                    }
                    budget.cancel();
                    jobs.abort_all();
                    speech_checks.abort_all();
                    if let Some(mut pending) = narrator.take() {
                        pending.shutdown().await;
                    }
                    if reason == "stopped" {
                        self.player.flush();
                    }
                    if reason == "no speech" {
                        self.player.play(chime(false));
                    }
                    tx.close().await?;
                    closing = Some((Instant::now(), reason));
                }
            }
            tokio::select! {
                           Some(result)=acts.join_next(), if !acts.is_empty() && closing.is_none()=>{
                               if result.as_ref().is_err_and(|e|e.is_cancelled()){continue;}
                               finished=Some((result?,Instant::now()));
                           }
                           // Not into the user's sentence, but other voices in the room
                           // must not hold a result back.
                           _ = std::future::ready(()), if closing.is_none() && finished.as_ref()
                               .is_some_and(|(_,at)|!speaking || at.elapsed()>Duration::from_secs(4))=>{
                               let Some(((generation,feature,text),_))=finished.take() else {continue};
                               if !extras.agent.as_ref().is_some_and(|a|a.valid(generation)) {continue;}
                               if let Some(end)=asked {stats.results.push((feature.clone(),end.elapsed().as_secs_f64()));}
                               result_number+=1;
                               println!("[{:5.1} s] result of {feature} sent to the voice",self.t());
                               // At most 500 tokens are accepted.
                               let text=text.chars().take(1000).collect::<String>();
                               trace.push("result",format!("{feature}: {text}"));
                               last_result=(feature,text);
                               owed=Some(Instant::now());
                               tx.commentary(&format!("result_{result_number}"),&spoken_result(&last_result.0,&last_result.1)).await?;
                               last_words=Instant::now();
                           }
                           Some(_) = speech_checks.join_next(), if !speech_checks.is_empty()=>{}
                           _ = tick.tick() => {
                               if let Some(t)=&test {
                                   t.busy.store(!acts.is_empty()||!jobs.is_empty()||finished.is_some()|| handoff.is_some()
            || owed.is_some_and(|t| t.elapsed() < Duration::from_secs(8)),Ordering::Release);
                               }
                               if closing.is_none() && let Some(a)=&extras.agent && !a.privacy(){
                                   let now=kepler_core::unix_ms();
                                   if !speaking && !self.player.busy() && let Some(text)=a.announcement(){
                                       result_number+=1;
                                       tx.commentary(&format!("result_{result_number}"),&format!("You lost sight of the person and searched. Say so in one short sentence in their language: {text}")).await?;
                                   }
                                   a.household_clear();
                                   let at=Instant::now();
                                   // The voice sees the people itself. Who the owner is comes
                                   // from the local face match and is in no picture.
                                   let note=a.awareness.brief(now);
                                   if !(video || gemini) || note.contains("owner") {
                                       view.update(&note,at);
                                   }
                                   // A note must not get between a question and its answer.
                                   let free=!speaking && !self.player.busy()
                                       && user_end.is_none_or(|t|t.elapsed()>Duration::from_secs(8))
                                       && pending_note.as_ref().is_none_or(|(_,t)|t.elapsed()>Duration::from_secs(20));
                                   if free && let Some(text)=view.due(at,&view_sent,view_at) {
                                       let clock=kepler::agent::berlin(now).unwrap_or_default();
                                       let id=format!("scene_{now}");
                                       tx.thinking(&id,&format!("Note at {clock}, no reply: {text}")).await?;
                                       println!("SCENE note {text}");
                                       pending_note=Some((id,at));
                                       view_at=Some(at);
                                       view_sent=text;
                                       stats.notes_sent+=1;
                                       kepler_core::rates::note();
                                   }
                                   if config.live.watch_speak && !speaking && !self.player.busy() && jobs.is_empty()
                                       && let Some((at,event))=a.awareness.cue()
                                       && at>cue_after && now.saturating_sub(at)<2500 {
                                       cue_after=now+30000;
                                       tx.commentary(&format!("cue_{now}"),&format!("Local event: {event}. Briefly acknowledge it once without naming anyone.")).await?;
                                   }
                               }
                               // The user spoke while something runs and nobody answered.
                               if closing.is_none() && !acts.is_empty() && !speaking && !self.player.busy()
                                   && !user_text.trim().is_empty() && still_told != user_end
                                   && user_end.is_some_and(|t|t.elapsed()>=Duration::from_millis(2500)) {
                                   still_told=user_end;
                                   println!("[{:5.1} s] still working, telling the user",self.t());
                                   tx.commentary(&format!("still_{}",kepler_core::unix_ms()),
                                       "The work the user asked for is still running. If they just said something that needs no other tool, react to it in a few words in their language and say that you are still on it.").await?;
                               }
                               if cue.is_some_and(|t|t.elapsed()>=Duration::from_millis(600)) && closing.is_none() {
                                   cue=None;
                                   // Nothing was said yet: the backend is still working.
                                   if user_end.is_some() && !self.player.busy() {
                                       tx.commentary(&format!("checking_{}",kepler_core::unix_ms()),
                                           "Say only one short word now, like 'okay' or 'Moment', in the user's language.").await?;
                                   }
                               }
                               if closing.is_none() && !speaking && !self.player.busy()
                                   && failed_picture.is_some_and(|t|t.elapsed()>=Duration::from_millis(1500)) {
                                   failed_picture=None;
                                   tx.commentary(&format!("picture_failed_{}",kepler_core::unix_ms()),live::picture_failure(video || gemini)).await?;
                               }
                               if closing.is_none() && !speaking && !self.player.busy()
                                   && let Some(a)=&extras.agent && let Some(msg)=a.faces.message(config.live.watch_speak){
                                   tx.commentary(&format!("identity_{}",kepler_core::unix_ms()),msg).await?;
                                   if msg.starts_with("A face"){println!("FEATURE introduction ok 0 prompt-sent");}
                               }
                               if closing.is_none() && reminder.is_none() && !speaking && !self.player.busy()
                                   && let Some(agent)=&extras.agent && agent.household_clear() && let Some(item)=agent.store.due(kepler_core::unix_ms()){
                                   reminder_number+=1;
                                   let id=format!("reminder_{reminder_number}");
                                   println!("FEATURE reminder_delivery start 0");
                                   tx.reminder(&id,&item.message).await?;
                                   reminder=Some((id,item));
                                   last_words=Instant::now();
                               }
                               // Recheck even without a new frame when stability or cooldown expires.
                               let due = extras.note.as_ref().filter(|rx| rx.has_changed().is_ok())
                                   .and_then(|rx| rx.borrow().due(Instant::now(), &note_sent, stats.last_note_at));
                               if extras.agent.is_none() && closing.is_none() && let Some(note) = due {
                                   self.note(&mut tx, &note, stats).await?;
                                   note_sent = note;
                               }
                           }
                           Some(result) = jobs.join_next(), if !jobs.is_empty() && closing.is_none() => {
                               if result.as_ref().is_err_and(|e|e.is_cancelled()){continue;}
                               let (id, feature, output): (String, String, String) = result?;
                               trace.push("result",format!("{feature}: {output}"));
                               if let Some(end)=asked {stats.results.push((feature,end.elapsed().as_secs_f64()));}
                               let output=if output.contains(NO_PICTURE) {
                                   failed_picture=Some(Instant::now());
                                   live::picture_failure(video || gemini).to_owned()
                               } else {output};
                               tx.finish_tool(&id, &output).await?;
                               owed = Some(Instant::now());
                               last_words = Instant::now();
                           }
                           frame = mic.recv(), if closing.is_none() => {
                               if extras.stopped(){continue;}
                               let (frame, at) = frame.context("microphone stopped")?;
                               let muted = (video || !config.live.barge_in) && (self.player.busy() || self.player.idle_for() < Duration::from_millis(250));
                               if muted {
                                   if speaking {
                                       // The sentence end will not be detected: drop the measurement.
                                       speaking = false;
                                       answer_start = None;
                                   }
                                   finder.reset();
                                   batch.extend_from_slice(&[0; FRAME_BYTES]);
                               } else {
                                   match finder.push(&config.ears, frame)? {
                                       Some(VoiceEvent::Interrupt) => {
                                           failed_picture=None;
                                           cue=None;
                                           if let Some(agent)=&extras.agent {agent.request_text("");}
                                           user_text.clear();
                                           if !speech_checks.is_empty() && let Some(a)=&extras.agent {a.faces.cancel();speech_checks.abort_all();}
                                           consent=extras.agent.as_ref().and_then(|a|a.faces.ticket()).filter(|t|at>*t);
                                           speaking = true;
                                           // An answer or hand-off may come before the end is detected.
                                           delegated=false;
                                           live.speech_began();
                                           last_speech = Instant::now();
                                           if config.live.barge_in && self.player.busy() {
                                               self.player.flush();
                                               stats.interruptions += 1;
                                               println!("[{:5.1} s] you spoke during playback: playback stopped", self.t());
                                           }
                                       }
                                       Some(VoiceEvent::Utterance(wav)) => {
                                           let spoken=at.checked_sub(silence).unwrap_or(at);
                                           trace.push_at(kepler_core::unix_ms().saturating_sub(spoken.elapsed().as_millis() as u64),"user_end","");
                                           extras.heard(self.heard,config,spoken,wav.len().saturating_sub(44) as f64/BYTES_PER_SEC);
                                           asked=Some(spoken);
                                           if let Some(ticket)=consent.take() && let Some(agent)=&extras.agent && agent.faces.ticket()==Some(ticket){
                                               let faces=agent.faces.clone();
                                               let client=self.client.clone();
                                               stats.wake_audio_secs+=wav.len().saturating_sub(44) as f64/BYTES_PER_SEC;
                                               speech_checks.spawn(async move{
                                                   let text=client.transcribe(wav).await.unwrap_or_default();
                                                   faces.heard(ticket,&text);
                                               });
                                           }
                                           speaking = false;
                                           last_speech = Instant::now();
                                           let end = at.checked_sub(silence).unwrap_or(at);
                                           if let Some(started) = answer_start.take() {
                                               let latency = started.saturating_duration_since(end).as_secs_f64();
                                               if delegated {stats.action_latencies.push(latency)} else {stats.latencies.push(latency)}
                                               println!("          answer began {latency:.2} s after the end of your sentence");
                                           } else {
                                               user_end = Some(end);
                                           }
                                       }
                                       None => {}
                                   }
                                   batch.extend_from_slice(&frame);
                               }
                               if video {
                                   live.push(std::mem::take(&mut batch), speaking);
                                   for frame in live.ready(Instant::now()) {
                                       tx.audio(&frame).await?;
                                   }
                                   continue;
                               }
                               if batch.len() >= FRAME_BYTES * SEND_FRAMES {
                                   if closing.is_none() {
                                       pacer.live(&batch, speaking);
                                   }
                                   batch.clear();
                               }
                               if let Some(chunk) = pacer.ready() {
                                   tx.audio(&chunk).await?;
                               }
                           }
                           event = rx.next() => match event {
                               None if closing.is_none() => anyhow::bail!("the connection to the voice was lost"),
                               None => { println!("[{:5.1} s] connection ended", self.t()); break }
                               Some(Err(e)) => return Err(e),
                               Some(Ok(LiveEvent::Audio(pcm))) => {
                                   let Some((pcm, begins)) = gate.pass(pcm, Instant::now()) else {continue};
                                   failed_picture=None;
                                   if closing.is_some_and(|(_, r)| r == "stopped") {
                                       continue;
                                   }
                                   if begins {
                                       trace.push("sound","");
                                       owed = None;
                                       stats.answers += 1;
                                       println!("FEATURE voice ok {} audio",user_end.map_or(0,|t|t.elapsed().as_millis()));
                                       user_text.clear();
                                       if let Some(end) = user_end.take() {
                                           let latency = Instant::now().saturating_duration_since(end).as_secs_f64();
                                           if delegated {stats.action_latencies.push(latency)} else {stats.latencies.push(latency)}
                                           println!("[{:5.1} s] answer starts {latency:.2} s after the end of your sentence{}", self.t(), if delegated {" (handed off)"} else {""});
                                       } else if speaking {
                                           stats.early += 1;
                                           answer_start = Some(Instant::now());
                                       }
                                   }
                                   self.player.play(pcm);
                               }
                               Some(Ok(LiveEvent::UserText(t))) => {
                                   if t.chars().any(char::is_alphabetic) && !t.contains('[') {last_words=Instant::now();}
                                   trace.push("heard",t.as_str());
                                   user_text.push_str(&t);
                                   if let Some(a)=&extras.agent{
                                       let phrase=user_text.trim_matches(|c:char|!c.is_alphabetic()).to_lowercase();
                                       if phrase.contains("laser off") || phrase.contains("laser aus") || phrase.contains("laser stop"){a.cancel_laser();}
                                       if matches!(phrase.as_str(),"stop"|"cancel"|"stopp"|"abbrechen"|"stop following"|"nicht mehr folgen"){
                                           a.cancel_request(true);budget.cancel();jobs.abort_all();acts.abort_all();speech_checks.abort_all();a.faces.cancel();
                                       }else if closing.is_none(){a.request_text(&user_text);}
                                   }
                                   // Only the recent suffix is needed for split goodbye words.
                                   if user_text.len() > 256 {
                                       let cut = user_text.floor_char_boundary(user_text.len() - 128);
                                       user_text.drain(..cut);
                                   }
                                   if goodbye.is_none() && said_goodbye(&user_text) {
                                       goodbye = Some(Instant::now());
                                   }
                               }
                               Some(Ok(LiveEvent::ContextAccepted(id))) => {
                                   if let Some((_,sent))=pending_note.take_if(|(note,_)|*note==id){println!("SCENE accepted ack_ms={}",sent.elapsed().as_millis());}
                               }
                               Some(Ok(LiveEvent::ContextRejected(e)))=>{pending_note=None;println!("SCENE rejected {}",e.summary());}
                               Some(Ok(LiveEvent::ModelText(t))) => trace.push("said",t),
                               Some(Ok(LiveEvent::ReminderAccepted(id))) => {
                                   if let Some((_,item))=reminder.take_if(|(event,_)|*event==id)
                                       && let Some(agent)=&extras.agent {
                                       println!("FEATURE reminder_delivery ok {} accepted",kepler_core::unix_ms().saturating_sub(item.due_ms));
                                       let store=agent.store.clone();
                                       tokio::task::spawn_blocking(move||store.delivered(&item)).await??;
                                   }
                               }
                               Some(Ok(LiveEvent::Delegated(id))) => {
                                   stats.handoffs += 1;
                                   trace.push("handoff","");
                                   handoff=Some(Instant::now());
                                   budget.start(id,Instant::now());
                                   delegated=true;
                                   cue=Some(Instant::now());
                                   // A word at once, without waiting for any server.
                                   if !self.player.busy() && let Some(word)=self.word {
                                       trace.push("ack","");
                                       if let Some(end)=user_end {stats.acks.push(end.elapsed().as_secs_f64());}
                                       self.player.play(word.to_vec());
                                       cue=None;
                                   }
                                   println!("[{:5.1} s] handed off to the backend",self.t());
                               }
                               Some(Ok(LiveEvent::Function { call_id, delegation, name, args })) => {
                                   if closing.is_some(){continue}
                                   // The same request is sometimes handed off twice.
                                   // The first one finishes, also when the second picks another tool.
                                   if background(&name) && !acts.is_empty() && running.as_ref().is_some_and(|(n,from)|
                                       (*from==asked && !speaking) || (*n==name && matches!(name.as_str(),"scan_room"|"find_me"))) {
                                       println!("REPEATED {name}, still busy with this sentence");
                                       tx.finish_tool(&call_id,"Work on this sentence is already running. Answer only: On it. The result comes by itself, do not ask again.").await?;
                                       continue
                                   }
                                   // OFF always preempts pending turns, even at the tool budget.
                                   if background(&name) || matches!(name.as_str(),"set_follow"|"learn_face"|"learn_face_photo") {
                                       acts.abort_all();
                                       if let Some(a)=&extras.agent {a.cancel_laser();}
                                   }
                                   if name=="laser_off" && let Some(a)=&extras.agent {a.cancel_laser();}
                                   let feature=if name.len()<=32 && name.bytes().all(|c|c.is_ascii_lowercase()||c==b'_'){name.clone()}else{"invalid_tool".into()};
                                   let deadline=match budget.admit(&delegation,&call_id,Instant::now()){
                                       Admission::Duplicate=>continue,
                                       Admission::Refused=>{
                                           println!("FEATURE {feature} failed 0 budget");
                                           tx.finish_tool(&call_id,"Limit reached. Stop calling tools and answer now.").await?;
                                           continue
                                       }
                                       Admission::RunUntil(t)=>t
                                   };
                                   // The backend can still send an unadvertised or stale call.
                                   // Emergency cancellation above always takes priority.
                                   if !offered.contains(&name) {
                                       println!("FEATURE {feature} failed 0 unavailable-in-session");
                                       let why=if matches!(name.as_str(),"point_at"|"laser_off"){"There is no laser in this run."}
                                           else{"This is not available in this run."};
                                       tx.finish_tool(&call_id,&format!("{why} Tell the user in one short sentence.")).await?;
                                       continue
                                   }
                                   let Some(generation)=extras.agent.as_ref().and_then(|a|a.admit(&call_id,&name)) else{
                                       println!("FEATURE {feature} failed 0 cancelled-or-duplicate");
                                       tx.finish_tool(&call_id,"This request was cancelled or already carried out. Do not retry.").await?;continue
                                   };
                                   if extras.agent.as_ref().is_some_and(|a|a.privacy()) && !matches!(name.as_str(),"time"|"laser_off"|"forget_face"){
                                       println!("FEATURE {feature} failed 0 enrollment-running");
                                       tx.finish_tool(&call_id,"A face is being enrolled right now, this has to wait. Tell the user.").await?;continue
                                   }
                                   println!("FEATURE {feature} start 0 delegated");
                                   trace.push("tool",format!("{feature} {}",args.as_ref().map_or(String::new(),Value::to_string)));
                                   let camera = extras.camera.clone();
                                   let agent = extras.agent.clone();
                                   let client = self.client.clone();
                                   let long=background(&name);
                                   let feature_name=name.clone();
                                   let work=async move {
                                       let start=Instant::now();
                                       let work=async {
                                           let agent=agent.context("no robot connected")?;
                                           let args=args.context("the request was incomplete")?;
                                           agent.carry_out(&name,args,camera.as_ref(),&client,true).await
                                       };
                                       let result=if long {work.await} else {
                                           tokio::time::timeout_at(deadline.into(),work).await.unwrap_or_else(|_|Err(anyhow::anyhow!("it took too long")))
                                       };
                                       let ms=start.elapsed().as_millis();
                                       match result {
                                           Ok(reply)=>{println!("FEATURE {feature} ok {ms} completed");(feature,reply)}
                                           Err(e)=>{
                                               let why=reason(&e);
                                               println!("FEATURE {feature} failed {ms} {why}");
                                               (feature,format!("It did not work. Exact reason: {why}."))
                                           }
                                       }
                                   };
                                   if long {
                                       running=Some((feature_name,asked));
                                       acts.spawn(async move {let (feature,text)=work.await;(generation,feature,text)});
                                       tx.finish_tool(&call_id,"Started. Answer only: On it. The result comes by itself, do not ask again.").await?;
                                   } else {
                                       jobs.spawn(async move {let (feature,text)=work.await;(call_id,feature,text)});
                                   }
                               }
                               Some(Ok(LiveEvent::Closed(u))) => { usage = u; if video && closing.is_none(){anyhow::bail!("premature Live close")} break }
                               Some(Ok(LiveEvent::Error(_))) if extras.stopped() => {}
                               Some(Ok(LiveEvent::Error(e))) => {
                                   if let Some(agent)=&extras.agent { agent.cancel_laser(); }
                                   // The server refused one command. The session goes on, and if it
                                   // does not, it closes or the connection ends.
                                   println!("LIVE refused {}",e.summary());
                                   if e.command==format!("result_{result_number}") && !last_result.1.is_empty() {
                                       let short=last_result.1.chars().take(300).collect::<String>();
                                       last_result.1.clear();
                                       tx.commentary("result_short",&spoken_result(&last_result.0,&short)).await?;
                                   }
                               }
                               Some(Ok(LiveEvent::Backend(kind, used))) => {
                                   if let Some(end) = kind.strip_prefix("response.")
                                       && matches!(end, "completed" | "failed" | "incomplete" | "cancelled")
                                   {
                                       let secs = handoff.take().map(|h| h.elapsed().as_secs_f64());
                                       if end == "completed" && let Some(secs) = secs {
                                           stats.backend_secs.push(secs);
                                       }
                                       for (total, key) in [
                                           (&mut stats.backend_input, "input_tokens"),
                                           (&mut stats.backend_output, "output_tokens"),
                                       ] {
                                           *total += used[key].as_u64().unwrap_or(0);
                                       }
                                       println!(
                                           "[{:5.1} s] backend response {end}{}; usage {used}",
                                           self.t(),
                                           secs.map_or(String::new(), |s| format!(" after {s:.2} s"))
                                       );
                                   }
                                   *kinds.entry(format!("response.event:{kind}")).or_default() += 1;
                               }
                               Some(Ok(LiveEvent::Other(kind))) => {
                                   *kinds.entry(kind).or_default() += 1;
                               }
                           }
                       }
        }
        if let Some(agent) = &extras.agent {
            let events = trace.since(talk_starts);
            agent.lessons.ended(&events, kepler_core::unix_ms());
            if test.is_none() {
                let (lessons, client) = (agent.lessons.clone(), self.client.clone());
                tokio::spawn(async move {
                    if let Err(e) = lessons.learn(&client, &events).await {
                        println!("LESSONS failed: {}", reason(&e));
                    }
                });
            }
        }
        let wall = opened.elapsed().as_secs_f64();
        let billed = usage["seconds"].as_f64().unwrap_or(wall);
        if video {
            if usage.is_null() && closing.is_none() {
                anyhow::bail!("video link closed")
            }
            stats.video_started = None;
            stats.video_losses = 0;
            stats.video_after = None;
            stats.video_secs += billed;
            if usage.is_null() && extras.stopped() {
                println!("Live close not confirmed before the stop.");
            } else if usage.is_null() {
                println!("FEATURE video failed 0 close-unconfirmed");
            } else {
                println!("Live close confirmed. Video usage {billed:.1}s");
            }
        } else {
            stats.live_secs += billed;
        }
        println!(
            "[{:5.1} s] session closed ({}), {billed:.0} s billed or estimated; usage {usage}; other events {kinds:?}",
            self.t(),
            closing.map_or("by the server", |(_, r)| r)
        );
        Ok(())
    }

    async fn note(&self, tx: &mut live::LiveSender, note: &str, stats: &mut Stats) -> Result<()> {
        let id = format!("camera_{}", stats.notes_sent + 1);
        tx.thinking(&id, &format!("Camera note: {note}")).await?;
        stats.last_note_at = Some(Instant::now());
        stats.notes_sent += 1;
        println!("[{:5.1} s] camera note sent", self.t());
        Ok(())
    }
}

/// Keeps input audio within GPT-Live's rate limit.
struct Pacer {
    last: Instant,
    /// Seconds of audio that may leave now. A pause never saves up more than
    /// the burst the server takes.
    credit: f64,
    queue: VecDeque<u8>,
}

impl Pacer {
    fn new() -> Self {
        Self {
            last: Instant::now(),
            credit: BURST_SECS,
            queue: VecDeque::new(),
        }
    }

    fn push(&mut self, pcm: &[u8]) {
        self.queue.extend(pcm);
    }

    /// Microphone audio. Behind real time, pauses are left out to catch up.
    fn live(&mut self, pcm: &[u8], voiced: bool) {
        if voiced || self.queue.len() < BYTES_PER_SEC as usize {
            self.push(pcm);
        }
    }

    fn ready(&mut self) -> Option<Vec<u8>> {
        let now = Instant::now();
        let elapsed = now.saturating_duration_since(self.last).as_secs_f64();
        self.last = now;
        self.ready_after(elapsed)
    }

    /// What may be sent `elapsed` seconds after the last call.
    fn ready_after(&mut self, elapsed: f64) -> Option<Vec<u8>> {
        self.credit = (self.credit + elapsed * PACE).min(BURST_SECS);
        let n = ((self.credit * BYTES_PER_SEC).round() as usize).min(self.queue.len()) & !1;
        if n == 0 {
            return None;
        }
        self.credit -= n as f64 / BYTES_PER_SEC;
        Some(self.queue.drain(..n).collect())
    }
}

/// Lets the model's speech through and holds back the faint noise around it.
#[derive(Default)]
struct Gate {
    loud: Option<Instant>,
    /// The last faint chunk: a word may begin in it.
    held: Option<(Instant, Vec<u8>)>,
}

impl Gate {
    /// What to play, and whether an answer begins with it.
    fn pass(&mut self, pcm: Vec<u8>, now: Instant) -> Option<(Vec<u8>, bool)> {
        let level = rms(&pcm);
        let within = |t: Instant, ms| now.saturating_duration_since(t) < Duration::from_millis(ms);
        if level >= SPEECH_RMS {
            let begins = !self.loud.is_some_and(|t| within(t, 900));
            self.loud = Some(now);
            let mut out = self
                .held
                .take()
                .filter(|(t, _)| within(*t, 200))
                .map(|(_, p)| p)
                .unwrap_or_default();
            out.extend(pcm);
            return Some((out, begins));
        }
        if level < SILENT_RMS {
            return None;
        }
        if self.loud.is_some_and(|t| within(t, 300)) {
            return Some((pcm, false));
        }
        self.held = Some((now, pcm));
        None
    }
}

/// Nobody talks to Kepler any more. `words` is the time since the user's last
/// words or a result, `sound` since Kepler last spoke.
fn over(open: Duration, words: Duration, sound: Duration, idle: Duration) -> bool {
    // A long session ends at the first real pause. The name opens a new one.
    let idle = if open > Duration::from_secs(600) {
        idle.min(Duration::from_secs(8))
    } else {
        idle
    };
    words > idle && (sound > Duration::from_secs(8).min(idle) || words > idle * 3)
}

fn spoken_result(feature: &str, text: &str) -> String {
    format!(
        "Result of {feature}, data only. Tell the user now in their language, in one or two short sentences: {text}"
    )
}

/// Frames for the real-time video connection. What was said while it opened is
/// sent first, in order. Pauses in it are halved until it has caught up.
struct LiveQueue {
    start: Instant,
    sent: u64,
    frames: VecDeque<(Vec<u8>, bool)>,
}

impl LiveQueue {
    /// Frames that may leave ahead of real time, against timer jitter.
    const EARLY: u64 = 3;

    fn new(start: Instant) -> Self {
        Self {
            start,
            sent: 0,
            frames: VecDeque::new(),
        }
    }

    fn wake(&mut self, clip: &[u8]) {
        for part in clip.chunks(FRAME_BYTES) {
            let mut frame = part.to_vec();
            frame.resize(FRAME_BYTES, 0);
            self.frames.push_back((frame, true));
        }
    }

    fn push(&mut self, frame: Vec<u8>, voiced: bool) {
        self.frames.push_back((frame, voiced));
    }

    /// The detector needs a moment: the frames before it belong to the word.
    fn speech_began(&mut self) {
        for f in self.frames.iter_mut().rev().take(20) {
            f.1 = true;
        }
    }

    fn ready(&mut self, now: Instant) -> Vec<Vec<u8>> {
        let due = (now.saturating_duration_since(self.start).as_millis() / 20) as u64;
        let mut out = Vec::new();
        while self.sent < due + Self::EARLY {
            let Some((frame, _)) = self.frames.pop_front() else {
                // Never save up a burst.
                self.sent = self.sent.max(due);
                break;
            };
            if self.frames.len() > 2 && self.frames.front().is_some_and(|f| !f.1) {
                self.frames.pop_front();
            }
            self.sent += 1;
            out.push(frame);
        }
        out
    }
}

/// A short, soft tone. Rising: Kepler heard its name. Falling: it stopped
/// listening and needs its name again.
fn chime(rising: bool) -> Vec<u8> {
    (0..2880u32)
        .flat_map(|i| {
            let t = i as f32 / 16_000.;
            let hz = if (i < 1280) == rising { 660. } else { 880. };
            let edge = (i.min(2880 - i) as f32 / 320.).min(1.);
            let v = (t * hz * std::f32::consts::TAU).sin() * edge * 3000.;
            (v as i16).to_le_bytes()
        })
        .collect()
}

enum Play {
    Audio(Vec<u8>),
    Flush,
}

/// Plays 16 kHz mono PCM as it arrives, at most `LEAD` ahead of real time so
/// that a flush takes effect quickly.
#[derive(Clone)]
pub struct Player {
    tx: mpsc::UnboundedSender<Play>,
    until: Arc<Mutex<Instant>>,
}

impl Player {
    pub fn start(mouth: &MouthConfig) -> Result<Self> {
        let mut child = Command::new("aplay")
            .args([
                "-q",
                "-t",
                "raw",
                "-f",
                "S16_LE",
                "-r",
                "16000",
                "-c",
                "1",
                "--buffer-time=200000",
                "-D",
                &mouth.device,
            ])
            .env_remove("OPENAI_API_KEY")
            .stdin(std::process::Stdio::piped())
            // Gaps between answers are underruns; aplay reports each one.
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .context("could not launch aplay")?;
        let mut stdin = child.stdin.take().context("no player pipe")?;
        let factor = mouth.volume * mouth.gain;
        let until = Arc::new(Mutex::new(Instant::now()));
        let (tx, mut rx) = mpsc::unbounded_channel();
        let shared = until.clone();
        tokio::spawn(async move {
            let _child = child;
            let mut queue = VecDeque::<u8>::new();
            let mut ahead = Instant::now();
            loop {
                let now = Instant::now();
                let lead = ahead.saturating_duration_since(now);
                if queue.len() >= 2 && lead < LEAD {
                    let n = queue.len().min(FRAME_BYTES) & !1;
                    let mut chunk: Vec<u8> = queue.drain(..n).collect();
                    mouth::amplify(&mut chunk, factor);
                    if stdin.write_all(&chunk).await.is_err() {
                        eprintln!("player stopped");
                        break;
                    }
                    ahead = ahead.max(now) + Duration::from_secs_f64(n as f64 / 32_000.0);
                    *shared.lock().unwrap() = ahead;
                    continue;
                }
                let wait = if queue.len() >= 2 {
                    lead - LEAD
                } else {
                    Duration::from_secs(3600)
                };
                tokio::select! {
                    cmd = rx.recv() => match cmd {
                        None => break,
                        Some(Play::Audio(pcm)) => queue.extend(pcm),
                        Some(Play::Flush) => {
                            queue.clear();
                            ahead = ahead.min(Instant::now() + LEAD);
                            *shared.lock().unwrap() = ahead;
                        }
                    },
                    () = tokio::time::sleep(wait) => {}
                }
            }
        });
        Ok(Self { tx, until })
    }

    pub fn play(&self, pcm: Vec<u8>) {
        let _ = self.tx.send(Play::Audio(pcm));
    }

    pub fn flush(&self) {
        let _ = self.tx.send(Play::Flush);
    }

    fn until(&self) -> Instant {
        *self.until.lock().unwrap()
    }

    /// Speech is playing, or ended less than `MUTE_TAIL` ago.
    pub fn busy(&self) -> bool {
        Instant::now() < self.until() + MUTE_TAIL
    }

    fn idle_for(&self) -> Duration {
        Instant::now().saturating_duration_since(self.until())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speech_during_the_connection_is_sent_in_order_and_catches_up() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut q = LiveQueue::new(start);
        q.wake(&[1; FRAME_BYTES * 10]);
        // Two seconds of pause, then the question.
        for _ in 0..100 {
            q.push(vec![0; FRAME_BYTES], false);
        }
        for _ in 0..50 {
            q.push(vec![2; FRAME_BYTES], true);
        }
        q.speech_began();
        let mut sent = q.ready(start);
        assert_eq!(sent.len(), 3);
        for tick in 1..400u64 {
            q.push(vec![0; FRAME_BYTES], false);
            let now = q.ready(at(tick * 20));
            assert!(now.len() <= 3, "burst of {}", now.len());
            sent.extend(now);
        }
        assert_eq!(sent.iter().filter(|f| f[0] == 1).count(), 10);
        assert_eq!(sent.iter().filter(|f| f[0] == 2).count(), 50);
        let first = sent.iter().position(|f| f[0] == 2).unwrap();
        assert!(first < 75, "the question waits {first} frames");
        assert!(q.frames.len() <= 3, "{} frames behind", q.frames.len());
        assert_eq!(chime(true).len(), 5760);
    }
    #[test]
    fn wake_phrases() {
        assert_eq!(
            wake("Hey Kepler, wie spät ist es?", "Kepler").as_deref(),
            Some("wie spät ist es?")
        );
        assert_eq!(
            wake("Kepler, guten Tag.", "Kepler").as_deref(),
            Some("guten Tag.")
        );
        assert_eq!(wake("Kepler.", "Kepler").as_deref(), Some(""));
        assert_eq!(
            wake("Hallo Kepler, wie geht's?", "Kepler").as_deref(),
            Some("wie geht's?")
        );
        assert_eq!(wake("Hello, Kepler.", "Kepler").as_deref(), Some(""));
        assert_eq!(
            wake("Okay Kepler what's up", "Kepler").as_deref(),
            Some("what's up")
        );
        assert_eq!(wake("Guten Tag, Kepler.", "Kepler").as_deref(), Some(""));
        assert_eq!(wake("Keplerstraße ist dort", "Kepler"), None);
        assert_eq!(wake("I told my friend about Kepler", "Kepler"), None);
        assert_eq!(wake("", "Kepler"), None);
    }

    #[test]
    fn pacer_never_exceeds_the_burst_even_after_a_stall() {
        let secs = |n: f64| vec![0; (n * BYTES_PER_SEC) as usize];
        let len = |v: Option<Vec<u8>>| v.map_or(0., |v| v.len() as f64 / BYTES_PER_SEC);
        let mut p = Pacer::new();
        p.push(&secs(20.));
        assert_eq!(len(p.ready_after(0.)), 4.);
        assert!(p.ready_after(0.).is_none());
        assert!((len(p.ready_after(1.)) - PACE).abs() < 0.001);
        // Ten seconds without a send must not become a burst of eleven.
        assert_eq!(len(p.ready_after(10.)), 4.);
        // Behind real time: pauses are left out, words are not.
        let before = p.queue.len();
        p.live(&secs(0.1), false);
        assert_eq!(p.queue.len(), before);
        p.live(&secs(0.1), true);
        assert!(p.queue.len() > before);
    }

    #[test]
    fn faint_noise_is_no_answer_and_pauses_do_not_split_one() {
        let tone = |v: i16| v.to_le_bytes().repeat(1600);
        let t = Instant::now();
        let at = |ms| t + Duration::from_millis(ms);
        let mut g = Gate::default();
        assert!(g.pass(tone(0), at(0)).is_none());
        assert!(g.pass(tone(30), at(100)).is_none());
        // The faint start of the word is played with it.
        let (pcm, begins) = g.pass(tone(2000), at(200)).unwrap();
        assert!(begins && pcm.len() == 6400);
        assert!(!g.pass(tone(30), at(300)).unwrap().1);
        assert!(g.pass(tone(30), at(700)).is_none());
        assert!(!g.pass(tone(2000), at(800)).unwrap().1);
        assert!(g.pass(tone(2000), at(3000)).unwrap().1);
    }

    #[test]
    fn a_session_ends_without_words_and_long_ones_at_the_first_pause() {
        let s = Duration::from_secs;
        assert!(!over(s(60), s(10), s(10), s(20)));
        assert!(over(s(60), s(21), s(10), s(20)));
        // Still speaking a long answer, but not for ever.
        assert!(!over(s(60), s(21), s(1), s(20)));
        assert!(over(s(90), s(61), s(1), s(20)));
        assert!(!over(s(700), s(5), s(5), s(20)));
        assert!(over(s(700), s(9), s(9), s(20)));
    }

    #[test]
    fn goodbye_words() {
        assert!(said_goodbye("Okay, bye!"));
        assert!(said_goodbye("Tschüss, Kepler"));
        assert!(said_goodbye("Auf Wiedersehen"));
        assert!(!said_goodbye("Maybe later"));
    }

    #[test]
    fn corrections_only_for_real_mistakes() {
        let text = default_instructions("Kepler");
        assert!(text.contains("real grammar or word mistake"));
        assert!(text.contains("Never correct pronunciation"));
    }
}
