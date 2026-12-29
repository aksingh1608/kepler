//! Bounded, memory-only GStreamer pipelines. Each input has a single producer.
use anyhow::{Context, Result, ensure};
use gstreamer::{self as gst, prelude::*};
use gstreamer_app::{AppSink, AppSinkCallbacks, AppSrc};
use tokio::sync::mpsc;

pub const OPUS_PAYLOAD: u8 = 111;

pub struct Pipe {
    graph: gst::Pipeline,
    input: AppSrc,
}
type Output = mpsc::Receiver<Vec<u8>>;

/// Pieces of 20 ms. Sound that waited while the session opened comes out all at
/// once. With a short queue a part of it was lost.
const SOUND: usize = 1000;

impl Pipe {
    fn new(caps: &str, chain: &str, capacity: usize) -> Result<(Self, Output)> {
        let pipeline = format!(
            "appsrc name=input is-live=true do-timestamp=true format=time caps={caps} ! {chain} ! appsink name=output sync=false async=false"
        );
        let graph = gst::parse::launch(&pipeline)?
            .downcast::<gst::Pipeline>()
            .ok()
            .context("missing pipeline")?;
        let input = graph
            .by_name("input")
            .and_then(|e| e.downcast::<AppSrc>().ok())
            .context("missing media input")?;
        let sink = graph
            .by_name("output")
            .and_then(|e| e.downcast::<AppSink>().ok())
            .context("missing media output")?;
        let (tx, rx) = mpsc::channel(capacity);
        sink.set_callbacks(
            AppSinkCallbacks::builder()
                .new_sample(move |sink| {
                    let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    let bytes = sample
                        .buffer()
                        .ok_or(gst::FlowError::Error)?
                        .map_readable()
                        .map_err(|_| gst::FlowError::Error)?;
                    tx.try_send(bytes.as_slice().to_vec())
                        .map_err(|_| gst::FlowError::Error)?;
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );
        let pipe = Self { graph, input };
        pipe.graph.set_state(gst::State::Playing)?;
        Ok((pipe, rx))
    }
    pub fn camera(width: u32, height: u32) -> Result<(Self, Output)> {
        Self::scaled(width, height, 640, 360)
    }
    pub fn scaled(width: u32, height: u32, out_w: u32, out_h: u32) -> Result<(Self, Output)> {
        ensure!(
            width > 0 && height > 0 && width.is_multiple_of(4),
            "unsupported RGB layout"
        );
        Self::new(
            &format!("video/x-raw,format=RGB,width={width},height={height},framerate=5/1"),
            &format!(
                "videoscale ! video/x-raw,width={out_w},height={out_h} ! videoconvert ! video/x-raw,format=I420 ! openh264enc complexity=low bitrate={} gop-size=10 ! video/x-h264,profile=constrained-baseline ! h264parse config-interval=-1 ! video/x-h264,alignment=au,stream-format=byte-stream",
                match out_w {
                    1280 => 800_000,
                    960 => 600_000,
                    _ => 400_000,
                }
            ),
            10,
        )
    }
    pub fn mic() -> Result<(Self, Output)> {
        Self::new(
            "audio/x-raw,format=S16LE,channels=1,layout=interleaved,rate=16000",
            "audioresample ! audio/x-raw,rate=48000 ! opusenc frame-size=20 bitrate=32000",
            SOUND,
        )
    }
    pub fn speaker() -> Result<(Self, Output)> {
        Self::new(
            &format!(
                "application/x-rtp,media=audio,encoding-name=OPUS,clock-rate=48000,payload={OPUS_PAYLOAD}"
            ),
            "rtpjitterbuffer latency=60 drop-on-latency=false ! rtpopusdepay ! opusdec ! audioconvert ! audioresample ! audio/x-raw,format=S16LE,rate=16000,channels=1",
            SOUND,
        )
    }
    pub fn check(&self) -> Result<()> {
        if let Some(bus) = self.graph.bus()
            && let Some(message) = bus.pop_filtered(&[gst::MessageType::Error])
            && let gst::MessageView::Error(e) = message.view()
        {
            anyhow::bail!("codec pipeline failed: {}", e.error())
        }
        Ok(())
    }
    pub fn push(&self, bytes: Vec<u8>) -> Result<()> {
        self.check()?;
        ensure!(
            self.input.current_level_bytes() < 6_000_000,
            "encoder fell behind"
        );
        self.input.push_buffer(gst::Buffer::from_mut_slice(bytes))?;
        Ok(())
    }
}

impl Drop for Pipe {
    fn drop(&mut self) {
        let _ = self.graph.set_state(gst::State::Null);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::time::{Duration, timeout};
    #[tokio::test]
    async fn synthetic_rgb_and_pcm_produce_h264_and_opus() {
        gst::init().unwrap();
        let (video, mut pictures) = Pipe::camera(1280, 720).unwrap();
        let (mic, mut packets) = Pipe::mic().unwrap();
        let (speaker, mut samples) = Pipe::speaker().unwrap();
        video.push(vec![96; 1280 * 720 * 3]).unwrap();
        let h264 = timeout(Duration::from_secs(3), pictures.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(h264.windows(4).any(|p| p == [0, 0, 1, 0x67]));
        for _ in 0..10 {
            mic.push(vec![0; 640]).unwrap();
        }
        for seq in 0u16..6 {
            let payload = timeout(Duration::from_secs(2), packets.recv())
                .await
                .unwrap()
                .unwrap();
            let mut rtp = vec![0x80, OPUS_PAYLOAD];
            rtp.extend(seq.to_be_bytes());
            rtp.extend((u32::from(seq) * 960).to_be_bytes());
            rtp.extend(1u32.to_be_bytes());
            rtp.extend(payload);
            speaker.push(rtp).unwrap();
        }
        let pcm = timeout(Duration::from_secs(3), samples.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(pcm.len() > 300 && pcm.len() % 2 == 0);
    }

    /// Sound that waited while the session opened reaches the decoder at once,
    /// and nobody may have taken anything out yet.
    #[tokio::test]
    async fn a_burst_of_waiting_sound_does_not_stop_the_codecs() {
        gst::init().unwrap();
        let (mic, mut packets) = Pipe::mic().unwrap();
        let (speaker, mut samples) = Pipe::speaker().unwrap();
        for _ in 0..100 {
            mic.push(vec![0; 640]).unwrap();
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
        mic.check().unwrap();
        for seq in 0u16..90 {
            let payload = packets.recv().await.unwrap();
            let mut rtp = vec![0x80, OPUS_PAYLOAD];
            rtp.extend(seq.to_be_bytes());
            rtp.extend((u32::from(seq) * 960).to_be_bytes());
            rtp.extend(1u32.to_be_bytes());
            rtp.extend(payload);
            speaker.push(rtp).unwrap();
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
        speaker.check().unwrap();
        let mut bytes = 0;
        while let Ok(pcm) = samples.try_recv() {
            bytes += pcm.len();
        }
        // Nearly all of the 1.8 s of sound came through.
        assert!(bytes > 50_000, "{bytes}");
    }
}
