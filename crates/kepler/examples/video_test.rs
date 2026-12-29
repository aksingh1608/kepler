//! Operator-started WebRTC proof. No neck, wake listener, file recording or tools.
//! Run with the explicit argument "run" and optionally 10–180 seconds.
#[path = "video/codec.rs"]
mod codec;
#[path = "video/peer.rs"]
mod peer;
#[path = "shared/voice.rs"]
mod voice;

use anyhow::{Context, Result, bail, ensure};
use codec::Pipe;
use ears::{Microphone, SpeechFinder};
use kepler_core::{
    Bus, Config, Sight, SightReceiver, Supervisor, VoiceEvent, sight_channel, unix_ms,
};
use kepler_openai::{
    Client,
    video::{MODEL, VIDEO_PER_MIN},
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::{
    sync::mpsc,
    time::{MissedTickBehavior, interval, timeout},
};

#[tokio::main]
async fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    ensure!(
        args.next().as_deref() == Some("run"),
        "usage: video_test run [10–180 seconds]"
    );
    let seconds = args
        .next()
        .map(|n| n.parse::<u64>())
        .transpose()?
        .unwrap_or(60);
    ensure!(
        args.next().is_none() && (10..=180).contains(&seconds),
        "expected 10–180 seconds"
    );
    let config = Arc::new(Config::load("config/kepler.toml")?);
    let client = Client::from_env(config.openai.clone())?;
    gstreamer::init()?;
    let bus = Bus::new(config.bus_capacity);
    let mut supervisor = Supervisor::new(bus.clone());
    let (tx, rx) = sight_channel();
    println!(
        "{MODEL} proof. Sharing microphone and colour video during the session. Ctrl-C stops."
    );
    supervisor.spawn(eyes::NAME, eyes::run(bus, config.clone(), tx));
    supervisor
        .run(session(&config, client, rx, Duration::from_secs(seconds)))
        .await
}

async fn session(
    config: &Config,
    client: Client,
    mut sight: SightReceiver,
    limit: Duration,
) -> Result<()> {
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let stop = async {
        tokio::select! { _=tokio::signal::ctrl_c()=>(), _=term.recv()=>() }
    };
    tokio::pin!(stop);
    let (width, height) = tokio::select! {
        _=&mut stop=>return Ok(()),
        frame=timeout(Duration::from_secs(60),sight.wait_for(|s|matches!(s,Sight::Frame(_))))=>{
            let ready=frame.context("camera startup timeout")??;
            let Sight::Frame(f)=&*ready else {unreachable!()};
            (f.width,f.height)
        }
    };
    let (camera, video) = Pipe::camera(width, height)?;
    let (mic, audio) = Pipe::mic()?;
    let (decoder, pcm) = Pipe::speaker()?;
    let mut connection = peer::Peer::new().await?;
    let start = Instant::now();
    let result = async {
        tokio::select! {
            _ = &mut stop => return Ok(()),
            r = connection.connect(&client, &config.live.voice) => r?,
        }
        let active = Instant::now();
        let count = AtomicU64::new(0);
        let baseline = Cpu::read()?;
        println!("Session started in {:.2}s. Waiting for the first shared frame.", start.elapsed().as_secs_f64());
        let result = tokio::select! {
            _ = &mut stop => { println!("Operator stop."); Ok(()) },
            _ = tokio::time::sleep(limit) => { println!("Requested duration reached."); Ok(()) },
            r = connection.run(audio, video, &decoder, &count) => r,
            r = images(&camera, &decoder, sight, width, height, &count) => r,
            r = sound(config, &mic, pcm) => r,
        };
        // At this point no future can submit another sample.
        let elapsed = active.elapsed().as_secs_f64();
        println!("Stream stopped after {elapsed:.1}s, {} H.264 frames submitted. Estimated video charge ${:.4} excluding setup and close.",
            count.load(Ordering::Relaxed), elapsed * VIDEO_PER_MIN / 60.);
        if let Ok(end) = Cpu::read() {
            println!("Mean process CPU {:.1}% of total host capacity.", baseline.percent(&end));
        }
        let close = connection.finish().await;
        if result.is_err() && let Err(e) = &close {
            eprintln!("{e}");
        }
        result.and(close)
    }.await;
    connection.disconnect().await;
    result
}

async fn images(
    camera: &Pipe,
    decoder: &Pipe,
    sight: SightReceiver,
    width: u32,
    height: u32,
    count: &AtomicU64,
) -> Result<()> {
    let mut tick = interval(Duration::from_millis(200));
    tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut previous = None;
    let mut start = None;
    let mut report = Instant::now();
    let mut cpu = Cpu::read()?;
    let mut sent = 0;
    let mut ready = false;
    loop {
        tick.tick().await;
        decoder.check()?;
        ensure!(sight.has_changed().is_ok(), "camera disconnected");
        let Sight::Frame(frame) = sight.borrow().clone() else {
            bail!("camera stopped")
        };
        let stamp = frame.detections.captured_at_ms;
        ensure!(unix_ms().abs_diff(stamp) < 1000, "camera stalled");
        if previous == Some(stamp) {
            continue;
        }
        previous = Some(stamp);
        ensure!(
            frame.width == width
                && frame.height == height
                && frame.rgb.len() == width as usize * height as usize * 3,
            "camera layout changed"
        );
        camera.push(frame.rgb.clone())?;
        let n = count.load(Ordering::Relaxed);
        if !ready && n > 0 {
            println!("First video frame submitted. Ask your questions now.");
            ready = true;
        }
        let first = *start.get_or_insert(frame.detections.frame);
        let seconds = report.elapsed().as_secs_f64();
        if seconds >= 5. {
            ensure!(n > sent, "no outgoing video samples");
            let end = Cpu::read()?;
            println!(
                "Detector {:.1} fps, video {:.1} fps, process CPU {:.1}% of machine.",
                frame.detections.frame.saturating_sub(first) as f64 / seconds,
                (n - sent) as f64 / seconds,
                cpu.percent(&end)
            );
            cpu = end;
            report = Instant::now();
            sent = n;
            start = Some(frame.detections.frame);
        }
    }
}

async fn sound(config: &Config, mic: &Pipe, mut pcm: mpsc::Receiver<Vec<u8>>) -> Result<()> {
    let player = voice::Player::start(&config.mouth)?;
    let mut input = Microphone::open(&config.ears)?;
    let mut finder = SpeechFinder::new(&config.ears)?;
    let mut end = None;
    let mut speech = false;
    let mut last_loud = None;
    let mut mute_until = Instant::now();
    let mut in_answer = false;
    loop {
        let frame = input.frame().await?;
        let muted = player.busy() || Instant::now() < mute_until;
        if muted {
            finder.reset();
            mic.push(vec![0; ears::FRAME_BYTES])?;
        } else {
            match finder.push(&config.ears, frame)? {
                Some(VoiceEvent::Interrupt) => {
                    speech = true;
                    last_loud = None;
                    end = None;
                }
                Some(VoiceEvent::Utterance(_)) => {
                    speech = false;
                    end = Instant::now()
                        .checked_sub(Duration::from_millis(config.ears.silence_ms.into()));
                }
                _ => {}
            }
            if speech && voice::rms(&frame) >= f64::from(config.ears.threshold) {
                last_loud = Some(Instant::now());
            }
            mic.push(frame.to_vec())?;
        }
        // Drain playback on the same 20 ms clock. Never cancel a partial microphone read.
        while let Ok(samples) = pcm.try_recv() {
            let now = Instant::now();
            if voice::rms(&samples) >= voice::SILENT_RMS {
                if !in_answer || now >= mute_until {
                    if let Some(at) = end.take() {
                        println!(
                            "First sound {:.2}s after estimated speech end.",
                            now.duration_since(at).as_secs_f64()
                        );
                    } else if speech && let Some(at) = last_loud.take() {
                        println!(
                            "First sound {:.2}s after last loud input (early response).",
                            now.duration_since(at).as_secs_f64()
                        );
                    } else {
                        println!("First sound before a confirmed speech endpoint.");
                    }
                    speech = false;
                }
                in_answer = true;
                mute_until = now + Duration::from_millis(300);
            } else if now >= mute_until {
                in_answer = false;
            }
            if in_answer {
                player.play(samples);
            }
        }
        if pcm.is_closed() {
            bail!("speaker decoder ended")
        }
    }
}

struct Cpu {
    process: u64,
    total: u64,
}
impl Cpu {
    fn read() -> Result<Self> {
        let stat = std::fs::read_to_string("/proc/self/stat")?;
        let mut fields = stat
            .rsplit_once(')')
            .context("bad process stat")?
            .1
            .split_whitespace()
            .skip(11);
        let process = fields.next().context("missing utime")?.parse::<u64>()?
            + fields.next().context("missing stime")?.parse::<u64>()?;
        let system = std::fs::read_to_string("/proc/stat")?;
        let total = system
            .lines()
            .next()
            .context("missing cpu stat")?
            .split_whitespace()
            .skip(1)
            .take(8)
            .map(str::parse::<u64>)
            .sum::<Result<u64, _>>()?;
        Ok(Self { process, total })
    }
    fn percent(&self, end: &Self) -> f64 {
        100. * end.process.saturating_sub(self.process) as f64
            / end.total.saturating_sub(self.total).max(1) as f64
    }
}
