use tokio::sync::{broadcast, watch};

use crate::Detections;

/// Best-effort observations only. Commands use a dedicated request queue.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// Latest selected person in camera coordinates. None clears the target.
    FollowTarget(Option<crate::FollowTarget>),
    Detections(Detections),
}

#[derive(Clone)]
pub struct Bus {
    events: broadcast::Sender<Event>,
    target: watch::Sender<Option<crate::FollowTarget>>,
    stop: watch::Sender<bool>,
    motion_inhibited: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Bus {
    pub fn new(capacity: usize) -> Self {
        Self {
            events: broadcast::channel(capacity).0,
            target: watch::channel(None).0,
            stop: watch::channel(false).0,
            motion_inhibited: Default::default(),
        }
    }

    pub fn publish(&self, event: Event) {
        if let Event::FollowTarget(target) = &event {
            if target.is_some() && self.motion_inhibited() {
                return;
            }
            self.target.send_replace(*target);
        }
        let _ = self.events.send(event);
    }

    /// The neck never replays a backlog of old camera targets.
    pub fn target(&self) -> Option<crate::FollowTarget> {
        let target = *self.target.borrow();
        if self.motion_inhibited() {
            None
        } else {
            target
        }
    }

    /// One-way shutdown latch. Voice can finish closing after motion is fenced.
    pub fn inhibit_motion(&self) {
        self.motion_inhibited
            .store(true, std::sync::atomic::Ordering::Release);
        self.target.send_replace(None);
    }
    pub fn motion_inhibited(&self) -> bool {
        self.is_stopped()
            || self
                .motion_inhibited
                .load(std::sync::atomic::Ordering::Acquire)
    }

    pub fn is_stopped(&self) -> bool {
        *self.stop.borrow()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }

    pub(crate) fn shutdown(&self) {
        self.stop.send_replace(true);
        self.target.send_replace(None);
    }

    /// Shutdown stays visible to late starters, even if the event buffer overflows.
    pub async fn stopped(&self) {
        let mut stop = self.stop.subscribe();
        let _ = stop.wait_for(|stopped| *stopped).await;
    }
}

pub async fn idle_until_shutdown(name: &str, bus: &Bus) {
    tracing::info!("{name} started");
    bus.stopped().await;
    tracing::info!("{name} stopped");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shutdown_clears_and_rejects_late_motion_targets() {
        let bus = Bus::new(1);
        let target = Event::FollowTarget(Some(crate::FollowTarget {
            x: 0.5,
            y: 0.5,
            distance_mm: None,
            captured_at_ms: 1,
            error_deg: Some([0., 0.]),
            fine: false,
        }));
        bus.publish(target.clone());
        assert!(bus.target().is_some());
        bus.shutdown();
        assert!(bus.target().is_none());
        bus.publish(target);
        assert!(bus.target().is_none());
    }

    #[tokio::test]
    async fn shutdown_survives_late_subscription() {
        let bus = Bus::new(1);
        bus.shutdown();
        tokio::time::timeout(std::time::Duration::from_secs(1), bus.stopped())
            .await
            .unwrap();
    }
}
