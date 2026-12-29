//! Anonymous, short lived evidence. Never controls the neck's target selection.
use super::*;
#[derive(Clone, Debug)]
pub(crate) struct Track {
    pub id: u64,
    pub item: Observation,
    pub confidence: f32,
    pub ambiguous: bool,
    origin: (u64, f32, f32),
    velocity: [f32; 2],
    pub moved: u64,
}
#[derive(Default)]
pub(super) struct Tracks {
    next: u64,
    pub current: Vec<Track>,
}
impl Tracks {
    pub fn update(
        &mut self,
        frame: &Frame,
        world: &World,
        at: u64,
        moving: bool,
        events: &mut Vec<Event>,
    ) {
        let mut old = std::mem::take(&mut self.current);
        for o in world.visible(at).take(32) {
            let (x, y) = o.center();
            let confidence = frame
                .detections
                .objects
                .iter()
                .find(|d| {
                    d.label == o.label
                        && (d.bbox.x0 / frame.width as f32 - o.bounds.x0).abs() < 0.001
                        && (d.bbox.y0 / frame.height as f32 - o.bounds.y0).abs() < 0.001
                })
                .map_or(0., |d| d.confidence);
            if confidence < 0.45 {
                continue;
            }
            let mut options = Vec::new();
            for (i, t) in old
                .iter()
                .enumerate()
                .filter(|(_, t)| t.item.label == o.label && at.saturating_sub(t.item.seen_ms) < 450)
            {
                let (a, b) = t.item.center();
                let dt = (at - t.item.seen_ms).min(180) as f32 / 1000.;
                let dz = o
                    .distance_mm
                    .zip(t.item.distance_mm)
                    .map_or(0., |(a, b)| a.abs_diff(b) as f32 / 2000.);
                let gap = (x - a - dt * t.velocity[0]).hypot(y - b - dt * t.velocity[1]) + dz;
                if gap < 0.23 {
                    options.push((gap, i))
                }
            }
            options.sort_by(|a, b| a.0.total_cmp(&b.0));
            let ambiguous = options.len() > 1 && options[1].0 - options[0].0 < 0.035;
            let mut t = if let Some((_, i)) = options.first() {
                let mut t = old.swap_remove(*i);
                let (a, b) = t.item.center();
                let dt = (at - t.item.seen_ms).max(1) as f32 / 1000.;
                t.velocity = [((x - a) / dt).clamp(-1., 1.), ((y - b) / dt).clamp(-1., 1.)];
                let (start, u, v) = t.origin;
                if moving || ambiguous {
                    t.origin = (at, x, y);
                    t.moved = at;
                } else if at - start >= 220 {
                    if (u - x).hypot(v - y) > 0.05 && o.label != "person" {
                        if at.saturating_sub(t.moved) > 700 {
                            events.push((
                                "object_moved",
                                start,
                                format!("{} #{} moved in view", o.label, t.id),
                            ));
                        }
                        t.moved = at;
                    }
                    t.origin = (at, x, y);
                }
                t.item = o.clone();
                t
            } else {
                self.next += 1;
                Track {
                    id: self.next,
                    item: o.clone(),
                    confidence,
                    ambiguous,
                    origin: (at, x, y),
                    velocity: [0.; 2],
                    moved: 0,
                }
            };
            t.confidence = confidence;
            t.ambiguous = ambiguous;
            self.current.push(t);
        }
        // A near tie is not a stable way to identify either participant.
        for a in 0..self.current.len() {
            for b in 0..a {
                let p = &self.current[a].item;
                let q = &self.current[b].item;
                if p.label == q.label
                    && p.bounds.intersection(&q.bounds)
                        > 0.65 * p.bounds.area().min(q.bounds.area())
                    && p.distance_mm
                        .zip(q.distance_mm)
                        .is_none_or(|(a, b)| a.abs_diff(b) < 180)
                {
                    self.current[a].ambiguous = true;
                    self.current[b].ambiguous = true;
                }
            }
        }
    }
}
pub(super) fn wrist_depth(frame: &Frame, l: Landmarks) -> [Option<u16>; 2] {
    [15, 16].map(|i| {
        let [x, y] = l.points[i]?;
        let grid = frame.calibration_depth.as_ref()?;
        let stride = frame.width.div_ceil(4) as usize;
        let col = (x * frame.width as f32 / 4.) as usize;
        let row = (y * frame.height as f32 / 4.) as usize;
        let mut samples = Vec::with_capacity(9);
        for j in row.saturating_sub(1)..=row + 1 {
            for k in col.saturating_sub(1)..=(col + 1).min(stride - 1) {
                if let Some(&v) = grid.get(j * stride + k)
                    && v > 0
                {
                    samples.push(v)
                }
            }
        }
        samples.sort_unstable();
        if samples.len() >= 3 {
            Some(samples[samples.len() / 2])
        } else {
            None
        }
    })
}
