//! Point-to-point text commands. One worker, bounded backlog, one reply per request.
use anyhow::{Context, Result, ensure};
use tokio::sync::{mpsc, oneshot};

use crate::Bus;

struct Request<T> {
    text: String,
    reply: oneshot::Sender<Result<T>>,
}

#[derive(Clone)]
pub struct Commands<T>(mpsc::Sender<Request<T>>);
pub struct Inbox<T>(mpsc::Receiver<Request<T>>);

pub fn commands<T>() -> (Commands<T>, Inbox<T>) {
    let (tx, rx) = mpsc::channel(4);
    (Commands(tx), Inbox(rx))
}

impl<T> Commands<T> {
    pub async fn request(&self, text: String) -> Result<T> {
        ensure!(
            !text.trim().is_empty() && text.chars().count() <= 4096,
            "expected 1–4096 characters"
        );
        let (reply, result) = oneshot::channel();
        self.0
            .send(Request { text, reply })
            .await
            .map_err(|_| anyhow::anyhow!("component unavailable"))?;
        result.await.context("component stopped before replying")?
    }
}

impl<T> Inbox<T> {
    /// Handle one request at a time. Dropping the caller cancels pending work.
    pub async fn serve(self, bus: Bus, mut worker: impl Worker<T>) -> Result<()> {
        let mut inbox = self.0;
        let work = async {
            while let Some(Request { text, mut reply }) = inbox.recv().await {
                tokio::select! {
                    biased;
                    _ = reply.closed() => continue,
                    result = worker.handle(text) => { let _ = reply.send(result); }
                }
            }
        };
        tokio::select! {
            biased;
            _ = bus.stopped() => {},
            _ = work => {},
        }
        Ok(())
    }
}

pub trait Worker<T>: Send {
    fn handle(&mut self, text: String) -> impl Future<Output = Result<T>> + Send;
}

/// Language and speech providers have no access to the robot's command queues.
pub trait Intelligence: Send + Sync {
    fn reply(
        &self,
        instructions: &str,
        history: &[(String, String)],
        question: &str,
    ) -> impl Future<Output = Result<String>> + Send;
}

pub trait Speech: Send + Sync {
    /// Return a complete WAV file.
    fn speech(&self, text: &str) -> impl Future<Output = Result<Vec<u8>>> + Send;
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Blocked(mpsc::Sender<()>);

    impl Worker<()> for Blocked {
        async fn handle(&mut self, _: String) -> Result<()> {
            self.0.send(()).await.unwrap();
            std::future::pending().await
        }
    }

    #[tokio::test]
    async fn shutdown_cancels_active_request_and_releases_caller() {
        let bus = Bus::new(1);
        let (tx, mut started) = mpsc::channel(1);
        let (ask, inbox) = commands();
        let worker = tokio::spawn(inbox.serve(bus.clone(), Blocked(tx)));
        let caller = tokio::spawn(async move { ask.request("hello".into()).await });
        started.recv().await.unwrap();
        bus.shutdown();
        worker.await.unwrap().unwrap();
        assert!(caller.await.unwrap().is_err());
    }
}
