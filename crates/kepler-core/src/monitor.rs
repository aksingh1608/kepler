//! An explicitly requested card for the local monitor. It contains no camera pixels.
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub struct Card {
    pub text: String,
    pub marker: Option<(f32, f32)>,
    pub expires_ms: u64,
}

#[derive(Default, Clone)]
pub struct Monitor(Arc<Mutex<Option<Card>>>);

impl Monitor {
    pub fn show(&self, text: String, marker: Option<(f32, f32)>, now: u64) {
        let expires_ms = now.saturating_add(if marker.is_some() { 15_000 } else { 120_000 });
        *self.0.lock().expect("display lock") = Some(Card {
            text,
            marker,
            expires_ms,
        });
    }
    pub fn clear(&self) {
        self.0.lock().expect("display lock").take();
    }
    pub fn read(&self, now: u64) -> Option<Card> {
        let mut slot = self.0.lock().expect("display lock");
        if slot.as_ref().is_some_and(|c| c.expires_ms <= now) {
            slot.take();
        }
        slot.clone()
    }
}
