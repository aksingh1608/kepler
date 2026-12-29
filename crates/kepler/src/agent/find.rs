//! Look for a person over the whole range, then follow them. Runs on request
//! and by itself after a loss, also between conversations.
use super::*;
use std::sync::atomic::Ordering;

/// Head and shoulders of a standing or sitting person are in the picture.
const LOOK_UP: f32 = 8.;
/// Search by itself after this long without anyone.
pub(super) const LOST: Duration = Duration::from_secs(4);

fn route(lo: f32, hi: f32, now: f32, voice: Option<f32>) -> Vec<f32> {
    let left_first = voice.map_or(now - lo <= hi - now, |v| v < now);
    let ends = if left_first { [lo, hi] } else { [hi, lo] };
    let mut out = Vec::new();
    // The voice first, then on to the end on that side, then the other one.
    out.extend(voice.map(|v| v.clamp(lo, hi)));
    out.extend(ends);
    out
}

impl Agent {
    /// Fresh people: how many, and the capture time.
    pub(super) fn people_now(&self) -> (usize, u64) {
        let now = unix_ms();
        let scene = self.scene.lock().unwrap();
        let mut stamp = 0;
        let count = scene
            .visible(now)
            .filter(|o| o.label == "person" && now.abs_diff(o.seen_ms) < 300)
            .inspect(|o| stamp = o.seen_ms)
            .count();
        (count, stamp)
    }
    fn owner_seen(&self) -> bool {
        self.presence()
            .is_some_and(|p| p.fresh_location(unix_ms()).is_some())
    }

    /// Direction of the last voice in degrees to the right of the base, or
    /// of the head when the microphones turn with it.
    pub fn heard_from(&self, bearing: f32, on_head: bool) {
        let Ok(p) = self.pose() else { return };
        let pan = if on_head { p.angles[0] } else { 0. };
        self.body.lock().unwrap().voice = Some((pan + bearing, Instant::now()));
    }

    pub fn pan(&self) -> Option<f32> {
        self.pose().ok().map(|p| p.angles[0])
    }

    /// Someone called Kepler. Look for them if nobody is in view.
    pub fn called(&self) {
        let mut b = self.body.lock().unwrap();
        if b.seen
            .is_none_or(|t| t.elapsed() > Duration::from_millis(1500))
        {
            b.searched = false;
            b.seen = Instant::now().checked_sub(LOST * 2);
        }
    }

    /// Search after every loss until the run ends. Independent of the voice.
    pub async fn watch(self) {
        let mut learned = Instant::now();
        loop {
            tokio::time::sleep(Duration::from_millis(200)).await;
            if learned.elapsed() > Duration::from_secs(20) {
                learned = Instant::now();
                let agent = self.clone();
                let _ = tokio::task::spawn_blocking(move || agent.learn_local()).await;
            }
            if !self.lost() {
                continue;
            }
            println!("FEATURE find_me start 0 nobody-in-view");
            let start = Instant::now();
            match self.find().await {
                Ok(text) => {
                    println!(
                        "FEATURE find_me ok {} automatic",
                        start.elapsed().as_millis()
                    );
                    if text.contains("nobody") {
                        *self.announce.lock().unwrap() = Some((text, Instant::now()));
                    }
                }
                Err(e) => println!(
                    "FEATURE find_me {} {} {e:#}",
                    if e.to_string().contains("newer request") {
                        "ok"
                    } else {
                        "failed"
                    },
                    start.elapsed().as_millis()
                ),
            }
        }
    }

    pub fn announcement(&self) -> Option<String> {
        let mut slot = self.announce.lock().unwrap();
        let (text, at) = slot.take()?;
        (at.elapsed() < Duration::from_secs(20)).then_some(text)
    }

    /// Bearing of the only person in view, to compare with a voice direction.
    pub fn person_bearing(&self) -> Option<f32> {
        let (count, _) = self.people_now();
        let scene = self.scene.lock().unwrap();
        let o = scene
            .visible(unix_ms())
            .find(|o| count == 1 && o.label == "person")?;
        let (k, w, _, _) = self.body.lock().unwrap().lens?;
        Some(k.angles_deg(o.center().0 * w as f32, k.cy).0)
    }

    /// True once per loss, when nothing else needs the head.
    pub fn lost(&self) -> bool {
        if self.stationary || self.privacy() || self.stopping.load(Ordering::Acquire) {
            return false;
        }
        let mut b = self.body.lock().unwrap();
        let idle = b.turn.is_none() && !b.scanning && !b.laser_on && !b.laser_fault;
        let due = idle
            && !b.searched
            && b.follow != Follow::Nobody
            && b.pose
                .is_some_and(|p| p.armed && unix_ms().abs_diff(p.at) < 250)
            && b.seen.is_some_and(|t| t.elapsed() > LOST);
        b.searched |= due;
        due
    }

    fn follow_found(&self) {
        let several = self.people_now().0 > 1;
        let mut b = self.body.lock().unwrap();
        b.follow = if several && self.owner_seen() {
            Follow::Owner
        } else {
            Follow::Tracked
        };
        b.turn = None;
    }

    /// Someone is in view: hold on to them and check whether it is the owner.
    /// None: the person disappeared again, or clearly is someone else.
    async fn confirm(&self, accept_other: bool) -> Option<String> {
        self.follow_found();
        let start = Instant::now();
        let mut last = Instant::now();
        loop {
            tokio::time::sleep(Duration::from_millis(40)).await;
            if self.people_now().0 > 0 {
                last = Instant::now();
            }
            if last.elapsed() > Duration::from_millis(900) {
                return None;
            }
            if self.owner_seen() {
                self.follow_found();
                return Some("I see the owner and follow them now.".into());
            }
            let other = self.presence().is_some_and(|p| p.other_faces >= 3);
            if other && !accept_other {
                return None;
            }
            if start.elapsed() > Duration::from_millis(1500) {
                let who = if other {
                    "I see a person, but the face does not match the owner. I follow them."
                } else {
                    "I see a person and follow them. The face is not clear enough to tell who it is."
                };
                return Some(who.into());
            }
        }
    }

    /// Turn over the whole range until a person is in view.
    pub async fn find(&self) -> Result<String> {
        let started = Instant::now();
        let done = |how: &str, text: String| {
            println!(
                "FIND {how} after {} ms, pan {:.0}",
                started.elapsed().as_millis(),
                self.pose().map_or(f32::NAN, |p| p.angles[0])
            );
            Ok(text)
        };
        let sweep = self.take_head().await?;
        self.body.lock().unwrap().searched = true;
        if self.people_now().0 > 0
            && let Some(text) = self.confirm(false).await
        {
            return done("already in view", text);
        }
        let lo = self.bounded([-90., LOOK_UP])?;
        let hi = self.bounded([90., LOOK_UP])?;
        let first = {
            let b = self.body.lock().unwrap();
            b.voice
                .filter(|(_, t)| t.elapsed() < Duration::from_secs(15))
                .map(|(v, _)| v)
                .or(b.last_person)
        };
        let mut someone = None;
        for pan in route(lo[0], hi[0], self.pose()?.angles[0], first) {
            // Several people can appear on one leg.
            'leg: loop {
                let goal = sweep.turn([pan, lo[1]])?;
                let limit = Instant::now() + travel(goal, self.pose()?.angles);
                let mut hits = 0;
                let mut stamp = 0;
                loop {
                    tokio::time::sleep(Duration::from_millis(40)).await;
                    ensure!(sweep.active(), "replaced by a newer request");
                    let p = self.pose()?;
                    ensure!(p.armed, "motion stopped");
                    let (count, at) = self.people_now();
                    if count == 0 {
                        hits = 0;
                    } else if at != stamp {
                        stamp = at;
                        hits += 1;
                    }
                    // The person already checked is still in the picture.
                    let known = someone.is_some_and(|s: f32| (s - p.angles[0]).abs() < 50.);
                    if hits >= 2 && !known {
                        if let Some(text) = self.confirm(false).await {
                            ensure!(sweep.active(), "replaced by a newer request");
                            return done("found", text);
                        }
                        if self.people_now().0 > 0 {
                            someone = Some(self.pose()?.angles[0]);
                        }
                        continue 'leg;
                    }
                    if settled(p, goal) {
                        break 'leg;
                    }
                    ensure!(Instant::now() < limit, "turn timed out");
                }
            }
        }
        // Only somebody else, or nobody.
        let goal = sweep.turn(someone.map_or([0., 0.], |pan| [pan, lo[1]]))?;
        self.wait_turn(goal).await?;
        if someone.is_some()
            && let Some(text) = self.confirm(true).await
        {
            return done("someone else", text);
        }
        self.follow_found();
        done(
            "nobody",
            format!(
                "I looked from {:.0} degrees left to {:.0} degrees right and see nobody. I am back at the centre.",
                -lo[0], hi[0]
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn route_starts_with_the_voice_then_the_nearer_end() {
        assert_eq!(route(-90., 90., 10., None), [90., -90.]);
        assert_eq!(route(-90., 90., -10., None), [-90., 90.]);
        assert_eq!(route(-90., 90., -10., Some(60.)), [60., 90., -90.]);
        assert_eq!(route(-30., 30., 0., Some(-120.)), [-30., -30., 30.]);
    }

    /// Moves 2 degrees every 10 ms toward the turn goal. A person stands at
    /// `person` degrees and is in the picture within 40 degrees.
    async fn world(a: &Agent, person: Option<f32>) {
        let mut pan = 0f32;
        let mut tilt = 0f32;
        loop {
            tokio::time::sleep(Duration::from_millis(10)).await;
            let goal = a.body.lock().unwrap().turn.as_ref().map(|t| t.goal);
            let mut moving = false;
            if let Some(g) = goal {
                moving = (g[0] - pan).abs() > 0.1;
                pan += (g[0] - pan).clamp(-2., 2.);
                tilt += (g[1] - tilt).clamp(-2., 2.);
            }
            a.feedback(
                [
                    (2048. + pan * 4096. / 360.) as u16,
                    (2048. - tilt * 4096. / 360.) as u16,
                ],
                moving,
                true,
            );
            let Sight::Frame(mut f) = super::super::tests::frame(unix_ms()) else {
                panic!()
            };
            let frame = Arc::get_mut(&mut f).unwrap();
            frame.detections.frame = frame.detections.captured_at_ms;
            if person.is_some_and(|p| (p - pan).abs() < 40.) {
                frame.detections.objects.truncate(1);
            } else {
                frame.detections.objects.clear();
            }
            a.select(&Sight::Frame(f), None);
        }
    }

    #[tokio::test]
    async fn finds_a_person_outside_the_view_without_a_conversation() {
        let a = super::super::tests::agent();
        a.feedback([2048, 2048], false, true);
        let text = tokio::select! {
            r = a.find() => r.unwrap(),
            _ = world(&a, Some(85.)) => unreachable!(),
            _ = tokio::time::sleep(Duration::from_secs(8)) => panic!("search stalled"),
        };
        assert!(text.contains("follow them"), "{text}");
        assert!(a.pose().unwrap().angles[0] > 40.);
        let b = a.body.lock().unwrap();
        assert!(b.turn.is_none() && !b.scanning && b.follow == Follow::Tracked);
    }

    #[tokio::test]
    async fn looks_first_where_somebody_was_last_seen() {
        let a = super::super::tests::agent();
        // Head at 23 degrees right, so without a memory it would go right.
        a.feedback([2308, 2048], false, true);
        a.body.lock().unwrap().last_person = Some(-68.);
        let start = Instant::now();
        tokio::select! {
            r = a.find() => assert!(r.unwrap().contains("follow them")),
            _ = world(&a, Some(-68.)) => unreachable!(),
            _ = tokio::time::sleep(Duration::from_secs(3)) => panic!("searched the wrong side"),
        };
        assert!(start.elapsed() < Duration::from_secs(3));
        assert!(a.pose().unwrap().angles[0] < -20.);
    }

    #[tokio::test]
    async fn reports_an_empty_room_and_returns_to_centre() {
        let a = super::super::tests::agent();
        a.feedback([2048, 2048], false, true);
        let text = tokio::select! {
            r = a.find() => r.unwrap(),
            _ = world(&a, None) => unreachable!(),
            _ = tokio::time::sleep(Duration::from_secs(8)) => panic!("search stalled"),
        };
        assert!(text.contains("nobody") && text.contains("90 degrees left"));
        assert!(a.pose().unwrap().angles[0].abs() < 3.);
    }

    #[tokio::test]
    async fn a_new_request_replaces_a_search_and_a_loss_is_searched_once() {
        let a = super::super::tests::agent();
        let _session = a.conversation();
        a.feedback([2048, 2048], false, true);
        assert!(!a.lost());
        a.body.lock().unwrap().seen = Instant::now().checked_sub(LOST * 2);
        assert!(a.lost() && !a.lost());
        let (search, ()) = tokio::join!(a.find(), async {
            tokio::time::sleep(Duration::from_millis(20)).await;
            a.begin_turn([20., 0.]).unwrap();
        });
        assert!(search.unwrap_err().to_string().contains("newer request"));
        let b = a.body.lock().unwrap();
        assert_eq!(b.turn.as_ref().unwrap().goal, [20., 0.]);
        assert!(!b.turn.as_ref().unwrap().returning && !b.scanning);
    }

    #[tokio::test]
    async fn stays_with_the_person_without_a_face_and_follow_me_starts_a_search() {
        let a = super::super::tests::agent();
        let _session = a.conversation();
        let target = Some(FollowTarget {
            x: 0.4,
            y: 0.5,
            error_deg: Some([5., 0.]),
            distance_mm: None,
            captured_at_ms: unix_ms(),
            fine: false,
        });
        a.feedback([2048, 2048], false, true);
        a.body.lock().unwrap().follow = Follow::Owner;
        let sight = super::super::tests::frame(unix_ms());
        assert!(a.select(&sight, target).is_some(), "froze without a face");
        assert!(!a.lost());
        // Half a person at the edge gives no target. That counts as lost.
        a.body.lock().unwrap().seen = Instant::now().checked_sub(LOST * 2);
        a.select(&super::super::tests::frame(unix_ms()), None);
        assert!(a.lost());
        let args = serde_json::json!({"target": "tracked"});
        let said = a.call("set_follow", args).await.unwrap();
        assert!(said.contains("look for them"), "{said}");
        a.feedback([2048, 2048], false, true);
        assert!(a.lost(), "follow me must search");
    }
}
