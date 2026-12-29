//! Short-lived, camera-relative scene memory. Never retains images or controls motion.
use crate::{BoundingBox, Bus, Frame, Sight, SightReceiver, unix_ms};
use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

#[derive(Clone, Debug)]
pub struct Observation {
    pub label: String,
    /// Fractions of the image width and height.
    pub bounds: BoundingBox,
    pub distance_mm: Option<u16>,
    pub seen_ms: u64,
    pub since_ms: u64,
}

impl Observation {
    pub fn center(&self) -> (f32, f32) {
        (
            (self.bounds.x0 + self.bounds.x1) * 0.5,
            (self.bounds.y0 + self.bounds.y1) * 0.5,
        )
    }

    pub fn describe(&self) -> String {
        let x = self.center().0;
        let side = if x < 0.33 {
            "left"
        } else if x > 0.67 {
            "right"
        } else {
            "centre"
        };
        let depth = self.distance_mm.map_or(String::new(), |d| {
            format!(", {:.1} m", f32::from(d) / 1000.)
        });
        format!("{} ({side}{depth})", self.label)
    }
}

#[derive(Clone, Default)]
pub struct World {
    current: Vec<Observation>,
    last: BTreeMap<String, Observation>,
}

impl World {
    pub fn observe(&mut self, sight: &Sight, now: u64) {
        self.last
            .retain(|_, o| now.saturating_sub(o.seen_ms) <= 120_000);
        let previous = std::mem::take(&mut self.current);
        let Sight::Frame(frame) = sight else { return };
        let Frame {
            width,
            height,
            detections,
            ..
        } = &**frame;
        let seen_ms = detections.captured_at_ms;
        if *width == 0 || *height == 0 || now.abs_diff(seen_ms) >= 1000 {
            return;
        }
        let (w, h) = (*width as f32, *height as f32);
        for detection in detections.objects.iter().take(64) {
            if !detection.valid_in(frame) {
                continue;
            }
            let b = detection.bbox;
            let bounds = BoundingBox {
                x0: b.x0 / w,
                x1: b.x1 / w,
                y0: b.y0 / h,
                y1: b.y1 / h,
            };
            let label = detection.label.clone();
            let since_ms = previous
                .iter()
                .find(|o| {
                    o.label == label
                        && seen_ms.abs_diff(o.seen_ms) < 1000
                        && o.bounds.intersection(&bounds) > 0.
                })
                .map_or(seen_ms, |o| o.since_ms);
            let item = Observation {
                label: label.clone(),
                bounds,
                distance_mm: detection.distance_mm.filter(|d| *d > 0),
                since_ms,
                seen_ms,
            };
            if label != "person" && (self.last.len() < 128 || self.last.contains_key(&label)) {
                self.last.insert(label, item.clone());
            }
            self.current.push(item);
        }
    }

    pub fn visible(&self, now: u64) -> impl Iterator<Item = &Observation> {
        self.current
            .iter()
            .filter(move |o| now.abs_diff(o.seen_ms) < 1000)
    }

    pub fn recent(&self, now: u64) -> impl Iterator<Item = &Observation> {
        self.last
            .values()
            .filter(move |o| now >= o.seen_ms && now - o.seen_ms <= 120_000)
    }

    pub fn summary(&self, now: u64, holding: bool) -> String {
        let person = self.visible(now).find(|o| o.label == "person");
        let mut lines = vec![];
        for item in self.visible(now).take(16) {
            let mut line = item.describe();
            if holding
                && item.label != "person"
                && let Some(p) = person
                && item.bounds.intersection(&p.bounds) > 0.25 * item.bounds.area()
                && item
                    .distance_mm
                    .zip(p.distance_mm)
                    .is_some_and(|(a, b)| a.abs_diff(b) < 600)
            {
                line.push_str(" overlaps the person at similar depth, possible held item only");
            }
            if item.seen_ms.saturating_sub(item.since_ms) >= 2000 {
                line.push_str(" consistently in view");
            }
            lines.push(line);
        }
        if lines.is_empty() {
            return " No current visual observations are available.".into();
        }
        format!(
            " Current detector estimates from the camera viewpoint. Distances are from the camera. The list can be incomplete. Never assume ownership, activity, or grasp. {}.",
            lines.join(". ")
        )
    }
}

#[derive(Clone, Default)]
pub struct Scene(Arc<RwLock<World>>);

impl Scene {
    pub fn snapshot(&self) -> World {
        self.0.read().expect("scene lock").clone()
    }
    pub async fn track(self, bus: Bus, mut sight: SightReceiver) -> anyhow::Result<()> {
        loop {
            self.0
                .write()
                .expect("scene lock")
                .observe(&sight.borrow_and_update(), unix_ms());
            tokio::select! {
                ()=bus.stopped()=>return Ok(()),
                update=sight.changed()=>update?,
            }
        }
    }
}
