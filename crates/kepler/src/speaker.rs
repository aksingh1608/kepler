//! Optional local speaker check before any utterance is submitted for transcription.
use anyhow::{Result, ensure};
use kepler_core::{Config, Transcription};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

#[derive(Clone, Default)]
pub struct Gate {
    #[cfg(feature = "speaker-id")]
    recognizer: Option<Arc<Recognizer>>,
    last_match: Arc<AtomicU64>,
    enabled: bool,
}

impl Gate {
    pub fn load(config: &Config) -> Result<Self> {
        let Some(settings) = &config.speaker else {
            return Ok(Self::default());
        };
        #[cfg(not(feature = "speaker-id"))]
        {
            let _ = settings;
            anyhow::bail!("speaker configured, rebuild with --features speaker-id");
        }
        #[cfg(feature = "speaker-id")]
        Ok(Self {
            recognizer: Some(Arc::new(Recognizer::load(settings)?)),
            enabled: true,
            ..Default::default()
        })
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }
    pub fn may_announce(&self, now: u64) -> bool {
        let matched = self.last_match.load(Ordering::Acquire);
        !self.enabled || (matched != 0 && now.abs_diff(matched) < 60_000)
    }

    pub fn matched_this_visit(&self) -> bool {
        self.last_match.load(Ordering::Acquire) != 0
    }

    pub fn session(&self) -> Self {
        Self {
            last_match: Default::default(),
            ..self.clone()
        }
    }

    async fn accepts(&self, wav: &[u8]) -> Result<bool> {
        if !self.enabled {
            return Ok(true);
        }
        self.last_match.store(0, Ordering::Release);
        ensure!(wav.len() > 44, "empty microphone recording");
        #[cfg(feature = "speaker-id")]
        if let Some(model) = self.recognizer.clone() {
            let samples: Vec<_> = wav[44..]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| f32::from(i16::from_le_bytes([pair[0], pair[1]])) / 32768.)
                .collect();
            let matched = tokio::task::spawn_blocking(move || model.matches(&samples)).await??;
            if matched {
                self.last_match
                    .store(kepler_core::unix_ms(), Ordering::Release);
            }
            return Ok(matched);
        }
        Ok(false)
    }
}

pub struct Checked<T>(pub Gate, pub T);

impl<T: Transcription> Transcription for Checked<T> {
    async fn transcribe(&self, wav: Vec<u8>) -> Result<String> {
        if !self.0.accepts(&wav).await? {
            return Ok(String::new());
        }
        self.1.transcribe(wav).await
    }
}

#[cfg(feature = "speaker-id")]
use anyhow::Context;
#[cfg(feature = "speaker-id")]
use sherpa_onnx::{SpeakerEmbeddingExtractor, SpeakerEmbeddingExtractorConfig, Wave};

#[cfg(feature = "speaker-id")]
struct Recognizer {
    extractor: SpeakerEmbeddingExtractor,
    references: Vec<Vec<f32>>,
    threshold: f32,
}

#[cfg(feature = "speaker-id")]
impl Recognizer {
    fn load(config: &kepler_core::SpeakerConfig) -> Result<Self> {
        ensure!(
            std::path::Path::new(&config.model).is_file(),
            "speaker model missing"
        );
        let extractor = SpeakerEmbeddingExtractor::create(&SpeakerEmbeddingExtractorConfig {
            model: Some(config.model.clone()),
            ..Default::default()
        })
        .context("loading speaker model")?;
        let mut model = Self {
            extractor,
            references: vec![],
            threshold: config.threshold,
        };
        for path in &config.samples {
            let wave = Wave::read(path).context("cannot read reference recording")?;
            ensure!(
                wave.sample_rate() == 16000 && (48_000..=480_000).contains(&wave.num_samples()),
                "expected 3–30 seconds of 16 kHz mono reference speech"
            );
            model.references.push(model.embedding(wave.samples())?);
        }
        Ok(model)
    }

    fn embedding(&self, samples: &[f32]) -> Result<Vec<f32>> {
        ensure!(
            samples.iter().all(|v| v.is_finite()) && samples.iter().any(|v| v.abs() > 0.01),
            "insufficient speech"
        );
        let stream = self.extractor.create_stream().context("speaker stream")?;
        stream.accept_waveform(16000, samples);
        stream.input_finished();
        ensure!(self.extractor.is_ready(&stream), "need more speech");
        let mut embedding = self
            .extractor
            .compute(&stream)
            .context("speaker inference failed")?;
        let norm = embedding.iter().map(|x| x * x).sum::<f32>().sqrt();
        ensure!(norm.is_finite() && norm > 0., "invalid voice embedding");
        for x in &mut embedding {
            *x /= norm
        }
        Ok(embedding)
    }

    fn matches(&self, samples: &[f32]) -> Result<bool> {
        if samples.len() < 16000 {
            return Ok(false);
        }
        Ok(self.score(samples)? >= self.threshold)
    }

    fn score(&self, samples: &[f32]) -> Result<f32> {
        let query = self.embedding(samples)?;
        let score = self
            .references
            .iter()
            .map(|reference| {
                reference
                    .iter()
                    .zip(&query)
                    .map(|(a, b)| a * b)
                    .sum::<f32>()
            })
            .sum::<f32>()
            / self.references.len() as f32;
        Ok(score)
    }
}

#[cfg(feature = "speaker-id")]
pub fn check(config: &Config, path: &str) -> Result<()> {
    let settings = config.speaker.as_ref().context("set [speaker] first")?;
    let model = Recognizer::load(settings)?;
    let wave = Wave::read(path).context("cannot read comparison clip")?;
    ensure!(
        wave.sample_rate() == 16000 && (16000..=480000).contains(&wave.num_samples()),
        "expected 1–30 seconds of 16 kHz mono speech"
    );
    let score = model.score(wave.samples())?;
    println!(
        "Similarity {score:.3}, threshold {:.3}, match {}",
        model.threshold,
        score >= model.threshold
    );
    Ok(())
}

#[test]
fn voice_permission_expires_and_does_not_transfer_to_next_visit() {
    let gate = Gate {
        enabled: true,
        ..Default::default()
    };
    assert!(!gate.may_announce(1000));
    gate.last_match.store(1000, Ordering::Release);
    assert!(gate.may_announce(60000));
    assert!(!gate.session().may_announce(60000));
    assert!(!gate.may_announce(61000));
}

#[cfg(feature = "speaker-id")]
#[test]
#[ignore = "requires local CAMPPlus and SR_DATA/test/3d-speaker public fixtures"]
fn speaker_model_separates_held_out_recordings() {
    let dir = std::env::var("SR_DATA").unwrap();
    let file = |s: &str| format!("{dir}/test/3d-speaker/{s}_16k.wav");
    let recognizer = Recognizer::load(&kepler_core::SpeakerConfig {
        model: concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../models/speaker/campplus.onnx"
        )
        .into(),
        samples: vec![file("speaker1_a_en"), file("speaker1_a_cn")],
        threshold: 0.35,
    })
    .unwrap();
    for (sample, expected) in [
        ("speaker1_b_en", true),
        ("speaker2_a_en", false),
        ("speaker2_a_cn", false),
    ] {
        let wave = Wave::read(&file(sample)).unwrap();
        assert_eq!(
            recognizer.matches(wave.samples()).unwrap(),
            expected,
            "{sample}"
        );
    }
    assert!(!recognizer.matches(&[0.0; 4000]).unwrap());
}

#[tokio::test]
async fn rejected_speech_never_reaches_provider() {
    struct Never;
    impl Transcription for Never {
        async fn transcribe(&self, _: Vec<u8>) -> Result<String> {
            panic!("unexpected upload")
        }
    }
    let gate = Gate {
        enabled: true,
        ..Default::default()
    };
    gate.last_match.store(1, Ordering::Release);
    let provider = Checked(gate.clone(), Never);
    assert!(provider.transcribe(vec![0; 100]).await.unwrap().is_empty());
    assert!(!gate.may_announce(2));
}
