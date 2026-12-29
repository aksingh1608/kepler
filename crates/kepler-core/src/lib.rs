//! Shared runtime, component interfaces, dialogue coordination and robot data types.

mod command;
mod config;
mod context;
mod dialogue;
mod error;
mod event;
mod laser;
mod monitor;
pub use laser::{AIM_MM, Calibration, LaserConfig, by_id};
mod neck;
mod room;
mod supervisor;
mod tracking;
mod vision;
pub use monitor::{Card, Monitor};
mod world;
pub use world::{Observation, Scene, World};

pub use command::{Commands, Inbox, Intelligence, Speech, Worker, commands};
pub use config::{
    AssistantConfig, Config, DetectorKind, Devices, EarsConfig, EyesConfig, FollowConfig,
    LiveBackend, LiveConfig, MouthConfig, MultiPerson, OpenAiConfig, ScreenConfig, SpeakerConfig,
    SpeechDetector, VoiceDirection, WatchMode,
};
pub use context::OwnerPresence;
pub use dialogue::{Dialogue, Transcription, VoiceEvent, VoiceInput, voice_channel};
pub use error::Error;
pub use event::{Bus, Event, idle_until_shutdown};
pub use neck::{AxisConfig, NeckConfig};
pub use room::{FollowTarget, Room, RoomStats};
pub use supervisor::Supervisor;
pub use tracking::FollowErrors;
pub use vision::{
    BoundingBox, Detection, Detections, Frame, Intrinsics, Landmarks, Sight, SightReceiver,
    SightSender, sight_channel, unix_ms, unix_ms_of,
};

pub mod faces;
pub mod rates;

/// The commit this program was built from.
pub const fn build_id() -> &'static str {
    env!("KEPLER_BUILD_ID")
}

/// Resolve build identity without loading configuration or opening any device.
pub fn report_build() -> bool {
    if std::env::args().skip(1).eq(["--build-id"]) {
        println!("{}", build_id());
        return true;
    }
    false
}
