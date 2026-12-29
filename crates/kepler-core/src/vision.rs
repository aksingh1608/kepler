//! What Kepler sees: detected objects, shared on the bus, and the latest
//! camera frame, shared through a watch channel.
//!
//! Frames never go on the event bus. They are large and only the newest one
//! matters, so the eyes keep replacing the value in a [`tokio::sync::watch`]
//! channel and readers such as the screen take whatever is newest.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tokio::sync::watch;

/// MediaPipe indices, normalized in the original colour frame. Missing is unknown.
#[derive(Clone, Copy, Debug)]
pub struct Landmarks {
    pub at: u64,
    pub bounds: BoundingBox,
    pub points: [Option<[f32; 2]>; 33],
}

/// A box in pixels of the colour image: (x0, y0) top left, (x1, y1) bottom right.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BoundingBox {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl BoundingBox {
    pub fn area(&self) -> f32 {
        (self.x1 - self.x0).max(0.0) * (self.y1 - self.y0).max(0.0)
    }

    /// Area of the overlap between two boxes.
    pub fn intersection(&self, other: &Self) -> f32 {
        let w = self.x1.min(other.x1) - self.x0.max(other.x0);
        let h = self.y1.min(other.y1) - self.y0.max(other.y0);
        w.max(0.0) * h.max(0.0)
    }
}

/// One object seen in one frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Detection {
    /// What it is, such as "person" or "cup".
    pub label: String,
    /// The detector's confidence, 0 to 1.
    pub confidence: f32,
    pub bbox: BoundingBox,
    /// Distance from the camera in millimetres, or `None` when the depth
    /// camera had no reading there.
    pub distance_mm: Option<u16>,
}

impl Detection {
    pub(crate) fn valid_in(&self, frame: &Frame) -> bool {
        let b = self.bbox;
        (0.0..=1.0).contains(&self.confidence)
            && b.x0 >= 0.
            && b.x0 < b.x1
            && b.x1 <= frame.width as f32
            && b.y0 >= 0.
            && b.y0 < b.y1
            && b.y1 <= frame.height as f32
    }
}

/// Everything detected in one frame. Sent on the bus as `Event::Detections`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Detections {
    /// Frame number, counting up from 0 since the camera started.
    pub frame: u64,
    /// When the frame was captured, in milliseconds since the Unix epoch.
    pub captured_at_ms: u64,
    /// Most confident first.
    pub objects: Vec<Detection>,
}

/// One processed camera frame: the colour picture and what was found in it.
#[derive(Debug)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    /// Packed 8-bit RGB, `width * height * 3` bytes.
    pub rgb: Vec<u8>,
    pub detections: Detections,
    /// When the eyes finished with the frame, in milliseconds since the Unix epoch.
    pub processed_at_ms: u64,
    /// Frames per second the eyes are processing, averaged over the last second.
    pub fps: f32,
    /// Median aligned range at the centre, used for a taught place or calibration target.
    pub centre_mm: Option<u16>,
    /// Aligned millimetres on a four-pixel grid, only in the calibration process.
    pub calibration_depth: Option<Vec<u16>>,
    /// Colour camera intrinsics in pixels, from the SDK.
    pub intrinsics: Option<Intrinsics>,
}

/// Pinhole intrinsics of the colour camera, in pixels of the colour image.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Intrinsics {
    pub fx: f32,
    pub fy: f32,
    pub cx: f32,
    pub cy: f32,
}

impl Intrinsics {
    pub(crate) fn valid(&self) -> bool {
        self.fx.is_finite()
            && self.fx > 0.
            && self.fy.is_finite()
            && self.fy > 0.
            && self.cx.is_finite()
            && self.cy.is_finite()
    }

    /// Angles from the optical axis to pixel (u, v), in degrees: positive to
    /// the right of the axis and above it.
    pub fn angles_deg(&self, u: f32, v: f32) -> (f32, f32) {
        (
            ((u - self.cx) / self.fx).atan().to_degrees(),
            ((self.cy - v) / self.fy).atan().to_degrees(),
        )
    }
}

/// The newest thing the camera has to show.
#[derive(Debug, Clone)]
pub enum Sight {
    /// No picture, and why, such as "camera disabled" or "starting camera".
    NoPicture(String),
    Frame(Arc<Frame>),
}

/// The eyes' end of the frame channel.
pub type SightSender = watch::Sender<Sight>;
/// A reader's end of the frame channel.
pub type SightReceiver = watch::Receiver<Sight>;

/// Creates the channel that carries the latest camera frame.
pub fn sight_channel() -> (SightSender, SightReceiver) {
    watch::channel(Sight::NoPicture("starting".to_owned()))
}

/// Milliseconds since the Unix epoch, now.
pub fn unix_ms() -> u64 {
    // Anchor the media timeline once. NTP jumps must not revive stale observations.
    static EPOCH: std::sync::OnceLock<(std::time::Instant, u64)> = std::sync::OnceLock::new();
    let (base, ms) =
        EPOCH.get_or_init(|| (std::time::Instant::now(), unix_ms_of(SystemTime::now())));
    ms.saturating_add(base.elapsed().as_millis() as u64)
}

/// Milliseconds since the Unix epoch at `time`, or 0 if it is before 1970.
pub fn unix_ms_of(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bbox(x0: f32, y0: f32, x1: f32, y1: f32) -> BoundingBox {
        BoundingBox { x0, y0, x1, y1 }
    }

    #[test]
    fn box_overlap() {
        let a = bbox(0.0, 0.0, 10.0, 10.0);
        assert_eq!(a.area(), 100.0);
        assert_eq!(a.intersection(&bbox(5.0, 5.0, 15.0, 15.0)), 25.0);
        assert_eq!(a.intersection(&bbox(20.0, 20.0, 30.0, 30.0)), 0.0);
    }

    #[test]
    fn pixel_angles_from_intrinsics() {
        let k = Intrinsics {
            fx: 600.0,
            fy: 600.0,
            cx: 640.0,
            cy: 360.0,
        };
        assert_eq!(k.angles_deg(640.0, 360.0), (0.0, 0.0));
        let (pan, tilt) = k.angles_deg(1240.0, 960.0);
        assert!((pan - 45.0).abs() < 1e-4, "{pan}");
        assert!((tilt + 45.0).abs() < 1e-4, "{tilt}");
        let (pan, tilt) = k.angles_deg(40.0, 0.0);
        assert!(pan < -44.9 && tilt > 30.0);
    }

    #[test]
    fn detections_serialise() {
        let d = Detection {
            label: "cup".into(),
            confidence: 0.5,
            bbox: bbox(1.0, 2.0, 3.0, 4.0),
            distance_mm: None,
        };
        let json = serde_json::to_string(&d).unwrap();
        assert_eq!(
            json,
            r#"{"label":"cup","confidence":0.5,"bbox":{"x0":1.0,"y0":2.0,"x1":3.0,"y1":4.0},"distance_mm":null}"#
        );
    }
}
