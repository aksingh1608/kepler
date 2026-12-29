//! Find anything that is described, turn the head so that the laser dot lands
//! on it, and light it while a local worker checks every camera frame. The
//! worker does not depend on the network or on the conversation.
use super::learn::side;
use super::*;
use kepler_core::{Calibration, Frame, Intrinsics, Landmarks, SightReceiver};
use kepler_openai::look::{Located, LookCamera, On, PictureProvider, Task};
use laser::{Device, Wire, safety};
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::task::JoinSet;

pub(super) struct Pointer {
    device: Mutex<Device<Box<dyn Wire>>>,
    sight: SightReceiver,
    stop: Arc<AtomicBool>,
    cal: Calibration,
    duration: Duration,
    acknowledged: AtomicBool,
}

/// A located thing, independent of where the head points now.
#[derive(Clone, Debug)]
struct Spot {
    /// Direction from the camera with the head at the centre: right, up, ahead.
    ray: [f32; 3],
    mm: Option<u16>,
    name: String,
    near: String,
    /// It is, touches, is worn or is held by one.
    on: On,
    on_head: bool,
    /// Large in the picture: the first look is precise enough.
    large: bool,
}

/// Why the light goes to a person's body instead of the exact spot.
#[derive(Clone, Copy, PartialEq)]
enum Body {
    No,
    Asked,
    Eyes,
    Reach,
}

const EYES: &str = "a person's eyes are right there";
const NOT_ANIMALS: &str = "it is, or touches, an animal, and I never point the laser there";
/// Several things fit equally. The rest is the question for the user.
const ASK: &str = "Two things fit. Ask the user only this: ";
/// How a target beyond the limits of the head is reported.
const REACH: &str = "out of my reach";

/// The check of one frame, before and during the light. People may be lit,
/// only their eyes may not.
struct Guard {
    pose: tokio::sync::watch::Receiver<Option<Landmarks>>,
}
impl Guard {
    fn check(
        &self,
        f: &Frame,
        cal: Calibration,
        at: [f32; 2],
        mm: u16,
    ) -> Result<(), &'static str> {
        if !safety::animals_clear(f, cal, unix_ms()) {
            return Err("an animal is too close to the beam, or the picture is unusable");
        }
        if !safety::eyes_clear(f, self.pose.borrow().as_ref(), Some(cal), at, mm) {
            return Err(EYES);
        }
        Ok(())
    }
}

/// What the user has to do when the head cannot turn far enough: `over` is
/// how far the goal is beyond the limits, right and up.
fn beyond([pan, tilt]: Angles) -> Option<String> {
    // A little more than needed, in steps that somebody can judge by eye.
    let turn = ((pan.abs() + 10.) / 5.).ceil() * 5.;
    let how = if pan > 0. {
        format!("turn my base about {turn:.0} degrees to my right, clockwise seen from above")
    } else if pan < 0. {
        format!("turn my base about {turn:.0} degrees to my left, counterclockwise seen from above")
    } else if tilt > 0. {
        "it is too high, move my base further away from it".into()
    } else if tilt < 0. {
        "it is too low, put my base lower or further away from it".into()
    } else {
        return None;
    };
    Some(format!("{REACH}: {how}"))
}

pub(super) fn camera_ray(k: Intrinsics, [u, v]: [f32; 2]) -> [f32; 3] {
    [(u - k.cx) / k.fx, (k.cy - v) / k.fy, 1.]
}
/// Tilt is inside pan: up first, then right.
pub(super) fn to_room([x, y, z]: [f32; 3], [pan, tilt]: Angles) -> [f32; 3] {
    let (st, ct) = tilt.to_radians().sin_cos();
    let (sp, cp) = pan.to_radians().sin_cos();
    let (y, z) = (y * ct + z * st, z * ct - y * st);
    [x * cp + z * sp, y, z * cp - x * sp]
}
pub(super) fn bearing_of([x, y, z]: [f32; 3]) -> Angles {
    [x.atan2(z).to_degrees(), y.atan2(x.hypot(z)).to_degrees()]
}
/// Head angles that put the camera pixel `aim` on the room direction `ray`.
fn solve(ray: [f32; 3], k: Intrinsics, aim: [f32; 2]) -> Angles {
    let want = bearing_of(ray);
    let aim = camera_ray(k, aim);
    let mut goal = want;
    for _ in 0..12 {
        let e = delta(want, bearing_of(to_room(aim, goal)));
        goal = [goal[0] + e[0], goal[1] + e[1]];
    }
    goal
}
/// The camera pixel a room direction falls on, for the current head angles.
fn project(ray: [f32; 3], k: Intrinsics, [pan, tilt]: Angles) -> Option<[f32; 2]> {
    let (sp, cp) = pan.to_radians().sin_cos();
    let (st, ct) = tilt.to_radians().sin_cos();
    let [x, y, z] = ray;
    let (x, z) = (x * cp - z * sp, x * sp + z * cp);
    let (y, z) = (y * ct - z * st, y * st + z * ct);
    (z > 0.05).then(|| [k.cx + k.fx * x / z, k.cy - k.fy * y / z])
}

fn lens(f: &Frame) -> Result<Intrinsics> {
    f.intrinsics
        .filter(|k| {
            [k.fx, k.fy, k.cx, k.cy].iter().all(|v| v.is_finite()) && k.fx > 0. && k.fy > 0.
        })
        .context("no camera calibration")
}

impl Spot {
    fn place(&self) -> String {
        let [pan, tilt] = bearing_of(self.ray);
        let height = match tilt {
            t if t < -12. => ", low",
            t if t > 15. => ", high up",
            _ => "",
        };
        let far = self.mm.map_or(String::new(), |mm| {
            format!(", {:.1} m away", f32::from(mm) / 1000.)
        });
        let near = if self.near.trim().is_empty() {
            String::new()
        } else {
            format!(", near {}", self.near)
        };
        format!("{} is {}{height}{far}{near}", self.name, side(pan))
    }
    fn at(frame: &Frame, pixel: [f32; 2], angles: Angles) -> Result<([f32; 3], Option<u16>)> {
        let ray = to_room(camera_ray(lens(frame)?, pixel), angles);
        Ok((ray, safety::depth_near(frame, pixel[0], pixel[1])))
    }
}

/// Short text from a picture model, safe to log, speak and compare.
fn tidy(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .take(80)
        .collect::<String>()
        .trim()
        .to_owned()
}

impl Pointer {
    fn frame(&self) -> Result<Arc<Frame>> {
        ensure!(
            !self.stop.load(Ordering::Acquire) && self.sight.has_changed().is_ok(),
            "stopped"
        );
        let f = fresh_frame(&self.sight)?;
        ensure!(
            (f.width, f.height) == (self.cal.width, self.cal.height),
            "camera resolution differs from the laser calibration"
        );
        Ok(f)
    }
    /// Pixel of the dot and the distance of what it will hit.
    fn dot(&self, f: &Frame, guess: u16) -> Result<([f32; 2], u16)> {
        let mut mm = guess;
        let mut at = [0.; 2];
        for _ in 0..4 {
            let [x, y] = self
                .cal
                .aim(mm)
                .with_context(|| format!("{mm} mm is outside the laser range"))?;
            at = [x * f.width as f32, y * f.height as f32];
            mm = safety::depth_near(f, at[0], at[1]).unwrap_or(mm);
        }
        Ok((at, mm))
    }
}

fn fresh_frame(sight: &SightReceiver) -> Result<Arc<Frame>> {
    let kepler_core::Sight::Frame(f) = sight.borrow().clone() else {
        bail!("no camera picture")
    };
    ensure!(
        matches!(
            unix_ms().checked_sub(f.detections.captured_at_ms),
            Some(0..=499)
        ),
        "the camera picture is stale"
    );
    Ok(f)
}

/// The laser worker outlives a cancelled request until the light is off.
struct Reservation(Agent);
impl Drop for Reservation {
    fn drop(&mut self) {
        let mut b = self.0.body.lock().unwrap_or_else(|e| e.into_inner());
        if std::thread::panicking() {
            b.laser_fault = true;
        }
        b.laser_epoch = b.laser_epoch.wrapping_add(1);
        b.laser_on = false;
        b.lit = false;
        b.turn = None;
    }
}

pub struct CancelOnDrop(Option<Agent>);
impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        if let Some(a) = &self.0 {
            a.cancel_laser();
        }
    }
}

impl Agent {
    pub fn enable_pointer(
        &mut self,
        mut device: Device<Box<dyn Wire>>,
        sight: SightReceiver,
        stop: Arc<AtomicBool>,
        cfg: &kepler_core::LaserConfig,
    ) -> Result<()> {
        cfg.validate(Some(&self.neck))?;
        laser::require_enabled(cfg)?;
        let cal = cfg.calibration.context("the laser is not calibrated")?;
        device.off()?;
        ensure!(!device.faulted(), "unreliable controller");
        self.pointer = Some(Arc::new(Pointer {
            device: Mutex::new(device),
            sight,
            stop,
            cal,
            duration: Duration::from_secs(cfg.max_on_secs),
            acknowledged: AtomicBool::new(false),
        }));
        Ok(())
    }
    pub fn verify_off(&self) -> Result<()> {
        self.cancel_laser();
        if let Some(p) = &self.pointer {
            let mut device = p.device.lock().unwrap_or_else(|e| e.into_inner());
            if let Err(e) = device.off() {
                self.body
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .laser_fault = true;
                return Err(e);
            }
            ensure!(
                !device.faulted(),
                "controller link fault, check emitter supply"
            );
        }
        Ok(())
    }
    pub fn overlay(
        &self,
        frame: &Frame,
        follow: Option<FollowTarget>,
    ) -> Option<screen::preview::Overlay> {
        let now = unix_ms();
        if self.privacy() || !self.faces.shareable(frame.detections.captured_at_ms) {
            return None;
        }
        let (mode, state, angles, turn) = {
            let b = self.body.try_lock().ok()?;
            let state = if b.laser_fault {
                "FAULT"
            } else if let Some(p) = &self.pointer {
                if p.acknowledged.load(Ordering::Acquire) {
                    "ON ack"
                } else if b.laser_on {
                    "pending"
                } else {
                    "OFF"
                }
            } else {
                "disabled"
            };
            let angles = b
                .pose
                .filter(|p| now.abs_diff(p.at) < 250)
                .map_or("no feedback".into(), |p| {
                    format!("pan {:+.1} tilt {:+.1}", p.angles[0], p.angles[1])
                });
            let mode = if b.scanning {
                "Searching".into()
            } else {
                format!("{:?}", b.follow)
            };
            (mode, state, angles, b.turn.is_some())
        };
        let pose = self
            .awareness
            .landmarks()
            .borrow()
            .as_ref()
            .filter(|l| now.abs_diff(l.at) < 250)
            .map(|p| p.points.iter().flatten().copied().collect())
            .unwrap_or_default();
        let owner = self.presence().and_then(|o| o.fresh_location(now));
        let target = follow
            .filter(|t| !turn && now.abs_diff(t.captured_at_ms) < 250)
            .map(|t| [t.x, t.y]);
        let aim = self.pointer.as_ref().and_then(|p| {
            let (at, _) = p.dot(frame, frame.centre_mm.filter(|mm| *mm > 0)?).ok()?;
            Some([at[0] / frame.width as f32, at[1] / frame.height as f32])
        });
        let owner_text = if owner.is_some() {
            "matched"
        } else {
            "unknown"
        };
        Some(screen::preview::Overlay {
            owner,
            target,
            pose,
            aim,
            status: format!("{mode} | owner {owner_text} | {angles} | laser {state}"),
            scene: self.awareness.current(now),
        })
    }
    pub fn has_pointer(&self) -> bool {
        self.pointer.is_some()
    }
    pub fn cancel_on_drop(&self) -> CancelOnDrop {
        CancelOnDrop(Some(self.clone()))
    }
    pub fn cancel_laser(&self) {
        let mut b = self.body.lock().unwrap();
        b.laser_epoch = b.laser_epoch.wrapping_add(1);
        if b.laser_on {
            b.turn = None;
        }
    }
    pub fn laser_epoch(&self) -> u64 {
        self.body.lock().unwrap().laser_epoch
    }
    pub fn neck_unavailable(&self) {
        self.body.lock().unwrap().pose = None;
        self.cancel_laser();
    }
    pub fn dark(&self) -> Result<bool> {
        let b = self.body.lock().unwrap();
        ensure!(
            !b.laser_fault,
            "laser OFF unconfirmed, disconnect ESP32 USB power"
        );
        Ok(!b.laser_on)
    }
    pub(super) async fn wait_dark(&self) -> Result<()> {
        let start = Instant::now();
        while !self.dark()? {
            ensure!(
                start.elapsed() < Duration::from_secs(1),
                "laser cancellation unconfirmed"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        Ok(())
    }

    /// The newest frame taken while the head stood still at known angles.
    async fn still(&self, camera: &LookCamera) -> Result<(Arc<Frame>, Angles)> {
        let start = Instant::now();
        loop {
            let resting = {
                let b = self.body.lock().unwrap();
                let p = b
                    .pose
                    .filter(|p| unix_ms().abs_diff(p.at) < 250)
                    .context("head feedback unavailable")?;
                ensure!(p.armed, "motion stopped");
                (b.stable >= 2).then_some(p.angles)
            };
            if let Some(angles) = resting {
                // The exposure must begin after the head has settled.
                camera
                    .wait_after(unix_ms() + 30)
                    .await
                    .context("no fresh picture")?;
                let f = fresh_frame(&camera.sight())?;
                let now = self.pose()?;
                if !now.moving && delta(now.angles, angles).iter().all(|d| d.abs() < 0.5) {
                    return Ok((f, now.angles));
                }
            }
            ensure!(
                start.elapsed() < Duration::from_secs(3),
                "the head does not stand still"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Find the description in the current view, or in half of it around `near`.
    async fn locate_here(
        &self,
        target: &str,
        camera: &LookCamera,
        provider: &impl PictureProvider,
        near: Option<[f32; 3]>,
    ) -> Result<Option<Spot>> {
        let (frame, angles) = self.still(camera).await?;
        let k = lens(&frame)?;
        let expected = near.and_then(|ray| project(ray, k, angles));
        // A plain detector name with exactly one hit needs no picture request.
        let distance = |o: &kepler_core::Detection| {
            let b = o.bbox;
            expected.map_or(0., |[x, y]| {
                ((b.x0 + b.x1) * 0.5 - x).hypot((b.y0 + b.y1) * 0.5 - y)
            })
        };
        let mut hits = frame
            .detections
            .objects
            .iter()
            .filter(|o| {
                o.label.eq_ignore_ascii_case(target)
                    && o.confidence >= 0.6
                    && !safety::exclusion(o, frame.width, frame.height)
                    && distance(o) < frame.width as f32 * 0.2
            })
            .collect::<Vec<_>>();
        if near.is_some() {
            hits.sort_by(|a, b| distance(a).total_cmp(&distance(b)));
            hits.truncate(1);
        }
        if let [one] = hits.as_slice() {
            let b = one.bbox;
            let pixel = [(b.x0 + b.x1) * 0.5, (b.y0 + b.y1) * 0.5];
            let (ray, mm) = Spot::at(&frame, pixel, angles)?;
            return Ok(Some(Spot {
                ray,
                mm: mm.or(one.distance_mm),
                name: target.into(),
                near: String::new(),
                on: On::Nobody,
                on_head: false,
                large: false,
            }));
        }
        let picture = camera
            .view(frame.detections.captured_at_ms - 1, expected)
            .await?;
        let still = settled(self.pose()?, angles);
        let area = picture.area;
        let reply = provider
            .inspect(Task::Locate(target), vec![picture])
            .await?;
        ensure!(still, "the head moved while looking");
        if near.is_none() {
            let ask = tidy(&Located::parse(&reply)?.ask);
            ensure!(ask.is_empty(), "{ASK}{ask}");
        }
        read_location(&reply, &frame, area, angles)
    }

    /// Search like a person: this view, where it was last seen, then the
    /// whole range. The next turn starts while a picture is examined.
    async fn seek(
        &self,
        target: &str,
        shown: Option<f32>,
        camera: &LookCamera,
        provider: &impl PictureProvider,
        sweep: &super::scan::Sweep<'_>,
    ) -> Result<Spot> {
        let spot = self.search(target, shown, camera, provider, sweep).await?;
        if spot.on == On::Nobody {
            let thing = memory::Thing {
                name: memory::name_for(target, &spot.name),
                angles: bearing_of(spot.ray),
                seen_ms: unix_ms(),
                missed: 0,
            };
            let (store, base) = (self.store.clone(), self.base.clone());
            if super::learn::description(&thing.name) {
                tokio::task::spawn_blocking(move || {
                    store.update(|p| Ok(p.learn_thing(&base, thing)))
                })
                .await??;
            }
        }
        Ok(spot)
    }

    /// Head pan to look at next when somebody points out of the picture.
    fn shown_by_hand(&self) -> Option<f32> {
        let p = (*self.awareness.last_landmarks().borrow())?;
        let pan = self.pose().ok()?.angles[0];
        // The arm that is stretched out furthest sideways.
        let arm = [(13, 15), (14, 16)]
            .iter()
            .filter_map(|(elbow, wrist)| Some(p.points[*wrist]?[0] - p.points[*elbow]?[0]))
            .max_by(|a, b| a.abs().total_cmp(&b.abs()))?;
        (arm.abs() > 0.05).then(|| pan + 45_f32.copysign(arm))
    }

    /// `shown`: where to look first if it is not in this view.
    async fn search(
        &self,
        target: &str,
        shown: Option<f32>,
        camera: &LookCamera,
        provider: &impl PictureProvider,
        sweep: &super::scan::Sweep<'_>,
    ) -> Result<Spot> {
        // Hold the head still for the first look.
        let here = self.pose()?.angles;
        sweep.turn(self.bounded(here)?)?;
        let remembered = self.store.snapshot().recall(&self.base, target);
        let mut problem = None;
        let mut requests = JoinSet::new();
        if remembered
            .first()
            .is_some_and(|t| (t.angles[0] - here[0]).abs() > 35.)
        {
            // It should be elsewhere: check this view on the way there.
            println!("SEEK remembered at {:?}", remembered[0].angles);
            self.examine(target, camera, provider, &mut requests)
                .await?;
        } else {
            match self.locate_here(target, camera, provider, None).await {
                Ok(Some(spot)) => return Ok(spot),
                Ok(None) => {}
                Err(e) if e.to_string().starts_with(ASK) => return Err(e),
                Err(e) => problem = Some(e),
            }
        }
        ensure!(sweep.active(), "replaced by a newer request");
        let (lo, hi) = (self.bounded([-90., 0.])?[0], self.bounded([90., 0.])?[0]);
        let mut checked = vec![here[0]];
        let route = shown
            .map(|pan| [pan, 0.])
            .into_iter()
            .chain(remembered.iter().take(3).map(|t| t.angles))
            .chain(
                super::scan::plan(lo, hi, here[0])
                    .into_iter()
                    .map(|pan| [pan, 0.]),
            )
            .collect::<Vec<_>>();
        for at in route {
            if checked.iter().any(|c| (c - at[0]).abs() < 22.) {
                continue;
            }
            checked.push(at[0]);
            let goal = sweep.turn(self.bounded(at)?)?;
            let turn = self.wait_turn(goal);
            tokio::pin!(turn);
            loop {
                tokio::select! {
                    r = &mut turn => { r?; break }
                    Some(r) = requests.join_next(), if !requests.is_empty() => {
                        if let Some(spot) = seen(r?, &mut problem) { return Ok(spot) }
                    }
                }
            }
            self.examine(target, camera, provider, &mut requests)
                .await?;
        }
        while let Some(r) = requests.join_next().await {
            if let Some(spot) = seen(r?, &mut problem) {
                return Ok(spot);
            }
        }
        if let Some(e) = problem {
            return Err(e.context(format!("I could not check every view for {target}")));
        }
        let last = remembered
            .first()
            .map_or(String::new(), |t| format!(". {}", self.last_seen(t)));
        bail!(
            "I looked everywhere I can turn and do not see {target}{last}. Ask the user for a hint where it could be"
        )
    }

    /// Send the current view off for a search and go on.
    async fn examine(
        &self,
        target: &str,
        camera: &LookCamera,
        provider: &impl PictureProvider,
        requests: &mut JoinSet<Result<Option<Spot>>>,
    ) -> Result<()> {
        let (frame, angles) = self.still(camera).await?;
        let picture = camera
            .view(frame.detections.captured_at_ms - 1, None)
            .await?;
        let (client, text, area) = (provider.clone(), target.to_owned(), picture.area);
        requests.spawn(async move {
            let reply = client.inspect(Task::Locate(&text), vec![picture]).await?;
            read_location(&reply, &frame, area, angles)
        });
        Ok(())
    }

    /// A spot on the body of a person, away from the eyes: the chest if the
    /// shoulders are known, otherwise the best visible part further down.
    /// `near` picks the person. Without it: the owner, else the largest one.
    async fn body(&self, camera: &LookCamera, near: Option<[f32; 3]>) -> Result<Spot> {
        let start = Instant::now();
        loop {
            let (frame, angles) = self.still(camera).await?;
            let k = lens(&frame)?;
            let (w, h) = (frame.width as f32, frame.height as f32);
            let close = near.and_then(|ray| project(ray, k, angles)).or_else(|| {
                let [x, y] = self.presence()?.fresh_location(unix_ms())?;
                Some([x * w, y * h])
            });
            let person = frame
                .detections
                .objects
                .iter()
                .filter(|o| o.label.eq_ignore_ascii_case("person"))
                .min_by(|a, b| {
                    let rank = |o: &kepler_core::Detection| {
                        let b = o.bbox;
                        match close {
                            // Distance from the box, zero inside.
                            Some([x, y]) => (x - x.clamp(b.x0.min(b.x1), b.x1))
                                .hypot(y - y.clamp(b.y0.min(b.y1), b.y1)),
                            None => -(b.x1 - b.x0) * (b.y1 - b.y0),
                        }
                    };
                    rank(a).total_cmp(&rank(b))
                });
            // Instead of something near the eyes: the hand beside it.
            let hand = near.and_then(|ray| project(ray, k, angles));
            if let Some(person) = person {
                let pose = *self.awareness.last_landmarks().borrow();
                if let Some((pixel, mm)) = self.body_pixel(&frame, person, pose, hand, k, angles) {
                    return Ok(Spot {
                        ray: to_room(camera_ray(k, pixel), angles),
                        mm: Some(mm),
                        name: "the person".into(),
                        near: String::new(),
                        on: On::Person,
                        on_head: false,
                        large: false,
                    });
                }
            }
            ensure!(
                start.elapsed() < Duration::from_secs(3),
                if person.is_some() {
                    "I see nothing of the person except the head"
                } else {
                    "I do not see a person now"
                }
            );
            tokio::time::sleep(Duration::from_millis(60)).await;
        }
    }

    fn body_pixel(
        &self,
        frame: &Frame,
        person: &kepler_core::Detection,
        pose: Option<Landmarks>,
        hand: Option<[f32; 2]>,
        k: Intrinsics,
        angles: Angles,
    ) -> Option<([f32; 2], u16)> {
        let (w, h) = (frame.width as f32, frame.height as f32);
        let b = person.bbox;
        let far = person.distance_mm.filter(|mm| *mm >= 200);
        let (middle, width, height) = ((b.x0 + b.x1) / 2., b.x1 - b.x0, b.y1 - b.y0);
        let mut points = Vec::new();
        if let (Some(p), Some([x, y])) = (pose, hand) {
            let mut wrists = [15, 16]
                .iter()
                .filter_map(|i| p.points[*i].map(|[x, y]| [x * w, y * h]))
                .map(|q| (q, (q[0] - x).hypot(q[1] - y)))
                .filter(|(_, d)| far.is_some_and(|mm| *d < 300. * k.fx / f32::from(mm)))
                .collect::<Vec<_>>();
            wrists.sort_by(|a, b| a.1.total_cmp(&b.1));
            points.extend(wrists.iter().map(|w| w.0));
        }
        // Half a metre below the top of the head is the chest. Then further
        // down, for somebody who bends or is partly outside the picture. Then
        // up to the shoulders: the head cannot turn down far.
        let mut rows = Vec::new();
        if let Some(mm) = far {
            let down = (5..=12).map(|i| i as f32 * 100.);
            let up = (3..=9).rev().map(|i| i as f32 * 50.);
            rows.extend(down.chain(up).map(|d| b.y0 + d * k.fx / f32::from(mm)));
        }
        rows.extend([0.5, 0.65, 0.8, 0.9, 0.35].map(|share| b.y0 + share * height));
        if let Some(p) = pose.filter(|p| p.at.abs_diff(frame.detections.captured_at_ms) < 200)
            && let [Some(l), Some(r)] = [p.points[11], p.points[12]]
        {
            let x = (l[0] + r[0]) / 2. * w;
            let y = l[1].max(r[1]) * h;
            if let Some(mm) = far.or_else(|| safety::depth_near(frame, x, y)) {
                points.push([x, y + 300. * k.fx / f32::from(mm)]);
            }
        }
        for y in rows {
            points.extend([0., -0.15, 0.15, -0.3, 0.3].map(|side| [middle + side * width, y]));
        }
        let mut other = None;
        for [x, y] in points {
            if !(b.x0.max(0.)..b.x1.min(w)).contains(&x) || !(b.y0..b.y1.min(h * 0.97)).contains(&y)
            {
                continue;
            }
            let seen = safety::depth_near(frame, x, y);
            // Between an arm and the body is the wall behind.
            if seen.zip(far).is_some_and(|(a, b)| a.abs_diff(b) > 500) {
                continue;
            }
            let Some(mm) = seen.or(far) else { continue };
            if !safety::eyes_clear(frame, pose.as_ref(), None, [x, y], mm) {
                continue;
            }
            let ray = to_room(camera_ray(k, [x, y]), angles);
            // The dot is not exactly in the middle of the picture.
            let dot = self.pointer.as_ref().and_then(|p| p.cal.aim(mm));
            let goal = solve(ray, k, dot.map_or([k.cx, k.cy], |[u, v]| [u * w, v * h]));
            let edge = |by: f32| [goal[0] + by, goal[1] + by];
            let inside = |g: Angles| self.bounded(g).is_ok_and(|b| b == g);
            if inside(edge(0.5)) && inside(edge(-0.5)) {
                return Some(([x, y], mm));
            }
            other.get_or_insert(([x, y], mm));
        }
        other
    }

    /// Find a described thing or place and turn to it. `stay` keeps the view
    /// until somebody asks to be followed, otherwise the head goes back.
    pub async fn look_toward(
        &self,
        target: &str,
        stay: bool,
        camera: &LookCamera,
        provider: impl PictureProvider,
    ) -> Result<String> {
        let sweep = self.take_head().await?;
        let spot = match self.seek(target, None, camera, &provider, &sweep).await {
            Err(e) if e.to_string().starts_with(ASK) => return Ok(e.to_string()),
            other => other?,
        };
        let goal = self.bounded(bearing_of(spot.ray))?;
        drop(sweep);
        self.begin_turn(goal)?;
        self.wait_turn(goal).await?;
        if stay {
            self.stay_here();
            return Ok(format!("I look at it now. {}. {STAY}", spot.place()));
        }
        Ok(format!("I look at it now. {}.", spot.place()))
    }

    /// "Where is X", "show me X", "point at X": find it and light it. When it
    /// was found but the light is refused, the answer still says where it is.
    pub async fn point_at(
        &self,
        args: &Value,
        camera: &LookCamera,
        provider: impl PictureProvider,
    ) -> Result<String> {
        let target = argument(args, "target")?.to_owned();
        // The user themselves needs no picture request.
        let what = argument(args, "what")?.to_lowercase();
        let me = what == "user";
        let pointer = self.pointer.clone().context("the laser is not available")?;
        if me && self.people_now().0 == 0 {
            let text = self.find().await?;
            ensure!(self.people_now().0 > 0, "{text}");
        }
        // This also ends an older pulse.
        let sweep = self.take_head().await?;
        let epoch = self.laser_epoch();
        let mut spot = if me {
            sweep.turn(self.bounded(self.pose()?.angles)?)?;
            self.body(camera, None).await?
        } else {
            let shown = if what == "pointed" {
                self.shown_by_hand()
            } else {
                None
            };
            match self.seek(&target, shown, camera, &provider, &sweep).await {
                Err(e) if e.to_string().starts_with(ASK) => return Ok(e.to_string()),
                other => other?,
            }
        };
        let mut body = if me { Body::Asked } else { Body::No };
        if spot.on == On::Person && spot.on_head {
            // Never at the eyes: the body of the same person instead.
            println!("LASER target is on the head, aiming at the body instead");
            spot = self.body(camera, Some(spot.ray)).await?;
            body = Body::Eyes;
        }
        println!(
            "LASER target located at {:?}, {:?} mm, on {:?}",
            bearing_of(spot.ray),
            spot.mm,
            spot.on
        );
        let request = Request {
            target: &target,
            epoch,
        };
        let lit = self
            .light(
                &pointer, request, &mut spot, &mut body, camera, &provider, sweep,
            )
            .await;
        let place = spot.place();
        match lit {
            Ok(()) if me => Ok("The laser points at your body now.".into()),
            Ok(()) if body == Body::Reach => Ok(
                "The laser points at the person now, at the nearest part the head can reach."
                    .into(),
            ),
            Ok(()) if body != Body::No => Ok(
                "The laser points at the hand or body now, because I never aim at the eyes.".into(),
            ),
            Ok(()) => Ok(format!("The laser points at it now. {place}.")),
            Err(e) => {
                println!("FEATURE laser_pulse failed 0 refused: {e:#}");
                self.trace.push(
                    "laser",
                    serde_json::json!({"target": target, "refused": format!("{e:#}")}).to_string(),
                );
                let why = e.to_string();
                if why.starts_with(REACH) {
                    return Ok(format!("{} is {why}.", spot.name));
                }
                Ok(format!("{place}. I did not use the laser because {e:#}."))
            }
        }
    }

    /// `body`: the aim is somebody's body, not a described thing.
    #[allow(clippy::too_many_arguments)]
    async fn light(
        &self,
        pointer: &Arc<Pointer>,
        request: Request<'_>,
        spot: &mut Spot,
        body: &mut Body,
        camera: &LookCamera,
        provider: &impl PictureProvider,
        sweep: super::scan::Sweep<'_>,
    ) -> Result<()> {
        let Request { target, epoch } = request;
        {
            let mut b = self.body.lock().unwrap();
            ensure!(!b.laser_fault, "the laser controller reported a fault");
            ensure!(
                b.laser_epoch == epoch && !b.laser_on && b.scanning && b.sweep == sweep.1,
                "cancelled"
            );
            // Hand the head from the search to the laser without a gap.
            b.laser_on = true;
            b.end_sweep();
        }
        let reservation = Reservation(self.clone());
        drop(sweep);
        let mut looked_again = spot.large;
        let mut goal;
        let (first, at, mm, guard) = loop {
            ensure!(spot.on != On::Animal, NOT_ANIMALS);
            let f = pointer.frame()?;
            let k = lens(&f)?;
            let mm = spot.mm.context("I get no distance reading there")?;
            let [x, y] = pointer
                .cal
                .aim(mm)
                .with_context(|| format!("{mm} mm is outside the laser range"))?;
            let pixel = [x * f.width as f32, y * f.height as f32];
            goal = solve(spot.ray, k, pixel);
            if let Some(how) = beyond(delta(goal, self.bounded(goal)?)) {
                // Another part of the same person may be within reach.
                if spot.on == On::Person
                    && *body == Body::No
                    && let Ok(part) = self.body(camera, Some(spot.ray)).await
                {
                    println!("LASER target is out of reach, trying the rest of the person");
                    *spot = part;
                    *body = Body::Reach;
                    looked_again = false;
                    continue;
                }
                bail!(how);
            }
            {
                let mut b = self.body.lock().unwrap();
                ensure!(b.laser_epoch == epoch && b.laser_on, "cancelled");
                let now = b.pose.context("head feedback unavailable")?.angles;
                let back = b.turn.as_ref().map_or(now, |t| t.back);
                b.turn = Some(Turn {
                    goal,
                    back,
                    returning: false,
                    fine: true,
                    until: Instant::now() + travel(goal, now) + HOLD,
                });
            }
            self.wait_turn(goal).await?;
            if !looked_again {
                looked_again = true;
                // Small things need a second look from here, at full resolution.
                let again = if *body != Body::No {
                    self.body(camera, Some(spot.ray)).await.map(Some)
                } else {
                    self.locate_here(target, camera, provider, Some(spot.ray))
                        .await
                };
                match again {
                    Ok(Some(new)) => {
                        let moved = delta(bearing_of(new.ray), bearing_of(spot.ray));
                        println!("LASER second look moved the aim by {moved:?} degrees");
                        if new.on != On::Nobody {
                            (spot.on, spot.on_head) = (new.on, new.on_head);
                        }
                        // Further away it is something else: the first look stands.
                        if moved.iter().all(|d| d.abs() < 12.) {
                            spot.ray = new.ray;
                            spot.mm = new.mm.or(spot.mm);
                            if moved.iter().any(|d| d.abs() >= 0.6) {
                                continue;
                            }
                        }
                    }
                    Ok(None) => {}
                    Err(e) => println!("LASER second look failed: {e:#}"),
                }
            }
            let first = self.settled_frame(pointer, epoch).await?;
            let (at, mm) = pointer.dot(&first, spot.mm.unwrap_or(first.centre_mm.unwrap_or(0)))?;
            let guard = Guard {
                pose: self.awareness.last_landmarks(),
            };
            match guard.check(&first, pointer.cal, at, mm) {
                Ok(()) if !spot.on_head => break (first, at, mm, guard),
                // On the face, or held in front of it: the hand or body instead.
                Ok(()) | Err(EYES) if spot.on == On::Person && *body == Body::No => {
                    println!("LASER target is at the eyes, aiming at the hand or body instead");
                    *spot = self.body(camera, Some(spot.ray)).await?;
                    *body = Body::Eyes;
                }
                Ok(()) => bail!(EYES),
                Err(e) => bail!(e),
            }
        };
        println!(
            "LASER aims at pixel {:.0},{:.0}, {mm} mm, head {goal:?}",
            at[0], at[1]
        );
        {
            let mut b = self.body.lock().unwrap();
            ensure!(b.laser_epoch == epoch && b.turn.is_some(), "cancelled");
            b.lit = true;
        }
        let mut cancel = self.cancel_on_drop();
        let (tx, rx) = tokio::sync::oneshot::channel();
        let pointer = pointer.clone();
        let named = target.to_owned();
        let pulse = tokio::task::spawn_blocking(move || {
            pulse(
                &reservation.0,
                &pointer,
                epoch,
                goal,
                first,
                at,
                mm,
                guard,
                tx,
                &named,
            )
        });
        if rx.await.is_err() {
            let reason = pulse.await.ok().and_then(Result::err);
            return Err(reason.unwrap_or_else(|| anyhow::anyhow!("the laser did not start")));
        }
        cancel.0 = None;
        Ok(())
    }

    /// The first frame after the head has come to rest.
    async fn settled_frame(&self, pointer: &Pointer, epoch: u64) -> Result<Arc<Frame>> {
        let settled_at = unix_ms();
        let wait = Instant::now();
        loop {
            ensure!(self.laser_epoch() == epoch, "cancelled");
            ensure!(
                wait.elapsed() < Duration::from_millis(1500),
                "the head does not stand still"
            );
            let f = pointer.frame()?;
            if f.detections.captured_at_ms > settled_at && self.body.lock().unwrap().stable >= 2 {
                return Ok(f);
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
}

struct Request<'a> {
    target: &'a str,
    epoch: u64,
}

/// One pointing request for the result file of a test.
fn record(
    trace: &crate::trace::Trace,
    target: &str,
    predicted: [f32; 2],
    mm: u16,
    lit: Option<u64>,
    dot: Result<[f32; 2], String>,
    stopped: Option<&str>,
) {
    let error = dot
        .as_ref()
        .ok()
        .map(|d| (d[0] - predicted[0]).hypot(d[1] - predicted[1]));
    let entry = serde_json::json!({
        "target": target, "predicted_px": predicted, "distance_mm": mm,
        "dot_px": dot.as_ref().ok(), "error_px": error, "no_dot": dot.err(),
        "lit_ms": lit, "stopped": stopped,
    });
    // At the time the light came on, not when the pulse ended.
    trace.push_at(lit.unwrap_or_else(unix_ms), "laser", entry.to_string());
}

fn seen(result: Result<Option<Spot>>, problem: &mut Option<anyhow::Error>) -> Option<Spot> {
    result.unwrap_or_else(|e| {
        println!("LOCATE one view failed: {e:#}");
        *problem = Some(e);
        None
    })
}

fn read_location(
    reply: &str,
    frame: &Frame,
    [x, y, w, h]: [f32; 4],
    angles: Angles,
) -> Result<Option<Spot>> {
    let l = Located::parse(reply).context("unreadable picture answer")?;
    if !l.found {
        return Ok(None);
    }
    let pixel = [
        (x + w * l.x / 1000.).min(frame.width as f32 - 1.),
        (y + h * l.y / 1000.).min(frame.height as f32 - 1.),
    ];
    let (ray, mm) = Spot::at(frame, pixel, angles)?;
    // Thin or shiny things in a hand give no reading of their own.
    let holder = || safety::person_at(frame, pixel).and_then(|p| p.distance_mm);
    Ok(Some(Spot {
        ray,
        mm: mm.or_else(holder),
        name: tidy(&l.name),
        near: tidy(&l.near),
        on: l.on,
        on_head: l.on_head,
        large: l.width >= 150. && l.height >= 150.,
    }))
}

/// Runs on a blocking thread. Any doubt switches the light off.
#[allow(clippy::too_many_arguments)]
fn pulse(
    a: &Agent,
    pointer: &Pointer,
    epoch: u64,
    goal: Angles,
    first: Arc<Frame>,
    at: [f32; 2],
    mm: u16,
    guard: Guard,
    started: tokio::sync::oneshot::Sender<()>,
    target: &str,
) -> Result<()> {
    let mut last = first.clone();
    let mut shown: Vec<Arc<Frame>> = Vec::new();
    let mut without_depth = 0;
    let mut reason = "";
    let acknowledged = std::cell::Cell::new(None);
    let lit = std::cell::Cell::new(None);
    let mut check = || -> std::result::Result<(), &'static str> {
        if a.stopping.load(Ordering::Acquire) || a.laser_epoch() != epoch {
            return Err("it was cancelled");
        }
        if !a.pose().is_ok_and(|s| {
            s.armed && !s.moving && delta(goal, s.angles).iter().all(|d| d.abs() < 1.2)
        }) {
            return Err("the head moved");
        }
        {
            let b = a.body.lock().unwrap();
            if !b.lit || b.laser_fault || b.turn.as_ref().is_none_or(|t| t.goal != goal) {
                return Err("it was cancelled");
            }
        }
        let f = pointer.frame().map_err(|_| "the camera picture is stale")?;
        if Arc::ptr_eq(&last, &f) {
            return Ok(());
        }
        let gap = f
            .detections
            .captured_at_ms
            .checked_sub(last.detections.captured_at_ms);
        if !matches!(gap, Some(1..=300)) {
            return Err("camera frames were missing");
        }
        guard.check(&f, pointer.cal, at, mm)?;
        // The thing was moved away. People may move, and may reach for it.
        let person = safety::person_at(&f, at).is_some();
        match safety::depth_near(&f, at[0], at[1]).filter(|_| !person) {
            Some(d) if d.abs_diff(mm) > (mm / 10).max(150) => {
                return Err("something moved into the beam");
            }
            Some(_) => without_depth = 0,
            None if person => without_depth = 0,
            None => without_depth += 1,
        }
        if without_depth > 10 {
            return Err("the distance reading was lost");
        }
        if shown.len() < 4
            && acknowledged
                .get()
                .is_some_and(|t| f.detections.captured_at_ms > t)
        {
            shown.push(f.clone());
        }
        last = f;
        Ok(())
    };
    let mut device = pointer.device.lock().unwrap();
    let start = Instant::now();
    println!("FEATURE laser_pulse start 0");
    let result = device.pulse(
        pointer.duration,
        || match check() {
            Ok(()) => true,
            Err(e) => {
                reason = e;
                false
            }
        },
        || {
            lit.set(Some(unix_ms()));
            acknowledged.set(Some(unix_ms() + 150));
            pointer.acknowledged.store(true, Ordering::Release);
            let _ = started.send(());
        },
    );
    // Try OFF again and latch faults before any logging, which can block.
    let backup = result.is_err().then(|| device.off());
    pointer.acknowledged.store(false, Ordering::Release);
    if device.faulted() {
        a.body.lock().unwrap().laser_fault = true;
    }
    let ms = start.elapsed().as_millis();
    let result = match result {
        Ok(()) => {
            println!("FEATURE laser_pulse ok {ms} complete");
            Ok(())
        }
        Err(e) => {
            let state = if !device.faulted() && reason == "it was cancelled" {
                "ok"
            } else {
                "failed"
            };
            let text = if reason.is_empty() {
                format!("{e:#}")
            } else {
                reason.into()
            };
            println!("FEATURE laser_pulse {state} {ms} stopped: {text}");
            if let Some(Err(e)) = backup {
                eprintln!("{e}");
            }
            Err(anyhow::anyhow!(text))
        }
    };
    drop(device);
    let dot =
        laser::calibration::find_dot(&[&first], &shown.iter().map(|f| &**f).collect::<Vec<_>>());
    record(
        &a.trace,
        target,
        at,
        mm,
        lit.get(),
        dot.as_ref().map(|d| d.at).map_err(|e| format!("{e:#}")),
        result.as_ref().err().map(ToString::to_string).as_deref(),
    );
    match dot {
        Ok(d) => println!(
            "LASER dot error {:.1},{:.1} px, peak {:.0}",
            d.at[0] - at[0],
            d.at[1] - at[1],
            d.peak
        ),
        Err(e) => println!("LASER dot not measured: {e:#}"),
    }
    result
}

#[cfg(test)]
#[path = "../../../../firmware/laser/src/gate.rs"]
mod gate;

#[cfg(test)]
mod tests {
    use super::*;
    use kepler_core::{BoundingBox, Detection, Detections, LiveConfig, Sight, sight_channel};
    use kepler_openai::look::Picture;
    use serde_json::json;
    use std::sync::atomic::AtomicU32;

    const W: f32 = 320.;
    const H: f32 = 180.;
    const LENS: Intrinsics = Intrinsics {
        fx: 172.,
        fy: 172.,
        cx: 160.,
        cy: 90.,
    };
    const CAL: Calibration = Calibration {
        width: 320,
        height: 180,
        near_mm: 700,
        far_mm: 3000,
        x: [0.01, 0.06],
        y: [-0.01, 0.05],
    };

    #[test]
    fn solved_angles_put_the_dot_on_the_thing() {
        for from in [[0., 0.], [-60., 20.], [85., -10.]] {
            for pixel in [[10., 20.], [160., 90.], [310., 150.]] {
                for mm in [400, 1500, 6000] {
                    let ray = to_room(camera_ray(LENS, pixel), from);
                    let again = project(ray, LENS, from).unwrap();
                    assert!((again[0] - pixel[0]).hypot(again[1] - pixel[1]) < 0.01);
                    let [x, y] = CAL.aim(mm).unwrap();
                    let aim = [x * W, y * H];
                    let at = project(ray, LENS, solve(ray, LENS, aim)).unwrap();
                    assert!(
                        (at[0] - aim[0]).hypot(at[1] - aim[1]) < 0.2,
                        "{at:?} {aim:?}"
                    );
                }
            }
        }
    }

    /// Real firmware parser and timers, no UART or GPIO.
    struct Mock {
        gate: gate::Gate,
        boot: Instant,
        on: Arc<AtomicBool>,
        flashes: Arc<AtomicU32>,
        lose_off: Arc<AtomicBool>,
    }
    impl Wire for Mock {
        fn exchange(&mut self, c: &str) -> Result<String> {
            let time = self.boot.elapsed().as_millis() as u64;
            let response = c
                .bytes()
                .chain(std::iter::once(b'\n'))
                .find_map(|b| self.gate.feed(b, time))
                .unwrap();
            if self.gate.on() && !self.on.swap(self.gate.on(), Ordering::SeqCst) {
                self.flashes.fetch_add(1, Ordering::SeqCst);
            }
            self.on.store(self.gate.on(), Ordering::SeqCst);
            ensure!(
                !(c == "OFF" && self.lose_off.load(Ordering::Acquire)),
                "lost reply"
            );
            Ok(response.into())
        }
    }

    /// What the simulated room does.
    #[derive(Clone, Default)]
    struct Room {
        /// Direction of the described thing as pan and tilt.
        thing: Angles,
        person: Option<Angles>,
        /// The person's nose is this many millimetres above the camera axis.
        /// None: no body pose.
        nose: Option<f32>,
        /// Top of the person above the camera axis in mm, without a pose.
        person_top: Option<f32>,
        held: bool,
        on_head: bool,
        animal: bool,
        /// Depth reading everywhere, 0 is no reading.
        mm: u16,
        stale: bool,
        shaking: bool,
        absent: bool,
        cloud_down: bool,
    }

    fn ray([pan, tilt]: Angles) -> [f32; 3] {
        to_room([0., 0., 1.], [pan, tilt])
    }

    /// Head angles at each capture time.
    type Past = std::collections::BTreeMap<u64, Angles>;

    #[derive(Clone)]
    struct Finder(Arc<Mutex<Room>>, Arc<Mutex<Past>>);
    impl PictureProvider for Finder {
        async fn inspect(&self, task: Task<'_>, pictures: Vec<Picture>) -> Result<String> {
            let Task::Locate(target) = task else { panic!() };
            assert!(target.contains("poster"));
            let angles = self.1.lock().unwrap()[&pictures[0].captured];
            let room = self.0.lock().unwrap().clone();
            ensure!(!room.cloud_down, "picture timeout");
            tokio::time::sleep(Duration::from_millis(30)).await;
            let [x, y, w, h] = pictures[0].area;
            let at = project(ray(room.thing), LENS, angles)
                .map(|[u, v]| [(u - x) / w * 1000., (v - y) / h * 1000.])
                .filter(|p| !room.absent && p.iter().all(|v| (0.0..=1000.).contains(v)));
            let [u, v] = at.unwrap_or_default();
            Ok(
                json!({"found":at.is_some(),"on":if room.held {"person"} else {"nobody"},
                "on_head":room.on_head,"name":"blue poster",
                "near":"the door","x":u.round(),"y":v.round(),"width":60,"height":60})
                .to_string(),
            )
        }
    }

    struct World {
        agent: Agent,
        room: Arc<Mutex<Room>>,
        past: Arc<Mutex<Past>>,
        sight: kepler_core::SightSender,
        camera: LookCamera,
        on: Arc<AtomicBool>,
        flashes: Arc<AtomicU32>,
        lose_off: Arc<AtomicBool>,
        /// Largest distance of the lit dot from the thing, in pixels x 100.
        miss: Arc<AtomicU32>,
    }

    fn world(room: Room) -> World {
        let (sight, rx) = sight_channel();
        let mut agent = super::super::tests::agent();
        let on = Arc::new(AtomicBool::new(false));
        let flashes = Arc::new(AtomicU32::new(0));
        let lose_off = Arc::new(AtomicBool::new(false));
        let wire: Box<dyn Wire> = Box::new(Mock {
            gate: Default::default(),
            boot: Instant::now(),
            on: on.clone(),
            flashes: flashes.clone(),
            lose_off: lose_off.clone(),
        });
        agent.pointer = Some(Arc::new(Pointer {
            device: Mutex::new(Device::identify(wire).unwrap()),
            sight: rx.clone(),
            stop: agent.stopping.clone(),
            cal: CAL,
            duration: Duration::from_millis(700),
            acknowledged: AtomicBool::new(false),
        }));
        let live = LiveConfig {
            look: true,
            ..Default::default()
        };
        World {
            camera: LookCamera::new(&live, rx, None).unwrap(),
            agent,
            room: Arc::new(Mutex::new(room)),
            past: Default::default(),
            sight,
            on,
            flashes,
            lose_off,
            miss: Default::default(),
        }
    }

    impl World {
        /// The room, the head and the camera, 100 times a second.
        async fn run(&self) {
            let last = self.past.lock().unwrap().values().last().copied();
            let mut pose = last.unwrap_or_default();
            let mut frame = 0;
            loop {
                tokio::time::sleep(Duration::from_millis(10)).await;
                frame += 1;
                let room = self.room.lock().unwrap().clone();
                let goal = self
                    .agent
                    .body
                    .lock()
                    .unwrap()
                    .turn
                    .as_ref()
                    .map(|t| t.goal);
                let mut moving = false;
                if let Some(g) = goal {
                    moving = delta(g, pose).iter().any(|d| d.abs() > 0.05);
                    for (now, goal) in pose.iter_mut().zip(g) {
                        *now += (goal - *now).clamp(-3., 3.);
                    }
                }
                if room.shaking {
                    moving = true;
                }
                {
                    // Servo steps are finer than this conversion.
                    let mut b = self.agent.body.lock().unwrap();
                    b.stable = if moving {
                        0
                    } else {
                        b.stable.saturating_add(1)
                    };
                    b.pose = Some(Pose {
                        angles: pose,
                        moving,
                        armed: true,
                        at: unix_ms(),
                    });
                }
                if self.on.load(Ordering::SeqCst)
                    && let Some(at) = project(ray(room.thing), LENS, pose)
                {
                    let [x, y] = CAL.aim(room.mm.max(300)).unwrap();
                    let miss = (at[0] - x * W).hypot(at[1] - y * H) * 100.;
                    self.miss.fetch_max(miss as u32, Ordering::SeqCst);
                }
                if room.stale || frame % 2 == 1 {
                    continue;
                }
                let now = unix_ms();
                self.past.lock().unwrap().insert(now, pose);
                let u = room
                    .person
                    .and_then(|p| project(ray(p), LENS, pose))
                    .map(|[u, _]| u)
                    .filter(|u| (0.0..W).contains(u));
                // Millimetres above the camera axis to a picture row.
                let axis = project(ray([pose[0], 0.]), LENS, pose).unwrap()[1];
                let row = |mm: f32| axis - mm * LENS.fy / 1500.;
                let half = if room.nose.is_some() { 30. } else { 15. };
                let mut objects = u
                    .map(|u| Detection {
                        label: "person".into(),
                        confidence: 0.9,
                        distance_mm: Some(1500),
                        bbox: BoundingBox {
                            x0: (u - half).max(0.),
                            x1: (u + half).min(W),
                            y0: room
                                .nose
                                .map(|n| n + 130.)
                                .or(room.person_top)
                                .map_or(20., |top| row(top).max(0.)),
                            y1: H,
                        },
                    })
                    .into_iter()
                    .collect::<Vec<_>>();
                let body = u.zip(room.nose).map(|(u, nose)| {
                    let bounds = objects[0].bbox;
                    let mut points = [None; 33];
                    for (i, x, y) in [
                        (0, u, row(nose)),
                        (11, u + 23., row(nose - 220.)),
                        (12, u - 23., row(nose - 220.)),
                    ] {
                        points[i] = (0.0..H).contains(&y).then_some([x / W, y / H]);
                    }
                    Landmarks {
                        at: now,
                        bounds,
                        points,
                    }
                });
                if room.animal {
                    objects.push(Detection {
                        label: "cat".into(),
                        confidence: 0.9,
                        distance_mm: None,
                        bbox: BoundingBox {
                            x0: 1.,
                            x1: 20.,
                            y0: 1.,
                            y1: 20.,
                        },
                    });
                }
                let frame = Sight::Frame(Arc::new(Frame {
                    width: 320,
                    height: 180,
                    rgb: vec![30; 320 * 180 * 3],
                    calibration_depth: Some(vec![room.mm; 80 * 45]),
                    centre_mm: Some(room.mm),
                    processed_at_ms: now,
                    fps: 28.,
                    intrinsics: Some(LENS),
                    detections: Detections {
                        frame,
                        captured_at_ms: now,
                        objects,
                    },
                }));
                self.agent.select_at(&frame, None, now, body);
                self.sight.send_replace(frame);
            }
        }

        async fn ask(&self) -> String {
            self.ask_for("the blue poster").await
        }
        async fn ask_for(&self, target: &str) -> String {
            let finder = Finder(self.room.clone(), self.past.clone());
            let user = if target == "me" { "yes" } else { "no" };
            let args = json!({"target":target,"what":if user=="yes" {"user"} else {"thing"}});
            // The room exists before the question.
            let work = async {
                tokio::time::sleep(Duration::from_millis(60)).await;
                self.agent.point_at(&args, &self.camera, finder).await
            };
            tokio::select! {
                r = work => r.unwrap_or_else(|e| format!("failed: {e:#}")),
                _ = self.run() => unreachable!(),
                _ = tokio::time::sleep(Duration::from_secs(20)) => panic!("pointing stalled"),
            }
        }
        async fn after(&self, ms: u64) {
            tokio::select! {
                _ = self.run() => {},
                _ = tokio::time::sleep(Duration::from_millis(ms)) => {},
            }
        }
    }

    /// `scripts/full-test.sh --simulate-laser` runs this by name.
    #[tokio::test(flavor = "multi_thread")]
    async fn simulated_pointing_demo() {
        // Anywhere in the range, without a detector label.
        for thing in [[4., -3.], [-80., 6.], [70., 25.]] {
            let w = world(Room {
                thing,
                mm: 1500,
                person: Some([thing[0] + 60., 0.]),
                ..Default::default()
            });
            let text = w.ask().await;
            assert!(
                text.starts_with("The laser points at it now. blue poster is"),
                "{thing:?}: {text}"
            );
            assert!(text.contains("1.5 m away") && text.contains("near the door"));
            assert!(w.on.load(Ordering::SeqCst));
            w.after(1200).await;
            assert!(!w.on.load(Ordering::SeqCst) && w.agent.dark().unwrap());
            assert_eq!(w.flashes.load(Ordering::SeqCst), 1);
            let miss = w.miss.load(Ordering::SeqCst);
            assert!(miss < 400, "{thing:?}: dot {miss}/100 px beside the thing");
            println!("SIMULATED pointing at {thing:?} ok, {miss}/100 px");
        }
        println!("SIMULATED pointing complete. No device was opened.");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn says_why_it_does_not_light_and_where_it_is() {
        let near = Room {
            thing: [10., 0.],
            mm: 1500,
            ..Default::default()
        };
        for (room, why) in [
            (
                Room {
                    // Somebody stands with the face in front of it.
                    person: Some([10., 0.]),
                    nose: Some(0.),
                    ..near.clone()
                },
                EYES,
            ),
            (
                Room {
                    mm: 0,
                    ..near.clone()
                },
                "no distance reading",
            ),
        ] {
            let w = world(room);
            let text = w.ask().await;
            assert!(text.contains(why), "{text}");
            assert!(text.contains("blue poster is about 10 degrees to my right"));
            assert_eq!(w.flashes.load(Ordering::SeqCst), 0);
            assert!(w.agent.dark().unwrap());
            assert!(!w.agent.body.lock().unwrap().scanning);
        }
        for (room, why) in [
            (
                Room {
                    absent: true,
                    ..near.clone()
                },
                "do not see the blue poster",
            ),
            (
                Room {
                    cloud_down: true,
                    ..near.clone()
                },
                "picture timeout",
            ),
        ] {
            let w = world(room);
            let text = w.ask().await;
            assert!(text.contains(why), "{text}");
            assert_eq!(w.flashes.load(Ordering::SeqCst), 0);
        }
    }

    fn standing() -> Room {
        Room {
            thing: [10., -4.],
            person: Some([10., 0.]),
            nose: Some(320.),
            mm: 1500,
            ..Default::default()
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn lights_people_and_what_they_hold_but_never_the_eyes() {
        let ok = "The laser points at it now";
        let body = "The laser points at the hand or body now";
        let held = Room {
            held: true,
            ..standing()
        };
        for (name, target, room, answer) in [
            ("me", "me", standing(), "The laser points at your body now."),
            (
                "me without shoulders",
                "me",
                Room {
                    nose: None,
                    ..standing()
                },
                "The laser points at your body now.",
            ),
            ("held", "the poster in my hand", held.clone(), ok),
            (
                "held without a pose",
                "the poster in my hand",
                Room {
                    nose: None,
                    ..held.clone()
                },
                ok,
            ),
            (
                "beside the person",
                "the poster",
                Room {
                    person: Some([18., 0.]),
                    ..standing()
                },
                ok,
            ),
            (
                "at the shoulder",
                "the poster on my shoulder",
                Room {
                    thing: [15., 4.],
                    ..held.clone()
                },
                ok,
            ),
            (
                "worn on the head",
                "the poster on my head",
                Room {
                    on_head: true,
                    thing: [10., 12.],
                    ..held.clone()
                },
                body,
            ),
            (
                // Head at the height of the camera: the chest is too low.
                "sitting, in front of the eyes",
                "the poster in my hand",
                Room {
                    thing: [10., -2.],
                    nose: Some(-50.),
                    ..held.clone()
                },
                body,
            ),
            (
                "sitting without a pose",
                "me",
                Room {
                    nose: None,
                    person_top: Some(60.),
                    ..standing()
                },
                "The laser points at your body now.",
            ),
            (
                "held in front of the eyes",
                "the poster in my hand",
                Room {
                    thing: [10., 12.],
                    ..held.clone()
                },
                body,
            ),
            (
                // The first look names a spot below the reach of the head.
                "somebody else, too low",
                "the person with the poster",
                Room {
                    thing: [10., -17.],
                    nose: Some(100.),
                    ..held.clone()
                },
                "The laser points at the person now, at the nearest part",
            ),
        ] {
            let w = world(room);
            let text = w.ask_for(target).await;
            assert!(text.starts_with(answer), "{name}: {text}");
            w.after(1200).await;
            assert_eq!(w.flashes.load(Ordering::SeqCst), 1, "{name}");
            assert!(w.agent.dark().unwrap(), "{name}");
        }
        // Held things are not remembered at a place.
        let w = world(held.clone());
        w.ask_for("the poster in my hand").await;
        assert!(w.agent.store.snapshot().things.is_empty());
        let w = world(Room {
            animal: true,
            ..held
        });
        let text = w.ask_for("the poster in my hand").await;
        // A cat elsewhere in the room does not matter.
        assert!(text.starts_with(ok), "{text}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn out_of_reach_names_the_way_to_turn_the_base() {
        for (thing, way) in [
            ([104., -3.], "to my right, clockwise"),
            ([-104., -3.], "to my left, counterclockwise"),
            ([0., -22.], "put my base lower"),
        ] {
            let w = world(Room {
                thing,
                mm: 1500,
                ..Default::default()
            });
            let text = w.ask().await;
            assert!(
                text.starts_with("blue poster is out of my reach: ") && text.contains(way),
                "{text}"
            );
            assert_eq!(text.matches('.').count(), 1, "{text}");
            assert_eq!(w.flashes.load(Ordering::SeqCst), 0);
        }
        assert!(beyond([14., 0.]).unwrap().contains("about 25 degrees"));
        assert_eq!(beyond([0., 0.]), None);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn eyes_coming_to_the_dot_switch_off_at_once() {
        type Fault = fn(&mut Room);
        let faults: [(&str, bool, Fault); 4] = [
            ("bending down", false, |r| r.nose = Some(-100.)),
            ("pose lost", true, |r| {
                r.nose = None;
                r.person_top = Some(450.);
            }),
            ("stepping closer", true, |r| r.mm = 1200),
            ("stale", false, |r| r.stale = true),
        ];
        for (name, stays, fault) in faults {
            let mut w = world(standing());
            Arc::get_mut(w.agent.pointer.as_mut().unwrap())
                .unwrap()
                .duration = Duration::from_secs(5);
            assert!(w.ask_for("me").await.contains("your body"), "{name}");
            assert!(w.on.load(Ordering::SeqCst));
            fault(&mut w.room.lock().unwrap());
            w.after(700).await;
            assert_eq!(w.on.load(Ordering::SeqCst), stays, "{name}");
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_found_thing_is_remembered_and_looked_for_there_first() {
        let w = world(Room {
            thing: [-80., 6.],
            mm: 1500,
            ..Default::default()
        });
        assert!(w.ask().await.contains("points at it now"));
        let t = w.agent.store.snapshot().recall(&w.agent.base, "poster");
        assert!((t[0].angles[0] + 80.).abs() < 2., "{t:?}");
        w.after(900).await;
        // Moved meanwhile: found elsewhere and corrected.
        w.room.lock().unwrap().thing = [70., 5.];
        assert!(w.ask().await.contains("to my right"));
        let t = w.agent.store.snapshot().recall(&w.agent.base, "poster");
        assert!((t[0].angles[0] - 70.).abs() < 2., "{t:?}");
        w.after(900).await;
        w.room.lock().unwrap().absent = true;
        let text = w.ask().await;
        assert!(text.contains("last saw") && text.contains("hint"), "{text}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn stays_at_a_place_until_asked_to_follow() {
        let w = world(Room {
            thing: [70., 5.],
            mm: 1500,
            ..Default::default()
        });
        let finder = Finder(w.room.clone(), w.past.clone());
        let args = json!({"target":"the poster corner","question":"-"});
        let work = async {
            tokio::time::sleep(Duration::from_millis(60)).await;
            w.agent.turn_to(&args, Some(&w.camera), finder).await
        };
        let text = tokio::select! {
            r = work => r.unwrap(),
            _ = w.run() => unreachable!(),
        };
        assert!(text.contains("until somebody says follow me"), "{text}");
        {
            let mut b = w.agent.body.lock().unwrap();
            assert!(b.turn.is_none() && b.follow == Follow::Nobody);
            b.seen = Instant::now().checked_sub(Duration::from_secs(60));
        }
        assert!(!w.agent.lost());
        w.agent
            .call("set_follow", json!({"target":"tracked"}))
            .await
            .unwrap();
        assert!(w.agent.lost());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn everything_unexpected_switches_the_light_off_at_once() {
        type Fault = fn(&World);
        let faults: [(&str, Fault); 8] = [
            ("eyes", |w| {
                let mut room = w.room.lock().unwrap();
                room.person = Some([10., 0.]);
                room.nose = Some(0.);
            }),
            ("moved", |w| w.room.lock().unwrap().mm = 900),
            ("stale", |w| w.room.lock().unwrap().stale = true),
            ("shaking", |w| w.room.lock().unwrap().shaking = true),
            ("cancel", |w| w.agent.cancel_laser()),
            ("stop word", |w| w.agent.cancel_request(true)),
            ("shutdown", |w| {
                w.agent.stopping.store(true, Ordering::Release);
            }),
            ("neck", |w| w.agent.neck_unavailable()),
        ];
        for (name, fault) in faults {
            let mut w = world(Room {
                thing: [10., 0.],
                mm: 1500,
                ..Default::default()
            });
            let p = Arc::get_mut(w.agent.pointer.as_mut().unwrap()).unwrap();
            p.duration = Duration::from_secs(5);
            assert!(w.ask().await.contains("points at it now"), "{name}");
            assert!(w.on.load(Ordering::SeqCst));
            fault(&w);
            w.after(700).await;
            assert!(!w.on.load(Ordering::SeqCst), "{name} left the light on");
            assert!(w.agent.dark().unwrap(), "{name}");
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_lost_off_reply_locks_the_laser_and_the_head() {
        let w = world(Room {
            thing: [10., 0.],
            mm: 1500,
            ..Default::default()
        });
        assert!(w.ask().await.contains("points at it now"));
        w.lose_off.store(true, Ordering::Release);
        w.after(1500).await;
        assert!(w.agent.dark().is_err());
        assert!(w.agent.verify_off().is_err());
        assert!(w.agent.begin_turn([0., 0.]).is_err());
        assert!(w.ask().await.contains("unconfirmed"));
    }
}
