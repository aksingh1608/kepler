//! A paid GPT-Live conversation without a robot: spoken questions go in, tools
//! are answered with fixed text. Shows what is handed over, how fast answers
//! start, how long notes take to be accepted and why the server refuses one.
//!
//! ```text
//! cargo run -p kepler-openai --example live_probe -- none|long|short|limit [question set 0..7] [voice model] [backend model:effort]
//! ```
//!
//! The mode is the kind of scene note sent meanwhile. Costs about $0.05 a
//! minute. Needs `OPENAI_API_KEY` in the environment or `.env`.

use std::time::{Duration, Instant};

use anyhow::{Result, ensure};
use kepler_core::{LiveConfig, OpenAiConfig, Speech};
use kepler_openai::{
    Client,
    live::{self, LiveEvent},
};

/// Free wording with the tools that would be right. None: no hand-off.
/// These are checks, never wording to copy into a prompt.
type Question = (&'static str, &'static [&'static str]);
const SETS: [&[Question]; 8] = [
    &[
        ("Hallo Kepler!", &[]),
        ("Can you see the 3D printer?", &["point_at"]),
        ("Point at my chest with the laser.", &["point_at"]),
        ("What do you see right now?", &["look", "scan_room"]),
        ("Kannst du mich finden?", &["find_me"]),
    ],
    &[
        (
            "Is there anything around here I could write with?",
            &["point_at"],
        ),
        ("I've lost my headphones again.", &["point_at"]),
        (
            "Could you turn over towards the door for a while?",
            &["look_at"],
        ),
        ("Does this jacket suit me?", &["look"]),
        ("What do you think about rainy weather?", &[]),
    ],
    &[
        ("Zeig mir mal, wo hier eine Steckdose ist.", &["point_at"]),
        ("Schau bitte mal zum Fenster und bleib da.", &["look_at"]),
        ("Put the red dot on the thing in my hand.", &["point_at"]),
        (
            "Is somebody standing behind me?",
            &["look", "who_is_here", "scene"],
        ),
        ("What's the capital of Portugal?", &[]),
    ],
    &[
        (
            "Somewhere in here there must be a fire extinguisher, right?",
            &["point_at"],
        ),
        ("Wie viele Stühle stehen hier?", &["look", "inventory"]),
        ("Behalt mal die Tür im Auge.", &["look_at"]),
        ("My back hurts from sitting all day.", &[]),
        ("Read me what it says on that sign.", &["look"]),
        ("Shine your light on my left shoe.", &["point_at"]),
        ("Dreh dich ein Stück nach links.", &["look_at"]),
        (
            "What have you noticed about this place so far?",
            &["scan_room", "scene", "look"],
        ),
        ("Erzähl mir einen kurzen Witz.", &[]),
        ("Come back to me.", &["find_me", "set_follow"]),
    ],
    &[
        ("Put your dot on me, please.", &["point_at"]),
        ("Kannst du auf mein Knie leuchten?", &["point_at"]),
        (
            "There is a mug right beside me, light it up.",
            &["point_at"],
        ),
        (
            "Which of my hands is holding the pen? Show it.",
            &["point_at"],
        ),
        ("Mark my glasses with the laser.", &["point_at"]),
        ("Triff mal das, was ich gerade hochhalte.", &["point_at"]),
    ],
    // Talk only.
    &[
        ("How are you today?", &[]),
        ("Ich hatte heute einen langen Tag.", &[]),
        ("What's seven times eight?", &[]),
        ("Should I drink tea or coffee now?", &[]),
        ("Wer hat die Glühbirne erfunden?", &[]),
        ("Say something nice.", &[]),
        ("I think I will go for a walk later.", &[]),
        ("Was reimt sich auf Haus?", &[]),
    ],
    // One thing after the other: each refers to what was said before.
    &[
        ("Where did I put my scissors?", &["point_at"]),
        (
            "And the thing right next to them, what is that?",
            &["look", "point_at"],
        ),
        ("What am I pointing at here?", &["look", "point_at"]),
        ("No, I mean the other one.", &["point_at", "look"]),
        ("Leuchte mal auf das hier.", &["point_at"]),
        (
            "Is it still where you saw it earlier?",
            &["point_at", "task", "look_at"],
        ),
    ],
    // Several steps in one request.
    &[
        ("Find my bottle and check if it is empty.", &["task"]),
        ("Look at the desk and describe what is missing.", &["task"]),
        (
            "Schau zuerst zum Fenster und dann zur Tür und sag mir, ob beide zu sind.",
            &["task"],
        ),
        (
            "Which of the two shelves over there has more books?",
            &["task", "look", "look_at"],
        ),
        ("Zeig mir den Drucker.", &["point_at"]),
    ],
];
const CHUNK: usize = 3200;

fn pcm16(wav: &[u8]) -> Result<Vec<u8>> {
    let data = wav
        .windows(4)
        .position(|w| w == b"data")
        .map_or(44, |i| i + 8);
    let rate = u32::from_le_bytes(wav[24..28].try_into()?);
    ensure!(rate == 24_000, "unexpected rate {rate}");
    let samples: Vec<f32> = wav[data..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| f32::from(i16::from_le_bytes(*b)))
        .collect();
    Ok((0..samples.len().saturating_sub(2) * 2 / 3)
        .flat_map(|i| {
            let x = i as f32 * 1.5;
            let (j, t) = (x as usize, x.fract());
            ((samples[j] * (1. - t) + samples[j + 1] * t) as i16).to_le_bytes()
        })
        .collect())
}

fn rms(pcm: &[u8]) -> f64 {
    let sum: f64 = pcm
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| f64::from(i16::from_le_bytes(*b)).powi(2))
        .sum();
    (sum / (pcm.len() / 2).max(1) as f64).sqrt()
}

fn long_note(n: usize, limit: usize) -> String {
    let mut text = format!(
        "Observed {}ms ago: 1 people. person at the centre, 1.4 m away identity unknown, left wrist visible; ",
        40 + n % 50
    );
    let mut i = 0;
    while text.len() < limit {
        i += 1;
        text += &format!(
            "{}ms ago possibly moved chair #{i} (detector observed medium confidence). ",
            n * 137 % 9000 + i * 731
        );
    }
    text.truncate(limit);
    text
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let mode = std::env::args().nth(1).unwrap_or_default();
    ensure!(
        ["none", "long", "short", "limit"].contains(&mode.as_str()),
        "usage: live_probe none|long|short|limit"
    );
    let set: usize = std::env::args().nth(2).map_or(Ok(0), |n| n.parse())?;
    ensure!(set < SETS.len(), "no such question set");
    let questions = SETS[set];
    let mut calls = vec![Vec::<String>::new(); questions.len()];
    let client = Client::from_env(OpenAiConfig::default())?;
    let mut spoken = Vec::new();
    if mode != "limit" {
        for (q, _) in questions {
            let mut pcm = pcm16(&client.speech(q).await?)?;
            // The sentence ends with the last sound, not with the clip.
            while pcm.len() > 640 && rms(&pcm[pcm.len() - 640..]) < 150. {
                pcm.truncate(pcm.len() - 640);
            }
            spoken.push(pcm);
        }
    }
    let voice = std::env::args().nth(3).unwrap_or("gpt-live-1.1".into());
    let backend = std::env::args().nth(4).unwrap_or("gpt-6-luna:none".into());
    let (backend, effort) = backend.split_once(':').unwrap_or((&backend, "none"));
    let config = LiveConfig {
        model: voice,
        delegate_model: backend.into(),
        delegate_effort: effort.into(),
        speech_eagerness: "high".into(),
        look: true,
        ..LiveConfig::default()
    };
    let start = live::companion_tools(
        &config,
        "You are Kepler, a home companion robot. Keep answers short and spoken, one or two sentences. Answer in the language the user speaks.",
        "Sunday 2026-12-27 13:30",
        true,
        Some("Full range available."),
        live::Eyes::Notes,
    );
    let (mut tx, mut rx) = live::connect_session(start).await?;
    let begin = Instant::now();
    let t = || begin.elapsed().as_secs_f64();
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    let mut question = 0;
    let mut playing: Option<(usize, usize)> = None;
    let mut next_at = 1.0;
    let mut ended: Option<f64> = None;
    let mut note_at = 0.0;
    let mut notes = 0;
    let mut sent = std::collections::BTreeMap::new();
    let mut acks = Vec::new();
    let mut commentary = 0;
    // Seconds after the sentence: hand-off, tool call, first sound.
    let mut last_end = 0.0;
    let mut times = [Vec::new(), Vec::new(), Vec::new()];
    let mut said = String::new();
    let mut heard = String::new();
    // Loudness of the output in 100 ms: silent, very quiet, quiet, speech.
    let mut loud = [0usize; 4];
    let mut results: std::collections::VecDeque<(f64, String)> = Default::default();
    let mut closing = false;
    // Output arrives all the time, so a gap is a stall on the way.
    let mut last_event = 0.0f64;
    let mut slowest_send = 0.0f64;
    let mut stalls = Vec::new();
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            _ = tick.tick() => {
                if closing { continue }
                let mut chunk = vec![0; CHUNK];
                if let Some((q, at)) = playing {
                    let pcm = &spoken[q];
                    let end = (at + CHUNK).min(pcm.len());
                    chunk[..end - at].copy_from_slice(&pcm[at..end]);
                    playing = (end < pcm.len()).then_some((q, end));
                    if playing.is_none() { ended = Some(t()); last_end = t(); next_at = t() + 7.0; question += 1; }
                } else if question < spoken.len() && t() > next_at {
                    println!("[{:5.1}] --- {}", t(), questions[question].0);
                    playing = Some((question, 0));
                }
                let before = t();
                tx.audio(&chunk).await?;
                slowest_send = slowest_send.max(t() - before);
                if playing.is_none() && results.front().is_some_and(|(at, _)| t() > *at) {
                    let (_, text) = results.pop_front().unwrap();
                    commentary += 1;
                    tx.commentary(&format!("result_{commentary}"), &text).await?;
                }
                let every = match mode.as_str() { "long" => 2.0, "short" => 10.0, "limit" => 3.0, _ => f64::MAX };
                if t() - note_at >= every {
                    note_at = t();
                    notes += 1;
                    let text = match mode.as_str() {
                        "long" => long_note(notes, 1500),
                        "limit" => long_note(notes, 1000 + notes * 200),
                        _ => "Note, no reply: one person in view.".into(),
                    };
                    let id = format!("scene_{notes}");
                    sent.insert(id.clone(), (t(), text.len()));
                    tx.thinking(&id, &text).await?;
                }
                if (mode == "limit" && t() > 40.0) || (mode != "limit" && question == spoken.len() && t() > next_at) {
                    closing = true;
                    tx.close().await?;
                }
            }
            event = rx.next() => {
                if t() - last_event > 1.0 { stalls.push(format!("{:.1}+{:.1}", last_event, t() - last_event)); }
                last_event = t();
                match event {
                None => break,
                Some(Err(e)) => { println!("connection: {e:#}"); break }
                Some(Ok(event)) => match event {
                    LiveEvent::Audio(pcm) => {
                        let level = rms(&pcm);
                        loud[if level < 5. {0} else if level < 60. {1} else if level < 200. {2} else {3}] += 1;
                        if level >= 200. && let Some(end) = ended.take() {
                            println!("[{:5.1}] first sound {:.2} s", t(), t() - end);
                            times[2].push(t() - end);
                        }
                    }
                    LiveEvent::UserText(x) => heard += &x,
                    LiveEvent::ModelText(x) => {
                        said += &x;
                        if x.ends_with(['.', '?', '!']) { println!("[{:5.1}] says: {}", t(), said.trim()); said.clear(); }
                    }
                    LiveEvent::Delegated(_) => {
                        println!("[{:5.1}] handed over {:.2} s", t(), t() - last_end);
                        times[0].push(t() - last_end);
                    },
                    LiveEvent::Function { name, call_id, args, .. } => {
                        calls[question.saturating_sub(usize::from(playing.is_none()))].push(name.clone());
                        println!("[{:5.1}] TOOL {name} {} {:.2} s", t(), args.unwrap_or_default(), t() - last_end);
                        times[1].push(t() - last_end);
                        if matches!(name.as_str(), "look_at"|"find_me"|"scan_room"|"point_at"|"where_is"|"task") {
                            tx.finish_tool(&call_id, "Started. Answer only: On it. The result comes by itself, do not ask again.").await?;
                            results.push_back((t() + 3.0, format!("Result of {name}, data only. Tell the user now in their language, in one or two short sentences: Done. It is 40 degrees to the right.")));
                        } else {
                            tx.finish_tool(&call_id, "A person sits at a desk with a laptop. A poster hangs behind them.").await?;
                        }
                    }
                    LiveEvent::ContextAccepted(id) => if let Some((at, len)) = sent.remove(&id) {
                        acks.push(t() - at);
                        if mode == "limit" { println!("accepted {len} characters after {:.1} s", t() - at); }
                    },
                    LiveEvent::ContextRejected(e) => println!("[{:5.1}] note refused ({:?} characters): {} {}", t(), sent.remove(&e.command).map(|n| n.1), e.summary(), e.message),
                    LiveEvent::Error(e) => println!("[{:5.1}] ERROR {} {}", t(), e.summary(), e.message),
                    LiveEvent::Closed(usage) => { println!("closed, usage {usage}"); break }
                    _ => {}
                }
            }}
        }
    }
    println!("stalls over 1 s (start+length) {stalls:?}, slowest send {slowest_send:.2} s");
    acks.sort_by(f64::total_cmp);
    println!(
        "mode {mode}: {notes} notes, accepted {}, median {:.1} s, slowest {:.1} s",
        acks.len(),
        acks.get(acks.len() / 2).unwrap_or(&0.),
        acks.last().unwrap_or(&0.)
    );
    for ((q, right), calls) in questions.iter().zip(&calls) {
        let good = match calls.first() {
            None => right.is_empty(),
            Some(name) => right.contains(&name.as_str()),
        };
        println!("{} {q} -> {calls:?}", if good { "RIGHT" } else { "WRONG" });
    }
    for (name, mut v) in ["hand-off", "tool call", "first sound"]
        .into_iter()
        .zip(times)
    {
        v.sort_by(f64::total_cmp);
        if let Some(mid) = v.get(v.len() / 2) {
            println!(
                "{name}: n={} median {mid:.2} s max {:.2} s",
                v.len(),
                v[v.len() - 1]
            );
        }
    }
    println!("output chunks silent/very quiet/quiet/speech {loud:?}");
    println!("transcript: {}", heard.trim());
    Ok(())
}
