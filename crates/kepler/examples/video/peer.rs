//! One connection owns both media tracks and the Live event channel.
use anyhow::{Context, Result, bail, ensure};
use kepler_openai::video::VideoSession;
use serde_json::Value;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{sync::mpsc, time::timeout};
use webrtc::{
    api::{
        APIBuilder,
        interceptor_registry::register_default_interceptors,
        media_engine::{MIME_TYPE_H264, MIME_TYPE_OPUS, MediaEngine},
    },
    data_channel::RTCDataChannel,
    interceptor::registry::Registry,
    media::Sample,
    peer_connection::{
        RTCPeerConnection, peer_connection_state::RTCPeerConnectionState,
        sdp::session_description::RTCSessionDescription,
    },
    rtp_transceiver::{
        RTCRtpTransceiverInit,
        rtp_codec::{RTCRtpCodecCapability, RTCRtpCodecParameters, RTPCodecType},
        rtp_transceiver_direction::RTCRtpTransceiverDirection,
    },
    stats::StatsReportType,
    track::track_local::track_local_static_sample::TrackLocalStaticSample,
    util::Marshal,
};

#[cfg(feature = "companion-video")]
#[path = "bridge.rs"]
// The video_test proof has its own fixed size and does not use the bridge.
#[allow(dead_code)]
pub mod bridge;

type Track = Arc<TrackLocalStaticSample>;
#[derive(PartialEq)]
enum Event {
    Started,
    Closed,
    Error,
    Disconnected,
}
pub struct Peer {
    pc: RTCPeerConnection,
    channel: Arc<RTCDataChannel>,
    events: mpsc::Receiver<Event>,
    audio: Track,
    video: Track,
    incoming: mpsc::Receiver<Vec<u8>>,
    closed: bool,
    epoch: Instant,
}

impl Peer {
    pub async fn new() -> Result<Self> {
        let mut engine = MediaEngine::default();
        let opus = RTCRtpCodecCapability {
            mime_type: MIME_TYPE_OPUS.into(),
            clock_rate: 48000,
            channels: 2,
            sdp_fmtp_line: "minptime=10;useinbandfec=1".into(),
            ..Default::default()
        };
        let h264 = RTCRtpCodecCapability {
            mime_type: MIME_TYPE_H264.into(),
            clock_rate: 90000,
            sdp_fmtp_line: "level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=42e01f"
                .into(),
            ..Default::default()
        };
        for (capability, payload_type, kind) in [
            (
                opus.clone(),
                super::codec::OPUS_PAYLOAD,
                RTPCodecType::Audio,
            ),
            (h264.clone(), 125, RTPCodecType::Video),
        ] {
            engine.register_codec(
                RTCRtpCodecParameters {
                    capability,
                    payload_type,
                    ..Default::default()
                },
                kind,
            )?;
        }
        let registry = register_default_interceptors(Registry::new(), &mut engine)?;
        let api = APIBuilder::new()
            .with_media_engine(engine)
            .with_interceptor_registry(registry)
            .build();
        let pc = api.new_peer_connection(Default::default()).await?;
        let epoch = Instant::now();
        let (control_tx, events) = mpsc::channel(8);
        let failed = control_tx.clone();
        pc.on_peer_connection_state_change(Box::new(move |state| {
            trace(epoch, format_args!("peer={state}"));
            if state == RTCPeerConnectionState::Failed {
                let _ = failed.try_send(Event::Disconnected);
            }
            Box::pin(async {})
        }));
        pc.on_ice_connection_state_change(Box::new(move |state| {
            trace(epoch, format_args!("ICE={state}"));
            Box::pin(async {})
        }));
        let audio = Arc::new(TrackLocalStaticSample::new(
            opus,
            "mic".into(),
            "kepler".into(),
        ));
        let video = Arc::new(TrackLocalStaticSample::new(
            h264,
            "camera".into(),
            "kepler".into(),
        ));
        for (track, direction) in [
            (audio.clone(), RTCRtpTransceiverDirection::Sendrecv),
            (video.clone(), RTCRtpTransceiverDirection::Sendonly),
        ] {
            let tx = pc
                .add_transceiver_from_track(
                    track,
                    Some(RTCRtpTransceiverInit {
                        direction,
                        send_encodings: vec![],
                    }),
                )
                .await?;
            let sender = tx.sender().await;
            tokio::spawn(async move { while sender.read_rtcp().await.is_ok() {} });
        }
        let (output, incoming) = mpsc::channel(24);
        pc.on_track(Box::new(move |track, _, _| {
            let output = output.clone();
            Box::pin(async move {
                if track.kind() != RTPCodecType::Audio {
                    return;
                }
                while let Ok((packet, _)) = track.read_rtp().await {
                    if let Ok(data) = packet.marshal()
                        && output.send(data.to_vec()).await.is_err()
                    {
                        break;
                    }
                }
            })
        }));
        let channel = pc.create_data_channel("oai-events", None).await?;
        trace(epoch, format_args!("channel={}", channel.ready_state()));
        channel.on_open(Box::new(move || {
            trace(epoch, "channel=open");
            Box::pin(async {})
        }));
        channel.on_error(Box::new(move |_| {
            trace(epoch, "channel error");
            Box::pin(async {})
        }));
        let closed = control_tx.clone();
        channel.on_close(Box::new(move || {
            trace(epoch, "channel=closed");
            let _ = closed.try_send(Event::Disconnected);
            Box::pin(async {})
        }));
        channel.on_message(Box::new(move |message| {
            let event = serde_json::from_slice::<Value>(&message.data).ok();
            let kind = event.as_ref().and_then(|v| v["type"].as_str());
            let control = match kind {
                Some("session.started") => {
                    trace(epoch, "session.started");
                    Some(Event::Started)
                }
                Some("session.closed") => {
                    let reason = event
                        .as_ref()
                        .and_then(|v| v["reason"].as_str())
                        .filter(|r| {
                            matches!(
                                *r,
                                "close_requested"
                                    | "expired"
                                    | "content"
                                    | "remote_hangup"
                                    | "connection_lost"
                            )
                        })
                        .unwrap_or("unknown");
                    let seconds = event.as_ref().and_then(|v| v["usage"]["seconds"].as_f64());
                    trace(
                        epoch,
                        format_args!(
                            "session.closed reason={reason}, usage seconds={}",
                            seconds.map_or("unavailable".into(), |s| s.to_string())
                        ),
                    );
                    Some(Event::Closed)
                }
                Some("error" | "session.error") | None => {
                    trace(epoch, "Live error or malformed event");
                    Some(Event::Error)
                }
                _ => None,
            };
            if let Some(control) = control {
                let _ = control_tx.try_send(control);
            }
            Box::pin(async {})
        }));
        Ok(Self {
            pc,
            channel,
            events,
            audio,
            video,
            incoming,
            closed: false,
            epoch,
        })
    }

    async fn offer(&self) -> Result<String> {
        let offer = self.pc.create_offer(None).await?;
        let mut done = self.pc.gathering_complete_promise().await;
        self.pc.set_local_description(offer).await?;
        timeout(Duration::from_secs(10), done.recv())
            .await
            .context("ICE gathering timed out")?;
        Ok(self
            .pc
            .local_description()
            .await
            .context("no local offer")?
            .sdp)
    }

    pub async fn connect(&mut self, provider: &impl VideoSession, voice: &str) -> Result<()> {
        let sdp = provider.answer(&self.offer().await?, voice).await?;
        let answer = RTCSessionDescription::answer(sdp)
            .map_err(|_| anyhow::anyhow!("invalid SDP answer"))?;
        self.pc
            .set_remote_description(answer)
            .await
            .map_err(|_| anyhow::anyhow!("unable to apply Live answer"))?;
        let event = timeout(Duration::from_secs(15), self.events.recv())
            .await
            .context("Live session did not start")?;
        ensure!(event == Some(Event::Started), "Live startup failed");
        Ok(())
    }

    pub async fn run(
        &mut self,
        mut audio: mpsc::Receiver<Vec<u8>>,
        mut video: mpsc::Receiver<Vec<u8>>,
        decoder: &super::codec::Pipe,
        count: &std::sync::atomic::AtomicU64,
    ) -> Result<()> {
        use std::sync::atomic::Ordering;
        let monitor = async {
            loop {
                tokio::time::sleep(Duration::from_secs(5)).await;
                let counts = consent(&self.pc).await.map_or_else(
                    || "no nominated pair".into(),
                    |(requests, replies)| {
                        format!("consent checks={requests} verified Binding replies={replies}")
                    },
                );
                trace(
                    self.epoch,
                    format_args!(
                        "peer={} ICE={} channel={} {counts}",
                        self.pc.connection_state(),
                        self.pc.ice_connection_state(),
                        self.channel.ready_state()
                    ),
                );
            }
        };
        tokio::pin!(monitor);
        loop {
            tokio::select! {
                _=&mut monitor=>unreachable!(),
                data=audio.recv()=>send(&self.audio,data,20).await?,
                data=video.recv()=>{
                    send(&self.video,data,200).await?;
                    count.fetch_add(1,Ordering::Relaxed);
                },
                packet=self.incoming.recv()=>decoder.push(packet.context("audio track ended")?)?,
                event=self.events.recv()=>match event{
                    Some(Event::Closed)=>{
                        self.closed = true;
                        bail!("Live closed before the requested duration");
                    },
                    Some(Event::Error)=>bail!("Live reported a session error"),
                    _=>bail!("unexpected Live disconnect"),
                }
            }
        }
    }

    pub async fn finish(&mut self) -> Result<()> {
        if self.closed {
            return Ok(());
        }
        trace(self.epoch, "requesting session.close");
        let close = async {
            self.channel
                .send_text(r#"{"type":"session.close"}"#)
                .await
                .ok()?;
            (self.events.recv().await == Some(Event::Closed)).then_some(())
        };
        self.closed = matches!(timeout(Duration::from_secs(15), close).await, Ok(Some(())));
        ensure!(
            self.closed,
            "Live close unconfirmed, final usage unavailable."
        );
        trace(self.epoch, "Live close confirmed.");
        Ok(())
    }

    pub async fn disconnect(&self) {
        let _ = timeout(Duration::from_secs(3), self.pc.close()).await;
    }
}

fn trace(epoch: Instant, message: impl std::fmt::Display) {
    println!("[WebRTC +{:.2}s] {message}", epoch.elapsed().as_secs_f64());
}

async fn consent(pc: &RTCPeerConnection) -> Option<(u64, u64)> {
    pc.get_stats().await.reports.values().find_map(|s| match s {
        StatsReportType::CandidatePair(p) if p.nominated => {
            Some((p.consent_requests_sent, p.responses_received))
        }
        _ => None,
    })
}

async fn send(track: &Track, data: Option<Vec<u8>>, ms: u64) -> Result<()> {
    let sample = Sample {
        data: data.context("encoder stopped")?.into(),
        duration: Duration::from_millis(ms),
        ..Default::default()
    };
    track.write_sample(&sample).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn missing_close_acknowledgement_is_an_error() {
        let mut peer = Peer::new().await.unwrap();
        assert!(peer.finish().await.is_err());
        assert!(!peer.closed);
        peer.disconnect().await;
    }

    #[tokio::test]
    async fn offer_has_both_tracks_and_control_channel() {
        let peer = Peer::new().await.unwrap();
        let offer = peer.offer().await.unwrap();
        peer.disconnect().await;
        let section = |name: &str| offer.split("\nm=").find(|s| s.starts_with(name)).unwrap();
        assert!(section("video ").contains("a=sendonly"));
        assert!(section("video ").contains("H264/90000"));
        assert!(section("audio ").contains("opus/48000/2"));
        assert!(section("audio ").contains("a=sendrecv"));
        assert!(section("application ").contains("webrtc-datachannel"));
    }
}

#[cfg(test)]
mod local_session {
    use super::*;
    use webrtc::api::setting_engine::SettingEngine;
    struct Local(RTCPeerConnection);
    impl VideoSession for Local {
        async fn answer(&self, offer: &str, _voice: &str) -> Result<String> {
            self.0
                .set_remote_description(RTCSessionDescription::offer(offer.into())?)
                .await?;
            let answer = self.0.create_answer(None).await?;
            let mut gathered = self.0.gathering_complete_promise().await;
            self.0.set_local_description(answer).await?;
            let _ = gathered.recv().await;
            Ok(self.0.local_description().await.unwrap().sdp)
        }
    }

    /// The other endpoint is in this process. No external signaling, camera or key.
    #[tokio::test]
    async fn encrypted_media_reaches_local_peer_after_started() {
        run_local(Duration::ZERO).await;
    }

    #[tokio::test]
    #[ignore = "one-minute duplex consent regression, local peers only"]
    async fn continuous_media_refreshes_consent_and_closes() {
        run_local(Duration::from_secs(60)).await;
    }

    #[cfg(feature = "companion-video")]
    #[tokio::test]
    async fn companion_delegation_over_media_channel() {
        use kepler_core::{Detections, Frame, Sight, sight_channel};
        use kepler_openai::live::LiveEvent;
        let mut settings = SettingEngine::default();
        settings.set_include_loopback_candidate(true);
        let mut engine = MediaEngine::default();
        engine.register_default_codecs().unwrap();
        let server = Local(
            APIBuilder::new()
                .with_setting_engine(settings)
                .with_media_engine(engine)
                .build()
                .new_peer_connection(Default::default())
                .await
                .unwrap(),
        );
        let (seen, mut events) = mpsc::channel(10);
        server.0.on_data_channel(Box::new(move|channel|{
            let seen=seen.clone();
            Box::pin(async move{
                let weak=Arc::downgrade(&channel);
                channel.on_open(Box::new(move||Box::pin(async move{
                    let channel=weak.upgrade().unwrap();
                    channel.send_text(r#"{"type":"session.started"}"#).await.unwrap();
                })));
                let weak=Arc::downgrade(&channel);
                channel.on_message(Box::new(move|msg|{
                    let channel=weak.upgrade().unwrap();
                    let seen=seen.clone();
                    Box::pin(async move{
                        let json:Value=serde_json::from_slice(&msg.data).unwrap();
                        let kind=json["type"].as_str().unwrap();
                        seen.send(kind.to_owned()).await.unwrap();
                        if kind=="session.thinking.append" {
                            channel.send_text(r#"{"type":"response.event","delegation_id":"d","event":{"type":"response.output_item.done","item":{"type":"function_call","name":"time","arguments":"{}","call_id":"c"}}}"#).await.unwrap();
                        }
                        if kind=="session.close"{
                            channel.send_text(r#"{"type":"session.closed","reason":"close_requested","usage":{"seconds":1}}"#).await.unwrap();
                        }
                    })
                }));
            })
        }));
        let (tx, sight) = sight_channel();
        let frame = || {
            Sight::Frame(Arc::new(Frame {
                width: 1280,
                height: 720,
                rgb: vec![0; 1280 * 720 * 3],
                fps: 28.,
                processed_at_ms: 0,
                centre_mm: None,
                calibration_depth: None,
                intrinsics: None,
                detections: Detections {
                    frame: 0,
                    captured_at_ms: kepler_core::unix_ms(),
                    objects: vec![],
                },
            }))
        };
        tx.send_replace(frame());
        let producer = tokio::spawn(async move {
            loop {
                tx.send_replace(frame());
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        });
        let (mut output, mut input) =
            bridge::open_with(&server, sight, Default::default(), Default::default())
                .await
                .unwrap();
        timeout(Duration::from_secs(5),async{
            output.audio(&[0;640]).await.unwrap();
            output.thinking("test","one person").await.unwrap();
            assert!(matches!(input.next().await,Some(Ok(LiveEvent::Function{call_id,..})) if call_id=="c"));
            output.finish_tool("c","noon").await.unwrap();
            output.close().await.unwrap();
            assert!(matches!(input.next().await,Some(Ok(LiveEvent::Closed(u))) if u["seconds"]==1));
            for kind in ["session.thinking.append","response.item.create","response.create","session.close"]{
                assert_eq!(events.recv().await.unwrap(),kind);
            }
        }).await.unwrap();
        producer.abort();
        server.0.close().await.unwrap();
    }

    async fn run_local(duration: Duration) {
        let mut settings = SettingEngine::default();
        settings.set_include_loopback_candidate(true);
        let mut engine = MediaEngine::default();
        engine.register_default_codecs().unwrap();
        let reply = Arc::new(TrackLocalStaticSample::new(
            RTCRtpCodecCapability {
                mime_type: MIME_TYPE_OPUS.into(),
                clock_rate: 48000,
                channels: 2,
                ..Default::default()
            },
            "reply".into(),
            "mock".into(),
        ));
        let server = Local(
            APIBuilder::new()
                .with_setting_engine(settings)
                .with_media_engine(engine)
                .build()
                .new_peer_connection(Default::default())
                .await
                .unwrap(),
        );
        server.0.add_track(reply.clone()).await.unwrap();
        server.0.on_data_channel(Box::new(|channel| {
            Box::pin(async move {
                assert_eq!(channel.label(), "oai-events");
                let weak = Arc::downgrade(&channel);
                channel.on_open(Box::new(move || {
                    Box::pin(async move {
                        weak.upgrade()
                            .unwrap()
                            .send_text(r#"{"type":"session.started"}"#)
                            .await
                            .unwrap();
                    })
                }));
                let weak = Arc::downgrade(&channel);
                channel.on_message(Box::new(move |m| {
                    let channel = weak.upgrade().unwrap();
                    Box::pin(async move {
                        assert_eq!(m.data.as_ref(), br#"{"type":"session.close"}"#);
                        channel
                            .send_text(r#"{"type":"session.closed","reason":"close_requested"}"#)
                            .await
                            .unwrap();
                    })
                }));
            })
        }));
        let (seen, mut media) = mpsc::channel(2);
        server.0.on_track(Box::new(move |track, _, _| {
            let seen = seen.clone();
            Box::pin(async move {
                let (p, _) = track.read_rtp().await.unwrap();
                assert!(!p.payload.is_empty());
                seen.send(track.kind()).await.unwrap();
                tokio::spawn(async move { while track.read_rtp().await.is_ok() {} });
            })
        }));
        let mut client = Peer::new().await.unwrap();
        client.connect(&server, "marin").await.unwrap();
        // Opus silence and a synthetic Annex B slice for the packetizer.
        let mut arrived = Vec::new();
        for _ in 0..15 {
            send(&client.audio, Some(vec![0xf8, 0xff, 0xfe]), 20)
                .await
                .unwrap();
            send(&client.video, Some(vec![0, 0, 0, 1, 0x65, 1, 2, 3]), 200)
                .await
                .unwrap();
            if let Ok(Some(kind)) = timeout(Duration::from_millis(100), media.recv()).await {
                arrived.push(kind);
            }
            if arrived.len() == 2 {
                break;
            }
        }
        assert!(
            arrived.contains(&RTPCodecType::Audio) && arrived.contains(&RTPCodecType::Video),
            "{arrived:?}"
        );
        if !duration.is_zero() {
            let start = Instant::now();
            let initial = consent(&client.pc).await.unwrap();
            let mut tick = tokio::time::interval(Duration::from_millis(20));
            let mut packets = 0u32;
            let mut last_packet = Instant::now();
            let mut received = 0;
            while start.elapsed() < duration {
                tick.tick().await;
                for track in [&client.audio, &reply] {
                    send(track, Some(vec![0xf8, 0xff, 0xfe]), 20).await.unwrap();
                }
                if packets.is_multiple_of(10) {
                    send(&client.video, Some(vec![0, 0, 0, 1, 0x65, 1, 2, 3]), 200)
                        .await
                        .unwrap();
                }
                while client.incoming.try_recv().is_ok() {
                    received += 1;
                    last_packet = Instant::now();
                }
                assert!(last_packet.elapsed() < Duration::from_secs(2));
                packets += 1;
            }
            let counts = consent(&client.pc).await.unwrap();
            println!("{received} return packets, consent {initial:?} -> {counts:?}");
            assert!(counts.0 >= 9 && counts.1 >= initial.1 + 9);
        }
        client.finish().await.unwrap();
        assert!(client.closed);
        client.disconnect().await;
        server.0.close().await.unwrap();
    }
}
