//! What Kepler has seen and in which direction. It stays until a fresh look
//! contradicts it. After a move the old map is archived, never deleted.
use crate::{Profile, RoomView};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A thing in a direction from the base: pan and tilt in degrees.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Thing {
    pub name: String,
    pub angles: [f32; 2],
    pub seen_ms: u64,
    /// Fresh looks at this spot in a row that did not show it.
    #[serde(default)]
    pub missed: u8,
}

/// Everything that depends on where the base stands.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Map {
    pub base: String,
    pub views: Vec<RoomView>,
    pub things: Vec<Thing>,
    pub places: BTreeMap<String, [f32; 2]>,
    pub place_names: BTreeMap<String, String>,
    pub bearings: BTreeMap<String, (String, u64)>,
    pub aliases: BTreeMap<String, String>,
}

const MAPS: usize = 12;
const THINGS: usize = 300;
const VIEWS: usize = 32;
/// Looks without a thing before it is forgotten. A description names only the
/// most notable things, so one look is no proof.
const MISSES: u8 = 4;

/// Clearly inside a picture taken at `view`.
fn inside(view: [f32; 2], at: [f32; 2]) -> bool {
    (view[0] - at[0]).abs() <= 30. && (view[1] - at[1]).abs() <= 15.
}
fn gap(a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

fn words(text: &str) -> Vec<String> {
    const FILL: &str = " the a an my your his her our of and this that is are some any der die das den dem ein eine einen mein meine meinen dein deine und ";
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && !FILL.contains(&format!(" {w} ")))
        .map(|w| match w.strip_suffix('s') {
            Some(one) if one.len() > 2 && !one.ends_with('s') => one.to_owned(),
            _ => w.to_owned(),
        })
        .collect()
}
/// "the red bottle on the desk" is a red bottle. The rest says where.
fn subject(target: &str) -> Vec<String> {
    const WHERE: &str = " on in at near next beside by under behind above from with to auf im am in an neben bei unter hinter vor aus ";
    let all = words(target);
    let end = all
        .iter()
        .position(|w| WHERE.contains(&format!(" {w} ")))
        .filter(|&i| i > 0)
        .unwrap_or(all.len());
    all[..end].to_vec()
}
/// How well a remembered name fits. The last word is the thing itself.
fn fit(subject: &[String], name: &str) -> usize {
    let name = words(name);
    match subject.last() {
        Some(last) if name.contains(last) => subject.iter().filter(|w| name.contains(w)).count(),
        _ => 0,
    }
}

impl Profile {
    fn map_empty(&self) -> bool {
        self.room_map.is_empty() && self.things.is_empty() && self.places.is_empty()
    }
    fn take_map(&mut self) -> Map {
        Map {
            base: std::mem::take(&mut self.mapped_base),
            views: std::mem::take(&mut self.room_map),
            things: std::mem::take(&mut self.things),
            places: std::mem::take(&mut self.places),
            place_names: std::mem::take(&mut self.place_names),
            bearings: std::mem::take(&mut self.bearings),
            aliases: std::mem::take(&mut self.aliases),
        }
    }
    /// Archive the current map and begin an empty one.
    pub fn start_map(&mut self, base: &str) {
        let empty = self.map_empty();
        let old = self.take_map();
        if !empty {
            self.old_maps.push(old);
            let extra = self.old_maps.len().saturating_sub(MAPS);
            self.old_maps.drain(..extra);
        }
        self.mapped_base = base.into();
    }
    /// Kepler is back: use archived map `index` again and drop the new one.
    pub fn restore_map(&mut self, index: usize) {
        if index >= self.old_maps.len() {
            return;
        }
        let map = self.old_maps.remove(index);
        self.mapped_base = map.base;
        self.room_map = map.views;
        self.things = map.things;
        self.places = map.places;
        self.place_names = map.place_names;
        self.bearings = map.bearings;
        self.aliases = map.aliases;
    }
    /// A new calibration or base name makes the stored angles meaningless.
    fn use_base(&mut self, base: &str) {
        if self.mapped_base == base {
            return;
        }
        let taught = !self.bearings.is_empty() && self.bearings.values().all(|(b, _)| b == base);
        if self.map_empty() || (self.room_map.is_empty() && self.things.is_empty() && taught) {
            self.mapped_base = base.into();
        } else {
            self.start_map(base);
        }
    }

    /// Merge one described picture into the map.
    pub fn learn_view(&mut self, base: &str, view: RoomView, seen: Vec<Thing>) {
        self.use_base(base);
        let at = view.angles;
        let mut updated = vec![false; self.things.len()];
        for new in seen {
            let same = (0..updated.len())
                .filter(|&i| !updated[i] && self.things[i].name == new.name)
                .min_by(|&a, &b| {
                    let d = |i: usize| gap(self.things[i].angles, new.angles);
                    d(a).total_cmp(&d(b))
                })
                // Here before, or moved within this picture. Elsewhere it is
                // another one until that spot is looked at again.
                .filter(|&i| {
                    let old = self.things[i].angles;
                    gap(old, new.angles) < 15. || inside(at, old)
                });
            match same {
                Some(i) => {
                    updated[i] = true;
                    self.things[i] = new;
                }
                None => self.things.push(new),
            }
        }
        for (thing, updated) in self.things.iter_mut().zip(updated) {
            if !updated && inside(at, thing.angles) {
                thing.missed += 1;
            }
        }
        self.things.retain(|t| t.missed < MISSES);
        self.trim();
        self.room_map
            .retain(|v| (v.angles[0] - at[0]).abs() >= 22. || (v.angles[1] - at[1]).abs() >= 20.);
        self.room_map.push(view);
        let extra = self.room_map.len().saturating_sub(VIEWS);
        self.room_map.drain(..extra);
    }

    /// One thing seen by itself. False if this is already known.
    pub fn learn_thing(&mut self, base: &str, new: Thing) -> bool {
        self.use_base(base);
        let near = self
            .things
            .iter_mut()
            .find(|t| t.name == new.name && gap(t.angles, new.angles) < 15.);
        match near {
            Some(t)
                if t.missed == 0
                    && gap(t.angles, new.angles) < 4.
                    && new.seen_ms.saturating_sub(t.seen_ms) < 600_000 =>
            {
                return false;
            }
            Some(t) => *t = new,
            None => self.things.push(new),
        }
        self.trim();
        true
    }
    fn trim(&mut self) {
        if self.things.len() > THINGS {
            self.things.sort_by_key(|t| t.seen_ms);
            self.things.drain(..self.things.len() - THINGS);
        }
    }

    /// Where a described thing or place was, the best match first.
    pub fn recall(&self, base: &str, target: &str) -> Vec<Thing> {
        if self.mapped_base != base {
            return Vec::new();
        }
        let subject = subject(target);
        let mut hits = self
            .things
            .iter()
            .cloned()
            .chain(self.room_map.iter().map(|v| Thing {
                name: v.place.clone(),
                angles: v.angles,
                seen_ms: v.seen_ms,
                missed: 0,
            }))
            .filter_map(|t| Some((fit(&subject, &t.name), t)).filter(|(n, _)| *n > 0))
            .collect::<Vec<_>>();
        hits.sort_by_key(|(n, t)| (usize::MAX - n, t.missed, u64::MAX - t.seen_ms));
        hits.into_iter().map(|(_, t)| t).collect()
    }
}

/// A name under which `recall` finds the thing again.
pub fn name_for(target: &str, seen: &str) -> String {
    let subject = subject(target);
    if subject.is_empty() || fit(&subject, seen) > 0 {
        seen.to_lowercase()
    } else {
        subject.join(" ")
    }
}

/// What a map says about one direction, for a comparison with a fresh picture.
pub fn known(views: &[RoomView], things: &[Thing], at: [f32; 2]) -> String {
    let places = views
        .iter()
        .filter(|v| (v.angles[0] - at[0]).abs() <= 25.)
        .map(|v| v.place.as_str())
        .filter(|p| *p != "unknown");
    let things = things
        .iter()
        .filter(|t| t.missed == 0 && (t.angles[0] - at[0]).abs() <= 35.)
        .map(|t| t.name.as_str())
        .take(20);
    let all = places.chain(things).collect::<Vec<_>>();
    // Too little to recognise a place by.
    if all.len() < 4 {
        String::new()
    } else {
        all.join(", ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn thing(name: &str, pan: f32, seen_ms: u64) -> Thing {
        Thing {
            name: name.into(),
            angles: [pan, 0.],
            seen_ms,
            missed: 0,
        }
    }
    fn view(place: &str, pan: f32, seen_ms: u64) -> RoomView {
        RoomView {
            place: place.into(),
            objects: vec![],
            angles: [pan, 0.],
            seen_ms,
        }
    }

    #[test]
    fn things_build_up_move_and_disappear_only_after_several_looks() {
        let mut p = Profile::default();
        p.learn_view(
            "b",
            view("desk", 0., 1),
            vec![thing("red bottle", 5., 1), thing("chair", -20., 1)],
        );
        p.learn_view("b", view("kitchen", 60., 2), vec![thing("chair", 70., 2)]);
        assert_eq!(p.things.len(), 3);
        // Moved within the picture.
        p.learn_view("b", view("desk", 1., 3), vec![thing("red bottle", 25., 3)]);
        assert_eq!(p.recall("b", "my bottle on the desk")[0].angles[0], 25.);
        assert_eq!(p.room_map.len(), 2);
        for i in 4..6 {
            p.learn_view("b", view("desk", 0., i), vec![]);
            assert_eq!(p.recall("b", "chairs").len(), 2);
        }
        p.learn_view("b", view("desk", 0., 6), vec![]);
        // The other chair was never in that picture.
        let left = p.recall("b", "chair");
        assert_eq!((left.len(), left[0].angles[0]), (1, 70.));
        assert_eq!(p.recall("b", "the kitchen")[0].angles[0], 60.);
        assert!(p.recall("b", "elephant").is_empty() && p.recall("other", "chair").is_empty());
    }

    #[test]
    fn a_move_keeps_the_old_map_and_coming_back_restores_it() {
        let mut p = Profile::default();
        p.learn_view("b", view("desk", 0., 1), vec![thing("lamp", 5., 1)]);
        p.places.insert("shelf".into(), [30., 0.]);
        p.start_map("b");
        assert!(p.recall("b", "lamp").is_empty() && p.places.is_empty());
        p.learn_view("b", view("garden", 0., 2), vec![thing("tree", 5., 2)]);
        let json = serde_json::to_vec(&p).unwrap();
        let mut p: Profile = serde_json::from_slice(&json).unwrap();
        p.restore_map(0);
        assert_eq!(p.recall("b", "lamp").len(), 1);
        assert_eq!(p.places["shelf"], [30., 0.]);
        assert!(p.recall("b", "tree").is_empty() && p.old_maps.is_empty());
        // A new servo calibration cannot reuse old angles.
        assert!(p.learn_thing("c", thing("cup", 1., 3)));
        assert_eq!(p.old_maps.len(), 1);
        assert!(!p.learn_thing("c", thing("cup", 2., 4)));
    }

    #[test]
    fn names_stay_findable() {
        assert_eq!(
            name_for("the 3D printer", "black 3D printer"),
            "black 3d printer"
        );
        assert_eq!(name_for("my mug on the table", "white cup"), "mug");
        let views = [view("desk", 0., 1)];
        let things = ["lamp", "pen", "cup"].map(|n| thing(n, 10., 1));
        assert_eq!(known(&views, &things, [0., 0.]), "desk, lamp, pen, cup");
        assert!(known(&views, &things, [80., 0.]).is_empty());
    }
}
