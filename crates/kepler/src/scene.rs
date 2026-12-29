//! Transient observations. No I/O or model inference on the tracking path.
use kepler_core::{Frame, Landmarks, Observation, World, unix_ms};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{Arc, Mutex},
};
use tokio::sync::watch;
mod narrator;
mod tracks;
pub(crate) use tracks::Track;
struct Change {
    at: u64,
    text: String,
    id: Option<u64>,
    source: &'static str,
    confidence: &'static str,
    expires: u64,
}
pub use narrator::Narrator;

#[derive(Default)]
struct Stable {
    value: Option<bool>,
    candidate: Option<(bool, u64)>,
    last: u64,
}
impl Stable {
    fn update(&mut self, sample: Option<bool>, at: u64, delay: u64) -> Option<(bool, u64)> {
        if at.saturating_sub(self.last) > 450 {
            self.candidate = None;
            self.value = None;
        }
        let Some(sample) = sample else {
            // No evidence cannot complete a stability window, or support
            // continued claims about a limb which has left the frame.
            self.candidate = None;
            self.value = None;
            return None;
        };
        self.last = at;
        if Some(sample) == self.value {
            self.candidate = None;
            return None;
        }
        let since = match self.candidate {
            Some((v, t)) if sample == v => t,
            _ => {
                self.candidate = Some((sample, at));
                return None;
            }
        };
        if at.saturating_sub(since) < delay {
            return None;
        }
        self.value = Some(sample);
        self.candidate = None;
        Some((sample, since))
    }
}
#[derive(Default)]
struct Wave {
    extreme: f32,
    direction: i8,
    reversals: u8,
    since: u64,
}
impl Wave {
    fn push(&mut self, x: f32, at: u64) -> Option<u64> {
        if self.since == 0 || at.saturating_sub(self.since) > 1800 {
            *self = Self {
                extreme: x,
                since: at,
                ..Default::default()
            };
            return None;
        }
        let delta = x - self.extreme;
        if self.direction != 0 && delta.signum() == self.direction as f32 {
            self.extreme = x;
        }
        if delta.abs() < 0.055 {
            return None;
        }
        let direction = if delta > 0. { 1 } else { -1 };
        if self.direction == -direction {
            self.reversals += 1;
        }
        self.extreme = x;
        self.direction = direction;
        if self.reversals >= 2 {
            let start = self.since;
            *self = Self::default();
            Some(start)
        } else {
            None
        }
    }
}
#[derive(Default)]
struct Body {
    visible: [Stable; 2],
    raised: [Stable; 2],
    facing: Stable,
    standing: Stable,
    waves: [Wave; 2],
    last: u64,
    wave_until: u64,
}
type Event = (&'static str, u64, String);
impl Body {
    fn observe(&mut self, l: Option<Landmarks>, now: u64, events: &mut Vec<Event>) {
        if now.saturating_sub(self.last) > 500 {
            *self = Self::default();
        }
        let Some(l) = l.filter(|l| l.at > self.last) else {
            return;
        };
        let at = l.at;
        self.last = at;
        let p = l.points;
        let both = self.raised.iter().all(|s| s.value == Some(true));
        for (i, key) in ["left_raised", "right_raised"].into_iter().enumerate() {
            let wrist = p[15 + i].is_some();
            let seen = self.visible[i].value;
            if let Some((visible, start)) =
                self.visible[i].update(Some(wrist), at, if wrist { 180 } else { 350 })
                && (visible || seen == Some(true))
            {
                let side = ["left", "right"][i];
                let status = if visible { "visible" } else { "uncertain" };
                events.push(("wrist", start, format!("{side} wrist {status}")));
            }
            let pair = p[15 + i].zip(p[11 + i]);
            let raised = pair.map(|(w, s)| {
                w[1] < s[1]
                    - if self.raised[i].value == Some(true) {
                        0.01
                    } else {
                        0.055
                    }
            });
            let was = self.raised[i].value;
            if let Some((up, start)) = self.raised[i].update(raised, at, 180) {
                if up {
                    events.push((key, start, key.replace('_', " ")))
                } else if was == Some(true) {
                    events.push(("lowered", start, key.replace("_raised", " hand lowered")))
                }
            }
            if raised == Some(true)
                && let Some((w, s)) = pair
            {
                if let Some(since) = self.waves[i].push(w[0] - s[0], at)
                    && at >= self.wave_until
                {
                    self.wave_until = at + 1500;
                    events.push(("wave", since, "possible wave".into()));
                }
            } else {
                self.waves[i] = Wave::default();
            }
        }
        if !both && self.raised.iter().all(|s| s.value == Some(true)) {
            events.push((
                "both_raised",
                at.saturating_sub(180),
                "both hands raised".into(),
            ));
        }
        // Shoulder order reverses in an unmirrored RGB frame. Missing nose alone
        // is not evidence that a person has turned away.
        let orientation = p[11].zip(p[12]).and_then(|(left, right)| {
            let dx = left[0] - right[0];
            if dx > 0.07 && p[0].is_some() {
                Some(true)
            } else if dx < -0.07 && p[0].is_none() {
                Some(false)
            } else {
                None
            }
        });
        if let Some((front, start)) = self.facing.update(orientation, at, 350) {
            events.push((
                if front { "facing" } else { "turned_away" },
                start,
                if front {
                    "likely facing camera"
                } else {
                    "likely turned away"
                }
                .into(),
            ));
        }
        // Both thighs and torso must support the same posture. Avoid inferring
        // standing from person-box height (the camera itself tilts).
        let posture = [0, 1].map(|i| {
            let (s, h, k) = (p[11 + i]?, p[23 + i]?, p[25 + i]?);
            let torso = h[1] - s[1];
            if torso < 0.09 {
                return None;
            }
            let ratio = (k[1] - h[1]) / torso;
            if ratio > 0.59 {
                Some(true)
            } else if (-0.15..0.34).contains(&ratio) {
                Some(false)
            } else {
                None
            }
        });
        let upright = if posture[0] == posture[1] {
            posture[0]
        } else {
            None
        };
        if let Some((up, start)) = self.standing.update(upright, at, 400) {
            let label = if up { "standing" } else { "sitting" };
            events.push((label, start, format!("possibly {label}")));
        }
    }
}

#[derive(Default)]
struct Item {
    visible: Stable,
    held: bool,
    rest: Option<[f32; 2]>,
    near_since: Option<u64>,
    joint: Option<(usize, f32, f32)>,
    lifted: bool,
    far_since: Option<u64>,
}
impl Item {
    fn update(
        &mut self,
        label: &str,
        obj: Option<&Observation>,
        pose: Option<(Landmarks, [Option<u16>; 2])>,
        at: u64,
        moving: bool,
        events: &mut Vec<Event>,
    ) {
        if moving {
            *self = Self::default();
            return;
        }
        let prior = self.visible.value;
        if let Some((seen, since)) = self.visible.update(
            Some(obj.is_some()),
            at,
            if obj.is_some() { 350 } else { 850 },
        ) {
            if seen {
                events.push(("appeared", since, format!("{label} appeared")))
            } else if prior == Some(true) {
                events.push(("disappeared", since, format!("{label} disappeared")))
            }
            self.rest = None;
            self.held = false;
        }
        let Some(o) = obj else {
            self.joint = None;
            self.lifted = false;
            self.held = false;
            self.near_since = None;
            self.far_since = None;
            return;
        };
        let (x, y) = o.center();
        let size = (o.bounds.x1 - o.bounds.x0).max(o.bounds.y1 - o.bounds.y0);
        if size > 0.36 || self.visible.value != Some(true) {
            self.joint = None;
            self.lifted = false;
            self.held = false;
            self.rest = None;
            self.near_since = None;
            self.far_since = None;
            return;
        }
        let Some((l, depths)) = pose else {
            self.joint = None;
            self.lifted = false;
            self.near_since = None;
            self.far_since = None;
            return;
        };
        let wrists = &l.points[15..17];
        let near = wrists.iter().enumerate().find_map(|(i, w)| {
            let [u, v] = (*w)?;
            let depth = depths[i]?.abs_diff(o.distance_mm?);
            ((u - x).hypot(v - y) < 0.085 + size * 0.55 && depth < 200).then_some((i, v))
        });
        let pt = [x, y];
        if let Some((i, v)) = near {
            match self.joint {
                Some((j, wy, oy)) if j == i => {
                    if wy - v > 0.04 && oy - y > 0.04 && ((wy - v) - (oy - y)).abs() < 0.09 {
                        self.lifted = true;
                    }
                }
                _ => {
                    self.joint = Some((i, v, y));
                    self.lifted = false;
                    self.near_since = None;
                }
            }
            self.far_since = None;
            let since = *self.near_since.get_or_insert(at);
            if self.lifted
                && !self.held
                && self.rest.is_some_and(|r| r[1] - y > 0.075)
                && at - since >= 250
            {
                self.held = true;
                events.push(("picked_up", since, format!("possibly picked up {label}")));
            }
        } else if wrists.iter().all(Option::is_some) {
            self.near_since = None;
            self.joint = None;
            self.lifted = false;
            if self.rest.is_none_or(|r| (x - r[0]).hypot(y - r[1]) > 0.035) {
                self.rest = Some(pt);
                self.far_since = None;
            }
            let since = *self.far_since.get_or_insert(at);
            if self.held && at - since >= 400 {
                self.held = false;
                events.push(("put_down", since, format!("possibly put down {label}")));
            }
        } else {
            self.far_since = None;
            self.near_since = None;
        }
    }
}

#[derive(Default)]
struct State {
    at: u64,
    revision: u64,
    description: Option<(u64, String)>,
    facts: String,
    changes: VecDeque<Change>,
    tracks: tracks::Tracks,
    frame: Option<u64>,
    lost: bool,
    people: Option<usize>,
    /// When the owner's face last matched exactly one person in view.
    owner_at: u64,
    pending: Option<(usize, u64)>,
    seen: bool,
    anchor: Option<(u64, [f32; 2], Option<u16>)>,
    moving_until: u64,
    body: Body,
    items: BTreeMap<String, Item>,
    cue: Option<(u64, &'static str)>,
}
#[derive(Clone)]
pub struct Awareness {
    state: Arc<Mutex<State>>,
    pose: watch::Sender<Option<Landmarks>>,
    last_pose: watch::Sender<Option<Landmarks>>,
}
impl Default for Awareness {
    fn default() -> Self {
        Self {
            state: Default::default(),
            pose: watch::channel(None).0,
            last_pose: watch::channel(None).0,
        }
    }
}
impl Awareness {
    /// The newest pose, also with several people in view. Stays when a pose
    /// is missing. The reader judges its age.
    pub fn last_landmarks(&self) -> watch::Receiver<Option<Landmarks>> {
        self.last_pose.subscribe()
    }
    pub fn landmarks(&self) -> watch::Receiver<Option<Landmarks>> {
        self.pose.subscribe()
    }
    pub fn observe(
        &self,
        frame: &Frame,
        world: &World,
        pose: Option<Landmarks>,
        owner: Option<[f32; 2]>,
        head_moving: bool,
        now: u64,
    ) {
        let at = frame.detections.captured_at_ms;
        if now.abs_diff(at) > 400 {
            return;
        }
        let mut s = self.state.lock().unwrap();
        if at <= s.at || s.frame.is_some_and(|id| frame.detections.frame <= id) {
            return;
        }
        kepler_core::rates::observed();
        if s.at > 0 && at - s.at > 500 {
            s.lost = true;
            s.description = None;
            s.tracks.current.clear();
        }
        s.frame = Some(frame.detections.frame);
        if at - s.at > 500 {
            s.pending = None;
            s.anchor = None;
            s.body = Body::default();
            s.items.clear();
        }
        s.at = at;
        let people = world
            .visible(now)
            .filter(|o| o.label == "person")
            .collect::<Vec<_>>();
        let count = people.len();
        let mut events = vec![];
        if s.lost {
            events.push((
                "gap",
                at,
                "view interrupted, intervening actions unknown".into(),
            ));
            s.lost = false;
        }
        s.tracks.update(frame, world, at, head_moving, &mut events);
        if head_moving {
            s.pending = None;
            s.people = Some(count);
        } else if s.people != Some(count) {
            if let Some((n, start)) = s.pending
                && n == count
            {
                if at - start >= if n == 0 { 650 } else { 280 } {
                    if n == 0 && s.seen {
                        events.push(("left", start, "person left view".into()));
                    }
                    if n > 0 && s.people == Some(0) && s.seen {
                        events.push((
                            "returned",
                            start,
                            "person back in view, identity unknown".into(),
                        ));
                    }
                    if s.people.is_some_and(|last| last < n) {
                        events.push(("arrival", start, "more people visible".into()));
                    }
                    if s.people.is_some_and(|last| last > n && n > 0) {
                        events.push(("left", start, "fewer people visible".into()));
                    }
                    s.people = Some(n);
                    s.pending = None;
                    s.seen |= n > 0;
                    s.revision += 1;
                }
            } else {
                s.pending = Some((count, at))
            }
        } else {
            s.pending = None;
        }
        if pose.is_some() {
            self.last_pose.send_replace(pose);
        }
        let pose = pose.filter(|p| at.abs_diff(p.at) < 250 && count == 1);
        self.pose.send_replace(pose);
        if count != 1 {
            s.anchor = None;
            s.body = Body::default();
            s.moving_until = 0;
        }
        if head_moving {
            s.body = Body::default();
        } else {
            s.body.observe(pose, at, &mut events);
        }
        if count == 1 && !head_moving {
            let o = people[0];
            let (x, y) = o.center();
            if let Some((t, [px, py], depth)) = s.anchor {
                let closer = depth
                    .zip(o.distance_mm)
                    .is_some_and(|(a, b)| a.saturating_sub(b) > 300);
                if at - t >= 450 {
                    if (x - px).hypot(y - py) > 0.045
                        || depth
                            .zip(o.distance_mm)
                            .is_some_and(|(a, b)| a.abs_diff(b) > 150)
                    {
                        if at >= s.moving_until {
                            events.push(("moving", t, "person moving".into()));
                        }
                        s.moving_until = at + 850;
                    }
                    if closer {
                        events.push(("closer", t, "person came closer".into()));
                    }
                    s.anchor = None;
                }
            }
            s.anchor.get_or_insert((at, [x, y], o.distance_mm));
        } else {
            s.anchor = None;
        }
        let objects = world
            .visible(now)
            .filter(|o| o.label != "person")
            .take(16)
            .collect::<Vec<_>>();
        let with_depth = pose.map(|l| (l, tracks::wrist_depth(frame, l)));
        for obj in &objects {
            if s.items.len() < 64 {
                s.items.entry(obj.label.clone()).or_default();
            }
        }
        for (name, item) in &mut s.items {
            let mut candidates = objects.iter().copied().filter(|o| o.label == *name);
            let first = candidates.next();
            let unique = candidates.next().is_none();
            item.update(
                name,
                first,
                with_depth.filter(|_| unique),
                at,
                head_moving,
                &mut events,
            );
        }
        let mut facts = format!("{count} people. ");
        let owner = owner.filter(|[x, y]| {
            people
                .iter()
                .filter(|o| {
                    let b = o.bounds;
                    *x >= b.x0 && *x <= b.x1 && *y >= b.y0 && *y <= b.y1
                })
                .count()
                == 1
        });
        if owner.is_some() {
            s.owner_at = at;
        }
        for o in people.iter().take(6) {
            let b = o.bounds;
            let matched =
                owner.is_some_and(|[x, y]| x >= b.x0 && x <= b.x1 && y >= b.y0 && y <= b.y1);
            facts += &format!(
                "{} {}, ",
                o.describe(),
                if matched {
                    "local owner match"
                } else {
                    "identity unknown"
                }
            );
        }
        if count == 1 {
            if at < s.moving_until {
                facts += "moving; ";
            }
            for (i, side) in ["left", "right"].iter().enumerate() {
                if pose.is_some_and(|l| l.points[15 + i].is_some()) {
                    facts += &format!(
                        "{side} wrist visible{}; ",
                        if s.body.raised[i].value == Some(true) {
                            " raised"
                        } else {
                            ""
                        }
                    );
                }
            }
            if at < s.body.wave_until {
                facts += "possible wave; ";
            }
            if pose.is_some()
                && let Some(up) = s.body.standing.value
            {
                facts += if up {
                    "likely standing; "
                } else {
                    "likely sitting; "
                };
            }
            if pose.is_some()
                && let Some(front) = s.body.facing.value
            {
                facts += if front {
                    "likely facing camera; "
                } else {
                    "likely turned away; "
                };
            }
        }
        for t in s
            .tracks
            .current
            .iter()
            .filter(|t| t.item.label != "person")
            .take(10)
        {
            facts += &format!(
                "#{} {} confidence {:.2}{}; ",
                t.id,
                t.item.describe(),
                t.confidence,
                if t.ambiguous {
                    " identity uncertain"
                } else {
                    ""
                }
            );
        }
        s.facts = facts;
        for (key, since, text) in events {
            s.revision += 1;
            if matches!(key, "wave" | "arrival") {
                s.cue = Some((at, key));
            }
            crate::markers::observe(key, now, s.revision);
            println!(
                "ACTION {key} {} at_ms={at} known_ms={now} revision={}",
                now.saturating_sub(since),
                s.revision
            );
            let body = matches!(
                key,
                "wrist"
                    | "left_raised"
                    | "right_raised"
                    | "both_raised"
                    | "lowered"
                    | "wave"
                    | "standing"
                    | "sitting"
                    | "facing"
                    | "turned_away"
            );
            let id = s
                .tracks
                .current
                .iter()
                .find(|t| {
                    if body {
                        t.item.label == "person"
                    } else {
                        text.contains(&t.item.label)
                    }
                })
                .filter(|t| !t.ambiguous)
                .map(|t| t.id);
            let (source, confidence) = match key {
                "picked_up" | "put_down" => ("pose+depth inferred", "low"),
                "wave" | "standing" | "sitting" | "facing" | "turned_away" => {
                    ("pose inferred", "medium")
                }
                "gap" => ("camera", "unknown"),
                _ if body => ("pose observed", "medium"),
                _ => ("detector observed", "medium"),
            };
            s.push(at, text, id, source, confidence);
        }
    }
    pub fn reset_session(&self) {
        let mut s = self.state.lock().unwrap();
        s.changes.clear();
        s.description = None;
        s.cue = None;
        s.revision += 1;
    }
    pub fn unavailable(&self) {
        self.pose.send_replace(None);
        let mut s = self.state.lock().unwrap();
        s.at = 0;
        s.frame = None;
        s.description = None;
        s.tracks.current.clear();
        s.lost = true;
        s.revision += 1;
    }
    pub(crate) fn tracks(&self, now: u64) -> Vec<Track> {
        let s = self.state.lock().unwrap();
        if s.at.abs_diff(now) > 400 {
            vec![]
        } else {
            s.tracks.current.clone()
        }
    }
    pub fn current(&self, now: u64) -> String {
        let s = self.state.lock().unwrap();
        let fresh = now.abs_diff(s.at) <= 500 && s.at > 0;
        let mut out = if fresh {
            format!("Observed {}ms ago: {}", now.saturating_sub(s.at), s.facts)
        } else {
            "Current view stale. Ask for another view.".into()
        };
        if fresh
            && let Some((at, text)) = &s.description
            && now.saturating_sub(*at) < 10000
        {
            out += &format!(
                " Earlier picture {} ms ago: {text}",
                now.saturating_sub(*at)
            );
        }
        let mut history = Vec::new();
        let mut size = out.len();
        for c in s.changes.iter().rev().filter(|c| c.expires >= now) {
            let id = c.id.map_or_else(String::new, |id| format!(" #{id}"));
            let row = format!(
                "{}ms ago {}{id} ({} {} confidence).",
                now.saturating_sub(c.at),
                c.text,
                c.source,
                c.confidence
            );
            if size + row.len() > 1450 {
                break;
            }
            size += row.len();
            history.push(row);
        }
        history.reverse();
        out += " Changes in order: ";
        out += &history.join(" ");
        out
    }
    /// Who is in view, in a few words. Empty while the view is stale. Every note
    /// takes up time in the conversation and long ones made the voice stop
    /// handing over requests, so details stay with the tools.
    pub fn brief(&self, now: u64) -> String {
        let s = self.state.lock().unwrap();
        if s.at == 0 || now.abs_diff(s.at) > 500 {
            return String::new();
        }
        let owner = s.owner_at > 0 && now.saturating_sub(s.owner_at) < 10_000;
        match s.people {
            None => String::new(),
            Some(0) => "Nobody in view.".into(),
            Some(1) if owner => "One person in view, the owner by face match.".into(),
            Some(1) => "One person in view.".into(),
            Some(n) if owner => format!("{n} people in view, one is the owner by face match."),
            Some(n) => format!("{n} people in view."),
        }
    }
    pub fn timestamp(&self) -> u64 {
        self.state.lock().unwrap().at
    }
    pub fn revision(&self) -> u64 {
        self.state.lock().unwrap().revision
    }
    pub fn cue(&self) -> Option<(u64, &'static str)> {
        self.state.lock().unwrap().cue
    }
}
impl State {
    fn push(
        &mut self,
        at: u64,
        text: String,
        id: Option<u64>,
        source: &'static str,
        confidence: &'static str,
    ) {
        let i = self.changes.partition_point(|c| c.at <= at);
        self.changes.insert(
            i,
            Change {
                at,
                text,
                id,
                source,
                confidence,
                expires: at + 120_000,
            },
        );
        if self.changes.len() > 20 {
            self.changes.pop_front();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kepler_core::{BoundingBox, Detection, Detections, Sight};
    fn pose(at: u64) -> Landmarks {
        let mut points = [None; 33];
        for (i, p) in [
            (0, [0.5, 0.2]),
            (11, [0.6, 0.35]),
            (12, [0.4, 0.35]),
            (15, [0.65, 0.18]),
            (16, [0.32, 0.55]),
            (23, [0.6, 0.65]),
            (24, [0.4, 0.65]),
            (25, [0.6, 0.71]),
            (26, [0.4, 0.71]),
        ] {
            points[i] = Some(p);
        }
        Landmarks {
            at,
            points,
            bounds: BoundingBox {
                x0: 0.1,
                x1: 0.9,
                y0: 0.,
                y1: 1.,
            },
        }
    }
    #[test]
    fn quick_gesture_survives_note_coalescing_and_expires_on_close() {
        let a = Awareness::default();
        let mut world = World::default();
        for at in (1000..=2000).step_by(50) {
            let mut l = pose(at);
            l.points[15] = Some([
                0.6,
                if (1200..1500).contains(&at) {
                    0.1
                } else {
                    0.65
                },
            ]);
            let frame = Arc::new(Frame {
                width: 1,
                height: 1,
                rgb: vec![0; 3],
                processed_at_ms: at,
                calibration_depth: None,
                centre_mm: None,
                intrinsics: None,
                fps: 28.,
                detections: Detections {
                    frame: at,
                    captured_at_ms: at,
                    objects: vec![Detection {
                        label: "person".into(),
                        bbox: l.bounds,
                        confidence: 0.99,
                        distance_mm: Some(1300),
                    }],
                },
            });
            world.observe(&Sight::Frame(frame.clone()), at);
            a.observe(&frame, &world, Some(l), None, false, at + 30);
            a.observe(&frame, &world, None, None, false, at + 32);
        }
        let line = a.current(2020);
        assert!(line.find("left raised").unwrap() < line.find("lowered").unwrap());
        assert!(!line.contains("possible wave"));
        // Gestures and moving things never reach the notes.
        assert_eq!(a.brief(2020), "One person in view.");
        assert_eq!(a.brief(9000), "");
        a.unavailable();
        assert!(a.current(2020).contains("stale"));
        a.reset_session();
        assert!(!a.current(2020).contains("raised"));
    }
    #[test]
    fn occlusion_and_camera_motion_never_complete_a_gesture() {
        let mut body = Body::default();
        let mut events = vec![];
        body.observe(Some(pose(1000)), 1000, &mut events);
        let mut hidden = pose(1150);
        hidden.points[15] = None;
        body.observe(Some(hidden), 1150, &mut events);
        body.observe(Some(pose(1210)), 1210, &mut events);
        assert!(!events.iter().any(|e| e.0 == "left_raised"));
        let a = Awareness::default();
        let mut world = World::default();
        for at in (1000..=2500).step_by(50) {
            let mut l = pose(at);
            l.points[15] = Some([0.3 + (at % 3) as f32 * 0.2, 0.12]);
            let frame = Arc::new(Frame {
                width: 1,
                height: 1,
                rgb: vec![0; 3],
                processed_at_ms: at,
                calibration_depth: None,
                centre_mm: None,
                intrinsics: None,
                fps: 28.,
                detections: Detections {
                    frame: at,
                    captured_at_ms: at,
                    objects: vec![Detection {
                        label: "person".into(),
                        bbox: l.bounds,
                        confidence: 0.99,
                        distance_mm: Some(1300),
                    }],
                },
            });
            world.observe(&Sight::Frame(frame.clone()), at);
            a.observe(&frame, &world, Some(l), None, true, at + 30);
        }
        assert!(a.state.lock().unwrap().changes.is_empty());
        assert!(!a.current(2510).contains("raised"));
    }
    #[test]
    fn stable_actions_need_distinct_frames_and_missing_points_expire() {
        let mut body = Body::default();
        let mut events = vec![];
        for t in (1000..=1400).step_by(100) {
            body.observe(Some(pose(t)), t, &mut events);
        }
        assert_eq!(
            events
                .iter()
                .filter(|e| e.0 != "wrist")
                .map(|e| e.0)
                .collect::<Vec<_>>(),
            ["left_raised", "facing", "sitting"]
        );
        assert!(events.iter().any(|e| e.2 == "left wrist visible"));
        for (i, x) in [0.55, 0.73, 0.56, 0.76, 0.56].into_iter().enumerate() {
            let mut l = pose(1500 + i as u64 * 100);
            l.points[0] = None;
            l.points.swap(11, 12);
            l.points[15] = Some([x, 0.1]);
            l.points[16] = Some([0.3, 0.2]);
            l.points[25] = Some([0.4, 0.92]);
            l.points[26] = Some([0.6, 0.92]);
            body.observe(Some(l), l.at, &mut events);
        }
        for key in [
            "both_raised",
            "right_raised",
            "standing",
            "wave",
            "turned_away",
        ] {
            assert!(events.iter().any(|e| e.0 == key), "{key}");
        }
        body.observe(None, 2600, &mut events);
        assert!(body.standing.value.is_none());
        let mut l = pose(2700);
        l.points[25] = None;
        for _ in 0..10 {
            body.observe(Some(l), 3000, &mut events);
        }
        assert!(body.standing.value.is_none() && body.raised[0].value.is_none());
    }
    #[test]
    fn object_requires_lift_with_wrist_then_visible_separation() {
        let mut events = vec![];
        let mut item = Item::default();
        for t in (1000..=2700).step_by(100) {
            let y = if (1700..2100).contains(&t) {
                0.42
            } else {
                0.65
            };
            let o = Observation {
                label: "cup".into(),
                bounds: BoundingBox {
                    x0: 0.45,
                    x1: 0.55,
                    y0: y - 0.05,
                    y1: y + 0.05,
                },
                distance_mm: Some(1100),
                seen_ms: t,
                since_ms: 1000,
            };
            let mut l = pose(t);
            if (1600..2100).contains(&t) {
                l.points[15] = Some([0.52, y]);
            }
            item.update(
                "cup",
                Some(&o),
                Some((l, [Some(1100); 2])),
                t,
                false,
                &mut events,
            );
        }
        assert_eq!(
            events.iter().map(|e| e.0).collect::<Vec<_>>(),
            ["appeared", "picked_up", "put_down"]
        );
    }
    #[test]
    fn loss_return_and_bounded_history_are_time_ordered() {
        let a = Awareness::default();
        let mut world = World::default();
        for t in (1000..=3600).step_by(100) {
            let mut objects = vec![];
            if !(1700..2900).contains(&t) {
                objects.push(Detection {
                    label: "person".into(),
                    confidence: 0.9,
                    bbox: pose(t).bounds,
                    distance_mm: Some(1400),
                });
            }
            let f = Arc::new(Frame {
                width: 1,
                height: 1,
                rgb: vec![0; 3],
                processed_at_ms: t,
                intrinsics: None,
                centre_mm: None,
                calibration_depth: None,
                fps: 28.,
                detections: Detections {
                    frame: t,
                    captured_at_ms: t,
                    objects,
                },
            });
            world.observe(&Sight::Frame(f.clone()), t);
            a.observe(&f, &world, None, None, false, t + 35);
        }
        let text = a.current(3640);
        assert!(text.contains("left view") && text.contains("back in view"));
        assert!(a.current(4500).contains("stale"));
        let mut s = a.state.lock().unwrap();
        for t in 0..30 {
            s.push(4000 + t, "x".into(), None, "test", "medium");
        }
        s.push(20, "late".into(), None, "test", "medium");
        assert_eq!(s.changes.len(), 20);
        assert_eq!(s.changes.front().unwrap().at, 4010);
    }
}
