//! Exercise real turn boundaries and cancellation without devices, credentials or network.
use std::time::Duration;

use anyhow::Result;
use kepler_core::{
    Bus, Dialogue, EarsConfig, Intelligence, Speech, Supervisor, Transcription, commands,
    voice_channel,
};
use tokio::io::AsyncWriteExt;
use tokio::sync::{mpsc, watch};

struct Fake;

impl Transcription for Fake {
    async fn transcribe(&self, wav: Vec<u8>) -> Result<String> {
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(&wav[8..16], b"WAVEfmt ");
        assert_eq!(&wav[24..28], &16000u32.to_le_bytes());
        assert_eq!(&wav[40..44], &((wav.len() - 44) as u32).to_le_bytes());
        Ok("Hello".into())
    }
}

impl Intelligence for Fake {
    async fn reply(&self, _: &str, history: &[(String, String)], question: &str) -> Result<String> {
        assert_eq!(question, "Hello");
        Ok(format!("Answer {}", history.len() + 1))
    }
}

impl Speech for Fake {
    async fn speech(&self, text: &str) -> Result<Vec<u8>> {
        Ok(text.as_bytes().to_vec())
    }
}

#[tokio::test]
async fn microphone_to_speaker_with_spoken_interruption() {
    let bus = Bus::new(1);
    let mut parts = Supervisor::new(bus.clone());
    let (ask, questions) = commands();
    let (say, speech) = commands();
    let (input, events) = voice_channel();
    let (playback, mut playing) = watch::channel(false);
    let (heard, mut observed) = mpsc::channel(1);
    let (mut microphone, stream) = tokio::io::duplex(640);
    let listener = playing.clone();
    let stop = bus.clone();
    parts.spawn("ears", async move {
        let config = EarsConfig {
            barge_in: true,
            ..Default::default()
        };
        tokio::select! {
            _ = stop.stopped() => Ok(()),
            result = ears::capture(stream, &config, input, listener) => result,
        }
    });
    parts.spawn(
        "brain",
        brain::run(bus.clone(), "K".into(), Fake, questions),
    );
    parts.spawn(
        "mouth",
        mouth::run_with_player(bus.clone(), Fake, speech, playback, move |wav| {
            let heard = heard.clone();
            async move {
                let first = wav == b"Answer 1";
                heard.send(wav).await.unwrap();
                if first {
                    // A second turn can run only if the first playback is cancelled.
                    std::future::pending::<()>().await;
                }
                Ok(())
            }
        }),
    );
    parts.spawn(
        "dialogue",
        Dialogue {
            ask,
            say: Some(say),
        }
        .listen(bus, Fake, events),
    );
    let exercise = async {
        for n in 1..=2 {
            microphone
                .write_all(&2000i16.to_le_bytes().repeat(320 * 25))
                .await?;
            microphone.write_all(&vec![0; 640 * 35]).await?;
            assert_eq!(
                observed.recv().await.unwrap(),
                format!("Answer {n}").as_bytes()
            );
            assert_eq!(*playing.borrow(), n == 1);
        }
        playing.wait_for(|active| !active).await.unwrap();
        Ok(())
    };
    tokio::time::timeout(Duration::from_secs(3), parts.run(exercise))
        .await
        .unwrap()
        .unwrap();
}
