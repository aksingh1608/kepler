//! Typed and spoken turns share one brain and the same cancellable speech queue.
use anyhow::{Context, Result};
use tokio::sync::mpsc;

use crate::{Bus, Commands};

pub trait Transcription: Send + Sync {
    fn transcribe(&self, wav: Vec<u8>) -> impl Future<Output = Result<String>> + Send;
}

pub enum VoiceEvent {
    /// Speech onset or an explicit stop from the operator.
    Interrupt,
    /// One complete recording, including the WAV header.
    Utterance(Vec<u8>),
}

pub type VoiceInput = mpsc::Sender<VoiceEvent>;

pub fn voice_channel() -> (VoiceInput, mpsc::Receiver<VoiceEvent>) {
    mpsc::channel(2)
}

pub struct Dialogue {
    pub ask: Commands<String>,
    pub say: Option<Commands<()>>,
}

impl Dialogue {
    pub async fn turn(&self, question: String, on_answer: impl FnOnce(&str)) -> Result<()> {
        let answer = self
            .ask
            .request(question)
            .await
            .context("chat unavailable")?;
        on_answer(&answer);
        if let Some(speech) = &self.say {
            speech.request(answer).await.context("speech unavailable")?;
        }
        Ok(())
    }

    async fn spoken_turn(&self, provider: &impl Transcription, wav: Vec<u8>) -> Result<()> {
        let text = provider
            .transcribe(wav)
            .await
            .context("transcription failed")?;
        if !text.trim().is_empty() {
            self.turn(text, |_| {}).await?;
        }
        Ok(())
    }

    /// Keep receiving onsets while transcribing, thinking or speaking. Dropping
    /// a turn closes its reply channel, cancelling the worker's in-flight future.
    pub async fn listen(
        self,
        bus: Bus,
        provider: impl Transcription,
        events: mpsc::Receiver<VoiceEvent>,
    ) -> Result<()> {
        self.listen_with_idle(bus, provider, events, std::future::pending)
            .await
    }

    /// Idle prompts share the same cancellation and playback boundaries as replies.
    pub async fn listen_with_idle<F: Future<Output = Result<()>> + Send>(
        self,
        bus: Bus,
        provider: impl Transcription,
        mut events: mpsc::Receiver<VoiceEvent>,
        mut idle: impl FnMut() -> F,
    ) -> Result<()> {
        let mut next = None;
        let mut recording = false;
        loop {
            let work = async {
                let Some(wav) = next.take() else {
                    // Interrupt also marks the start of a recording.
                    let delay = if recording { 35 } else { 1 };
                    tokio::time::sleep(std::time::Duration::from_secs(delay)).await;
                    recording = false;
                    return idle().await;
                };
                tracing::info!("transcribing voice input");
                self.spoken_turn(&provider, wav).await
            };
            let event = tokio::select! {
                biased;
                () = bus.stopped() => return Ok(()),
                event = events.recv() => event.context("voice input disconnected")?,
                result = work => {
                    if let Err(error) = result {
                        tracing::warn!("voice turn failed: {error:#}");
                    }
                    continue;
                }
            };
            recording = matches!(event, VoiceEvent::Interrupt);
            next = match event {
                VoiceEvent::Interrupt => None,
                VoiceEvent::Utterance(wav) => Some(wav),
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Worker, commands};
    use std::time::Duration;

    struct Recorder(mpsc::Sender<u8>);

    impl Transcription for Recorder {
        async fn transcribe(&self, wav: Vec<u8>) -> Result<String> {
            self.0.send(wav[0]).await.unwrap();
            match wav[0] {
                1 => std::future::pending().await,
                2 => anyhow::bail!("temporary failure"),
                3 => Ok(" ".into()),
                _ => Ok("hello".into()),
            }
        }
    }

    struct Brain(mpsc::Sender<String>);

    impl Worker<String> for Brain {
        async fn handle(&mut self, text: String) -> Result<String> {
            self.0.send(text).await.unwrap();
            Ok("answer".into())
        }
    }

    #[tokio::test]
    async fn interrupt_then_recover_from_failed_and_empty_transcriptions() {
        let bus = Bus::new(1);
        let (input, events) = voice_channel();
        let (ask, inbox) = commands();
        let (started, mut calls) = mpsc::channel(1);
        let (questions, mut heard) = mpsc::channel(1);
        let brain = tokio::spawn(inbox.serve(bus.clone(), Brain(questions)));
        let session = tokio::spawn(Dialogue { ask, say: None }.listen(
            bus.clone(),
            Recorder(started),
            events,
        ));
        tokio::time::timeout(Duration::from_secs(2), async {
            for id in 1..=4 {
                input.send(VoiceEvent::Utterance(vec![id])).await.unwrap();
                assert_eq!(calls.recv().await, Some(id));
                if id == 1 {
                    input.send(VoiceEvent::Interrupt).await.unwrap();
                }
            }
            assert_eq!(heard.recv().await.as_deref(), Some("hello"));
            bus.shutdown();
            brain.await.unwrap().unwrap();
            session.await.unwrap().unwrap();
            assert!(heard.recv().await.is_none());
        })
        .await
        .unwrap();
    }
}
