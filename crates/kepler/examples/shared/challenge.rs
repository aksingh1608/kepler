//! Test mode: runs a list of challenges through the real conversation and
//! writes one result file (JSON lines) per run.
//!
//! Each challenge is a new conversation. Its sentences are spoken by a
//! synthetic voice straight into the session, the same audio for every
//! backend, or by a person (`"speaker": "person"`). The view is the live
//! camera, or still pictures (`"view"`) without a robot.
use super::*;
use anyhow::ensure;
use kepler::trace::Event;
use kepler_core::{BoundingBox, Detection, Detections, Frame, Sight, SightSender, Speech, unix_ms};
use serde_json::json;
use std::path::{Path, PathBuf};

/// Longest wait for an answer, including what Kepler does for it.
const ANSWER: Duration = Duration::from_secs(45);

/// RGB, width, height and the person the detector would report.
type Picture = Arc<Mutex<Option<(Vec<u8>, u32, u32, Vec<Detection>)>>>;

/// Repeats one still picture like a camera would.
pub struct Stills {
    pub dir: PathBuf,
    now: Picture,
}

impl Stills {
    pub fn start(dir: PathBuf, tx: SightSender) -> Self {
        let now = Picture::default();
        let shared = now.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_millis(33));
            let mut frame = 0;
            loop {
                tick.tick().await;
                let Some((rgb, width, height, objects)) = shared.lock().unwrap().clone() else {
                    continue;
                };
                frame += 1;
                let at = unix_ms();
                tx.send_replace(Sight::Frame(Arc::new(Frame {
                    width,
                    height,
                    rgb,
                    detections: Detections {
                        frame,
                        captured_at_ms: at,
                        objects,
                    },
                    processed_at_ms: at,
                    fps: 30.,
                    centre_mm: None,
                    calibration_depth: None,
                    intrinsics: None,
                })));
            }
        });
        Self { dir, now }
    }

    fn show(&self, name: &str, people: &Value) -> Result<()> {
        ensure!(
            !name.contains("..") && !name.starts_with('/'),
            "invalid picture name"
        );
        let jpeg = std::fs::read(self.dir.join(name)).with_context(|| format!("view {name}"))?;
        let (rgb, w, h) = kepler_openai::look::decode(&jpeg)?;
        let person = people[name].as_array().map(|b| {
            let at = |i: usize| b.get(i).and_then(Value::as_f64).unwrap_or(0.) as f32;
            Detection {
                label: "person".into(),
                confidence: 0.9,
                bbox: BoundingBox {
                    x0: at(0),
                    y0: at(1),
                    x1: at(2),
                    y1: at(3),
                },
                distance_mm: Some(1500),
            }
        });
        *self.now.lock().unwrap() = Some((rgb, w, h, person.into_iter().collect()));
        Ok(())
    }
}

/// 16 kHz samples of a sentence, without the silence around it.
pub fn pcm16(wav: &[u8]) -> Result<Vec<u8>> {
    let data = wav
        .windows(4)
        .position(|w| w == b"data")
        .map_or(44, |i| i + 8);
    ensure!(wav.len() > data + 2, "empty speech");
    let rate = u32::from_le_bytes(wav[24..28].try_into()?);
    let samples: Vec<f32> = wav[data..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| f32::from(i16::from_le_bytes(*b)))
        .collect();
    let step = f64::from(rate) / 16_000.;
    let mut out: Vec<u8> = (0..((samples.len() - 1) as f64 / step) as usize)
        .flat_map(|i| {
            let x = i as f64 * step;
            let (j, t) = (x as usize, x.fract() as f32);
            ((samples[j] * (1. - t) + samples[j + 1] * t) as i16).to_le_bytes()
        })
        .collect();
    while out.len() > FRAME_BYTES && rms(&out[out.len() - FRAME_BYTES..]) < 150. {
        out.truncate(out.len() - FRAME_BYTES);
    }
    Ok(out)
}

/// A quiet room: exact zeros are not what a microphone delivers.
fn quiet(seed: &mut u32) -> [u8; FRAME_BYTES] {
    let mut frame = [0; FRAME_BYTES];
    for sample in frame.as_chunks_mut::<2>().0 {
        *seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        *sample = ((*seed >> 28) as i16 - 8).to_le_bytes();
    }
    frame
}

/// Results of the run so far, one JSON object per line.
struct Report {
    path: PathBuf,
}
impl Report {
    fn write(&self, value: &Value) -> Result<()> {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(&self.path)?;
        writeln!(file, "{value}")?;
        Ok(())
    }
}

fn text(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or_default().to_owned()
}

/// Every pointing request with the time since the end of the sentence before it.
pub fn pointing(events: &[Event]) -> Vec<Value> {
    let mut end = None;
    let mut out = Vec::new();
    for e in events {
        if e.kind == "user_end" {
            end = Some(e.at);
        }
        if e.kind == "laser" {
            let mut v: Value = serde_json::from_str(&e.text).unwrap_or_default();
            v["at_ms"] = json!(e.at);
            v["after_sentence_s"] = json!(end.map(|t| (e.at as f64 - t as f64) / 1000.));
            out.push(v);
        }
    }
    out
}

/// All pointing requests of an ordinary run, with backend and commit.
pub fn write_pointing(config: &Config, trace: &Trace, path: &Path) -> Result<()> {
    let requests = pointing(&trace.since(0));
    if requests.is_empty() {
        return Ok(());
    }
    let report = Report { path: path.into() };
    report.write(&head(config))?;
    for r in requests {
        report.write(&r)?;
    }
    Ok(())
}

fn head(config: &Config) -> Value {
    let gemini = config.live.backend == kepler_core::LiveBackend::Gemini;
    let model = if gemini {
        &config.live.gemini_model
    } else if config.live.video {
        kepler_openai::video::MODEL
    } else {
        &config.live.model
    };
    json!({"commit": kepler_core::build_id(), "backend": if gemini {"gemini"} else {"openai"},
        "model": model, "video": config.live.video, "started_ms": unix_ms()})
}

/// Times in seconds after the end of the sentence.
fn turn(said: &Value, end: u64, events: &[Event]) -> Value {
    let after = |at: u64| (at as f64 - end as f64) / 1000.;
    let first = |kind: &str| events.iter().find(|e| e.kind == kind).map(|e| after(e.at));
    let join = |kind: &str| {
        events
            .iter()
            .filter(|e| e.kind == kind)
            .map(|e| e.text.trim())
            .collect::<Vec<_>>()
            .join(" ")
    };
    let list = |kind: &str| {
        events
            .iter()
            .filter(|e| e.kind == kind)
            .map(|e| json!({"at_s": after(e.at), "text": e.text}))
            .collect::<Vec<_>>()
    };
    let looked = events.iter().any(|e| {
        e.kind == "tool"
            && !matches!(
                e.text.split(' ').next(),
                Some("time" | "recall" | "remember" | "manage" | "compare")
            )
    });
    json!({
        "said": said["text"], "kind": said["kind"], "expect": said["expect"], "view": said["view"],
        "heard": join("heard"), "answer": join("said"),
        "first_sound_s": first("sound"), "okay_s": first("ack"), "handoff_s": first("handoff"),
        "looked_again": looked, "tools": list("tool"), "results": list("result"),
        "laser": pointing(events).into_iter().map(|mut v| {
            v["after_sentence_s"] = json!(v["at_ms"].as_u64().map(after));
            v
        }).collect::<Vec<_>>(),
    })
}

/// Sends the sentences of one challenge and waits for each answer.
struct Voice {
    test: Arc<Test>,
    trace: Trace,
    player: Player,
    to: Option<mpsc::Sender<([u8; FRAME_BYTES], Instant)>>,
    seed: u32,
}

impl Voice {
    async fn pause(&mut self, time: Duration) {
        let end = Instant::now() + time;
        while Instant::now() < end {
            self.frame(None).await;
        }
    }
    async fn frame(&mut self, pcm: Option<&[u8]>) {
        let mut frame = quiet(&mut self.seed);
        if let Some(pcm) = pcm {
            frame[..pcm.len()].copy_from_slice(pcm);
        }
        if let Some(to) = &self.to {
            let _ = to.try_send((frame, Instant::now()));
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    /// The end of the sentence in Unix milliseconds. None: nobody spoke.
    async fn say(&mut self, pcm: &[u8], mark: usize) -> Option<u64> {
        if self.to.is_some() {
            // Real time, without drift from many short sleeps.
            let begin = Instant::now();
            for (i, part) in pcm.chunks(FRAME_BYTES).enumerate() {
                let mut frame = [0; FRAME_BYTES];
                frame[..part.len()].copy_from_slice(part);
                if let Some(to) = &self.to {
                    let _ = to.try_send((frame, Instant::now()));
                }
                let due = begin + Duration::from_millis(20 * (i as u64 + 1));
                tokio::time::sleep_until(due.into()).await;
            }
            return Some(unix_ms());
        }
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(30) {
            if let Some(e) = self.trace.first(mark, "user_end") {
                return Some(e.at);
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        None
    }

    /// Until Kepler has answered, finished what it does and is silent again.
    async fn answered(&mut self, mark: usize) {
        let start = Instant::now();
        while start.elapsed() < ANSWER && !self.test.done.load(Ordering::Acquire) {
            self.frame(None).await;
            let quiet = !self.player.busy() && self.player.idle_for() > Duration::from_millis(2200);
            if quiet
                && !self.test.busy.load(Ordering::Acquire)
                && self.trace.first(mark, "sound").is_some()
            {
                return;
            }
        }
    }
}

/// `part` (k, n): only every n-th challenge, from k.
#[allow(clippy::too_many_arguments)]
/// Runs the list. `stills`: pictures instead of the camera.
pub async fn run(
    config: &Config,
    instructions: &str,
    list: &Path,
    out: &Path,
    mut extras: Extras,
    stills: Option<Stills>,
    stats: &mut Stats,
    part: Option<(usize, usize)>,
) -> Result<()> {
    let list: Value = serde_json::from_slice(&std::fs::read(list)?).context("challenge list")?;
    let challenges = list["challenges"].as_array().context("no challenges")?;
    let person = list["speaker"] == "person";
    let client = Client::from_env(config.openai.clone())?;
    let mut speech = config.openai.clone();
    speech.voice = "echo".into();
    let reader = Client::from_env(speech)?;
    let word = ready_word(&client).await;
    let mut finder = SpeechFinder::new(&config.ears)?;
    let heard = Heard::default();
    let player = Player::start(&config.mouth)?;
    let trace = extras.trace.clone();
    let report = Report { path: out.into() };
    let mut results = Vec::new();
    let mut first = head(config);
    first["run"] = json!(out.file_stem().map(|s| s.to_string_lossy()));
    first["list"] = list["name"].clone();
    first["speaker"] = json!(if person { "person" } else { "synthetic" });
    first["view"] = json!(if stills.is_some() { "stills" } else { "camera" });
    report.write(&first)?;
    let mut live_mic = if person {
        Some(start_mic(config, extras.stop.clone(), heard.clone())?)
    } else {
        None
    };
    let mine = |i: usize| part.is_none_or(|(k, n)| i % n == k);
    for (_, c) in challenges.iter().enumerate().filter(|(i, _)| mine(*i)) {
        if extras.stopped() {
            break;
        }
        let id = text(c, "id");
        let turns = c["turns"].as_array().context("challenge without turns")?;
        if let Some(stills) = &stills {
            stills.show(&text(c, "view"), &list["people"])?;
        }
        let setup = text(c, "setup");
        if !setup.is_empty() && stills.is_none() {
            println!("CHALLENGE {id} setup: {setup}");
            player.play(pcm16(&reader.speech(&setup).await?)?);
            let wait = c["wait_s"].as_u64().unwrap_or(8).min(60);
            tokio::time::sleep(Duration::from_secs(wait)).await;
        }
        let mut clips = Vec::new();
        for t in turns {
            // A person is told what to say, unless they may choose the words.
            let words = text(t, "text");
            let words = if person {
                format!("Please say: {words}")
            } else {
                words
            };
            clips.push(pcm16(&reader.speech(&words).await?)?);
        }
        println!("CHALLENGE {id} start");
        let test = Arc::new(Test::default());
        extras.test = Some(test.clone());
        let (tx, mut fake) = mpsc::channel(1000);
        let mut voice = Voice {
            test: test.clone(),
            trace: trace.clone(),
            player: player.clone(),
            to: (!person).then_some(tx),
            seed: 1,
        };
        let sight = extras.sight.clone();
        let done = Mutex::new(Vec::new());
        let speak = async {
            while !test.open.load(Ordering::Acquire) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            voice.pause(Duration::from_millis(1500)).await;
            for (t, clip) in turns.iter().zip(&clips) {
                if let (Some(stills), Some(view)) = (&stills, t["view"].as_str()) {
                    stills.show(view, &list["people"])?;
                    voice.pause(Duration::from_millis(1500)).await;
                }
                if person {
                    player.play(clip.clone());
                    voice
                        .pause(Duration::from_secs_f64(
                            clip.len() as f64 / BYTES_PER_SEC + 0.6,
                        ))
                        .await;
                }
                let labels = sight.as_ref().map(|s| match &*s.borrow() {
                    Sight::Frame(f) => f
                        .detections
                        .objects
                        .iter()
                        .map(|o| o.label.clone())
                        .collect(),
                    _ => Vec::new(),
                });
                let mark = trace.mark();
                let end = voice.say(clip, mark).await;
                if end.is_some() {
                    voice.answered(mark).await;
                }
                let events = trace.since(mark);
                let mut result = turn(t, end.unwrap_or_else(unix_ms), &events);
                result["detected"] = json!(labels);
                println!(
                    "CHALLENGE {id} turn first sound {} s, looked again {}",
                    result["first_sound_s"], result["looked_again"]
                );
                done.lock().unwrap().push(result);
            }
            test.done.store(true, Ordering::Release);
            // Keep the microphone open until the session has closed.
            for _ in 0..800 {
                voice.frame(None).await;
            }
            Ok::<_, anyhow::Error>(())
        };
        let session = Session {
            word: word.as_deref(),
            heard: &heard,
            client: &client,
            config,
            instructions,
            player: &player,
            start: Instant::now(),
            deadline: Instant::now() + Duration::from_secs(600),
        };
        finder.reset();
        let mic = live_mic.as_mut().unwrap_or(&mut fake);
        while mic.try_recv().is_ok() {}
        let failure = {
            let talk = session.run(&[], Instant::now(), mic, &mut finder, &mut extras, stats);
            tokio::pin!(talk);
            // The session ends the challenge, also when the connection is lost.
            let result = tokio::select! {
                r = &mut talk => r,
                r = speak => { r?; talk.await }
            };
            result.err().map(|e| reason(&e))
        };
        test.done.store(true, Ordering::Release);
        let spoken = done.into_inner().unwrap();
        if let Some(start) = stats.video_started.take() {
            stats.video_secs += start.elapsed().as_secs_f64();
        }
        let mut record = json!({
            "id": id, "truth": c["truth"], "view": c["view"], "setup": c["setup"],
            "turns": spoken, "error": failure,
        });
        record["verdict"] = judge(&client, &record).await;
        report.write(&record)?;
        println!("CHALLENGE {id} verdict {}", record["verdict"]);
        results.push(record);
    }
    extras.test = None;
    let summary = summary(&results);
    report.write(&json!({"summary": summary}))?;
    println!("CHALLENGES {summary:#}");
    println!("Results in {}", out.display());
    Ok(())
}

/// Judge the answers of an earlier run again, so that results of different
/// versions are measured with the same judge and the same list.
#[allow(dead_code)]
pub async fn rejudge(config: &Config, list: &Path, results: &Path, out: &Path) -> Result<()> {
    let client = Client::from_env(config.openai.clone())?;
    let list: Value = serde_json::from_slice(&std::fs::read(list)?)?;
    let report = Report { path: out.into() };
    let mut judged = Vec::new();
    for line in std::fs::read_to_string(results)?.lines() {
        let mut r: Value = serde_json::from_str(line)?;
        let known = list["challenges"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|c| c["id"] == r["id"]);
        if let Some(c) = known {
            r["truth"] = c["truth"].clone();
            for (i, t) in r["turns"].as_array_mut().into_iter().flatten().enumerate() {
                t["expect"] = c["turns"][i]["expect"].clone();
            }
            r["verdict"] = judge(&client, &r).await;
            judged.push(r.clone());
        } else if r.get("summary").is_some() {
            continue;
        }
        report.write(&r)?;
    }
    let summary = summary(&judged);
    println!("{summary:#}");
    report.write(&json!({ "summary": summary }))
}

/// A strong model compares the answers with the truth. The raw answers stay
/// in the file, so every verdict can be checked by hand.
async fn judge(client: &Client, record: &Value) -> Value {
    match client.judge(record).await {
        Ok(v) => v,
        Err(e) => json!({"error": reason(&e)}),
    }
}

fn median(mut v: Vec<f64>) -> Value {
    if v.is_empty() {
        return Value::Null;
    }
    v.sort_by(f64::total_cmp);
    json!({"n": v.len(), "p50": v[(v.len() - 1) / 2], "max": v[v.len() - 1]})
}

fn summary(results: &[Value]) -> Value {
    let mut kinds = BTreeMap::<String, [usize; 3]>::new();
    let mut sounds = BTreeMap::<&str, Vec<f64>>::new();
    for r in results {
        let verdicts = r["verdict"]["turns"].as_array();
        for (i, t) in r["turns"].as_array().into_iter().flatten().enumerate() {
            let k = kinds.entry(text(t, "kind")).or_default();
            k[0] += 1;
            k[1] +=
                usize::from(verdicts.is_some_and(|v| v.get(i).is_some_and(|v| v["right"] == true)));
            k[2] += usize::from(t["looked_again"] == true);
            if let Some(s) = t["first_sound_s"].as_f64() {
                let direct =
                    t["handoff_s"].is_null() && t["tools"].as_array().is_none_or(Vec::is_empty);
                sounds
                    .entry(if direct { "direct" } else { "with_tool" })
                    .or_default()
                    .push(s);
            }
        }
    }
    let kinds: BTreeMap<_, _> = kinds
        .into_iter()
        .map(|(k, [n, right, looked])| (k, json!({"n": n, "right": right, "looked_again": looked})))
        .collect();
    let sounds: BTreeMap<_, _> = sounds.into_iter().map(|(k, v)| (k, median(v))).collect();
    json!({"by_kind": kinds, "first_sound_s": sounds})
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_turn_keeps_times_after_the_sentence_and_what_was_done() {
        let t = Trace::default();
        for (at, kind, text) in [
            (1900, "handoff", ""),
            (2200, "sound", ""),
            (2300, "said", "It is an orange."),
            (2400, "tool", "look {\"question\":\"is it\"}"),
        ] {
            t.push_at(at, kind, text);
        }
        let said = json!({"text":"That is no orange","kind":"false_correction"});
        let r = turn(&said, 1000, &t.since(0));
        assert_eq!(r["first_sound_s"], 1.2);
        assert_eq!(r["looked_again"], true);
        let all = summary(&[json!({"turns":[r],"verdict":{"turns":[{"right":true}]}})]);
        assert_eq!(all["by_kind"]["false_correction"]["right"], 1);
        assert_eq!(all["first_sound_s"]["with_tool"]["n"], 1);
    }
}
