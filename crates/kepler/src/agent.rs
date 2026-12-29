//! Local state. Camera and motion never wait for network, disk or speech.
use anyhow::{Context, Result, bail, ensure};
use kepler_core::{FollowTarget, NeckConfig, OwnerPresence, Sight, World, unix_ms};
use memory::{Reminder, Store};
use serde_json::Value;
use std::{
    process::Command,
    sync::{Arc, Mutex, atomic::AtomicU64},
    time::{Duration, Instant},
};
use tokio::sync::watch;

type Angles = [f32; 2];
mod find;
mod learn;
mod pointing;
mod run;
pub use run::CompanionRun;
pub mod lessons;
mod objects;
mod places;
mod scan;
mod session;
pub mod tools;
mod verify;

#[derive(Default, Clone, Copy, PartialEq, Debug)]
enum Follow {
    #[default]
    Tracked,
    Nearest,
    Owner,
    Friend,
    Nobody,
    #[cfg(feature = "owner")]
    Joint(eyes::pose::Joint),
}

#[derive(Clone, Copy)]
struct Pose {
    angles: Angles,
    moving: bool,
    armed: bool,
    at: u64,
}

struct Turn {
    goal: Angles,
    back: Angles,
    until: Instant,
    returning: bool,
    /// Aim within the fine dead band.
    fine: bool,
}

#[derive(Default)]
struct Body {
    pose: Option<Pose>,
    lens: Option<(kepler_core::Intrinsics, u32, u32, u64)>,
    follow: Follow,
    friend: Option<String>,
    stable: u8,
    #[cfg(feature = "owner")]
    acquiring: Option<Instant>,
    turn: Option<Turn>,
    /// A scan or search owns the head. Only turns with this id are accepted.
    scanning: bool,
    sweep: u64,
    /// The last fresh person, and whether that loss was already searched.
    seen: Option<Instant>,
    searched: bool,
    /// Pan angle at which somebody was last seen.
    last_person: Option<f32>,
    /// When the owner's face was last matched in this conversation.
    owner_at: Option<Instant>,
    /// A fresh look that did not fit the map: head pan and time.
    misfit: Option<(f32, Instant)>,
    /// A new map was started: compare it with the archived ones once.
    compare: bool,
    learned_at: Option<Instant>,
    /// Bearing of the last voice, in head degrees.
    voice: Option<(f32, Instant)>,
    // Reserved from the first turn until OFF acknowledgement.
    laser_epoch: u64,
    lit: bool,
    laser_fault: bool,
    laser_on: bool,
}

#[derive(Clone)]
pub struct Agent {
    pub trace: crate::trace::Trace,
    pub lessons: lessons::Lessons,
    pub awareness: crate::scene::Awareness,
    pub moved_ms: Arc<AtomicU64>,
    pub store: Store,
    pub faces: kepler_core::faces::Faces,
    pub profile: Option<kepler_core::faces::Owner>,
    #[cfg(feature = "owner")]
    pub joints: Option<eyes::pose::Worker>,
    scene: Arc<Mutex<World>>,
    owner: Option<watch::Receiver<OwnerPresence>>,
    body: Arc<Mutex<Body>>,
    neck: NeckConfig,
    task: Arc<Mutex<session::Task>>,
    stationary: bool,
    pub frame_hands: bool,
    pub base: String,
    pub stopping: Arc<std::sync::atomic::AtomicBool>,
    /// Something to tell the user from work nobody asked for just now.
    pub announce: Arc<Mutex<Option<(String, Instant)>>>,
    /// Camera, detector and pose are healthy: the head may power up.
    pub armable: Arc<std::sync::atomic::AtomicBool>,
    pointer: Option<Arc<pointing::Pointer>>,
}

// Use the host zoneinfo database, including Berlin's historical and future DST rules.
// No shell or user-provided options.
fn date(instant: &str, format: &str) -> Result<String> {
    let output = Command::new("/usr/bin/date")
        .env("TZ", "Europe/Berlin")
        .env("LC_ALL", "C")
        .args(["--date", instant, format])
        .output()?;
    ensure!(output.status.success(), "invalid Berlin date");
    Ok(String::from_utf8(output.stdout)?.trim().to_owned())
}

pub fn berlin(now: u64) -> Result<String> {
    Ok(format!(
        "{} Europe/Berlin",
        date(&format!("@{}", now / 1000), "+%F %T %Z")?
    ))
}

fn due(when: &str, now: u64) -> Result<u64> {
    let ms = if let Some(seconds) = when.strip_prefix('+') {
        let delay = seconds.parse::<u64>()?;
        ensure!((1..=2592000).contains(&delay), "invalid delay");
        now.checked_add(delay * 1000).context("invalid delay")?
    } else {
        ensure!(
            when.len() == 16
                && when
                    .bytes()
                    .all(|c| c.is_ascii_digit() || b"- :".contains(&c)),
            "use YYYY-MM-DD HH:MM"
        );
        let s = date(when, "+%s")?.parse::<u64>()?;
        ensure!(
            date(&format!("@{s}"), "+%F %R")? == when,
            "invalid local time"
        );
        s.checked_mul(1000).context("invalid time")?
    };
    ensure!(
        ms > now && ms - now <= 2_592_000_000,
        "use a future time within 30 days"
    );
    Ok(ms)
}

fn argument<'a>(args: &'a Value, key: &str) -> Result<&'a str> {
    args[key]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.chars().count() <= 300 && !s.contains(char::is_control))
        .context("missing or invalid argument")
}

impl Agent {
    pub fn new(
        neck: NeckConfig,
        owner: Option<watch::Receiver<OwnerPresence>>,
        store: Store,
    ) -> Self {
        Self {
            trace: Default::default(),
            lessons: Default::default(),
            awareness: Default::default(),
            neck,
            task: Default::default(),
            stationary: false,
            frame_hands: false,
            base: "fixed".into(),
            stopping: Default::default(),
            pointer: None,
            announce: Default::default(),
            armable: Default::default(),
            #[cfg(feature = "owner")]
            joints: None,
            owner,
            store,
            faces: Default::default(),
            profile: None,
            scene: Default::default(),
            body: Default::default(),
            moved_ms: Default::default(),
        }
    }

    pub fn stationary(mut self) -> Self {
        self.stationary = true;
        self
    }

    pub fn motion_range(&self) -> Option<String> {
        let n = &self.neck;
        (!self.stationary).then(|| {
            format!(
                "Active range from centre in degrees: {} left, {} right, {} up, {} down.",
                (-n.pan.min_deg).min(90),
                n.pan.max_deg.min(90),
                n.tilt.max_deg.min(39),
                (-n.tilt.min_deg).min(13)
            )
        })
    }

    pub fn feedback(&self, positions: [u16; 2], moving: bool, armed: bool) {
        let axes = [self.neck.pan, self.neck.tilt];
        let angles = std::array::from_fn(|i| {
            let axis = axes[i];
            (positions[i] as f32 - axis.center as f32) * 360. / 4096.
                * if axis.reversed { -1. } else { 1. }
        });
        let mut b = self.body.lock().unwrap();
        b.stable = if !moving
            && armed
            && b.pose.is_some_and(|p| {
                p.armed && !p.moving && unix_ms().abs_diff(p.at) < 250 && settled(p, angles)
            }) {
            b.stable.saturating_add(1)
        } else {
            0
        };
        b.pose = Some(Pose {
            angles,
            moving,
            armed,
            at: unix_ms(),
        });
    }

    fn presence(&self) -> Option<OwnerPresence> {
        self.owner
            .as_ref()
            .and_then(|rx| rx.has_changed().ok().map(|_| *rx.borrow()))
            .filter(|o| o.available)
    }

    pub fn motion_started(&self) -> bool {
        self.pose().is_ok_and(|p| p.armed)
    }
    fn pose(&self) -> Result<Pose> {
        self.body
            .lock()
            .unwrap()
            .pose
            .filter(|p| unix_ms().abs_diff(p.at) < 250)
            .context("head feedback unavailable")
    }

    /// The only output to the neck is a fresh angular target. No writes or raw goals.
    pub fn select(&self, sight: &Sight, tracked: Option<FollowTarget>) -> Option<FollowTarget> {
        self.select_at(sight, tracked, unix_ms(), None)
    }

    fn select_at(
        &self,
        sight: &Sight,
        tracked: Option<FollowTarget>,
        now: u64,
        estimate: Option<kepler_core::Landmarks>,
    ) -> Option<FollowTarget> {
        let mut scene = self.scene.lock().unwrap();
        let public =
            !matches!(sight, Sight::Frame(f) if !self.faces.shareable(f.detections.captured_at_ms));
        if public {
            scene.observe(sight, now);
        } else {
            scene.observe(&Sight::NoPicture("private".into()), now);
            self.awareness.unavailable();
        }
        let mut tracked = tracked;
        if matches!(sight, Sight::NoPicture(_)) {
            self.awareness.unavailable();
        }
        if let Sight::Frame(f) = sight {
            #[cfg(feature = "owner")]
            let landmarks = self.joints.as_ref().and_then(|worker| {
                // Several people: the followed one, else the largest.
                let people = scene.visible(now).filter(|o| o.label == "person");
                let person = people.min_by(|a, b| {
                    let rank = |o: &kepler_core::Observation| match tracked {
                        Some(t) => (o.center().0 - t.x).abs(),
                        None => -o.bounds.area(),
                    };
                    rank(a).total_cmp(&rank(b))
                })?;
                worker.sample(f, person.bounds)
            });
            #[cfg(not(feature = "owner"))]
            let landmarks: Option<kepler_core::Landmarks> = None;
            let landmarks = landmarks.or(estimate);
            if public {
                self.body.lock().unwrap().lens = f
                    .intrinsics
                    .map(|k| (k, f.width, f.height, f.detections.captured_at_ms));
                self.awareness.observe(
                    f,
                    &scene,
                    landmarks,
                    self.presence().and_then(|p| p.fresh_location(now)),
                    now.saturating_sub(self.moved_ms.load(std::sync::atomic::Ordering::Relaxed))
                        < 300,
                    now,
                );
            }
            // Only bias an existing normal follow target. Never acquire or
            // prolong tracking from a landmark, or override an explicit turn.
            if self.frame_hands
                && scene.visible(now).filter(|o| o.label == "person").count() == 1
                && let (Some(t), Some(l), Some(k)) = (&mut tracked, landmarks, f.intrinsics)
                && let Some(y) = l.points[15..17]
                    .iter()
                    .flatten()
                    .map(|p| p[1])
                    .reduce(f32::min)
                && y < 0.18
                && t.y > 0.38
                && let Some(error) = &mut t.error_deg
            {
                let aim = t.y.min((t.y + y) * 0.5).clamp(0.1, 0.5);
                let tilt = k.angles_deg(t.x * f.width as f32, aim * f.height as f32).1;
                if tilt.is_finite() {
                    error[1] = tilt;
                }
            }
        }
        if self.stationary || self.stopping.load(std::sync::atomic::Ordering::Acquire) {
            return None;
        }
        let Sight::Frame(f) = sight else { return None };
        let stamp = f.detections.captured_at_ms;
        if now.checked_sub(stamp)? >= 250 {
            return None;
        }
        let mut body = self.body.lock().unwrap();
        let pose = body.pose;
        if body.lit || body.laser_fault || (body.laser_on && body.turn.is_none()) {
            return None;
        }
        if tracked.is_some() {
            body.seen = Some(Instant::now());
            body.searched = false;
            body.last_person = tracked
                .as_ref()
                .and_then(|t| Some(pose?.angles[0] + t.error_deg?[0]));
        }
        if let Some(turn) = &mut body.turn {
            let p = pose.filter(|p| p.armed && now.abs_diff(p.at) < 250)?;
            let t = Instant::now();
            if t >= turn.until && !turn.returning {
                turn.goal = turn.back;
                turn.returning = true;
                turn.fine = false;
                turn.until = t + travel(turn.goal, p.angles);
            }
            let error = delta(turn.goal, p.angles);
            if turn.returning && (t >= turn.until || settled(p, turn.goal)) {
                body.turn = None;
            } else {
                return Some(FollowTarget {
                    x: 0.5,
                    y: 0.5,
                    error_deg: Some(error),
                    distance_mm: None,
                    captured_at_ms: stamp,
                    fine: turn.fine,
                });
            }
        }
        let people = scene.visible(now).filter(|o| o.label == "person");
        let selected = match body.follow {
            Follow::Tracked => return tracked,
            Follow::Nobody => return None,
            #[cfg(feature = "owner")]
            Follow::Joint(joint) => {
                let t = tracked?;
                let mut candidates = people.filter(|o| {
                    let b = o.bounds;
                    t.x >= b.x0 && t.x <= b.x1 && t.y >= b.y0 && t.y <= b.y1
                });
                let person = candidates.next()?;
                if candidates.next().is_some() {
                    return None;
                }
                let ([x, y], at) = self.joints.as_ref()?.target(f, person.bounds, joint)?;
                let k = f.intrinsics?;
                let (pan, tilt) = k.angles_deg(x * f.width as f32, y * f.height as f32);
                if !pan.is_finite() || !tilt.is_finite() || k.fx <= 0. || k.fy <= 0. {
                    return None;
                }
                if let Some(start) = body.acquiring.take() {
                    println!(
                        "FEATURE {} ok {} landmark",
                        joint.label(),
                        start.elapsed().as_millis()
                    );
                }
                return Some(FollowTarget {
                    x,
                    y,
                    error_deg: Some([pan, tilt]),
                    distance_mm: person.distance_mm,
                    captured_at_ms: at,
                    fine: false,
                });
            }
            Follow::Nearest => {
                tracked?;
                people.min_by_key(|o| o.distance_mm.unwrap_or(u16::MAX))?
            }
            Follow::Owner | Follow::Friend => {
                let place = if body.follow == Follow::Owner {
                    self.presence().and_then(|p| p.fresh_location(now))
                } else {
                    body.friend
                        .as_deref()
                        .and_then(|name| self.faces.location(name, now))
                };
                // The face is not readable in every picture. Stay with the
                // tracked person until it is.
                let Some([x, y]) = place else { return tracked };
                let mut candidates = people.filter(|o| {
                    let b = o.bounds;
                    x >= b.x0 && x <= b.x1 && y >= b.y0 && y <= b.y1
                });
                let person = candidates.next()?;
                if candidates.next().is_some() {
                    return None;
                }
                person
            }
        };
        let b = selected.bounds;
        let x = selected.center().0;
        let y = b.y0 + 0.25 * (b.y1 - b.y0);
        let k = f.intrinsics?;
        if ![k.fx, k.fy, k.cx, k.cy].iter().all(|v| v.is_finite()) || k.fx <= 0. || k.fy <= 0. {
            return None;
        }
        let (pan, tilt) = k.angles_deg(x * f.width as f32, y * f.height as f32);
        Some(FollowTarget {
            x,
            y,
            error_deg: Some([pan, tilt]),
            distance_mm: selected.distance_mm,
            captured_at_ms: stamp,
            fine: false,
        })
    }

    fn people(&self, now: u64) -> String {
        let scene = self.scene.lock().unwrap();
        let people = scene
            .visible(now)
            .filter(|o| o.label == "person" && now.abs_diff(o.seen_ms) < 400)
            .map(|o| o.describe())
            .collect::<Vec<_>>();
        let owner = match self.presence() {
            None => "Owner matching unavailable.",
            Some(p)
                if p.fresh_location(now).is_some_and(|[x, y]| {
                    scene
                        .visible(now)
                        .filter(|o| {
                            let b = o.bounds;
                            o.label == "person"
                                && now.abs_diff(o.seen_ms) < 400
                                && x >= b.x0
                                && x <= b.x1
                                && y >= b.y0
                                && y <= b.y1
                        })
                        .count()
                        == 1
                }) =>
            {
                "The owner is likely visible. Speaker unknown."
            }
            _ => "No confirmed local owner match.",
        };
        format!(
            "{} people detected. {} {owner} Local friend matches: {:?}. Enrolled friends are friends of the owner. Speaker unknown. Ask who is speaking when uncertain. {}",
            people.len(),
            people.join(", "),
            self.faces.friends(),
            self.profile.as_ref().map_or(String::new(), |p| format!(
                "{} is the {}. This profile alone never identifies the speaker.",
                p.name, p.relationship
            ))
        )
    }

    fn bounded(&self, angles: Angles) -> Result<Angles> {
        let mut result = angles;
        for (i, axis) in [self.neck.pan, self.neck.tilt].into_iter().enumerate() {
            ensure!(angles[i].is_finite(), "invalid angle");
            let lo = (axis.min_deg as f32).max([-90., -13.][i]);
            let hi = (axis.max_deg as f32).min([90., 39.][i]);
            result[i] = angles[i].clamp(lo, hi);
        }
        Ok(result)
    }

    fn begin_turn(&self, goal: Angles) -> Result<Angles> {
        self.request_turn(goal, None)
    }

    /// A turn on request replaces a running scan or search. A sweep turn is
    /// valid only while its own sweep still owns the head.
    fn request_turn(&self, goal: Angles, sweep: Option<u64>) -> Result<Angles> {
        let p = self.pose()?;
        ensure!(p.armed, "head is not armed");
        ensure!(self.bounded(goal)? == goal, "outside active range");
        let task = self.task.lock().unwrap();
        // An automatic search also runs between conversations.
        ensure!(sweep.is_some() || !task.cancelled, "cancelled");
        let mut body = self.body.lock().unwrap();
        ensure!(
            !self.stopping.load(std::sync::atomic::Ordering::Acquire),
            "stopping"
        );
        ensure!(!body.laser_fault, "laser fault, motion is locked");
        ensure!(!body.laser_on, "the laser is still in use");
        match sweep {
            Some(id) => ensure!(
                body.scanning && body.sweep == id,
                "replaced by a newer request"
            ),
            None => body.end_sweep(),
        }
        let back = body.turn.as_ref().map_or(p.angles, |t| t.back);
        body.turn = Some(Turn {
            goal,
            back,
            until: Instant::now() + travel(goal, p.angles) + HOLD,
            returning: false,
            fine: false,
        });
        Ok(goal)
    }

    async fn wait_turn(&self, goal: Angles) -> Result<()> {
        let start = Instant::now();
        let limit = travel(goal, self.pose()?.angles);
        loop {
            tokio::time::sleep(Duration::from_millis(40)).await;
            let p = self.pose()?;
            ensure!(p.armed, "motion stopped");
            ensure!(start.elapsed() < limit, "turn timed out");
            let mut body = self.body.lock().unwrap();
            let turn = body
                .turn
                .as_mut()
                .filter(|t| !t.returning && t.goal == goal)
                .context("turn cancelled")?;
            if settled(p, goal) && (!turn.fine || on_goal(p, goal)) {
                turn.until = Instant::now() + HOLD;
                return Ok(());
            }
        }
    }

    fn local(&self, name: &str, args: &Value) -> Result<String> {
        let now = unix_ms();
        match name {
            "learn_face" | "learn_face_photo" => {
                ensure!(self.presence().is_some(), "matcher unavailable");
                self.faces
                    .introduce(argument(args, "name")?, name == "learn_face_photo")
            }
            "correct_face" | "forget_face" => {
                let result = if name == "forget_face" {
                    self.faces.forget(argument(args, "name")?)
                } else {
                    self.faces
                        .correct(argument(args, "old")?, argument(args, "new")?)
                };
                if result.is_ok() {
                    self.cancel_request(true);
                    self.awareness.reset_session();
                }
                result
            }
            "time" => berlin(now),
            "manage" => self.manage(args),
            "who_is_here" => Ok(self.people(now)),
            "where_is" => self.locate(argument(args, "object")?, now),
            "compare" => self.compare(args, now),
            "remember" => {
                let note = argument(args, "note")?;
                self.store.update(|p| p.remember(note.to_owned()))?;
                Ok("Note saved locally.".into())
            }
            "recall" => {
                if !self.household_clear() {
                    return Ok(
                        "I only read saved notes to the owner alone, and I have not recognised the owner's face yet.".into(),
                    );
                }
                let topic = argument(args, "topic")?.to_lowercase();
                let facts = self
                    .store
                    .snapshot()
                    .facts
                    .into_iter()
                    .filter(|s| s.to_lowercase().contains(&topic))
                    .take(3)
                    .collect::<Vec<_>>();
                Ok(serde_json::to_string(&facts)?)
            }
            "set_reminder" => {
                let message = argument(args, "text")?.to_owned();
                let due_ms = due(argument(args, "when")?, now)?;
                let at = berlin(due_ms)?;
                self.store
                    .update(|p| p.schedule(Reminder { due_ms, message }))?;
                Ok(format!(
                    "Saved for {at}, announced in an active conversation or on next wake."
                ))
            }
            "teach_place" => {
                let key = argument(args, "name")?.to_lowercase();
                ensure!(key.len() <= 64, "place name too long");
                let p = self.pose()?;
                ensure!(
                    p.armed && !p.moving && self.body.lock().unwrap().stable >= 1,
                    "wait for the head to settle"
                );
                let angles = p.angles;
                ensure!(self.bounded(angles)? == angles, "outside active range");
                self.store.update(|profile| {
                    ensure!(
                        profile.places.len() < 64 || profile.places.contains_key(&key),
                        "place limit"
                    );
                    profile.aliases.remove(&key);
                    profile
                        .bearings
                        .insert(key.clone(), (self.base.clone(), now));
                    profile
                        .place_names
                        .insert(key.clone(), argument(args, "name")?.to_owned());
                    profile.places.insert(key, angles);
                    Ok(())
                })?;
                Ok("Place saved at the measured angles.".into())
            }
            "set_follow" => {
                let target = argument(args, "target")?.to_lowercase();
                let mut friend = None;
                let follow = match target.as_str() {
                    "resume" => self
                        .task
                        .lock()
                        .unwrap()
                        .previous
                        .unwrap_or_else(|| self.body.lock().unwrap().follow),
                    "stay" => Follow::Nobody,
                    name if name.starts_with("friend ") => {
                        let key = name.trim_start_matches("friend ").trim();
                        ensure!(
                            self.faces.location(key, now).is_some(),
                            "friend match uncertain"
                        );
                        friend = Some(key.to_string());
                        Follow::Friend
                    }
                    "nearest" => Follow::Nearest,
                    "owner" => {
                        ensure!(self.presence().is_some(), "owner matching unavailable");
                        Follow::Owner
                    }
                    "nobody" => Follow::Nobody,
                    "tracked" => Follow::Tracked,
                    #[cfg(feature = "owner")]
                    target @ ("face" | "left_hand" | "right_hand") => {
                        ensure!(self.joints.is_some(), "pose unavailable");
                        use eyes::pose::Joint;
                        Follow::Joint(match target {
                            "face" => Joint::Face,
                            "left_hand" => Joint::Left,
                            _ => Joint::Right,
                        })
                    }
                    _ => bail!("invalid follow target"),
                };
                let task = self.task.lock().unwrap();
                ensure!(
                    !task.cancelled && !self.stopping.load(std::sync::atomic::Ordering::Acquire),
                    "cancelled"
                );
                let mut body = self.body.lock().unwrap();
                body.turn = None;
                body.laser_epoch = body.laser_epoch.wrapping_add(1);
                body.end_sweep();
                // "Follow me" with nobody in view: look for them now.
                let here = body
                    .seen
                    .is_some_and(|t| t.elapsed() < Duration::from_millis(1500));
                if follow != Follow::Nobody && !here {
                    body.seen = Instant::now().checked_sub(find::LOST * 2);
                    body.searched = false;
                }
                #[cfg(feature = "owner")]
                if let Follow::Joint(j) = follow {
                    body.acquiring = Some(Instant::now());
                    println!("FEATURE {} start 0 waiting-for-landmark", j.label());
                }
                if let Some(friend) = friend {
                    body.friend = Some(friend)
                }
                body.follow = follow;
                Ok(match (follow, here) {
                    (Follow::Nobody, _) => "The head stays where it is now.".into(),
                    (_, true) => format!("Following now, mode {follow:?}."),
                    _ => "Nobody to follow in view, so I am turning to look for them now.".into(),
                })
            }
            _ => bail!("unknown tool"),
        }
    }

    /// Turn to a direction, a taught place or anything that can be described.
    pub async fn turn_to(
        &self,
        args: &Value,
        camera: Option<&kepler_openai::look::LookCamera>,
        provider: impl kepler_openai::look::PictureProvider,
    ) -> Result<String> {
        self.wait_dark().await?;
        let target = argument(args, "target")?.trim().to_lowercase();
        let target = target.strip_prefix("object ").unwrap_or(&target);
        let word = target.split_whitespace().next().unwrap_or_default();
        let direction = matches!(word, "left" | "right" | "up" | "down" | "centre" | "center")
            && target
                .split_whitespace()
                .nth(1)
                .is_none_or(|w| w == "max" || w.trim_end_matches('°').parse::<f32>().is_ok());
        // A question about another direction ends with a look back.
        let stay = !args["question"]
            .as_str()
            .is_some_and(|q| q.chars().any(char::is_alphabetic));
        if direction || self.bearing(target).is_ok() {
            let report = self
                .call("look_at", serde_json::json!({"target":target}))
                .await?;
            if direction || !stay || !report.starts_with("Arrived") {
                return Ok(report);
            }
            self.stay_here();
            return Ok(format!("I look at {target} now. {STAY}"));
        }
        let camera = camera.context("pictures are switched off, so I cannot search for it")?;
        self.look_toward(target, stay, camera, provider).await
    }

    /// Keep this view until somebody asks to be followed again.
    fn stay_here(&self) {
        let mut t = self.task.lock().unwrap();
        let mut b = self.body.lock().unwrap();
        if b.follow != Follow::Nobody {
            t.previous = Some(b.follow);
        }
        b.turn = None;
        b.follow = Follow::Nobody;
    }

    pub async fn call(&self, name: &str, args: Value) -> Result<String> {
        ensure!(
            name == "laser_off" || !self.stopping.load(std::sync::atomic::Ordering::Acquire),
            "stopping"
        );
        if name == "scene" {
            let request = self.task.lock().unwrap().request.clone();
            return Ok(self.route_scene(&request));
        }
        ensure!(
            !self.stationary
                || !matches!(
                    name,
                    "look_at" | "teach_place" | "set_follow" | "point_at" | "scan_room"
                ),
            "the head is disabled in this run"
        );
        if name == "laser_off" {
            self.cancel_laser();
            self.wait_dark().await?;
            ensure!(
                self.has_pointer(),
                "no controller connected, physical OFF unverified"
            );
            let a = self.clone();
            tokio::task::spawn_blocking(move || a.verify_off()).await??;
            return Ok("Controller reports OFF. Optical output is unverified.".into());
        }
        if name == "look_at" {
            let target = argument(&args, "target")?.to_lowercase();
            let [pan, tilt] = self.pose()?.angles;
            // Keep multi-word places such as "left shelf" intact.
            let (direction, amount) = match target.split_once(' ') {
                Some((dir @ ("left" | "right" | "up" | "down"), "max")) => (dir, Some(360.)),
                Some((dir @ ("left" | "right" | "up" | "down"), s))
                    if let Ok(deg) = s.trim().trim_end_matches('°').parse::<f32>() =>
                {
                    (dir, Some(deg))
                }
                _ => (target.as_str(), None),
            };
            let step = amount.unwrap_or(10.);
            ensure!(step.is_finite() && step > 0., "invalid degrees");
            let requested = match direction {
                "left" if amount == Some(360.) => [self.neck.pan.min_deg as f32, tilt],
                "right" if amount == Some(360.) => [self.neck.pan.max_deg as f32, tilt],
                "up" if amount == Some(360.) => [pan, self.neck.tilt.max_deg as f32],
                "down" if amount == Some(360.) => [pan, self.neck.tilt.min_deg as f32],
                "left" => [pan - step, tilt],
                "right" => [pan + step, tilt],
                "up" => [pan, tilt + step],
                "down" => [pan, tilt - step],
                "centre" | "center" => [0., 0.],
                _ => match self.bearing(&target) {
                    Ok(goal) => goal,
                    Err(reason) => return Ok(reason.into()),
                },
            };
            let goal = self.bounded(requested)?;
            if goal != requested
                && amount.is_none()
                && !matches!(direction, "left" | "right" | "up" | "down")
            {
                return Ok("That place is beyond how far I can turn. No movement.".into());
            }
            let report = self.visit(goal, target).await?;
            if goal != requested {
                return Ok(format!(
                    "This is as far as I can turn. {} {report}",
                    self.motion_range().unwrap_or_default()
                ));
            }
            return Ok(report);
        }
        if matches!(
            name,
            "set_follow" | "where_is" | "compare" | "learn_face" | "learn_face_photo"
        ) {
            return self.local(name, &args);
        }
        let agent = self.clone();
        let name = name.to_owned();
        tokio::task::spawn_blocking(move || agent.local(&name, &args)).await?
    }
}

fn delta(goal: Angles, current: Angles) -> Angles {
    [goal[0] - current[0], goal[1] - current[1]]
}
const STAY: &str = "I stay like this until somebody says follow me.";
/// Watch a requested view this long before returning.
const HOLD: Duration = Duration::from_secs(10);
/// Time allowed for a turn. The head covers about 13 degrees per second.
fn travel(goal: Angles, current: Angles) -> Duration {
    let far = delta(goal, current)
        .iter()
        .fold(0f32, |a, v| a.max(v.abs()));
    Duration::from_secs_f32(5. + far / 8.)
}
/// Close enough for the laser: about 25 mm at 2 m.
fn on_goal(p: Pose, goal: Angles) -> bool {
    !p.moving && delta(goal, p.angles).iter().all(|x| x.abs() < 0.8)
}
impl Body {
    fn end_sweep(&mut self) {
        self.scanning = false;
        self.sweep = self.sweep.wrapping_add(1);
    }
}
fn settled(p: Pose, goal: Angles) -> bool {
    !p.moving && delta(goal, p.angles).iter().all(|x| x.abs() < 3.)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kepler_core::{AxisConfig, BoundingBox, Detection, Detections, Frame, Intrinsics};
    use serde_json::json;
    pub(super) fn agent() -> Agent {
        Agent::new(
            NeckConfig {
                device: "/dev/fake".into(),
                pan: AxisConfig {
                    center: 2048,
                    min_deg: -90,
                    max_deg: 90,
                    reversed: false,
                },
                tilt: AxisConfig {
                    center: 2048,
                    min_deg: -13,
                    max_deg: 39,
                    reversed: true,
                },
            },
            None,
            Store::default(),
        )
    }
    pub(super) fn frame(ms: u64) -> Sight {
        Sight::Frame(Arc::new(Frame {
            width: 100,
            height: 100,
            rgb: vec![],
            fps: 30.,
            processed_at_ms: ms,
            calibration_depth: None,
            centre_mm: None,
            intrinsics: Some(Intrinsics {
                fx: 50.,
                fy: 50.,
                cx: 50.,
                cy: 50.,
            }),
            detections: Detections {
                frame: 0,
                captured_at_ms: ms,
                objects: [
                    ("person", 0., 2000),
                    ("person", 60., 900),
                    ("cup", 5., 1200),
                ]
                .map(|(label, x, mm)| Detection {
                    label: label.into(),
                    confidence: 0.9,
                    distance_mm: Some(mm),
                    bbox: BoundingBox {
                        x0: x,
                        x1: x + 30.,
                        y0: 0.,
                        y1: 80.,
                    },
                })
                .into(),
            },
        }))
    }

    #[test]
    fn private_relationship_alone_never_identifies_the_speaker() {
        let mut a = agent();
        a.profile = Some(kepler_core::faces::Owner {
            name: "Lee Doe".into(),
            relationship: "builder and owner".into(),
        });
        let empty = a.local("who_is_here", &json!({})).unwrap();
        assert!(
            empty.contains("Lee Doe")
                && empty.contains("Speaker unknown")
                && !empty.contains("likely visible")
        );
        let now = unix_ms();
        let mut p = OwnerPresence::default();
        for t in [now - 600, now - 300, now] {
            p.observe(true, t)
        }
        p.location = Some([0.1, 0.2]);
        let (_tx, rx) = watch::channel(p);
        a.owner = Some(rx);
        a.select(&frame(now), None);
        let both = a.people(now);
        assert!(both.contains("2 people") && both.contains("Speaker unknown"));
        let Sight::Frame(mut one) = frame(now) else {
            panic!()
        };
        Arc::get_mut(&mut one).unwrap().detections.objects.remove(1);
        a.select(&Sight::Frame(one), None);
        assert!(a.people(now).contains("owner is likely visible"));
    }
    #[test]
    fn berlin_both_clock_changes_and_reminder_bounds() {
        assert!(berlin(1774746000000).unwrap().contains("03:00:00 CEST"));
        assert!(berlin(1792890000000).unwrap().contains("02:00:00 CET"));
        assert_eq!(due("+60", 0).unwrap(), 60_000);
        assert!(due("+0", 0).is_err());
        assert!(due("2026-03-29 02:30", 1774745000000).is_err());
        assert_eq!(
            due("2026-03-29 03:15", 1774745000000).unwrap(),
            1774746900000
        );
    }
    #[test]
    fn turn_uses_only_fresh_observations_and_resumes_previous_policy() {
        let a = agent();
        assert!(a.begin_turn([1., 0.]).is_err());
        a.feedback([2048, 2048], false, false);
        assert!(a.begin_turn([1., 0.]).is_err());
        a.feedback([2048, 2048], false, true);
        a.local("set_follow", &json!({"target":"nobody"})).unwrap();
        assert!(a.begin_turn([-200., 100.]).is_err());
        a.begin_turn([-90., 39.]).unwrap();
        assert!(a.select(&frame(unix_ms() - 500), None).is_none());
        assert_eq!(
            a.select(&frame(unix_ms()), None).unwrap().error_deg,
            Some([-90., 39.])
        );
        a.feedback([1934, 2048], false, true);
        a.body.lock().unwrap().turn.as_mut().unwrap().until = Instant::now();
        assert!(
            a.select(&frame(unix_ms()), None)
                .unwrap()
                .error_deg
                .unwrap()[0]
                > 9.
        );
        a.feedback([2048, 2048], false, true);
        assert!(a.select(&frame(unix_ms()), None).is_none());
        assert!(a.body.lock().unwrap().turn.is_none());
    }
    #[test]
    fn owner_tracking_needs_recent_unique_local_association() {
        let mut a = agent();
        let now = unix_ms();
        let mut p = OwnerPresence::default();
        for t in [now - 600, now - 300, now] {
            p.observe(true, t)
        }
        p.location = Some([0.1, 0.2]);
        let (tx, rx) = watch::channel(p);
        a.owner = Some(rx);
        a.local("set_follow", &json!({"target":"owner"})).unwrap();
        let owner = a.select(&frame(now), None).unwrap();
        assert_eq!(owner.distance_mm, Some(2000));
        tx.send_modify(OwnerPresence::failed);
        assert!(a.select(&frame(now), None).is_none());
        assert!(a.people(now).contains("unavailable"));
        a.local("set_follow", &json!({"target":"nearest"})).unwrap();
        assert_eq!(
            a.select(&frame(now), Some(owner)).unwrap().distance_mm,
            Some(900)
        );
    }
    #[tokio::test]
    async fn a_turn_beyond_the_range_goes_to_the_limit() {
        let mut a = agent();
        a.neck.pan.min_deg = -30;
        a.neck.pan.max_deg = 30;
        a.feedback([2048, 2048], false, true);
        for target in ["right 120", "up 80", "down 45", "left 160"] {
            let request = a.call("look_at", json!({"target":target}));
            tokio::pin!(request);
            let goal = tokio::select! {
                _ = &mut request => panic!("cannot arrive without feedback"),
                _ = tokio::time::sleep(Duration::from_millis(20)) =>
                    a.body.lock().unwrap().turn.as_ref().unwrap().goal,
            };
            assert!(a.bounded(goal).unwrap() == goal && goal != [0., 0.]);
            a.feedback([2048, 2048], false, true);
        }
    }

    #[tokio::test]
    async fn stationary_keeps_observations_and_local_tools_without_pose() {
        let a = agent().stationary();
        assert!(a.motion_range().is_none());
        assert!(a.call("look_at", json!({"target":"left"})).await.is_err());
        assert!(
            a.call("set_follow", json!({"target":"owner"}))
                .await
                .is_err()
        );
        assert!(
            a.call("time", json!({}))
                .await
                .unwrap()
                .contains("Europe/Berlin")
        );
        a.select(&frame(unix_ms()), None);
        assert!(
            a.call("who_is_here", json!({}))
                .await
                .unwrap()
                .contains("2 people")
        );
        a.store.update(|p| p.remember("blue book".into())).unwrap();
        a.call("remember", json!({"note":"extra book"}))
            .await
            .unwrap();
        assert!(
            !a.call("recall", json!({"topic":"book"}))
                .await
                .unwrap()
                .contains("blue")
        );
        let Sight::Frame(mut alone) = frame(unix_ms()) else {
            panic!()
        };
        Arc::get_mut(&mut alone)
            .unwrap()
            .detections
            .objects
            .remove(1);
        a.select(&Sight::Frame(alone), None);
        assert!(
            a.call("recall", json!({"topic":"book"}))
                .await
                .unwrap()
                .contains("blue")
        );
        a.call("set_reminder", json!({"text":"tea","when":"+5"}))
            .await
            .unwrap();
        assert_eq!(a.store.due(unix_ms() + 6000).unwrap().message, "tea");
    }

    #[tokio::test]
    async fn teach_recall_remind_and_report_a_previous_sighting() {
        let a = agent();
        a.feedback([2162, 1934], false, true);
        a.feedback([2162, 1934], false, true);
        a.call("teach_place", json!({"name":"Kitchen"}))
            .await
            .unwrap();
        assert!(
            a.store.snapshot().places["kitchen"]
                .iter()
                .all(|v| (*v - 10.).abs() < 0.1)
        );
        a.call("remember", json!({"note":"The cup is blue"}))
            .await
            .unwrap();
        assert!(
            a.call("recall", json!({"topic":"cup"}))
                .await
                .unwrap()
                .contains("blue")
        );
        a.call("set_reminder", json!({"text":"tea","when":"+5"}))
            .await
            .unwrap();
        assert_eq!(a.store.due(unix_ms() + 6000).unwrap().message, "tea");
        a.select(&frame(unix_ms()), None);
        assert!(a.people(unix_ms()).contains("2 people"));
        a.select(&Sight::NoPicture("offline".into()), None);
        assert!(
            a.call("where_is", json!({"object":"cup"}))
                .await
                .unwrap()
                .contains("left, 1.2 m")
        );
    }
}
