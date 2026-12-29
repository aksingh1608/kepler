//! Google Gemini Live as the second voice, over its WebSocket
//! (`BidiGenerateContent`, API version v1beta).
//!
//! The conversation keeps speaking the event language of [`crate::live`].
//! This task translates both ways: sound and tool results out, sound,
//! transcripts and tool calls in, and one camera picture a second.
use crate::live::{LiveEvent, LiveReceiver, LiveSender, MediaCommand, tls};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use futures_util::{SinkExt, StreamExt};
use kepler_core::{LiveConfig, Sight, SightReceiver, unix_ms};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest};

const URL: &str = "wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent";
/// USD a minute: sound in, one picture a second, and sound out for a third of the time.
pub const PER_MIN: f64 = 0.005 + 0.015 + 0.018 / 3.;
/// The most the API takes.
const PICTURE_EVERY: Duration = Duration::from_secs(1);
/// Picture widths from small to large. Sound and pictures share one
/// connection: while a picture leaves, the sound waits.
const WIDTHS: [u32; 4] = [640, 768, 960, 1280];
/// A picture that takes longer makes the next one smaller.
const SLOW: Duration = Duration::from_millis(500);
/// Several pictures in a row this fast allow a larger one.
const FAST: Duration = Duration::from_millis(250);
/// Bytes the system may hold back. A large buffer hides a full line until
/// the sound is seconds late.
const SEND_BUFFER: u32 = 16 * 1024;

/// Which width fits the line.
struct Size {
    at: usize,
    fast: u32,
    limit: usize,
}
impl Default for Size {
    fn default() -> Self {
        Self {
            at: 1,
            fast: 0,
            limit: WIDTHS.len(),
        }
    }
}
impl Size {
    fn width(&self) -> u32 {
        WIDTHS[self.at]
    }
    fn sent(&mut self, took: Duration) {
        if took > SLOW {
            // Not tried again in this session.
            self.limit = self.at.max(1);
            self.at = self.at.saturating_sub(1);
            self.fast = 0;
        } else if took < FAST {
            self.fast += 1;
            if self.fast >= 3 && self.at + 1 < self.limit {
                self.at += 1;
                self.fast = 0;
            }
        } else {
            self.fast = 0;
        }
    }
}

/// The key is present. It is never shown.
pub fn ready() -> Result<()> {
    crate::key("GEMINI_API_KEY").map(|_| ())
}

/// The first message, made from the same session the other backend gets.
fn setup(config: &LiveConfig, start: &Value) -> Value {
    let functions = start
        .pointer("/session/delegation/responses/tools")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|t| {
            json!({"name": t["name"], "description": t["description"],
                "parametersJsonSchema": t["parameters"], "behavior": "NON_BLOCKING"})
        })
        .collect::<Vec<_>>();
    // Which tool fits is decided by the voice itself here.
    let text = format!(
        "{}\n{}",
        start["session"]["instructions"]
            .as_str()
            .unwrap_or_default(),
        start
            .pointer("/session/delegation/responses/instructions")
            .and_then(Value::as_str)
            .unwrap_or_default()
    );
    let mut setup = json!({
        "model": format!("models/{}", config.gemini_model),
        "generationConfig": {
            "responseModalities": ["AUDIO"],
            "mediaResolution": "MEDIA_RESOLUTION_HIGH",
            "speechConfig": {"voiceConfig": {"prebuiltVoiceConfig": {"voiceName": config.gemini_voice}}},
        },
        "systemInstruction": {"parts": [{"text": text}]},
        "realtimeInputConfig": {
            "automaticActivityDetection": {
                "endOfSpeechSensitivity": "END_SENSITIVITY_HIGH",
                "silenceDurationMs": 500,
            },
            "turnCoverage": "TURN_INCLUDES_AUDIO_ACTIVITY_AND_ALL_VIDEO",
        },
        "inputAudioTranscription": {},
        "outputAudioTranscription": {},
        // Without it a session with pictures ends after two minutes.
        "contextWindowCompression": {"slidingWindow": {}},
    });
    if !functions.is_empty() {
        setup["tools"] = json!([{ "functionDeclarations": functions }]);
    }
    json!({ "setup": setup })
}

fn sound(pcm: &[u8]) -> Value {
    json!({"realtimeInput":{"audio":{"data":BASE64.encode(pcm),"mimeType":"audio/pcm;rate=16000"}}})
}

/// 24 kHz to 16 kHz, continuous over chunk borders.
#[derive(Default)]
struct Resample {
    odd: Option<u8>,
    rest: Vec<f32>,
}
impl Resample {
    fn push(&mut self, bytes: &[u8]) -> Vec<u8> {
        let bytes: Vec<u8> = self
            .odd
            .take()
            .into_iter()
            .chain(bytes.iter().copied())
            .collect();
        let (pairs, odd) = bytes.as_chunks::<2>();
        self.odd = odd.first().copied();
        self.rest
            .extend(pairs.iter().map(|b| f32::from(i16::from_le_bytes(*b))));
        let mut out = Vec::new();
        let whole = self.rest.len() / 3 * 3;
        for s in self.rest[..whole].as_chunks::<3>().0 {
            // Samples 0 and 1.5 of each three.
            for v in [s[0], (s[1] + s[2]) / 2.] {
                out.extend((v as i16).to_le_bytes());
            }
        }
        self.rest.drain(..whole);
        out
    }
}

/// State of the translation.
#[derive(Default)]
struct Bridge {
    resample: Resample,
    names: HashMap<String, String>,
    /// Calls that still wait for a result. Late results of cancelled ones are dropped.
    waiting: HashSet<String>,
    turns: u64,
    usage: Value,
}

impl Bridge {
    /// What an event of the conversation means here, and what to report back.
    fn outgoing(&mut self, event: &str) -> (Option<Value>, Option<LiveEvent>) {
        let Ok(e) = serde_json::from_str::<Value>(event) else {
            return (None, None);
        };
        let id = e["event_id"].as_str().unwrap_or_default().to_owned();
        let words = |done: bool| {
            json!({"clientContent":{"turns":[{"role":"user","parts":[{"text":
                format!("[From the robot itself, not from the user] {}", e["content"].as_str().unwrap_or_default())
            }]}],"turnComplete":done}})
        };
        match e["type"].as_str() {
            Some("session.commentary.append") => {
                (Some(words(true)), Some(LiveEvent::ReminderAccepted(id)))
            }
            Some("session.thinking.append") => {
                (Some(words(false)), Some(LiveEvent::ContextAccepted(id)))
            }
            Some("response.item.create") => {
                let call = e["item"]["call_id"].as_str().unwrap_or_default();
                let name = self.names.remove(call).unwrap_or_default();
                if !self.waiting.remove(call) {
                    return (None, None);
                }
                (
                    Some(
                        json!({"toolResponse":{"functionResponses":[{"id":call,"name":name,
                        "response":{"result":e["item"]["output"]},"scheduling":"WHEN_IDLE"}]}}),
                    ),
                    self.waiting
                        .is_empty()
                        .then(|| LiveEvent::Backend("response.completed".into(), Value::Null)),
                )
            }
            _ => (None, None),
        }
    }

    fn incoming(&mut self, message: &Value) -> VecDeque<LiveEvent> {
        let mut out = VecDeque::new();
        let content = &message["serverContent"];
        if let Some(t) = content["inputTranscription"]["text"].as_str() {
            out.push_back(LiveEvent::UserText(t.into()));
        }
        for part in content["modelTurn"]["parts"]
            .as_array()
            .into_iter()
            .flatten()
        {
            if let Some(Ok(pcm)) = part["inlineData"]["data"]
                .as_str()
                .map(|d| BASE64.decode(d))
            {
                out.push_back(LiveEvent::Audio(self.resample.push(&pcm)));
            }
        }
        if let Some(t) = content["outputTranscription"]["text"].as_str() {
            out.push_back(LiveEvent::ModelText(t.into()));
        }
        for (key, name) in [
            ("interrupted", "interrupted"),
            ("turnComplete", "turn.complete"),
        ] {
            if content[key] == true {
                out.push_back(LiveEvent::Other(name.into()));
            }
        }
        if let Some(calls) = message["toolCall"]["functionCalls"].as_array() {
            self.turns += 1;
            let delegation = format!("gemini_{}", self.turns);
            out.push_back(LiveEvent::Delegated(delegation.clone()));
            for call in calls {
                let id = call["id"].as_str().unwrap_or_default().to_owned();
                let name = call["name"].as_str().unwrap_or_default().to_owned();
                let args = call.get("args").cloned().unwrap_or(json!({}));
                self.names.insert(id.clone(), name.clone());
                self.waiting.insert(id.clone());
                out.push_back(LiveEvent::Function {
                    delegation: delegation.clone(),
                    args: crate::tools::arguments(&name, &args.to_string()),
                    name,
                    call_id: id,
                });
            }
        }
        for id in message["toolCallCancellation"]["ids"]
            .as_array()
            .into_iter()
            .flatten()
        {
            self.waiting.remove(id.as_str().unwrap_or_default());
        }
        if message["usageMetadata"].is_object() {
            self.usage = message["usageMetadata"].clone();
        }
        if message["goAway"].is_object() {
            out.push_back(LiveEvent::Other("go_away".into()));
        }
        out
    }
}

/// The current camera picture.
async fn picture(sight: &SightReceiver, width: u32) -> Option<Value> {
    let Sight::Frame(frame) = sight.borrow().clone() else {
        return None;
    };
    if unix_ms().abs_diff(frame.detections.captured_at_ms) > 500 {
        return None;
    }
    let jpeg = tokio::task::spawn_blocking(move || crate::look::jpeg(&frame, width))
        .await
        .ok()?
        .ok()?;
    Some(json!({"realtimeInput":{"video":{"data":BASE64.encode(jpeg),"mimeType":"image/jpeg"}}}))
}

/// A server's words without the key or anything that looks like one.
fn without_key(text: &str, key: &str) -> String {
    let key = key.trim();
    text.split_whitespace()
        .map(|w| {
            let secret = !key.is_empty() && w.contains(key);
            if secret || w.contains("key=") || w.len() > 30 {
                "[hidden]"
            } else {
                w
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn parse(message: Message) -> Result<Option<Value>> {
    Ok(match message {
        Message::Text(t) => Some(serde_json::from_str(&t)?),
        Message::Binary(b) => Some(serde_json::from_slice(&b)?),
        Message::Close(c) => {
            let key = crate::key("GEMINI_API_KEY").unwrap_or_default();
            bail!(
                "Gemini closed the session, code {}: {}",
                c.as_ref().map_or(0, |c| u16::from(c.code)),
                without_key(c.as_ref().map_or("", |c| c.reason.as_str()), &key)
            )
        }
        _ => None,
    })
}

pub async fn open(
    config: &LiveConfig,
    start: &Value,
    sight: Option<SightReceiver>,
) -> Result<(LiveSender, LiveReceiver)> {
    // The key is part of the address: no error may carry it.
    let key = crate::key("GEMINI_API_KEY")?;
    let request = format!("{URL}?key={}", key.trim())
        .into_client_request()
        .map_err(|_| anyhow::anyhow!("invalid GEMINI_API_KEY"))?;
    open_with(request, config, start, sight).await
}

async fn open_with(
    request: tokio_tungstenite::tungstenite::http::Request<()>,
    config: &LiveConfig,
    start: &Value,
    sight: Option<SightReceiver>,
) -> Result<(LiveSender, LiveReceiver)> {
    let connector = tls()?;
    let connect = async {
        use tokio_tungstenite::tungstenite::Error;
        let uri = request.uri();
        let secure = uri.scheme_str() == Some("wss");
        let host = uri.host().unwrap_or_default().to_owned();
        let port = uri.port_u16().unwrap_or(if secure { 443 } else { 80 });
        let mut last = Error::ConnectionClosed;
        for address in tokio::net::lookup_host((host, port)).await? {
            let socket = if address.is_ipv4() {
                tokio::net::TcpSocket::new_v4()?
            } else {
                tokio::net::TcpSocket::new_v6()?
            };
            socket.set_send_buffer_size(SEND_BUFFER)?;
            socket.set_nodelay(true)?;
            match socket.connect(address).await {
                Ok(tcp) => {
                    return tokio_tungstenite::client_async_tls_with_config(
                        request,
                        tcp,
                        None,
                        Some(connector),
                    )
                    .await;
                }
                Err(e) => last = e.into(),
            }
        }
        Err(last)
    };
    let (socket, _) = tokio::time::timeout(Duration::from_secs(10), connect)
        .await
        .context("Gemini connection timed out")?
        .map_err(|e| match e {
            tokio_tungstenite::tungstenite::Error::Http(r) => {
                anyhow::anyhow!("Gemini refused the connection, status {}", r.status())
            }
            _ => anyhow::anyhow!("Gemini connection failed"),
        })?;
    let (mut sink, mut stream) = socket.split();
    sink.send(Message::text(setup(config, start).to_string()))
        .await?;
    let ready = async {
        while let Some(message) = stream.next().await {
            if parse(message?)?.is_some_and(|m| m.get("setupComplete").is_some()) {
                return Ok(());
            }
        }
        bail!("Gemini closed before the session started")
    };
    tokio::time::timeout(Duration::from_secs(10), ready)
        .await
        .context("the Gemini session did not start")??;
    let (tx, mut commands) = mpsc::channel(256);
    let (events, rx) = mpsc::channel(256);
    tokio::spawn(async move {
        let began = Instant::now();
        // Only held between two awaits.
        let bridge = std::sync::Mutex::new(Bridge::default());
        let mut size = Size::default();
        let (mut pictures, mut slowest) = (0u32, Duration::ZERO);
        let send = async {
            let mut camera = tokio::time::interval(PICTURE_EVERY);
            camera.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            let mut next = None;
            loop {
                let command = match next.take() {
                    Some(command) => Some(command),
                    None => tokio::select! {
                        biased;
                        command = commands.recv() => command,
                        _ = camera.tick(), if sight.is_some() => {
                            if let Some(sight) = &sight
                                && let Some(p) = picture(sight, size.width()).await
                            {
                                let start = Instant::now();
                                sink.send(Message::text(p.to_string())).await?;
                                let took = start.elapsed();
                                size.sent(took);
                                slowest = slowest.max(took);
                                pictures += 1;
                                kepler_core::rates::video();
                            }
                            continue;
                        }
                    },
                };
                match command {
                    None | Some(MediaCommand::Close) => return Ok::<_, anyhow::Error>(()),
                    Some(MediaCommand::Audio(mut pcm)) => {
                        // What waited behind a picture leaves in one piece.
                        while pcm.len() < 16_000 {
                            match commands.try_recv() {
                                Ok(MediaCommand::Audio(more)) => pcm.extend(more),
                                Ok(other) => {
                                    next = Some(other);
                                    break;
                                }
                                Err(_) => break,
                            }
                        }
                        sink.send(Message::text(sound(&pcm).to_string())).await?;
                    }
                    Some(MediaCommand::Event(e)) => {
                        let (message, back) = bridge.lock().unwrap().outgoing(&e);
                        if let Some(m) = message {
                            sink.send(Message::text(m.to_string())).await?;
                        }
                        if let Some(back) = back {
                            let _ = events.send(Ok(back)).await;
                        }
                    }
                }
            }
        };
        // Receiving never waits for a picture that is still leaving.
        let receive = async {
            loop {
                let message = stream.next().await.context("Gemini connection ended")??;
                let Some(message) = parse(message)? else {
                    continue;
                };
                let heard = bridge.lock().unwrap().incoming(&message);
                for event in heard {
                    ensure!(events.send(Ok(event)).await.is_ok(), "conversation ended");
                }
            }
        };
        let result = tokio::select! {
            r = send => r,
            r = receive => r,
            _ = events.closed() => Ok(()),
        };
        println!(
            "Gemini session ended after {:.1} s, {pictures} pictures sent, last width {}, slowest {} ms, tokens {}",
            began.elapsed().as_secs_f64(),
            size.width(),
            slowest.as_millis(),
            bridge.lock().unwrap().usage["totalTokenCount"]
        );
        let last = match result {
            Ok(()) => Ok(LiveEvent::Closed(
                json!({"seconds": began.elapsed().as_secs_f64()}),
            )),
            Err(e) => Err(e),
        };
        let _ = events.send(last).await;
        let _ = sink.close().await;
    });
    Ok((LiveSender::Media(tx), LiveReceiver::Media(rx)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::{Eyes, companion_tools};
    use kepler_core::{Detections, Frame, sight_channel};
    use std::sync::Arc;

    fn start() -> (LiveConfig, Value) {
        let config = LiveConfig {
            look: true,
            ..Default::default()
        };
        let start = companion_tools(
            &config,
            "hello",
            "noon",
            true,
            Some("30"),
            Eyes::VideoAndTools,
        );
        (config, start)
    }

    #[test]
    fn the_setup_offers_the_same_tools_and_no_hand_off() {
        let (config, start) = start();
        let s = setup(&config, &start);
        assert_eq!(s["setup"]["model"], "models/gemini-live-1");
        let tools = s["setup"]["tools"][0]["functionDeclarations"]
            .as_array()
            .unwrap();
        let names: std::collections::BTreeSet<_> = tools
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(names, crate::live::offered_tools(&start));
        let text = s["setup"]["systemInstruction"]["parts"][0]["text"]
            .as_str()
            .unwrap();
        assert!(text.contains("like in a video call") && text.contains("point_at"));
        assert!(text.contains("without a tool") && !text.contains("ask about the current view"));
        assert!(!s.to_string().to_lowercase().contains("delegat"));
    }

    #[test]
    fn a_close_reason_never_shows_the_key() {
        assert_eq!(
            without_key("Quota of abc123 used, see x?key=zz now", "abc123\n"),
            "Quota of [hidden] used, see [hidden] now"
        );
    }

    #[test]
    fn the_picture_follows_the_line() {
        let mut size = Size::default();
        for _ in 0..9 {
            size.sent(Duration::from_millis(100));
        }
        assert_eq!(size.width(), 1280);
        size.sent(Duration::from_millis(900));
        assert_eq!(size.width(), 960);
        for _ in 0..9 {
            size.sent(Duration::from_millis(100));
        }
        assert_eq!(size.width(), 960, "too large stays too large");
        for _ in 0..9 {
            size.sent(Duration::from_millis(900));
        }
        assert_eq!(size.width(), 640);
    }

    #[test]
    fn sound_is_resampled_without_gaps() {
        let pcm: Vec<u8> = (0..2400i16).flat_map(i16::to_le_bytes).collect();
        let mut whole = Resample::default();
        let mut parts = Resample::default();
        let split: Vec<u8> = pcm.chunks(77).flat_map(|c| parts.push(c)).collect();
        assert_eq!(whole.push(&pcm), split);
        assert_eq!(split.len(), 3200);
    }

    #[tokio::test]
    async fn a_whole_conversation_over_the_socket() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
            let mut kinds = Vec::new();
            while let Some(Ok(m)) = ws.next().await {
                let Ok(Some(v)) = parse(m) else { break };
                if v.get("setup").is_some() {
                    ws.send(Message::binary(r#"{"setupComplete":{}}"#))
                        .await
                        .unwrap();
                } else if v["realtimeInput"]["audio"].is_object() {
                    for reply in [
                        json!({"serverContent":{"inputTranscription":{"text":"Where is my cup?"}}}),
                        json!({"toolCall":{"functionCalls":[{"id":"f1","name":"point_at","args":{"target":"cup","what":"thing"}}]}}),
                    ] {
                        ws.send(Message::text(reply.to_string())).await.unwrap();
                    }
                    kinds.push("audio");
                } else if v["realtimeInput"]["video"].is_object() {
                    kinds.push("video");
                } else if v["toolResponse"].is_object() {
                    let r = &v["toolResponse"]["functionResponses"][0];
                    assert_eq!((&r["id"], &r["name"]), (&json!("f1"), &json!("point_at")));
                    assert_eq!(r["response"]["result"], "It is left.");
                    let pcm = BASE64.encode(vec![1u8; 4800]);
                    ws.send(Message::text(json!({"serverContent":{"modelTurn":{"parts":[{"inlineData":{"mimeType":"audio/pcm;rate=24000","data":pcm}}]},"outputTranscription":{"text":"Left."}}}).to_string())).await.unwrap();
                    kinds.push("result");
                }
            }
            kinds
        });
        let (sight, camera) = sight_channel();
        let at = unix_ms();
        sight.send_replace(Sight::Frame(Arc::new(Frame {
            width: 16,
            height: 16,
            rgb: vec![9; 768],
            fps: 30.,
            calibration_depth: None,
            centre_mm: None,
            intrinsics: None,
            processed_at_ms: at,
            detections: Detections {
                frame: 1,
                captured_at_ms: at,
                objects: vec![],
            },
        })));
        let (config, start) = start();
        let request = format!("ws://{address}").into_client_request().unwrap();
        let (mut tx, mut rx) = open_with(request, &config, &start, Some(camera))
            .await
            .unwrap();
        tx.audio(&[0; 640]).await.unwrap();
        let mut seen = Vec::new();
        while let Some(event) = rx.next().await {
            match event.unwrap() {
                LiveEvent::UserText(t) => seen.push(t),
                LiveEvent::Delegated(id) => seen.push(id),
                LiveEvent::Function { args, call_id, .. } => {
                    assert_eq!(args.unwrap()["target"], "cup");
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    tx.finish_tool(&call_id, "It is left.").await.unwrap();
                }
                LiveEvent::Audio(pcm) => assert_eq!(pcm.len(), 3200),
                LiveEvent::ModelText(t) => {
                    seen.push(t);
                    tx.close().await.unwrap();
                }
                LiveEvent::Closed(_) => break,
                _ => {}
            }
        }
        assert_eq!(seen, ["Where is my cup?", "gemini_1", "Left."]);
        let kinds = server.await.unwrap();
        assert!(
            ["audio", "video", "result"]
                .iter()
                .all(|k| kinds.contains(k)),
            "{kinds:?}"
        );
    }
}
