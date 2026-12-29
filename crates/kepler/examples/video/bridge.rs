//! One WebRTC connection per wake. Never send media after a close request.
use super::{super::codec::Pipe, *};
use kepler_core::{Sight, SightReceiver, unix_ms};
use kepler_openai::{
    Client,
    live::{self, LiveEvent, LiveReceiver, LiveSender, MediaCommand},
    video::Conversation,
};
use tokio::time::{MissedTickBehavior, interval};

/// Sizes from small to large. The size follows the packets that get lost: a
/// line of 1 Mbit/s loses up to a hundred packets a session at 1280.
const SIZES: [(u32, u32); 3] = [(640, 360), (960, 540), (1280, 720)];
const START: usize = 1;
/// Loss in one window of 5 s that makes the picture smaller.
const LOSS: i64 = 10;

/// The size for the next window. `clean` counts windows without loss, `limit`
/// is the size that turned out too large in this session.
fn next_size(at: usize, lost: i64, slow: bool, clean: &mut u32, limit: &mut usize) -> usize {
    if slow || lost > LOSS {
        *clean = 0;
        *limit = at.max(1);
        return at.saturating_sub(1);
    }
    *clean = if lost == 0 { *clean + 1 } else { 0 };
    if *clean >= 2 && at + 1 < *limit {
        *clean = 0;
        return at + 1;
    }
    at
}

/// One packet that does not get out is lost like any other. Only when nothing
/// gets out for about a second is the link gone.
#[derive(Default)]
struct Unsent(u32);
impl Unsent {
    const LIMIT: u32 = 50;
    fn check(&mut self, sent: Result<()>) -> Result<()> {
        let Err(e) = sent else {
            self.0 = 0;
            return Ok(());
        };
        if self.0 == 0 {
            println!("FEATURE video start 0 packet-not-sent: {e:#}");
        }
        self.0 += 1;
        ensure!(self.0 < Self::LIMIT, "nothing gets out: {e:#}");
        Ok(())
    }
}

pub async fn open(
    client: &Client,
    start: Value,
    sight: SightReceiver,
    stop: Arc<std::sync::atomic::AtomicBool>,
) -> Result<(LiveSender, LiveReceiver)> {
    let provider = Conversation { client, start };
    open_with(&provider, sight, stop, client.picture_uploads()).await
}

pub(super) async fn open_with(
    provider: &impl VideoSession,
    sight: SightReceiver,
    stop: Arc<std::sync::atomic::AtomicBool>,
    uploads: kepler_openai::look::Uploads,
) -> Result<(LiveSender, LiveReceiver)> {
    gstreamer::init()?;
    let (w, h) = match &*sight.borrow() {
        Sight::Frame(f) => (f.width, f.height),
        _ => bail!("no video frame"),
    };
    let (mic, mut audio) = Pipe::mic()?;
    let (decoder, mut pcm) = Pipe::speaker()?;
    let (mut camera, mut video) = Pipe::scaled(w, h, SIZES[START].0, SIZES[START].1)?;
    let mut peer = Peer::new().await?;
    if let Err(e) = peer.connect(provider, "").await {
        peer.disconnect().await;
        return Err(e);
    }
    let (tx, mut commands) = mpsc::channel(32);
    let (events, rx) = mpsc::channel(128);
    let sink = events.clone();
    peer.channel.on_message(Box::new(move |message| {
        let sink = sink.clone();
        Box::pin(async move {
            let event = std::str::from_utf8(&message.data)
                .context("invalid event")
                .and_then(live::parse_event);
            if let Ok(LiveEvent::Closed(ref usage)) = event {
                println!(
                    "Video close event, billed seconds {:?}",
                    usage["seconds"].as_f64()
                );
            }
            let _ = sink.send(event).await;
        })
    }));
    tokio::spawn(async move {
        let begin = Instant::now();
        let mut tick = interval(Duration::from_millis(200));
        tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
        let mut count = 0u64;
        let mut sent = 0;
        let mut bytes = 0u64;
        let mut limited = 0u64;
        let mut previous_frame = None;
        let mut previous_send: Option<Instant> = None;
        let mut last = 0;
        let mut window = Instant::now();
        let mut base = None;
        let mut at = START;
        let mut size = SIZES[at];
        let (mut clean, mut limit, mut lost_before) = (0, SIZES.len(), 0);
        let mut unsent = Unsent::default();
        let mut closing = false;
        let mut paused = false;
        let mut cpu = Cpu::read();
        let result=async {
            loop {
                tokio::select! {
                    _=events.closed()=>break,
                    command=commands.recv()=>match command {
                        None=>break,
                        Some(MediaCommand::Close) if !closing=>{
                            closing=true;
                            peer.channel.send_text(r#"{"type":"session.close"}"#).await?;
                        }
                        Some(MediaCommand::Event(json)) if !closing=>{peer.channel.send_text(json).await?;}
                        Some(MediaCommand::Audio(data)) if !closing && !stop.load(std::sync::atomic::Ordering::Acquire)=>mic.push(data)?,
                        _=>{}
                    },
                    event=peer.events.recv()=>match event {
                        Some(Event::Started)=>{},
                        _=>bail!("peer or channel closed")
                    },
                    data=audio.recv(), if !closing=>{
                        let data=Some(data.context("sound encoder stopped")?);
                        unsent.check(send(&peer.audio,data,20).await)?;
                    },
                    data=video.recv(), if !closing=>{
                        if matches!(&*sight.borrow(),Sight::NoPicture(reason) if reason=="private"){paused=true;continue;}
                        if paused || stop.load(std::sync::atomic::Ordering::Acquire){continue;}
                        let now=Instant::now();
                        let ms=previous_send.replace(now).map_or(200,|t|now.duration_since(t).as_millis() as u64);
                        let data=data.context("picture encoder stopped")?;
                        bytes+=data.len() as u64;
                        unsent.check(send(&peer.video,Some(data),ms).await)?;
                        count+=1;
                        kepler_core::rates::video();
                    },
                    packet=peer.incoming.recv()=>decoder.push(packet.context("audio track ended")?)?,
                    samples=pcm.recv()=>{
                        let samples=samples.context("audio decoder stopped")?;
                        if !closing && events.send(Ok(LiveEvent::Audio(samples))).await.is_err(){break}
                    },
                    _=tick.tick(), if !closing=>{
                        if stop.load(std::sync::atomic::Ordering::Acquire){continue;}
                        camera.check()?;mic.check()?;decoder.check()?;
                        let latest=sight.borrow().clone();
                        if matches!(&latest,Sight::NoPicture(reason) if reason=="private"){paused=true;continue;}
                        let Sight::Frame(frame)=latest else {bail!("camera stopped")};
                        if paused{
                            (camera,video)=Pipe::scaled(w,h,size.0,size.1)?;
                            previous_send=None;window=Instant::now();base=None;sent=count;bytes=0;paused=false;
                        }
                        let stamp=frame.detections.captured_at_ms;
                        ensure!(sight.has_changed().is_ok() && unix_ms().abs_diff(stamp)<500 && (frame.width,frame.height)==(w,h),"camera stale or changed");
                        // Yield before encoding. Dropping encoded P-frames would corrupt
                        // the stream. Keep audio, ICE, detection and local control running.
                        let now=Instant::now();
                        if uploads.active() && previous_frame.is_some_and(|t|now.duration_since(t)<Duration::from_millis(950)){
                            limited+=1;
                        } else if stamp!=last {
                            camera.push(frame.rgb.clone())?;
                            previous_frame=Some(now);
                            last=stamp;
                        }
                        let first=*base.get_or_insert(frame.detections.frame);
                        let secs=window.elapsed().as_secs_f64();
                        if secs>=5. {
                            ensure!(count>sent,"video encoder stalled");
                            let fps=frame.detections.frame.saturating_sub(first) as f64/secs;
                            let rate=(count-sent) as f64/secs;
                            let end=Cpu::read();
                            let kbps=bytes as f64*8./secs/1000.;
                            println!("video {}x{} detector={fps:.1}fps sent={rate:.1}fps cpu={:.1}% h264_kbps={kbps:.0} picture_skips={limited} lost_nack={:?} consent={:?}",size.0,size.1,cpu.percent(&end),lost(&peer.pc).await,consent(&peer.pc).await);
                            cpu=end;
                            let gone=lost(&peer.pc).await.0;
                            at=next_size(at,gone-lost_before,limited==0 && (fps<22.0 || rate<4.),&mut clean,&mut limit);
                            lost_before=gone;
                            let next=if w<SIZES[at].0 {size} else {SIZES[at]};
                            if next!=size {
                                (camera,video)=Pipe::scaled(w,h,next.0,next.1)?;
                                size=next;
                            }
                            base=Some(frame.detections.frame);window=Instant::now();sent=count;bytes=0;limited=0;
                        }
                    }
                }
            }
            Ok::<_,anyhow::Error>(())
        }.await;
        if let Err(error) = result
            && !closing
        {
            let category = match error.to_string().as_str() {
                "camera stopped" | "camera stale or changed" => "camera",
                "peer or channel closed" => "channel",
                "audio decoder stopped" | "audio track ended" => "audio",
                "video encoder stalled" => "encoder",
                _ => "media",
            };
            println!(
                "FEATURE video failed {} {category}: {error:#}",
                begin.elapsed().as_millis()
            );
            let _ = events
                .send(Err(anyhow::anyhow!("video transport lost")))
                .await;
            let _ = timeout(
                Duration::from_secs(1),
                peer.channel.send_text(r#"{"type":"session.close"}"#),
            )
            .await;
        }
        println!(
            "video transport ended after {:.1}s frames={count}",
            begin.elapsed().as_secs_f64()
        );
        peer.disconnect().await;
    });
    Ok((LiveSender::Media(tx), LiveReceiver::Media(rx)))
}

/// Packets the server did not get, and how many the sender sent again.
async fn lost(pc: &RTCPeerConnection) -> (i64, u64) {
    let stats = pc.get_stats().await.reports;
    stats.values().fold((0, 0), |(lost, nacks), s| match s {
        StatsReportType::RemoteInboundRTP(r) if r.kind == "video" => (lost + r.packets_lost, nacks),
        StatsReportType::OutboundRTP(r) if r.kind == "video" => (lost, nacks + r.nack_count),
        _ => (lost, nacks),
    })
}

struct Cpu(u64, u64);
impl Cpu {
    fn read() -> Self {
        let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
        let work = stat
            .rsplit_once(')')
            .map(|(_, tail)| {
                tail.split_whitespace()
                    .skip(11)
                    .take(2)
                    .filter_map(|s| s.parse::<u64>().ok())
                    .sum()
            })
            .unwrap_or_default();
        let total = std::fs::read_to_string("/proc/stat")
            .unwrap_or_default()
            .split_whitespace()
            .skip(1)
            .take(8)
            .filter_map(|s| s.parse::<u64>().ok())
            .sum();
        Self(work, total)
    }
    fn percent(&self, end: &Self) -> f64 {
        100. * end.0.saturating_sub(self.0) as f64 / end.1.saturating_sub(self.1).max(1) as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_picture_follows_the_line() {
        let (mut clean, mut limit) = (0, SIZES.len());
        let mut step = |at, lost| next_size(at, lost, false, &mut clean, &mut limit);
        // Two clean windows: larger. Loss: smaller, and that size is not tried again.
        assert_eq!(step(1, 0), 1);
        assert_eq!(step(1, 0), 2);
        assert_eq!(step(2, 40), 1);
        for _ in 0..5 {
            assert_eq!(step(1, 0), 1);
        }
        assert_eq!(step(1, 3), 1);
        assert_eq!(step(1, 11), 0);
        assert_eq!(step(0, 99), 0);
    }

    #[test]
    fn one_lost_packet_does_not_end_the_session() {
        let mut unsent = Unsent::default();
        let fail = || Err(anyhow::anyhow!("no buffer space"));
        for _ in 0..200 {
            assert!(unsent.check(fail()).is_ok());
            assert!(unsent.check(Ok(())).is_ok());
        }
        let ended = (0..Unsent::LIMIT).position(|_| unsent.check(fail()).is_err());
        assert_eq!(ended, Some(Unsent::LIMIT as usize - 1));
    }

    #[tokio::test]
    async fn synthetic_video_cost() {
        gstreamer::init().unwrap();
        for (w, h) in [(640, 360), (960, 540), (1280, 720)] {
            let (pipe, mut rx) = Pipe::scaled(1280, 720, w, h).unwrap();
            let start = Cpu::read();
            let mut tick = interval(Duration::from_millis(200));
            let mut rgb = vec![0; 1280 * 720 * 3];
            for i in 0..21 {
                tick.tick().await;
                for (j, p) in rgb.iter_mut().enumerate() {
                    *p = (j / 32 + i * 5) as u8;
                }
                pipe.push(rgb.clone()).unwrap();
                assert!(
                    !timeout(Duration::from_secs(2), rx.recv())
                        .await
                        .unwrap()
                        .unwrap()
                        .is_empty()
                );
            }
            println!(
                "Synthetic RGB generator and encoder only {w}x{h} cpu={:.2}%",
                start.percent(&Cpu::read())
            );
        }
    }
}
