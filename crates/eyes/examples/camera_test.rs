//! Camera test: proves we can get colour and depth frames from the Orbbec
//! Gemini 335. Not part of the eyes feature.
//!
//! Setup steps are in `crates/eyes/README.md`. Run on the Jetson with:
//!
//! ```text
//! cargo run -p eyes --example camera_test --features orbbec
//! ```

use std::fs;
use std::path::Path;
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};
use image::{ImageBuffer, Luma, Rgb, RgbImage};
use orbbec::{Context, DepthFrame, Frame, FrameType, Pipeline, StreamProfile, StreamType};
use orbbec_sys::{
    OBFormat_OB_FORMAT_BGR as BGR, OBFormat_OB_FORMAT_BGRA as BGRA,
    OBFormat_OB_FORMAT_MJPG as MJPG, OBFormat_OB_FORMAT_RGB as RGB,
    OBFormat_OB_FORMAT_RGBA as RGBA, OBFormat_OB_FORMAT_Y16 as Y16,
    OBFormat_OB_FORMAT_YUYV as YUYV, OBFormat_OB_FORMAT_Z16 as Z16,
};

const COLOUR_SIZE: (u32, u32) = (1280, 720);
const DEPTH_SIZE: (u32, u32) = (848, 480);
const FPS: u32 = 30;
const RUN_TIME: Duration = Duration::from_secs(10);
const OUT_DIR: &str = "captures";

/// Colour formats we can turn into a PNG, best first.
const COLOUR_FORMATS: [i32; 6] = [RGB, BGR, RGBA, BGRA, YUYV, MJPG];
/// Depth formats holding 16-bit millimetres, best first.
const DEPTH_FORMATS: [i32; 2] = [Z16, Y16];

fn main() -> Result<()> {
    // Read the device info in its own context and close it before the
    // pipeline opens the camera.
    {
        let ctx = Context::new().context("creating Orbbec context")?;
        let devices = ctx.query_devices().context("listing devices")?;
        let Some(info) = devices.first() else {
            bail!("no Orbbec camera found (check the USB cable and udev rules)");
        };
        println!("Camera:     {}", info.name);
        println!("Serial:     {}", info.serial_number);
        println!("Firmware:   {}", info.firmware_version);
        println!("Connection: {}", info.connection_type);
    }

    let mut pipeline = Pipeline::new().context("creating pipeline")?;
    let colour = pick_profile(&pipeline, StreamType::Color, COLOUR_SIZE, &COLOUR_FORMATS)?;
    let depth = pick_profile(&pipeline, StreamType::Depth, DEPTH_SIZE, &DEPTH_FORMATS)?;
    println!("Colour mode: {}", describe(&colour));
    println!("Depth mode:  {}", describe(&depth));

    let mut config = orbbec::Config::new()?;
    config.enable_stream_with_profile(&colour)?;
    config.enable_stream_with_profile(&depth)?;
    let framesets = pipeline
        .start_capture(Some(&config))
        .context("starting streams")?;

    println!("Streaming for {} s...", RUN_TIME.as_secs());
    let start = Instant::now();
    let mut colour_count = 0u32;
    let mut depth_count = 0u32;
    let mut last_colour_index = None;
    let mut last_depth_index = None;
    let mut latest_colour: Option<Frame> = None;
    let mut latest_depth: Option<DepthFrame> = None;
    let mut next_print = Duration::from_secs(1);

    while start.elapsed() < RUN_TIME {
        let frameset = match framesets.recv_timeout(Duration::from_secs(2)) {
            Ok(frameset) => frameset,
            Err(RecvTimeoutError::Timeout) => bail!("no frames for 2 s"),
            Err(RecvTimeoutError::Disconnected) => bail!("capture stopped"),
        };
        if let Some(frame) = frameset.frame(FrameType::Color)
            && last_colour_index != Some(frame.index())
        {
            last_colour_index = Some(frame.index());
            colour_count += 1;
            latest_colour = Some(frame);
        }
        if let Some(frame) = frameset.frame(FrameType::Depth)
            && last_depth_index != Some(frame.index())
        {
            last_depth_index = Some(frame.index());
            depth_count += 1;
            latest_depth = DepthFrame::try_new(frame);
        }

        let elapsed = start.elapsed();
        if elapsed >= next_print {
            match latest_depth.as_ref().and_then(DepthFrame::center_depth_mm) {
                Some(0) => println!(
                    "  t={:>2} s  centre depth: no reading",
                    next_print.as_secs()
                ),
                Some(mm) => println!("  t={:>2} s  centre depth: {mm} mm", next_print.as_secs()),
                None => println!(
                    "  t={:>2} s  centre depth: no depth frame yet",
                    next_print.as_secs()
                ),
            }
            next_print += Duration::from_secs(1);
        }
    }
    let secs = start.elapsed().as_secs_f64();
    pipeline.stop().context("stopping streams")?;

    println!(
        "Colour: {colour_count} frames, {:.1} fps",
        f64::from(colour_count) / secs
    );
    println!(
        "Depth:  {depth_count} frames, {:.1} fps",
        f64::from(depth_count) / secs
    );

    let colour = latest_colour.context("no colour frame received")?;
    let depth = latest_depth.context("no depth frame received")?;
    fs::create_dir_all(OUT_DIR)?;
    let out = Path::new(OUT_DIR);
    colour_image(&colour)?.save(out.join("colour.png"))?;
    let (raw, coloured) = depth_images(&depth)?;
    raw.save(out.join("depth16.png"))?;
    coloured.save(out.join("depth_colour.png"))?;
    println!("Saved colour.png, depth16.png and depth_colour.png in {OUT_DIR}/");
    Ok(())
}

/// Picks the supported mode closest to `size`, preferring 30 fps and the
/// earliest format in `formats`.
fn pick_profile(
    pipeline: &Pipeline,
    stream: StreamType,
    size: (u32, u32),
    formats: &[i32],
) -> Result<StreamProfile> {
    let list = pipeline.stream_profiles(stream)?;
    list.collect()
        .into_iter()
        .filter_map(|p| {
            let rank = formats.iter().position(|&f| f == p.format())?;
            let size_diff = p.width().abs_diff(size.0) + p.height().abs_diff(size.1);
            Some(((size_diff, p.fps().abs_diff(FPS), rank), p))
        })
        .min_by_key(|(key, _)| *key)
        .map(|(_, p)| p)
        .with_context(|| format!("no usable {stream} mode"))
}

fn describe(p: &StreamProfile) -> String {
    format!(
        "{}x{} @ {} fps, {}",
        p.width(),
        p.height(),
        p.fps(),
        format_name(p.format())
    )
}

fn format_name(format: i32) -> &'static str {
    match format {
        RGB => "RGB",
        BGR => "BGR",
        RGBA => "RGBA",
        BGRA => "BGRA",
        YUYV => "YUYV",
        MJPG => "MJPG",
        Z16 => "Z16",
        Y16 => "Y16",
        _ => "other",
    }
}

/// Converts a colour frame in any of `COLOUR_FORMATS` to RGB.
fn colour_image(frame: &Frame) -> Result<RgbImage> {
    let (w, h, data) = (frame.width(), frame.height(), frame.data());
    let rgb: Vec<u8> = match frame.format() {
        RGB => data.to_vec(),
        BGR => data
            .as_chunks()
            .0
            .iter()
            .flat_map(|&[b, g, r]| [r, g, b])
            .collect(),
        RGBA => data
            .as_chunks()
            .0
            .iter()
            .flat_map(|&[r, g, b, _]| [r, g, b])
            .collect(),
        BGRA => data
            .as_chunks()
            .0
            .iter()
            .flat_map(|&[b, g, r, _]| [r, g, b])
            .collect(),
        YUYV => data
            .as_chunks()
            .0
            .iter()
            .flat_map(|&[y0, u, y1, v]| {
                let [r0, g0, b0] = yuv_to_rgb(y0, u, v);
                let [r1, g1, b1] = yuv_to_rgb(y1, u, v);
                [r0, g0, b0, r1, g1, b1]
            })
            .collect(),
        MJPG => return Ok(image::load_from_memory(data)?.to_rgb8()),
        other => bail!("unsupported colour format {other}"),
    };
    RgbImage::from_raw(w, h, rgb).context("colour frame has the wrong size")
}

/// BT.601 YUV to RGB.
fn yuv_to_rgb(y: u8, u: u8, v: u8) -> [u8; 3] {
    let (y, u, v) = (f32::from(y), f32::from(u) - 128.0, f32::from(v) - 128.0);
    let clamp = |x: f32| x.round().clamp(0.0, 255.0) as u8;
    [
        clamp(y + 1.402 * v),
        clamp(y - 0.344 * u - 0.714 * v),
        clamp(y + 1.772 * u),
    ]
}

/// 16-bit greyscale image of depth in millimetres.
type Depth16Image = ImageBuffer<Luma<u16>, Vec<u16>>;

/// Returns the raw 16-bit depth image and a colour-mapped picture of it.
/// Near is red, far is blue, no reading is black.
fn depth_images(depth: &DepthFrame) -> Result<(Depth16Image, RgbImage)> {
    let (w, h) = (depth.width(), depth.height());
    let pixels = depth.pixels();

    // Stretch the colours over the 2nd to 98th percentile of valid readings.
    let mut valid: Vec<u16> = pixels.iter().copied().filter(|&d| d > 0).collect();
    valid.sort_unstable();
    let (near, far) = match valid.len() {
        0 => (0.0, 1.0),
        n => (f32::from(valid[n / 50]), f32::from(valid[n * 49 / 50])),
    };
    let range = (far - near).max(1.0);

    let coloured = RgbImage::from_fn(w, h, |x, y| {
        let d = pixels[(y * w + x) as usize];
        if d == 0 {
            return Rgb([0, 0, 0]);
        }
        let t = 1.0 - ((f32::from(d) - near) / range).clamp(0.0, 1.0);
        Rgb(jet(t))
    });
    let raw = ImageBuffer::from_raw(w, h, pixels).context("depth frame has the wrong size")?;
    Ok((raw, coloured))
}

/// Jet colour map: 0 is blue, 1 is red.
fn jet(t: f32) -> [u8; 3] {
    let channel = |c: f32| ((1.5 - (4.0 * t - c).abs()).clamp(0.0, 1.0) * 255.0) as u8;
    [channel(3.0), channel(2.0), channel(1.0)]
}
