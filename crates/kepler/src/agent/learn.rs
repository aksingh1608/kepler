//! Kepler builds its map while it runs. During a conversation every new view
//! is described once in the background. Between conversations only the local
//! detector adds things, no picture leaves the robot.
use super::pointing::{bearing_of, camera_ray, to_room};
use super::*;
use kepler_openai::look::{Described, LookCamera, PictureProvider, Task};
use memory::{RoomView, Thing};

/// The same direction is described again after this long.
const AGAIN: u64 = 180_000;
/// Pause between two background pictures.
const PAUSE: Duration = Duration::from_secs(8);

/// One described view in head angles.
pub(super) struct Seen {
    pub view: RoomView,
    pub things: Vec<Thing>,
    /// It still looks like the place in the map.
    same: Option<bool>,
}

pub(super) fn description(text: &str) -> bool {
    !text.trim().is_empty()
        && text.chars().count() <= 96
        && text
            .chars()
            .all(|c| c.is_alphanumeric() || " -'’./()&–".contains(c))
}
fn alive(name: &str) -> bool {
    name.split_whitespace().any(|w| {
        matches!(
            w,
            "person" | "people" | "man" | "woman" | "child" | "face" | "hand" | "cat" | "dog"
        )
    })
}

/// Time since something was seen, for speech.
pub(super) fn ago(seen_ms: u64) -> String {
    let secs = unix_ms().saturating_sub(seen_ms) / 1000;
    match secs {
        0..60 => "just now".into(),
        60..7200 => format!("{} minutes ago", secs / 60),
        7200..172_800 => format!("{} hours ago", secs / 3600),
        _ => format!("{} days ago", secs / 86_400),
    }
}
pub(super) fn side(pan: f32) -> String {
    match pan {
        p if p < -5. => format!("about {:.0} degrees to my left", -p),
        p if p > 5. => format!("about {p:.0} degrees to my right"),
        _ => "straight ahead of me".into(),
    }
}

impl Agent {
    pub(super) fn last_seen(&self, t: &Thing) -> String {
        format!(
            "I last saw {} {}, {}",
            t.name,
            side(t.angles[0]),
            ago(t.seen_ms)
        )
    }

    /// What the map says about a direction, to check a fresh picture against.
    pub(super) fn known(&self, at: Angles) -> String {
        let p = self.store.snapshot();
        if p.mapped_base != self.base {
            return String::new();
        }
        memory::known(&p.room_map, &p.things, at)
    }

    pub(super) fn describe(&self, reply: &str, angles: Angles, seen_ms: u64) -> Result<Seen> {
        let d = Described::parse(reply)?;
        ensure!(description(&d.place), "invalid map description");
        let lens = self.body.lock().unwrap().lens;
        let things = d
            .things
            .into_iter()
            .map(|(name, at)| (name.trim().to_lowercase(), at))
            .filter(|(name, _)| description(name) && !alive(name))
            .take(16)
            .collect::<Vec<_>>();
        Ok(Seen {
            view: RoomView {
                place: d.place.trim().to_lowercase(),
                objects: things.iter().map(|(n, _)| n.clone()).collect(),
                angles,
                seen_ms,
            },
            things: things
                .into_iter()
                .map(|(name, [x, y])| Thing {
                    name,
                    angles: lens.map_or(angles, |(k, w, h, _)| {
                        let pixel = [x * w as f32 / 1000., y * h as f32 / 1000.];
                        bearing_of(to_room(camera_ray(k, pixel), angles))
                    }),
                    seen_ms,
                    missed: 0,
                })
                .collect(),
            same: d.same,
        })
    }

    /// Merge fresh views. Two that do not fit, from different directions or
    /// moments, and none that fits: Kepler was moved. True for a new map.
    pub(super) fn keep(&self, seen: Vec<Seen>) -> Result<bool> {
        let odd = seen.iter().filter(|s| s.same == Some(false)).count();
        let moved = {
            let mut b = self.body.lock().unwrap();
            if seen.iter().any(|s| s.same == Some(true)) {
                b.misfit = None;
                false
            } else if let Some(s) = seen.iter().find(|s| s.same == Some(false)) {
                let pan = s.view.angles[0];
                let before = b.misfit.is_some_and(|(p, t)| {
                    let age = t.elapsed();
                    age < Duration::from_secs(900)
                        && ((p - pan).abs() > 20. || age > Duration::from_secs(20))
                });
                let moved = odd > 1 || before;
                b.misfit = (!moved).then(|| (pan, Instant::now()));
                b.compare |= moved;
                moved
            } else {
                false
            }
        };
        self.store.update(|p| {
            if moved {
                p.start_map(&self.base);
            }
            for s in seen {
                // One odd view is no proof and must not spoil the map.
                if moved || s.same != Some(false) {
                    p.learn_view(&self.base, s.view, s.things);
                }
            }
            Ok(())
        })?;
        if moved {
            println!("MAP the surroundings changed, new map started, old one kept");
            *self.announce.lock().unwrap() = Some((
                "I seem to be in a new place. I start a new map and keep the old one.".into(),
                Instant::now(),
            ));
        }
        Ok(moved)
    }

    /// The head rests, nothing else uses it, and this view is not known yet.
    pub fn learn_due(&self) -> bool {
        if self.stationary
            || self.privacy()
            || self.stopping.load(std::sync::atomic::Ordering::Acquire)
        {
            return false;
        }
        let (at, pending) = {
            let b = self.body.lock().unwrap();
            if b.scanning
                || b.turn.is_some()
                || b.laser_on
                || b.stable < 3
                || b.learned_at.is_some_and(|t| t.elapsed() < PAUSE)
            {
                return false;
            }
            let Some(p) = b.pose.filter(|p| p.armed) else {
                return false;
            };
            let pending = b.compare || b.misfit.is_some_and(|(_, t)| t.elapsed().as_secs() > 20);
            (p.angles, pending)
        };
        let p = self.store.snapshot();
        let now = unix_ms();
        pending
            || p.mapped_base != self.base
            || !p.room_map.iter().any(|v| {
                (v.angles[0] - at[0]).abs() < 22.
                    && (v.angles[1] - at[1]).abs() < 20.
                    && now.saturating_sub(v.seen_ms) < AGAIN
            })
    }

    async fn view_of(
        &self,
        known: &str,
        camera: &LookCamera,
        provider: &impl PictureProvider,
    ) -> Result<Seen> {
        let before = self.pose()?;
        let picture = camera.after(unix_ms()).await?;
        let after = self.pose()?;
        ensure!(
            !after.moving
                && delta(after.angles, before.angles)
                    .iter()
                    .all(|d| d.abs() < 1.),
            "the head moved"
        );
        let captured = picture.captured;
        let reply = provider
            .inspect(Task::MapView(known), vec![picture])
            .await?;
        ensure!(!self.privacy(), "private");
        self.describe(&reply, after.angles, captured)
    }

    /// Describe the current view once and merge it into the map.
    pub async fn learn(&self, camera: &LookCamera, provider: impl PictureProvider) -> Result<()> {
        let compare = {
            let mut b = self.body.lock().unwrap();
            b.learned_at = Some(Instant::now());
            std::mem::take(&mut b.compare)
        };
        let at = self.pose()?.angles;
        if compare {
            // Back in a place that Kepler already knows?
            let maps = self.store.snapshot().old_maps;
            for (i, map) in maps.iter().enumerate().rev().take(3) {
                let known = memory::known(&map.views, &map.things, at);
                if map.base != self.base || known.is_empty() {
                    continue;
                }
                let seen = self.view_of(&known, camera, &provider).await?;
                if seen.same == Some(true) {
                    self.store.update(|p| {
                        p.restore_map(i);
                        Ok(())
                    })?;
                    println!("MAP recognised an earlier place, its map is back");
                    self.keep(vec![seen])?;
                    return Ok(());
                }
            }
        }
        let seen = self.view_of(&self.known(at), camera, &provider).await?;
        println!(
            "MAP learned a view at {:.0} deg, {} things",
            seen.view.angles[0],
            seen.things.len()
        );
        let agent = self.clone();
        tokio::task::spawn_blocking(move || agent.keep(vec![seen])).await??;
        Ok(())
    }

    /// Things the local detector sees now. Costs nothing and sends nothing.
    pub(super) fn learn_local(&self) {
        if self.stationary || self.privacy() {
            return;
        }
        let (angles, (k, w, h, _)) = {
            let b = self.body.lock().unwrap();
            let Some((p, lens)) = b.pose.zip(b.lens) else {
                return;
            };
            // After a misfit the angles may belong to another place.
            if b.stable < 3 || b.scanning || b.misfit.is_some() || !p.armed {
                return;
            }
            (p.angles, lens)
        };
        let now = unix_ms();
        let things = self
            .scene
            .lock()
            .unwrap()
            .visible(now)
            .filter(|o| now.saturating_sub(o.seen_ms) < 300 && now - o.since_ms.min(now) > 2000)
            .filter(|o| !alive(&o.label) && description(&o.label) && !animal(&o.label))
            .map(|o| {
                let (x, y) = o.center();
                Thing {
                    name: o.label.clone(),
                    angles: bearing_of(to_room(
                        camera_ray(k, [x * w as f32, y * h as f32]),
                        angles,
                    )),
                    seen_ms: now,
                    missed: 0,
                }
            })
            .collect::<Vec<_>>();
        let saved = self.store.snapshot();
        let mut probe = saved;
        // Write only when something is new, moved or due for a new time.
        if things
            .iter()
            .cloned()
            .any(|t| probe.learn_thing(&self.base, t))
            && let Err(e) = self.store.update(|p| {
                for t in things {
                    p.learn_thing(&self.base, t);
                }
                Ok(())
            })
        {
            eprintln!("MAP not saved: {e:#}");
        }
    }
}

fn animal(label: &str) -> bool {
    matches!(
        label,
        "bird" | "horse" | "sheep" | "cow" | "elephant" | "bear" | "zebra" | "giraffe"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn reply(place: &str, same: &str, things: &[(&str, i32)]) -> String {
        let things = things
            .iter()
            .map(|(n, x)| json!({"name":n,"x":x,"y":500}))
            .collect::<Vec<_>>();
        json!({"place":place,"same_spot":same,"things":things}).to_string()
    }

    #[test]
    fn a_moved_base_needs_two_odd_views_and_one_fitting_view_clears_it() {
        let a = super::super::tests::agent();
        let see = |pan: f32, same: &str, place: &str| {
            let s = a
                .describe(
                    &reply(place, same, &[("lamp", 500), ("person", 400), ("dog", 1)]),
                    [pan, 0.],
                    unix_ms(),
                )
                .unwrap();
            assert_eq!(s.things.len(), 1);
            a.keep(vec![s]).unwrap()
        };
        assert!(!see(0., "unsure", "desk"));
        assert!(!see(40., "no", "garden"));
        // The odd view did not enter the map.
        assert_eq!(a.store.snapshot().room_map.len(), 1);
        assert!(!see(0., "yes", "desk"));
        assert!(!see(-40., "no", "garden"));
        assert!(see(0., "no", "garden"));
        let p = a.store.snapshot();
        assert_eq!((p.old_maps.len(), p.room_map.len()), (1, 1));
        assert_eq!(p.old_maps[0].views[0].place, "desk");
        assert!(a.announcement().unwrap().contains("new place"));
        assert!(a.body.lock().unwrap().compare);
    }

    #[test]
    fn nothing_is_learned_while_the_head_is_busy() {
        let a = super::super::tests::agent();
        assert!(!a.learn_due());
        for _ in 0..5 {
            a.feedback([2048, 2048], false, true);
        }
        assert!(a.learn_due());
        a.keep(vec![
            a.describe(&reply("desk", "unsure", &[]), [2., 0.], unix_ms())
                .unwrap(),
        ])
        .unwrap();
        assert!(!a.learn_due());
        a.body.lock().unwrap().scanning = true;
        a.body.lock().unwrap().compare = true;
        assert!(!a.learn_due());
    }
}
