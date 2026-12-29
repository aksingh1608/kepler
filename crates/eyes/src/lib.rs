//! The `eyes` part of Kepler: runs the depth camera and the object detector
//! all the time, puts each frame's detections on the bus and shares the
//! newest frame through the sight channel.
//!
//! The camera and GPU code is behind the `detect` feature (the kepler
//! binary's `jetson` feature). Without it the part only logs
//! "camera disabled", so Kepler still runs on the laptop.

mod dedupe;
pub mod detector;
#[cfg(feature = "owner")]
pub mod owner;
pub mod person;
#[cfg(feature = "owner")]
pub mod pose;
#[cfg(feature = "detect")]
pub use live::{camera, detector as tensorrt, preview};
#[cfg(feature = "detect")]
mod live;

use std::sync::Arc;

use kepler_core::{Bus, Config, SightSender};

pub use dedupe::remove_duplicates;

// The camera and comparison examples use image directly.
#[cfg(any(feature = "orbbec", feature = "onnx-test"))]
use image as _;
#[cfg(feature = "onnx-test")]
use ort as _;
// Only the detect_test example uses this one.
#[cfg(feature = "detect")]
use font8x8 as _;

/// Name used in logs.
pub const NAME: &str = "eyes";

/// Starts the part and runs until shutdown.
pub async fn run(bus: Bus, config: Arc<Config>, sight: SightSender) -> anyhow::Result<()> {
    #[cfg(feature = "detect")]
    {
        live::run(bus, config, sight).await
    }
    #[cfg(not(feature = "detect"))]
    {
        let _ = config;
        sight.send_replace(kepler_core::Sight::NoPicture(
            "camera disabled: this build has no camera support (on the Jetson, build with --features jetson)".into(),
        ));
        tracing::info!("{NAME}: camera disabled (build with --features jetson on the Jetson)");
        kepler_core::idle_until_shutdown(NAME, &bus).await;
        Ok(())
    }
}
