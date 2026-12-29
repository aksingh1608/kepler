//! Single-person presence and target selection for hands-free room sessions.
//! All decisions stay local. This is presence detection, not identity verification.
use std::time::Duration;

use anyhow::{Result, bail};
use tokio::time::{Instant, timeout};

use crate::{Bus, Detection, Event, Frame, MultiPerson, Sight, SightReceiver, unix_ms};

pub(super) const ENTRY: Duration = Duration::from_millis(250);
const EXIT: Duration = Duration::from_secs(2);
const STALE: Duration = Duration::from_secs(1);
/// Aim point below the top of the person's box, as a fraction of its height.
const AIM_FROM_TOP: f32 = 0.25;
const PEOPLE_STABLE: Duration = Duration::from_millis(1500);

/// Location in the camera image, expressed as fractions from the left and top.
/// A visual observation only. There are no motor or laser commands here.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FollowTarget {
    pub x: f32,
    pub y: f32,
    /// Angle from the camera's optical axis to the aim point, in degrees,
    /// from the camera intrinsics: `[pan, tilt]`, positive to the right and
    /// up. `None` when the frame had no intrinsics.
    pub error_deg: Option<[f32; 2]>,
    pub distance_mm: Option<u16>,
    pub captured_at_ms: u64,
    /// Settle within the fine dead band (laser aiming), not the follow one.
    pub fine: bool,
}

/// Counts for the multi-person choice.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RoomStats {
    /// Frames with more than one person in view.
    pub crowded_frames: u64,
    /// Confirmed replacements of a lost track, including one-person frames.
    /// This is a geometric estimate, not identity recognition.
    pub jumps: u64,
}

#[derive(Default)]
struct PeopleCount {
    shown: Option<usize>,
    candidate: Option<(usize, Instant)>,
}

impl PeopleCount {
    fn observe(&mut self, n: usize, now: Instant) {
        if self.shown == Some(n) {
            self.candidate = None;
        } else if let Some((count, since)) = self.candidate
            && count == n
        {
            if now - since >= PEOPLE_STABLE {
                self.shown = Some(n);
                self.candidate = None;
            }
        } else {
            self.candidate = Some((n, now));
        }
    }
}

/// `Room::default()` holds still while more than one person is in view.
pub struct Room {
    multi: MultiPerson,
    first: Option<Instant>,
    last: Option<Instant>,
    active: bool,
    target: Option<FollowTarget>,
    tracker: crate::tracking::Tracker,
    stats: RoomStats,
    tracks: u64,
    count: PeopleCount,
    notes: Option<crate::context::CameraNotes>,
    owner: Option<tokio::sync::watch::Receiver<crate::OwnerPresence>>,
    captured: Option<u64>,
    expires: Option<Instant>,
}

impl Default for Room {
    fn default() -> Self {
        Self {
            multi: MultiPerson::Hold,
            first: None,
            last: None,
            active: false,
            target: None,
            tracker: Default::default(),
            stats: RoomStats::default(),
            tracks: 0,
            count: PeopleCount::default(),
            notes: None,
            owner: None,
            captured: None,
            expires: None,
        }
    }
}

impl Room {
    pub fn new(multi: MultiPerson) -> Self {
        Self {
            multi,
            ..Self::default()
        }
    }

    /// Enable compact camera notes for the live companion only.
    pub fn with_camera_notes(mut self, objects: bool) -> Self {
        self.notes = Some(crate::context::CameraNotes::new(objects));
        self
    }

    /// An owner match is only a conversation cue. It never authorizes
    /// access to the profile, nor does it override motion safeguards.
    pub fn set_owner_source(&mut self, source: tokio::sync::watch::Receiver<crate::OwnerPresence>) {
        self.owner = Some(source);
    }

    pub fn camera_note(&self) -> &str {
        self.notes.as_ref().map_or("", |notes| notes.text())
    }

    pub fn stats(&self) -> RoomStats {
        self.stats
    }

    /// Local track number. Remains stable during short gaps. Never use
    /// it as proof of identity or authorization.
    pub fn track_id(&self) -> Option<u64> {
        self.active.then_some(self.tracks)
    }

    /// Last stable count. None means unavailable, distinct from an empty room.
    pub fn people_count(&self) -> Option<usize> {
        self.count.shown
    }

    fn forget_track(&mut self) {
        self.tracker = Default::default();
        self.first = None;
        self.last = None;
        self.active = false;
        self.target = None;
    }

    fn reset(&mut self) {
        self.forget_track();
        self.count = PeopleCount::default();
        if let Some(notes) = &mut self.notes {
            notes.unavailable();
        }
        self.captured = None;
        self.expires = None;
    }

    fn observe(&mut self, frame: &Frame, now: Instant, wall_ms: u64) {
        let captured = frame.detections.captured_at_ms;
        let age = Duration::from_millis(wall_ms.abs_diff(captured));
        if age >= STALE || frame.width == 0 || frame.height == 0 {
            self.reset();
            return;
        }
        if self.expires.is_some_and(|deadline| now >= deadline) {
            self.reset();
        }
        // Replayed frames cannot extend a track or confirm a count.
        if self.captured.is_some_and(|last| captured <= last) {
            return;
        }
        self.captured = Some(captured);
        self.expires = Some(now + (STALE - age));
        let people: Vec<&Detection> = frame
            .detections
            .objects
            .iter()
            .filter(|d| d.label == "person" && d.valid_in(frame))
            .collect();
        self.count.observe(people.len(), now);
        if let Some(notes) = &mut self.notes {
            let owner = self.owner.as_ref().and_then(|rx| {
                let state = *rx.borrow();
                (rx.has_changed().is_ok() && state.available)
                    .then(|| !people.is_empty() && state.likely_present(wall_ms))
            });
            // Live debounces the complete note, including the count, for 1.5 s.
            // Using the already debounced count here would double that delay.
            notes.observe(frame, Some(people.len()), owner, now);
        }
        if people.is_empty() {
            self.first = None;
            self.target = None;
            self.tracker.miss();
            if self.last.is_none_or(|last| now - last >= EXIT) {
                self.forget_track();
            }
            return;
        }
        if people.len() > 1 {
            self.stats.crowded_frames += 1;
            if self.multi == MultiPerson::Hold {
                self.forget_track();
                return;
            }
        }
        self.last = Some(now);
        let person = match self.multi {
            MultiPerson::Hold => {
                let first = *self.first.get_or_insert(now);
                if !self.active && now - first < ENTRY {
                    return;
                }
                people[0]
            }
            MultiPerson::KeepTarget => {
                let Some(selection) = self.tracker.select(&people, frame, now) else {
                    self.target = None;
                    return;
                };
                if selection.switched {
                    self.stats.jumps += 1;
                    self.tracks += 1;
                    self.target = None;
                }
                selection.person
            }
        };
        if !self.active {
            self.tracks += 1;
            self.active = true;
        }
        let b = &person.bbox;
        // Aim at head and shoulders: the box's horizontal centre, a quarter of
        // its height below the top edge. Smooth frame-to-frame detection jitter.
        let x = (b.x0 + b.x1) * 0.5 / frame.width as f32;
        let y = (b.y0 + (b.y1 - b.y0) * AIM_FROM_TOP) / frame.height as f32;
        let previous = self.target;
        let x = previous.map_or(x, |p| p.x + 0.35 * (x - p.x));
        let y = previous.map_or(y, |p| p.y + 0.35 * (y - p.y));
        let error_deg = frame.intrinsics.filter(|k| k.valid()).map(|k| {
            let (pan, tilt) = k.angles_deg(x * frame.width as f32, y * frame.height as f32);
            [pan, tilt]
        });
        self.target = Some(FollowTarget {
            x,
            y,
            error_deg,
            distance_mm: person.distance_mm.filter(|&mm| mm > 0),
            captured_at_ms: captured,
            fine: false,
        });
    }

    /// Process one camera update, expiry or shutdown. Consumers that also
    /// need counts and track changes can inspect them after each call.
    pub async fn update(&mut self, bus: &Bus, sight: &mut SightReceiver) -> Result<bool> {
        self.update_selected(bus, sight, |_, target| target).await
    }

    /// Select a local target from this exact observation before publishing it.
    pub async fn update_selected(
        &mut self,
        bus: &Bus,
        sight: &mut SightReceiver,
        select: impl FnOnce(&Sight, Option<FollowTarget>) -> Option<FollowTarget>,
    ) -> Result<bool> {
        let mut current = Sight::NoPicture(String::new());
        let left = self
            .expires
            .map_or(STALE, |at| at.saturating_duration_since(Instant::now()));
        tokio::select! {
            biased;
            () = bus.stopped() => {
                self.reset();
                bus.publish(Event::FollowTarget(None));
                return Ok(false);
            }
            update = timeout(left, sight.changed()) => match update {
                Ok(Ok(())) => {
                    current = sight.borrow_and_update().clone();
                    match &current {
                    Sight::NoPicture(_) => self.reset(),
                    Sight::Frame(frame) => self.observe(frame, Instant::now(), unix_ms()),
                    }
                }
                Ok(Err(_)) => {
                    self.reset();
                    bus.publish(Event::FollowTarget(None));
                    bail!("camera feed closed");
                }
                Err(_) => self.reset(),
            }
        }
        let selected = select(&current, self.target);
        if selected != bus.target() {
            bus.publish(Event::FollowTarget(selected));
        }
        Ok(self.active)
    }

    /// Wait for a change in occupancy or shutdown, continuing to publish
    /// targets and immediately clearing them on a missed detection.
    pub async fn wait_for_change(&mut self, bus: &Bus, sight: &mut SightReceiver) -> Result<bool> {
        let active = self.active;
        loop {
            let current = self.update(bus, sight).await?;
            if bus.is_stopped() || current != active {
                return Ok(current && !bus.is_stopped());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BoundingBox, Detection, Detections, Intrinsics, sight_channel};
    use std::sync::Arc;

    fn frame(count: usize, left: f32, time: u64) -> Frame {
        Frame {
            width: 100,
            height: 100,
            rgb: Vec::new(),
            processed_at_ms: time,
            fps: 30.,
            calibration_depth: None,
            centre_mm: None,
            intrinsics: Some(Intrinsics {
                fx: 100.,
                fy: 100.,
                cx: 50.,
                cy: 50.,
            }),
            detections: Detections {
                frame: 0,
                captured_at_ms: time,
                objects: vec![
                    Detection {
                        label: "person".into(),
                        confidence: 0.9,
                        distance_mm: Some(1500),
                        bbox: BoundingBox {
                            x0: left,
                            y0: 10.,
                            x1: left + 20.,
                            y1: 90.
                        }
                    };
                    count
                ],
            },
        }
    }

    #[test]
    fn short_glimpses_do_not_activate_and_loss_clears_target_before_sleep() {
        let start = Instant::now();
        let mut room = Room::default();
        for (ms, count) in [(0, 1), (100, 0), (300, 1), (500, 1)] {
            room.observe(
                &frame(count, 10., ms),
                start + Duration::from_millis(ms),
                ms,
            );
            assert!(!room.active);
        }
        let now = start + Duration::from_millis(600);
        room.observe(&frame(1, 10., 600), now, 600);
        assert!(room.active);
        let target = room.target.unwrap();
        assert_eq!(target.distance_mm, Some(1500));
        assert_eq!(target.x, 0.2);
        // A quarter of the 10..90 box below its top, and degrees from the
        // intrinsics: positive pan is right, positive tilt is up.
        assert!((target.y - 0.3).abs() < 1e-6);
        let [pan, tilt] = target.error_deg.unwrap();
        assert!(
            (pan - (-30f32 / 100.).atan().to_degrees()).abs() < 1e-4,
            "{pan}"
        );
        assert!(
            (tilt - (20f32 / 100.).atan().to_degrees()).abs() < 1e-4,
            "{tilt}"
        );
        room.observe(&frame(1, 50., 650), now + Duration::from_millis(50), 650);
        let x = room.target.unwrap().x;
        assert!(x > 0.2 && x < 0.6);
        room.observe(&frame(0, 0., 700), now + Duration::from_millis(100), 700);
        assert!(room.active && room.target.is_none());
        room.observe(&frame(0, 0., 2800), now + Duration::from_millis(2200), 2800);
        assert!(!room.active);
    }

    #[test]
    fn a_group_or_stale_image_immediately_ends_the_session() {
        for (count, captured) in [(2, 2000), (1, 0)] {
            let mut room = Room::default();
            let start = Instant::now();
            room.observe(&frame(1, 0., 1500), start, 1500);
            room.observe(&frame(1, 0., 1750), start + ENTRY, 1750);
            assert!(room.active);
            room.observe(&frame(count, 0., captured), start + ENTRY * 2, 2000);
            assert!(!room.active && room.target.is_none());
        }
    }

    /// A frame with people at (left edge, depth in mm).
    fn crowd(people: &[(f32, u16)], time: u64) -> Frame {
        let mut f = frame(0, 0., time);
        f.detections.objects = people
            .iter()
            .map(|&(left, mm)| Detection {
                label: "person".into(),
                confidence: 0.9,
                distance_mm: Some(mm),
                bbox: BoundingBox {
                    x0: left,
                    y0: 10.,
                    x1: left + 20.,
                    y1: 90.,
                },
            })
            .collect();
        f
    }

    #[test]
    fn keep_target_stays_with_the_followed_person_when_a_second_appears() {
        let mut room = Room::new(MultiPerson::KeepTarget);
        let start = Instant::now();
        // One person on the left, far away.
        room.observe(&crowd(&[(10., 2500)], 0), start, 0);
        room.observe(&crowd(&[(12., 2500)], 300), start + ENTRY + ENTRY, 300);
        assert!(room.active);
        // A nearer second person on the right does not take over.
        for (i, ms) in [400u64, 450, 500].into_iter().enumerate() {
            let left = 14. + i as f32;
            room.observe(
                &crowd(&[(70., 900), (left, 2500)], ms),
                start + Duration::from_millis(ms),
                ms,
            );
            let t = room.target.unwrap();
            assert!(t.x < 0.4, "followed the other person: {}", t.x);
            assert_eq!(t.distance_mm, Some(2500));
        }
        assert_eq!(room.stats().crowded_frames, 3);
        assert_eq!(room.stats().jumps, 0);
    }

    #[test]
    fn keep_target_without_a_target_takes_the_nearest_person() {
        let mut room = Room::new(MultiPerson::KeepTarget);
        let start = Instant::now();
        room.observe(&crowd(&[(10., 2500), (70., 900)], 0), start, 0);
        room.observe(&crowd(&[(10., 2500), (70., 900)], 300), start + ENTRY, 300);
        let t = room.target.unwrap();
        assert_eq!(t.distance_mm, Some(900));
        assert!(t.x > 0.7);
    }

    #[test]
    fn hold_ends_the_target_when_a_second_person_appears() {
        let mut room = Room::new(MultiPerson::Hold);
        let start = Instant::now();
        room.observe(&crowd(&[(10., 2500)], 0), start, 0);
        room.observe(&crowd(&[(10., 2500)], 300), start + ENTRY, 300);
        assert!(room.target.is_some());
        room.observe(
            &crowd(&[(10., 2500), (70., 900)], 350),
            start + ENTRY * 2,
            350,
        );
        assert!(!room.active && room.target.is_none());
    }

    #[test]
    fn live_notes_include_only_stable_objects_and_reset_on_camera_loss() {
        for enabled in [true, false] {
            let t = Instant::now();
            let mut r = Room::new(MultiPerson::KeepTarget).with_camera_notes(enabled);
            for ms in [0, 300, 600, 1000, 1500] {
                let mut f = frame(2, 5., ms);
                f.detections.objects[1].label = "apple".into();
                r.observe(&f, t + Duration::from_millis(ms), ms);
                if ms == 0 {
                    assert!(!r.camera_note().contains("apple"));
                }
            }
            assert!(r.camera_note().contains("One person"));
            assert_eq!(r.camera_note().contains("apple (left)"), enabled);
            for ms in [1600, 2000, 2500, 3100] {
                show(&mut r, t, ms, &[OWNER, FRIEND]);
            }
            assert!(!r.camera_note().contains("apple"));
            assert!(r.camera_note().contains("Two people"));
            assert!(r.camera_note().contains("joined"));
            assert!(!r.camera_note().contains("the owner"));
            r.observe(&frame(0, 0., 3100), t + Duration::from_millis(4100), 4100);
            assert!(r.camera_note().contains("unavailable"));
            assert!(!r.camera_note().contains("Two people"));
        }
    }

    #[test]
    fn owner_hint_expires_and_cannot_override_the_track() {
        let t = Instant::now();
        let mut r = Room::new(MultiPerson::KeepTarget).with_camera_notes(true);
        let (tx, rx) = tokio::sync::watch::channel(crate::OwnerPresence::default());
        r.set_owner_source(rx);
        for ms in [0, 500, 1000, 1500] {
            tx.send_modify(|p| p.observe(true, ms));
            show(&mut r, t, ms, &[OWNER]);
        }
        assert!(r.camera_note().contains("the owner"));
        show(&mut r, t, 1550, &[FRIEND]);
        assert!(r.target.is_none());
        for ms in [1900, 2200, 2500] {
            show(&mut r, t, ms, &[OWNER]);
        }
        assert!(!r.camera_note().contains("the owner"));
    }

    const OWNER: (f32, u16) = (10., 2500);
    const FRIEND: (f32, u16) = (70., 900);

    fn show(room: &mut Room, t: Instant, ms: u64, people: &[(f32, u16)]) {
        room.observe(&crowd(people, ms), t + Duration::from_millis(ms), ms);
    }

    fn following(t: Instant) -> Room {
        let mut r = Room::new(MultiPerson::KeepTarget);
        show(&mut r, t, 0, &[OWNER]);
        show(&mut r, t, 260, &[OWNER]);
        assert_eq!(r.track_id(), Some(1));
        r
    }

    #[test]
    fn one_frame_dropout_never_hands_the_target_to_the_friend() {
        let t = Instant::now();
        let mut r = following(t);
        show(&mut r, t, 294, &[OWNER, FRIEND]);
        show(&mut r, t, 328, &[FRIEND]);
        assert!(r.target.is_none());
        for ms in [362, 396] {
            show(&mut r, t, ms, &[FRIEND, OWNER]);
            assert_eq!(r.target.unwrap().distance_mm, Some(2500));
            assert_eq!(r.track_id(), Some(1));
        }
        assert_eq!(
            r.stats(),
            RoomStats {
                crowded_frames: 3,
                jumps: 0
            }
        );
    }

    #[test]
    fn nearby_friend_at_the_same_depth_cannot_steal_a_missed_track() {
        let t = Instant::now();
        let mut r = following(t);
        let nearby = (32., 2500);
        show(&mut r, t, 300, &[OWNER, nearby]);
        for ms in [335, 370, 405] {
            show(&mut r, t, ms, &[nearby]);
            assert!(r.target.is_none(), "followed a recently seen bystander");
        }
        show(&mut r, t, 440, &[nearby, OWNER]);
        assert_eq!(r.target.unwrap().x, 0.2);
        assert_eq!(r.stats().jumps, 0);
    }

    #[test]
    fn replacement_requires_grace_and_consistency_and_counts_once() {
        for replacement in [FRIEND, (10., 900), (70., 2500)] {
            let t = Instant::now();
            let mut r = following(t);
            for ms in [300, 450, 600, 759] {
                show(&mut r, t, ms, &[replacement]);
                assert!(r.target.is_none());
                assert_eq!(r.stats().jumps, 0);
            }
            for ms in [780, 815, 850] {
                show(&mut r, t, ms, &[replacement]);
                let target = r.target.unwrap();
                assert_eq!(target.x, (replacement.0 + 10.) / 100.);
                assert_eq!(target.distance_mm, Some(replacement.1));
                assert_eq!(r.stats().jumps, 1);
                assert_eq!(r.track_id(), Some(2));
            }
        }
    }

    #[test]
    fn a_glimpse_after_a_gap_does_not_confirm_a_replacement() {
        let t = Instant::now();
        let mut r = following(t);
        show(&mut r, t, 310, &[FRIEND]);
        show(&mut r, t, 550, &[]);
        show(&mut r, t, 800, &[FRIEND]);
        assert!(r.target.is_none());
        show(&mut r, t, 820, &[OWNER]);
        assert_eq!(r.track_id(), Some(1));
        assert_eq!(r.stats().jumps, 0);
        assert_eq!(r.target.unwrap().distance_mm, Some(2500));
    }

    #[test]
    fn crossing_uses_motion_but_ambiguous_frames_never_drive_the_head() {
        let t = Instant::now();
        let mut r = following(t);
        for (ms, x) in [(310, 15.), (360, 20.), (410, 25.)] {
            show(&mut r, t, ms, &[(x, 2500)]);
        }
        show(&mut r, t, 460, &[(30., 2500), (30., 2500)]);
        assert!(r.target.is_none());
        show(&mut r, t, 510, &[(25., 2500), (35., 2500)]);
        assert_eq!(r.target.unwrap().x, 0.45);
        assert_eq!(r.stats().jumps, 0);
    }

    #[test]
    fn missing_depth_does_not_erase_recent_evidence_or_invent_a_range() {
        let t = Instant::now();
        let mut r = following(t);
        show(&mut r, t, 300, &[(10., 0)]);
        assert_eq!(r.target.unwrap().distance_mm, None);
        show(&mut r, t, 340, &[(10., 900), (12., 2500)]);
        assert_eq!(r.target.unwrap().distance_mm, Some(2500));
    }

    #[test]
    fn invalid_boxes_and_intrinsics_cannot_produce_a_motion_command() {
        let t = Instant::now();
        let mut r = following(t);
        let mut f = crowd(&[OWNER], 300);
        f.intrinsics.as_mut().unwrap().fx = 0.;
        r.observe(&f, t + Duration::from_millis(300), 300);
        assert_eq!(r.target.unwrap().error_deg, None);
        for (ms, x) in [(340, f32::NAN), (380, -1.), (420, 95.)] {
            show(&mut r, t, ms, &[(x, 2500)]);
            assert!(r.target.is_none());
        }
    }

    #[test]
    fn count_requires_continuous_fresh_evidence_after_a_stall() {
        let t = Instant::now();
        let mut r = Room::default();
        for ms in [0, 500, 1000, 1500] {
            show(&mut r, t, ms, &[OWNER]);
        }
        assert_eq!(r.people_count(), Some(1));
        show(&mut r, t, 1550, &[OWNER, FRIEND]);
        show(&mut r, t, 1600, &[OWNER]);
        assert_eq!(r.people_count(), Some(1));
        for ms in [1700, 2200, 2700, 3200] {
            show(&mut r, t, ms, &[OWNER, FRIEND]);
        }
        assert_eq!(r.people_count(), Some(2));
        show(&mut r, t, 3300, &[]);
        show(&mut r, t, 4400, &[]);
        assert_eq!(r.people_count(), None);
        for ms in [4900, 5400, 5899] {
            show(&mut r, t, ms, &[]);
            assert_eq!(r.people_count(), None);
        }
        show(&mut r, t, 5900, &[]);
        assert_eq!(r.people_count(), Some(0));
    }

    #[test]
    fn replay_cannot_confirm_entry_or_count_a_crowd_twice() {
        let t = Instant::now();
        let mut r = Room::new(MultiPerson::KeepTarget);
        for (ms, captured) in [(0, 100), (300, 100), (400, 90)] {
            r.observe(
                &crowd(&[OWNER, FRIEND], captured),
                t + Duration::from_millis(ms),
                100 + ms,
            );
        }
        assert_eq!(r.stats().crowded_frames, 1);
        assert!(r.target.is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn a_missed_person_clears_the_bus_before_a_replacement_can_arm() {
        let bus = Bus::new(1);
        let (camera, mut sight) = sight_channel();
        let mut r = Room::new(MultiPerson::KeepTarget);
        let now = unix_ms();
        let mut last = 0;
        for (ms, people) in [
            (0, vec![OWNER]),
            (260, vec![OWNER]),
            (300, vec![FRIEND]),
            (340, vec![OWNER, FRIEND]),
        ] {
            tokio::time::advance(Duration::from_millis(ms - last)).await;
            last = ms;
            camera.send_replace(Sight::Frame(Arc::new(crowd(&people, now - 340 + ms))));
            r.update(&bus, &mut sight).await.unwrap();
            assert_eq!(
                bus.target().and_then(|v| v.distance_mm),
                matches!(ms, 260 | 340).then_some(2500)
            );
        }
        drop(camera);
        assert!(r.update(&bus, &mut sight).await.is_err());
        assert_eq!(bus.target(), None);
        assert_eq!(r.track_id(), None);
    }

    #[tokio::test(start_paused = true)]
    async fn stalled_feed_clears_tracked_person_and_releases_voice_session() {
        let bus = Bus::new(8);
        let mut events = bus.subscribe();
        let (camera, mut sight) = sight_channel();
        let mut room = Room::default();
        let now = unix_ms();
        room.observe(&frame(1, 0., now - 1), Instant::now(), now);
        tokio::time::advance(ENTRY).await;
        camera.send_replace(Sight::Frame(Arc::new(frame(1, 0., unix_ms()))));
        assert!(room.wait_for_change(&bus, &mut sight).await.unwrap());
        assert!(matches!(
            events.try_recv(),
            Ok(Event::FollowTarget(Some(_)))
        ));
        assert!(!room.wait_for_change(&bus, &mut sight).await.unwrap());
        assert!(matches!(events.try_recv(), Ok(Event::FollowTarget(None))));
    }
}
