//! The Orbbec Gemini 335: colour plus depth aligned to the colour image.
//!
//! Alignment runs in the camera when it supports the chosen modes. Otherwise
//! the SDK's `Align` filter warps each depth frame to the colour view on the
//! host. In this SDK build the pipeline's software align mode does nothing,
//! so the filter is used instead.
//! Adapted from `examples/detect_test.rs`.

use std::sync::mpsc::Receiver;
use std::time::{Duration, SystemTime};

use anyhow::{Context as _, Result, ensure};
use kepler_core::{Detection, EyesConfig, Intrinsics};
use orbbec::{
    AlignFilter, AlignMode, DepthFrame, FrameType, Frameset, Pipeline, StreamProfile, StreamType,
};
use orbbec_sys::{
    OBFormat_OB_FORMAT_RGB as RGB, OBFormat_OB_FORMAT_Y16 as Y16, OBFormat_OB_FORMAT_Z16 as Z16,
};
use rustix::time::{ClockId, clock_gettime};

/// Half-size of the depth patch at a box centre: 4 gives a 9x9 patch.
const PATCH_RADIUS: i64 = 4;

/// A running camera. Dropping it stops the streams.
pub struct Camera {
    pipeline: Pipeline,
    pub framesets: Receiver<Frameset>,
    /// Host-side depth-to-colour alignment, when the camera can't align
    /// these modes itself.
    align: Option<AlignFilter>,
}

impl Camera {
    /// Starts colour and depth in the modes closest to `config`, with depth
    /// aligned to colour, in hardware if the camera supports it for these
    /// modes, otherwise on the host with the SDK's `Align` filter (see
    /// [`Camera::aligned`]).
    pub fn start(config: &EyesConfig) -> Result<Self> {
        let mut pipeline = Pipeline::new()
            .context("opening the camera (is it plugged in, with the udev rules installed?)")?;
        let colour = pick_profile(
            &pipeline,
            StreamType::Color,
            (config.colour_width, config.colour_height),
            config.fps,
            &[RGB],
        )?;
        let depth = pick_profile(
            &pipeline,
            StreamType::Depth,
            (config.depth_width, config.depth_height),
            config.fps,
            &[Z16, Y16],
        )?;
        pipeline.enable_frame_sync()?;
        let mut hardware_error = None;
        for mode in [AlignMode::D2cHardware, AlignMode::Disable] {
            let mut ob_config = orbbec::Config::new()?;
            ob_config.enable_stream_with_profile(&colour)?;
            ob_config.enable_stream_with_profile(&depth)?;
            ob_config.set_align_mode(mode)?;
            match pipeline.start_capture(Some(&ob_config)) {
                Ok(framesets) => {
                    let align = match mode {
                        AlignMode::D2cHardware => None,
                        _ => Some(AlignFilter::new().context("creating the Align filter")?),
                    };
                    tracing::info!(
                        "camera: colour {}, depth {}, depth-to-colour alignment {}",
                        describe(&colour),
                        describe(&depth),
                        if align.is_some() {
                            "on the host (Align filter)"
                        } else {
                            "in the camera"
                        }
                    );
                    return Ok(Self {
                        pipeline,
                        framesets,
                        align,
                    });
                }
                Err(e) if matches!(mode, AlignMode::D2cHardware) => hardware_error = Some(e),
                Err(e) => {
                    return Err(e).with_context(|| {
                        format!("starting streams (hardware alignment: {hardware_error:?})")
                    });
                }
            }
        }
        unreachable!("the last mode returns")
    }

    /// The colour camera's intrinsics from the SDK, scaled to a `width` x
    /// `height` colour image.
    pub fn colour_intrinsics(&self, width: u32, height: u32) -> Result<Intrinsics> {
        let k = self
            .pipeline
            .camera_param()
            .context("reading camera parameters")?
            .rgb;
        ensure!(
            k.width > 0 && k.height > 0 && k.fx > 0.0 && k.fy > 0.0,
            "camera reported unusable colour intrinsics {k:?}"
        );
        let (sx, sy) = (
            width as f32 / f32::from(k.width),
            height as f32 / f32::from(k.height),
        );
        Ok(Intrinsics {
            fx: k.fx * sx,
            fy: k.fy * sy,
            cx: k.cx * sx,
            cy: k.cy * sy,
        })
    }

    /// Returns the frameset with its depth frame aligned to the colour frame,
    /// pixel for pixel, or `None` if colour or depth is missing. Fails if the
    /// aligned depth does not have the colour frame's size.
    pub fn aligned(&self, frameset: Frameset) -> Result<Option<Frameset>> {
        let frameset = match &self.align {
            None => frameset,
            Some(align) => {
                if !align.set_align_target(&frameset, StreamType::Color)? {
                    return Ok(None);
                }
                match align.process(&frameset)? {
                    Some(frame) => Frameset::from_frame(frame),
                    None => return Ok(None),
                }
            }
        };
        let (Some(colour), Some(depth)) = (
            frameset.frame(FrameType::Color),
            frameset.frame(FrameType::Depth),
        ) else {
            return Ok(None);
        };
        ensure!(
            (depth.width(), depth.height()) == (colour.width(), colour.height()),
            "depth {}x{} is not aligned to colour {}x{}",
            depth.width(),
            depth.height(),
            colour.width(),
            colour.height()
        );
        drop((colour, depth));
        Ok(Some(frameset))
    }
}

impl Drop for Camera {
    fn drop(&mut self) {
        match self.pipeline.stop() {
            Ok(()) => tracing::info!("camera stopped"),
            Err(e) => tracing::warn!("stopping the camera: {e}"),
        }
    }
}

/// Picks the supported mode closest to `size`, preferring `fps` and the
/// earliest format in `formats`.
fn pick_profile(
    pipeline: &Pipeline,
    stream: StreamType,
    size: (u32, u32),
    fps: u32,
    formats: &[i32],
) -> Result<StreamProfile> {
    let list = pipeline.stream_profiles(stream)?;
    list.collect()
        .into_iter()
        .filter_map(|p| {
            let rank = formats.iter().position(|&f| f == p.format())?;
            let size_diff = p.width().abs_diff(size.0) + p.height().abs_diff(size.1);
            Some(((size_diff, p.fps().abs_diff(fps), rank), p))
        })
        .min_by_key(|(key, _)| *key)
        .map(|(_, p)| p)
        .with_context(|| format!("no usable {stream} mode"))
}

fn describe(p: &StreamProfile) -> String {
    let format = match p.format() {
        RGB => "RGB",
        Z16 => "Z16",
        Y16 => "Y16",
        _ => "other",
    };
    format!("{}x{} @ {} fps {format}", p.width(), p.height(), p.fps())
}

/// Turns the SDK's host timestamp (`CLOCK_MONOTONIC`, microseconds) into wall
/// clock time, so other machines can compare against it. Falls back to now if
/// the timestamp is missing or in the future.
pub fn capture_time(system_timestamp_us: u64) -> SystemTime {
    let now = clock_gettime(ClockId::Monotonic);
    let now_us = u64::try_from(now.tv_sec).unwrap_or(0) * 1_000_000
        + u64::try_from(now.tv_nsec).unwrap_or(0) / 1_000;
    let age = now_us
        .checked_sub(system_timestamp_us)
        .filter(|_| system_timestamp_us > 0)
        .unwrap_or(0);
    SystemTime::UNIX_EPOCH
        + Duration::from_millis(kepler_core::unix_ms().saturating_sub(age / 1000))
}

/// Median depth of the non-zero pixels in a small patch at the box centre.
/// The depth frame may be a different size from the `w`x`h` colour image.
pub fn distance_mm(depth: &DepthFrame, d: &Detection, w: u32, h: u32) -> Option<u16> {
    let b = &d.bbox;
    let cx = ((b.x0 + b.x1) / 2.0 / w as f32 * depth.width() as f32) as i64;
    let cy = ((b.y0 + b.y1) / 2.0 / h as f32 * depth.height() as f32) as i64;
    patch(depth, cx, cy)
}

pub(super) fn centre_mm(depth: &DepthFrame) -> Option<u16> {
    patch(
        depth,
        i64::from(depth.width() / 2),
        i64::from(depth.height() / 2),
    )
}

fn patch(depth: &DepthFrame, cx: i64, cy: i64) -> Option<u16> {
    let mut values: Vec<u16> = (-PATCH_RADIUS..=PATCH_RADIUS)
        .flat_map(|dy| (-PATCH_RADIUS..=PATCH_RADIUS).map(move |dx| (cx + dx, cy + dy)))
        .filter_map(|(x, y)| depth.pixel(u32::try_from(x).ok()?, u32::try_from(y).ok()?))
        .filter(|&v| v > 0)
        .collect();
    if values.is_empty() {
        return None;
    }
    let mid = values.len() / 2;
    Some(*values.select_nth_unstable(mid).1)
}

static SCENE_DEPTH: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn enable_scene_depth() {
    SCENE_DEPTH.store(true, std::sync::atomic::Ordering::Release);
    enable_calibration_depth();
}
static CALIBRATING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn enable_calibration_depth() {
    CALIBRATING.store(true, std::sync::atomic::Ordering::Release);
}
pub(super) fn calibration_depth(depth: &DepthFrame, w: u32, h: u32) -> Option<Vec<u16>> {
    if !CALIBRATING.load(std::sync::atomic::Ordering::Acquire)
        || depth.width() != w
        || depth.height() != h
    {
        return None;
    }
    if SCENE_DEPTH.load(std::sync::atomic::Ordering::Relaxed) {
        let data = depth.pixels();
        return Some(
            data.chunks_exact(w as usize)
                .step_by(4)
                .flat_map(|row| row.iter().step_by(4).copied())
                .collect(),
        );
    }
    Some(
        (0..h)
            .step_by(4)
            .flat_map(|y| {
                (0..w)
                    .step_by(4)
                    .map(move |x| depth.pixel(x, y).unwrap_or_default())
            })
            .collect(),
    )
}
