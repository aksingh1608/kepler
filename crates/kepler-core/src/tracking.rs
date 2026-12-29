//! Short-lived, camera-relative association. Prediction ranks observations
//! only. A predicted position must never become a motor target.
use crate::{Detection, Frame};
use std::time::Duration;
use tokio::time::Instant;

const MAX_GAP: f32 = 0.25;
const DEPTH_WEIGHT_PER_M: f32 = 0.5;
const GRACE: Duration = Duration::from_millis(500);
const PREDICTION: Duration = Duration::from_millis(150);

#[derive(Clone, Copy)]
struct Pick {
    x: f32,
    y: f32,
    depth: Option<u16>,
}

impl Pick {
    fn of(d: &Detection, frame: &Frame) -> Self {
        let b = d.bbox;
        Self {
            x: (b.x0 + b.x1) * 0.5 / frame.width as f32,
            y: (b.y0 + b.y1) * 0.5 / frame.height as f32,
            depth: d.distance_mm.filter(|&mm| mm > 0),
        }
    }

    fn gap(self, other: Self) -> f32 {
        let depth = match (self.depth, other.depth) {
            (Some(a), Some(b)) => f32::from(a.abs_diff(b)) / 1000. * DEPTH_WEIGHT_PER_M,
            // Prefer a consistent depth over a hole in the depth map.
            (Some(_), None) => 0.04,
            _ => 0.,
        };
        (self.x - other.x).hypot(self.y - other.y) + depth
    }
}

struct Track {
    pick: Pick,
    seen: Instant,
    velocity: [f32; 2],
    depth_seen: Instant,
}

impl Track {
    fn new(pick: Pick, now: Instant) -> Self {
        Self {
            pick,
            seen: now,
            velocity: [0.; 2],
            depth_seen: now,
        }
    }

    fn predict(&self, now: Instant) -> Pick {
        // A stopped track retains its last measured depth. Forgetting it
        // here would let a person at the same pixel but a different range
        // bypass replacement confirmation as soon as grace expires.
        if now - self.seen >= GRACE {
            return self.pick;
        }
        let dt = (now - self.seen).min(PREDICTION).as_secs_f32();
        let mut p = self.pick;
        p.x += (self.velocity[0] * dt).clamp(-0.1, 0.1);
        p.y += (self.velocity[1] * dt).clamp(-0.1, 0.1);
        p
    }

    fn update(&mut self, mut p: Pick, now: Instant) {
        let dt = (now - self.seen).as_secs_f32();
        for (speed, delta) in self
            .velocity
            .iter_mut()
            .zip([p.x - self.pick.x, p.y - self.pick.y])
        {
            *speed = if (0.01..=0.15).contains(&dt) {
                0.5 * *speed + 0.5 * (delta / dt).clamp(-2., 2.)
            } else {
                0.
            };
        }
        if p.depth.is_some() {
            self.depth_seen = now;
        } else if now - self.depth_seen <= GRACE {
            p.depth = self.pick.depth;
        }
        self.pick = p;
        self.seen = now;
    }
}

#[derive(Default)]
pub(super) struct Tracker {
    current: Option<Track>,
    // Other boxes from the last successful match. During a dropout a
    // nearby bystander can be inside the normal distance gate.
    others: Vec<Pick>,
    // A replacement must be consistent across frames, even after the
    // grace period. A single stray box can never take over.
    candidate: Option<(Pick, Instant)>,
}

pub(super) struct Selection<'a> {
    pub person: &'a Detection,
    pub switched: bool,
}

impl Tracker {
    fn remember_others(&mut self, people: &[&Detection], selected: &Detection, frame: &Frame) {
        self.others.clear();
        self.others.extend(
            people
                .iter()
                .filter(|&&d| !std::ptr::eq(d, selected))
                .take(16)
                .map(|&d| Pick::of(d, frame)),
        );
    }

    pub fn miss(&mut self) {
        self.candidate = None;
    }

    pub fn select<'a>(
        &mut self,
        people: &[&'a Detection],
        frame: &Frame,
        now: Instant,
    ) -> Option<Selection<'a>> {
        if let Some(track) = &mut self.current {
            let prediction = track.predict(now);
            let mut best = None;
            let mut next = f32::INFINITY;
            let mut score = f32::INFINITY;
            for &d in people {
                let p = Pick::of(d, frame);
                let gap = prediction.gap(p);
                if self.others.iter().any(|other| other.gap(p) + 0.04 < gap) {
                    continue;
                }
                if gap < score {
                    next = score;
                    score = gap;
                    best = Some((d, p));
                } else {
                    next = next.min(gap);
                }
            }
            if let Some((person, p)) = best.filter(|_| score <= MAX_GAP) {
                self.candidate = None;
                // Two effectively tied detections at a crossing. Wait for
                // evidence instead of letting detector order decide.
                if next - score < 0.02 {
                    return None;
                }
                track.update(p, now);
                self.remember_others(people, person, frame);
                return Some(Selection {
                    person,
                    switched: false,
                });
            }
        }

        // Initial acquisition or a possible replacement. Prefer the
        // nearest measured depth, breaking ties by apparent size.
        let person = people.iter().copied().min_by(|a, b| {
            // Keep a candidate through changes in ordering or relative
            // distance while waiting for confirmation.
            if let Some((last, _)) = self.candidate {
                let left = last.gap(Pick::of(a, frame));
                let right = last.gap(Pick::of(b, frame));
                if left.min(right) <= MAX_GAP {
                    return left.total_cmp(&right);
                }
            }
            let depth = |d: &Detection| d.distance_mm.filter(|&mm| mm > 0).unwrap_or(u16::MAX);
            depth(a)
                .cmp(&depth(b))
                .then(b.bbox.area().total_cmp(&a.bbox.area()))
        })?;
        let p = Pick::of(person, frame);
        let since = self
            .candidate
            .filter(|(last, _)| last.gap(p) <= MAX_GAP)
            .map_or(now, |(_, since)| since);
        self.candidate = Some((p, since));
        if now - since < super::room::ENTRY
            || self.current.as_ref().is_some_and(|t| now - t.seen < GRACE)
        {
            return None;
        }
        self.candidate = None;
        let switched = self.current.replace(Track::new(p, now)).is_some();
        self.remember_others(people, person, frame);
        Some(Selection { person, switched })
    }
}

/// Constant-space absolute angular errors in degrees, in pan/tilt order.
#[derive(Default)]
pub struct FollowErrors {
    samples: u64,
    sum: [f64; 2],
    peak: [f32; 2],
}

impl FollowErrors {
    pub fn record(&mut self, angles: [f32; 2]) {
        if !angles.iter().all(|v| v.is_finite()) {
            return;
        }
        self.samples += 1;
        for (i, angle) in angles.into_iter().enumerate() {
            self.sum[i] += f64::from(angle.abs());
            self.peak[i] = self.peak[i].max(angle.abs());
        }
    }

    /// Mean and worst absolute error per axis. Missing samples are not
    /// evidence of perfect tracking.
    pub fn summary(&self) -> Option<[(f64, f32); 2]> {
        (self.samples > 0)
            .then(|| std::array::from_fn(|i| (self.sum[i] / self.samples as f64, self.peak[i])))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_are_absolute_and_skip_invalid_samples() {
        let mut errors = FollowErrors::default();
        errors.record([f32::NAN, 4.]);
        assert_eq!(errors.summary(), None);
        errors.record([-6., 3.]);
        errors.record([2., -2.]);
        assert_eq!(errors.summary(), Some([(4., 6.), (2.5, 3.)]));
    }
}
