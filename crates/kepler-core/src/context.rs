//! Compact, transient camera context for live conversation. No pixels,
//! biometric data, or cross-session guest records are retained here.
use crate::Frame;
use std::time::Duration;
use tokio::time::Instant;

const SAMPLE: Duration = Duration::from_millis(250);
const MAX_ITEMS: usize = 10;

#[derive(Default)]
pub(super) struct CameraNotes {
    objects: bool,
    owner: Option<bool>,
    previous: Vec<String>,
    visible: Vec<String>,
    sampled: Option<Instant>,
    count: Option<usize>,
    arrival: Option<Instant>,
    text: String,
}

impl CameraNotes {
    pub fn new(objects: bool) -> Self {
        Self {
            objects,
            ..Self::default()
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn unavailable(&mut self) {
        if self.sampled.is_some() {
            *self = Self::new(self.objects);
            self.text = "Camera unavailable. Discard earlier people and object estimates.".into();
        }
    }

    pub fn observe(
        &mut self,
        frame: &Frame,
        count: Option<usize>,
        owner: Option<bool>,
        now: Instant,
    ) {
        let changed = count != self.count || self.owner != owner;
        self.owner = owner;
        if !changed && self.sampled.is_some_and(|t| now - t < SAMPLE) {
            return;
        }
        self.sampled = Some(now);
        // A count change is only a possible arrival. Never infer identity.
        if self.count == Some(1)
            && count.is_some_and(|n| n >= 2)
            && self
                .arrival
                .is_none_or(|t| now - t >= Duration::from_secs(60))
        {
            self.arrival = Some(now);
        }
        self.count = count;
        if self.objects {
            let mut items = Vec::new();
            for d in frame.detections.objects.iter().take(64) {
                if d.label == "person"
                    || !d.valid_in(frame)
                    || d.label.is_empty()
                    || d.label.len() > 24
                    || !d.label.bytes().all(|c| c.is_ascii_lowercase() || c == b' ')
                {
                    continue;
                }
                let x = (d.bbox.x0 + d.bbox.x1) * 0.5 / frame.width as f32;
                let side = if x < 0.33 {
                    "left"
                } else if x > 0.67 {
                    "right"
                } else {
                    "centre"
                };
                items.push(format!("{} ({side})", d.label));
                if items.len() == MAX_ITEMS {
                    break;
                }
            }
            items.sort_unstable();
            items.dedup();
            // Require agreement across samples. Stable order avoids updates
            // caused only by changing detector confidence.
            self.visible = items
                .iter()
                .filter(|s| self.previous.contains(s))
                .cloned()
                .collect();
            self.previous = items;
        }
        let mut text = match count {
            None => "People count uncertain.".to_owned(),
            Some(0) => "Nobody in view.".into(),
            Some(1) => "One person in view.".into(),
            Some(2) => "Two people in view.".into(),
            Some(n) => format!("{n} people in view."),
        };
        if self.owner == Some(true) {
            text.push_str(" Local match suggests the owner is in view. Speaker unknown.");
        } else if self.owner.is_none() {
            text.push_str(" Owner matching unavailable.");
        }
        if count.is_some_and(|n| n >= 2)
            && self
                .arrival
                .is_some_and(|t| now - t < Duration::from_secs(12))
        {
            text.push_str(" Someone may have joined recently.");
        }
        if self.objects {
            if self.visible.is_empty() {
                text.push_str(" No reliable object labels.");
            } else {
                text.push_str(" Possible objects in camera view — ");
                text.push_str(&self.visible.join(", "));
                text.push('.');
            }
        }
        self.text = text;
    }
}

/// Evidence of the enrolled owner's presence. Deliberately carries no
/// image, name, speaker identity, authorization or motion target.
#[derive(Default, Clone, Copy)]
pub struct OwnerPresence {
    matches: u8,
    captured: Option<u64>,
    pub available: bool,
    pub positive_samples: u64,
    pub failures: u64,
    /// Clear faces in a row that did not match the owner.
    pub other_faces: u8,
    /// Transient normalized face centre for associating a confirmed owner with a box.
    pub location: Option<[f32; 2]>,
}

impl OwnerPresence {
    pub fn failed(&mut self) {
        self.location = None;
        self.other_faces = 0;
        self.failures += 1;
        self.available = false;
        self.matches = 0;
    }

    pub fn observe(&mut self, matched: bool, captured: u64) {
        if self.captured.is_some_and(|last| captured <= last) {
            return;
        }
        if !matched || self.captured.is_none_or(|last| captured - last > 1000) {
            self.matches = 0;
        }
        self.available = true;
        self.location = None;
        if matched {
            self.positive_samples += 1;
            self.matches = self.matches.saturating_add(1);
        }
        self.captured = Some(captured);
    }

    pub fn likely_present(self, now: u64) -> bool {
        self.available
            && self.matches >= 3
            && self
                .captured
                .is_some_and(|last| now >= last && now - last < 1000)
    }

    pub fn fresh_location(self, now: u64) -> Option<[f32; 2]> {
        self.location
            .filter(|_| self.likely_present(now) && self.captured.is_some_and(|t| now - t < 500))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failure_revokes_owner_evidence_and_recovery_requires_three_fresh_hits() {
        let mut p = OwnerPresence::default();
        for ms in [1, 251, 501] {
            p.observe(true, ms);
        }
        assert!(p.likely_present(550));
        p.failed();
        assert!(!p.likely_present(551));
        assert!(!p.available);
        for ms in [600, 850] {
            p.observe(true, ms);
        }
        assert!(!p.likely_present(900));
        p.observe(true, 1100);
        assert!(p.likely_present(1100));
        assert_eq!((p.positive_samples, p.failures), (6, 1));
    }

    #[test]
    fn owner_evidence_requires_recent_distinct_matches_and_expires() {
        let mut presence = OwnerPresence::default();
        for ms in [0, 0, 250, 250] {
            presence.observe(true, ms);
            assert!(!presence.likely_present(ms));
        }
        presence.observe(true, 500);
        assert!(presence.likely_present(700));
        assert!(!presence.likely_present(1500));
        presence.observe(true, 1800);
        assert!(!presence.likely_present(1800));
        presence.observe(true, 2100);
        presence.observe(true, 2400);
        assert!(presence.likely_present(2400));
        presence.observe(false, 2600);
        assert!(!presence.likely_present(2600));
    }
}
