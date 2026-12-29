use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::Error;

/// Recorded independently of the active port assignments.
#[derive(Debug, Clone, Deserialize, Default, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct Devices {
    pub neck_serial: String,
    pub laser_serial: String,
    pub camera_serial: String,
}

impl Devices {
    fn matches(path: &str, serial: &str) -> bool {
        !serial.is_empty()
            && serial.bytes().all(|c| c.is_ascii_alphanumeric())
            && path == format!("/dev/serial/by-id/usb-1a86_USB_Single_Serial_{serial}-if00")
    }

    pub fn neck_matches(&self, path: &str) -> bool {
        Self::matches(path, &self.neck_serial)
    }

    pub fn laser_matches(&self, path: &str) -> bool {
        Self::matches(path, &self.laser_serial) && !self.neck_matches(path)
    }
}

/// Kepler's settings, loaded from `config/kepler.toml`.
#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// The robot's name.
    pub name: String,
    /// Default log filter, e.g. "info". `RUST_LOG` overrides it.
    #[serde(default = "default_log_level")]
    pub log_level: String,
    /// How many events the bus buffers per receiver.
    #[serde(default = "default_bus_capacity")]
    pub bus_capacity: usize,
    #[serde(default)]
    pub devices: Devices,
    /// Camera and object detector settings.
    #[serde(default)]
    pub eyes: EyesConfig,
    #[serde(default)]
    pub ears: EarsConfig,
    /// Speaker output for spoken replies.
    #[serde(default)]
    pub mouth: MouthConfig,
    /// Absent until the head is assembled and measured.
    pub neck: Option<crate::NeckConfig>,
    #[serde(default)]
    pub laser: crate::LaserConfig,
    /// Web page settings.
    #[serde(default)]
    pub screen: ScreenConfig,
    #[serde(default)]
    pub openai: OpenAiConfig,
    /// Live voice sessions (OpenAI GPT-Live over WebSocket).
    #[serde(default)]
    pub live: LiveConfig,
    #[serde(default)]
    pub follow: FollowConfig,
    #[serde(default)]
    pub assistant: AssistantConfig,
    pub speaker: Option<SpeakerConfig>,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct AssistantConfig {
    pub memory_dir: Option<PathBuf>,
    pub monitor_port: Option<u16>,
    pub personality: Option<String>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SpeakerConfig {
    pub model: String,
    pub samples: Vec<String>,
    pub threshold: f32,
}

/// Microphone input is opened only in voice mode.
#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct EarsConfig {
    pub device: String,
    /// RMS amplitude of 16-bit samples.
    pub threshold: u16,
    pub silence_ms: u16,
    /// Keep listening during playback. Requires acoustic echo isolation.
    pub barge_in: bool,
    /// Channels the capture device delivers, e.g. 6 for the ReSpeaker 4 Mic
    /// Array on `hw:CARD=ArrayUAC10,DEV=0`.
    pub channels: u8,
    /// The channel to keep, counted from 0. On the ReSpeaker, channel 0 is
    /// the processed (beamformed, echo-cancelled) signal.
    pub channel: u8,
    /// Software gain on that channel, 1–64, applied before speech detection
    /// and transcription (`threshold` is compared after it). For quiet
    /// inputs without a mixer control.
    pub gain: f32,
    /// Speech must also be this many times louder than the background level,
    /// which is tracked continuously. 0 disables it (fixed `threshold` only).
    pub noise_ratio: f32,
    /// How the start and end of speech are found: `loudness` (`threshold`,
    /// `noise_ratio`) or `silero` (Silero VAD on the CPU; needs the ears
    /// `silero` cargo feature, `vad_model` and ONNX Runtime).
    pub detector: SpeechDetector,
    /// Silero VAD ONNX file.
    pub vad_model: String,
    /// Silero speech probability that starts speech, 0.1–0.95. Speech
    /// continues while the probability stays above this minus 0.15.
    pub vad_threshold: f32,
    /// ONNX Runtime library to load for `silero`. Empty: `ORT_DYLIB_PATH`,
    /// else the system `libonnxruntime.so`.
    pub onnxruntime: String,
    /// Audio kept from before speech starts, so the first word is not cut.
    pub pre_roll_ms: u16,
    /// Clips with less speech than this are dropped.
    pub min_speech_ms: u16,
    /// How the four raw microphones sit relative to the head, to turn toward
    /// a voice. Not set: the direction is only logged.
    pub voice_direction: Option<VoiceDirection>,
}

/// Mounting of the microphone array, measured from logged voice directions.
#[derive(Debug, Clone, Copy, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct VoiceDirection {
    /// Measured angle of a voice straight ahead, in degrees.
    pub ahead_deg: f32,
    /// The measured angle falls when the voice moves to Kepler's right.
    pub reversed: bool,
    /// The array turns with the head instead of standing on the base.
    pub on_head: bool,
}

impl VoiceDirection {
    /// Degrees to the right of the array's front, -180 to 180.
    pub fn bearing(self, measured: f32) -> f32 {
        let d = measured - self.ahead_deg;
        let d = if self.reversed { -d } else { d };
        (d + 180.).rem_euclid(360.) - 180.
    }
}

/// How the ears find speech in the microphone signal.
#[derive(Debug, Default, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SpeechDetector {
    /// Frame loudness against `threshold` (and the background, with `noise_ratio`).
    #[default]
    Loudness,
    /// Silero VAD speech probability.
    Silero,
}

/// Spoken replies are played with `aplay`.
#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct MouthConfig {
    /// ALSA playback device, e.g. `plughw:CARD=ArrayUAC10,DEV=0`.
    pub device: String,
    /// Software gain, 0.01–1.0, for outputs without a mixer control.
    pub volume: f32,
    /// Extra gain, 1–8, for quiet speakers, applied with the volume;
    /// samples clip at full scale. OpenAI speech peaks about 8 dB below
    /// full scale, so about 2.2 uses the whole range.
    pub gain: f32,
}

impl Default for MouthConfig {
    fn default() -> Self {
        Self {
            device: "default".into(),
            volume: 1.0,
            gain: 1.0,
        }
    }
}

impl Default for EarsConfig {
    fn default() -> Self {
        Self {
            device: "default".into(),
            threshold: 600,
            silence_ms: 700,
            barge_in: false,
            channels: 1,
            channel: 0,
            gain: 1.0,
            noise_ratio: 0.0,
            detector: SpeechDetector::Loudness,
            vad_model: "models/silero_vad/silero_vad.onnx".into(),
            vad_threshold: 0.5,
            onnxruntime: String::new(),
            pre_roll_ms: 300,
            min_speech_ms: 400,
            voice_direction: None,
        }
    }
}

/// Selects preprocessing, class numbering and the corresponding ONNX file.
#[derive(Debug, Default, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DetectorKind {
    #[default]
    DfineS,
    RfDetrSmall,
}

impl DetectorKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::DfineS => "dfine_s",
            Self::RfDetrSmall => "rf_detr_small",
        }
    }
}

impl EyesConfig {
    pub fn model_path(&self) -> &Path {
        match self.detector {
            DetectorKind::DfineS => &self.model,
            DetectorKind::RfDetrSmall => &self.rf_detr_model,
        }
    }
}

/// Settings for the `eyes` part.
#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct EyesConfig {
    pub detector: DetectorKind,
    pub rf_detr_model: PathBuf,
    /// Colour stream mode. The closest mode the camera supports is used.
    pub colour_width: u32,
    pub colour_height: u32,
    /// Depth stream mode. The closest mode the camera supports is used.
    pub depth_width: u32,
    pub depth_height: u32,
    /// Frame rate for both streams.
    pub fps: u32,
    /// D-FINE-S ONNX model. Kept for compatibility with existing configs.
    pub model: PathBuf,
    /// Objects below this confidence (0 to 1) are ignored.
    pub min_confidence: f32,
}

impl Default for EyesConfig {
    fn default() -> Self {
        Self {
            colour_width: 1280,
            colour_height: 720,
            depth_width: 848,
            depth_height: 480,
            fps: 30,
            detector: DetectorKind::DfineS,
            rf_detr_model: PathBuf::from("models/rfdetr_small_coco/model.onnx"),
            model: PathBuf::from("models/dfine_s_coco/model.onnx"),
            min_confidence: 0.5,
        }
    }
}

/// Settings for the `screen` part.
#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct ScreenConfig {
    /// Address and port the web page is served on.
    pub address: SocketAddr,
    /// JPEG quality of the live picture, 1 to 100.
    pub jpeg_quality: u8,
}

impl Default for ScreenConfig {
    fn default() -> Self {
        Self {
            address: SocketAddr::from(([127, 0, 0, 1], 8080)),
            jpeg_quality: 75,
        }
    }
}

fn default_log_level() -> String {
    "info".to_owned()
}

fn default_bus_capacity() -> usize {
    64
}

impl Config {
    /// Reads and parses a config file.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, Error> {
        let path = path.as_ref();
        let text = std::fs::read_to_string(path).map_err(|source| Error::ConfigRead {
            path: path.to_owned(),
            source,
        })?;
        let config: Self = toml::from_str(&text).map_err(|source| Error::ConfigParse {
            path: path.to_owned(),
            source,
        })?;
        config.validate()?;
        Ok(config)
    }
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct OpenAiConfig {
    pub model: String,
    pub speech_model: String,
    pub transcription_model: String,
    /// Optional context for transcription, e.g. the languages spoken. Short
    /// clips are otherwise sometimes transcribed in the wrong language or
    /// script. Empty sends none.
    pub transcription_prompt: String,
    pub voice: String,
}

#[derive(Debug, Default, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LiveBackend {
    #[default]
    Openai,
    Gemini,
}

/// A live voice session: audio streams both ways and the model takes turns
/// by itself.
#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct LiveConfig {
    /// Who listens, sees and speaks.
    pub backend: LiveBackend,
    pub gemini_model: String,
    pub gemini_voice: String,
    pub watch: WatchMode,
    pub watch_max_usd_per_hour: f64,
    pub watch_speak: bool,
    pub frame_hands: bool,
    pub base_id: String,
    /// GPT-Live model, e.g. `gpt-live-1.1`.
    pub model: String,
    pub voice: String,
    /// Session instructions. Empty: a short default built from the name.
    pub instructions: String,
    /// Close the session after this many seconds without speech, 5–600.
    pub idle_secs: u16,
    /// Keep the microphone open while Kepler speaks, relying on the
    /// device's echo cancellation. Off: the microphone is muted meanwhile.
    pub barge_in: bool,
    /// Backend model for questions the live model hands off (Responses
    /// delegation), e.g. `gpt-6-luna`. Empty: client delegation, where
    /// nothing answers a hand-off.
    pub delegate_model: String,
    /// Include local object labels and image-relative positions in live
    /// automatic camera notes.
    pub object_notes: bool,
    /// Allow a delegated look to send a single colour frame to OpenAI.
    pub look: bool,
    /// Share live colour only during an active companion conversation.
    pub video: bool,
    /// Enable local owner matching in the companion demo (requires feature owner).
    pub owner_recognition: bool,
    /// Reasoning effort for the backend model: `none`, `low`, ... `none`
    /// answers fastest. Empty: the model's default.
    pub delegate_effort: String,
    /// How early Kepler replies: `low`, `medium` or `high`. Empty: default.
    pub speech_eagerness: String,
}
#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum WatchMode {
    Off,
    Session,
    Always,
}

/// What follow-me does when more than one person is in view.
#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MultiPerson {
    /// Keep the person already followed (the detection closest to the last
    /// target in position and depth); with no target yet, the nearest one.
    #[default]
    KeepTarget,
    /// Hold still until only one person is in view.
    Hold,
}

/// Follow-me target choice.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct FollowConfig {
    pub multi_person: MultiPerson,
}

impl Default for LiveConfig {
    fn default() -> Self {
        Self {
            backend: LiveBackend::Openai,
            gemini_model: "gemini-live-1".into(),
            gemini_voice: "Kore".into(),
            watch: WatchMode::Off,
            frame_hands: false,
            base_id: "fixed".into(),
            watch_max_usd_per_hour: 0.15,
            watch_speak: false,
            model: "gpt-live-1.1".into(),
            voice: "marin".into(),
            instructions: String::new(),
            idle_secs: 30,
            barge_in: false,
            delegate_model: "gpt-6-luna".into(),
            object_notes: true,
            look: false,
            video: false,
            owner_recognition: false,
            delegate_effort: "none".into(),
            speech_eagerness: "high".into(),
        }
    }
}

impl Default for OpenAiConfig {
    fn default() -> Self {
        Self {
            model: "gpt-4.1-mini".into(),
            speech_model: "gpt-4o-mini-tts".into(),
            transcription_model: "gpt-transcribe".into(),
            transcription_prompt: String::new(),
            voice: "coral".into(),
        }
    }
}

impl Config {
    pub fn validate(&self) -> Result<(), Error> {
        self.laser.validate(self.neck.as_ref())?;
        if !self.laser.device.is_empty() && !self.devices.laser_matches(&self.laser.device) {
            return Err(Error::InvalidConfig(
                "laser port must match the registered laser adapter",
            ));
        }
        if let Some(neck) = &self.neck
            && !self.devices.neck_serial.is_empty()
            && !self.devices.neck_matches(&neck.device)
        {
            return Err(Error::InvalidConfig(
                "neck port must match the registered neck adapter",
            ));
        }
        use Error::InvalidConfig;
        if self.assistant.monitor_port == Some(0)
            || self
                .assistant
                .memory_dir
                .as_ref()
                .is_some_and(|p| p.as_os_str().is_empty())
            || self
                .assistant
                .personality
                .as_ref()
                .is_some_and(|s| s.trim().is_empty() || s.len() > 1000)
        {
            return Err(InvalidConfig("invalid assistant settings"));
        }
        if let Some(s) = &self.speaker
            && (s.model.trim().is_empty()
                || !(2..=8).contains(&s.samples.len())
                || s.samples.iter().any(|v| v.trim().is_empty())
                || !(0.1..=1.).contains(&s.threshold))
        {
            return Err(InvalidConfig(
                "speaker requires model, 2–8 reference samples and threshold 0.1–1",
            ));
        }
        if self.name.trim().is_empty() {
            return Err(InvalidConfig("name cannot be blank"));
        }
        if !(1..=65536).contains(&self.bus_capacity) {
            return Err(InvalidConfig("bus_capacity must be 1–65536"));
        }
        if self.mouth.device.trim().is_empty()
            || !(0.01..=1.0).contains(&self.mouth.volume)
            || !(1.0..=8.0).contains(&self.mouth.gain)
        {
            return Err(InvalidConfig(
                "mouth requires a device, volume 0.01–1.0 and gain 1–8",
            ));
        }
        if self.ears.device.trim().is_empty()
            || !(1..=32767).contains(&self.ears.threshold)
            || !(200..=3000).contains(&self.ears.silence_ms)
            || !(1..=8).contains(&self.ears.channels)
            || self.ears.channel >= self.ears.channels
            || !(1.0..=64.0).contains(&self.ears.gain)
            || !(self.ears.noise_ratio == 0.0 || (1.5..=10.0).contains(&self.ears.noise_ratio))
            || !(0.1..=0.95).contains(&self.ears.vad_threshold)
            || self.ears.vad_model.trim().is_empty()
            || self.ears.pre_roll_ms > 1000
            || self.ears.min_speech_ms > 3000
        {
            return Err(InvalidConfig(
                "ears requires a device, threshold 1–32767, silence_ms 200–3000, channels 1–8, a channel below channels, gain 1–64, noise_ratio 0 or 1.5–10, vad_threshold 0.1–0.95, a vad_model, pre_roll_ms up to 1000 and min_speech_ms up to 3000",
            ));
        }
        if self.live.look && self.live.delegate_model.trim().is_empty() {
            return Err(InvalidConfig("live.look requires a delegate_model"));
        }
        if !matches!(
            self.live.delegate_effort.as_str(),
            "" | "none" | "low" | "medium" | "high" | "xhigh" | "max"
        ) || !matches!(
            self.live.speech_eagerness.as_str(),
            "" | "low" | "medium" | "high"
        ) {
            return Err(InvalidConfig(
                "live.delegate_effort or live.speech_eagerness has an unknown value",
            ));
        }
        if self
            .ears
            .voice_direction
            .is_some_and(|v| !v.ahead_deg.is_finite())
        {
            return Err(InvalidConfig("ears.voice_direction needs a finite angle"));
        }
        if !self.live.watch_max_usd_per_hour.is_finite() || self.live.watch_max_usd_per_hour < 0. {
            return Err(InvalidConfig("invalid live.watch_max_usd_per_hour"));
        }
        if self.live.model.trim().is_empty()
            || self.live.voice.trim().is_empty()
            || !(5..=600).contains(&self.live.idle_secs)
        {
            return Err(InvalidConfig(
                "live requires a model, a voice and idle_secs 5–600",
            ));
        }
        if let Some(neck) = &self.neck {
            neck.validate()?;
        }
        let eyes = &self.eyes;
        if eyes.model_path().as_os_str().is_empty() {
            return Err(InvalidConfig("selected detector needs an ONNX path"));
        }
        if [
            eyes.colour_width,
            eyes.colour_height,
            eyes.depth_width,
            eyes.depth_height,
            eyes.fps,
        ]
        .iter()
        .any(|&value| !(1..=65535).contains(&value))
        {
            return Err(InvalidConfig("camera dimensions and fps must be 1–65535"));
        }
        if !(0.0..=1.0).contains(&eyes.min_confidence) {
            return Err(InvalidConfig("eyes.min_confidence must be 0–1"));
        }
        if !(1..=100).contains(&self.screen.jpeg_quality) {
            return Err(InvalidConfig("screen.jpeg_quality must be 1–100"));
        }
        if [
            &self.openai.model,
            &self.openai.speech_model,
            &self.openai.transcription_model,
            &self.openai.voice,
        ]
        .iter()
        .any(|s| s.trim().is_empty())
        {
            return Err(InvalidConfig("OpenAI models and voice cannot be blank"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn look_requires_explicit_opt_in_and_responses_delegation() {
        assert!(!LiveConfig::default().look);
        let mut config: Config = toml::from_str("name = 'K'\n[live]\nlook = true").unwrap();
        assert!(config.live.look);
        config.validate().unwrap();
        config.live.delegate_model.clear();
        assert!(config.validate().is_err());
    }

    #[test]
    fn example_config_parses() {
        let text = include_str!("../../../config/kepler.example.toml");
        let config: Config = toml::from_str(text).unwrap();
        assert_eq!(config.name, "Kepler");
        assert!(config.bus_capacity > 0);
        // The example documents the defaults.
        assert_eq!(config.eyes, EyesConfig::default());
        assert_eq!(config.ears, EarsConfig::default());
        assert_eq!(config.screen, ScreenConfig::default());
        assert_eq!(config.openai, OpenAiConfig::default());
        config.validate().unwrap();
    }

    #[test]
    fn defaults_apply() {
        let config: Config = toml::from_str(r#"name = "K""#).unwrap();
        assert_eq!(config.log_level, "info");
        assert_eq!(config.bus_capacity, 64);
        assert_eq!(config.screen.address.to_string(), "127.0.0.1:8080");
        assert_eq!(config.eyes.min_confidence, 0.5);
    }

    #[test]
    fn partial_sections_keep_other_defaults() {
        let config: Config = toml::from_str(
            "name = \"K\"\n[screen]\naddress = \"127.0.0.1:9000\"\n[eyes]\nfps = 15\n",
        )
        .unwrap();
        assert_eq!(config.screen.address.port(), 9000);
        assert_eq!(config.screen.jpeg_quality, 75);
        assert_eq!(config.eyes.fps, 15);
        assert_eq!(config.eyes.colour_width, 1280);
    }

    #[test]
    fn respeaker_capture_and_mouth_settings() {
        let config: Config = toml::from_str(
            "name = \"K\"\n[ears]\ndevice = \"hw:CARD=ArrayUAC10,DEV=0\"\nchannels = 6\nchannel = 0\n[mouth]\ndevice = \"plughw:CARD=ArrayUAC10,DEV=0\"\nvolume = 0.4\n",
        )
        .unwrap();
        config.validate().unwrap();
        assert_eq!((config.ears.channels, config.ears.channel), (6, 0));
        assert_eq!(config.ears.silence_ms, 700);
        assert_eq!(config.mouth.volume, 0.4);
        let default: Config = toml::from_str("name = \"K\"").unwrap();
        assert_eq!(default.mouth, MouthConfig::default());
        assert_eq!((default.ears.channels, default.ears.channel), (1, 0));
        assert_eq!(default.ears.detector, SpeechDetector::Loudness);
        assert_eq!(default.live, LiveConfig::default());
        assert_eq!(
            (
                default.live.model.as_str(),
                default.live.idle_secs,
                default.live.barge_in
            ),
            ("gpt-live-1.1", 30, false)
        );
        assert_eq!(default.live.delegate_model, "gpt-6-luna");
        assert_eq!(default.follow.multi_person, MultiPerson::KeepTarget);
        let hold: Config =
            toml::from_str("name = \"K\"\n[follow]\nmulti_person = \"hold\"\n").unwrap();
        assert_eq!(hold.follow.multi_person, MultiPerson::Hold);
        assert!(
            toml::from_str::<Config>("name = \"K\"\n[follow]\nmulti_person = \"any\"\n").is_err()
        );
        let vad: Config = toml::from_str(
            "name = \"K\"\n[ears]\ndetector = \"silero\"\npre_roll_ms = 300\nsilence_ms = 800\nmin_speech_ms = 400\n",
        )
        .unwrap();
        vad.validate().unwrap();
        assert_eq!(vad.ears.detector, SpeechDetector::Silero);
        assert_eq!(
            (
                vad.ears.pre_roll_ms,
                vad.ears.silence_ms,
                vad.ears.min_speech_ms
            ),
            (300, 800, 400)
        );
    }

    #[test]
    fn missing_file_is_an_error() {
        assert!(matches!(
            Config::load("does/not/exist.toml"),
            Err(Error::ConfigRead { .. })
        ));
    }

    #[test]
    fn rejects_invalid_settings() {
        for setting in [
            "bus_capacity=0",
            "[ears]\nthreshold=0",
            "[ears]\nsilence_ms=10",
            "[ears]\nchannels=6\nchannel=6",
            "[ears]\nchannels=0\nchannel=0",
            "[mouth]\nvolume=0",
            "[ears]\ngain=0.5",
            "[ears]\ngain=100",
            "[ears]\nnoise_ratio=1",
            "[ears]\nnoise_ratio=20",
            "[ears]\nvad_threshold=1",
            "[ears]\nvad_model=''",
            "[ears]\npre_roll_ms=2000",
            "[ears]\nmin_speech_ms=5000",
            "[mouth]\nvolume=1.5",
            "[mouth]\ngain=0.5",
            "[mouth]\ngain=10",
            "[live]\nidle_secs=2",
            "[live]\nmodel=''",
            "[live]\nvoice=' '",
            "[mouth]\ndevice=' '",
            "[openai]\ntranscription_model=''",
            "[screen]\njpeg_quality=101",
            "[eyes]\nfps=0",
            "[eyes]\ncolour_width=0",
            "[eyes]\nmin_confidence=nan",
            "[openai]\nvoice=''",
        ] {
            let config: Config = toml::from_str(&format!("name='K'\n{setting}")).unwrap();
            assert!(config.validate().is_err(), "{setting}");
        }
        assert!(toml::from_str::<Config>("name='K'\n[ears]\ndetector='energy'").is_err());
    }

    #[test]
    fn switching_detector_keeps_existing_model_overrides() {
        let mut config: Config = toml::from_str("name='K'\n[eyes]\nmodel='local.onnx'").unwrap();
        assert_eq!(config.eyes.detector, DetectorKind::DfineS);
        assert_eq!(config.eyes.model_path(), Path::new("local.onnx"));
        config =
            toml::from_str("name='K'\n[eyes]\ndetector='rf_detr_small'\nrf_detr_model='rf.onnx'")
                .unwrap();
        assert_eq!(config.eyes.detector, DetectorKind::RfDetrSmall);
        assert_eq!(config.eyes.model_path(), Path::new("rf.onnx"));
        assert!(toml::from_str::<Config>("name='K'\n[eyes]\ndetector='unknown'").is_err());
    }
}
