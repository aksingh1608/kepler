//! Run named, long-lived components together. A lost component stops the robot.
use std::collections::HashMap;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use tokio::task::{Id, JoinSet};

use crate::Bus;

pub struct Supervisor {
    bus: Bus,
    tasks: JoinSet<Result<()>>,
    names: HashMap<Id, &'static str>,
}

impl Supervisor {
    pub fn new(bus: Bus) -> Self {
        Self {
            bus,
            tasks: JoinSet::new(),
            names: HashMap::new(),
        }
    }

    pub fn spawn(
        &mut self,
        name: &'static str,
        task: impl Future<Output = Result<()>> + Send + 'static,
    ) {
        let id = self.tasks.spawn(task).id();
        self.names.insert(id, name);
    }

    async fn next(&mut self) -> Result<&'static str> {
        let (id, result) = match self
            .tasks
            .join_next_with_id()
            .await
            .context("no components running")?
        {
            Ok(pair) => pair,
            Err(error) => (error.id(), Err(error.into())),
        };
        let name = self.names.remove(&id).expect("registered task");
        result.with_context(|| format!("{name} failed"))?;
        Ok(name)
    }

    pub async fn run(mut self, stop: impl Future<Output = Result<()>>) -> Result<()> {
        let mut result = tokio::select! {
            result = stop => result,
            part = self.next() => part.and_then(|name| Err(anyhow!("{name} exited unexpectedly"))),
        };
        if let Err(e) = &result {
            tracing::error!("stopping Kepler: {e:#}");
        }
        self.bus.shutdown();
        let drain = async {
            while !self.tasks.is_empty() {
                if let Err(e) = self.next().await {
                    tracing::error!("shutdown: {e:#}");
                    result = result.and(Err(e));
                }
            }
            result
        };
        tokio::time::timeout(Duration::from_secs(5), drain)
            .await
            .with_context(|| format!("shutdown timed out waiting for {:?}", self.names.values()))?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn component_failure_stops_peers_without_a_signal() {
        let bus = Bus::new(1);
        let mut parts = Supervisor::new(bus.clone());
        let (tx, rx) = tokio::sync::oneshot::channel();
        parts.spawn("peer", async move {
            bus.stopped().await;
            tx.send(()).unwrap();
            Ok(())
        });
        parts.spawn("screen", async { anyhow::bail!("port occupied") });
        let error = parts.run(std::future::pending()).await.unwrap_err();
        assert_eq!(format!("{error:#}"), "screen failed: port occupied");
        rx.await.unwrap();
    }

    #[tokio::test]
    async fn panic_names_the_component() {
        let mut parts = Supervisor::new(Bus::new(1));
        parts.spawn("test", async { panic!("boom") });
        let error = parts.run(std::future::pending()).await.unwrap_err();
        assert_eq!(error.to_string(), "test failed");
    }
}
