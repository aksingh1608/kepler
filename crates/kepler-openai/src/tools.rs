//! Strict schemas and execution limits for Live Responses delegations.
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

pub(crate) const LOOK_DESCRIPTION: &str = "Inspect the newest full-size colour picture. Always use look for counting fingers, reading small text or identifying exactly what is in a hand, even with live video. Prefix question with [action] for movement over time.";

const FUNCTIONS: &[(&str, &str, &[&str])] = &[
    (
        "point_at",
        "Whenever the user wants to know whether or where a thing is, or wants it found, shown or pointed at. Uses the current picture and memory, searches all directions if needed, and lights the thing with the laser. target is a short English description of any thing, in the user's terms with every detail and hint they gave, including things and body parts of people and what somebody holds, wears or has beside them. what is user if the target is the user as a person, pointed if it is whatever their hand or finger points at, otherwise thing.",
        &["target", "what"],
    ),
    ("laser_off", "Switch the laser off now.", &[]),
    (
        "find_me",
        "Look around until a person is in view, then follow them. Whenever the user wants you to find, see or look at them.",
        &[],
    ),
    (
        "scan_room",
        "refresh always: look around the whole range now and list what is there. refresh if_stale: only tell what is remembered about this place, without moving.",
        &["refresh"],
    ),
    (
        "look_at",
        "Turn the head. target is left, right, up, down or centre, with optional degrees ('right 40', 'left max'), or a short English description of any thing or place. It is searched in all directions and Kepler stays there until told to follow again. question is what to answer about the new view, or - for only looking there.",
        &["target", "question"],
    ),
    (
        "look",
        "Examine the whole current picture. For what is visible, also in the background or behind the person, what somebody holds or wears, counting, reading and details. Pass the user's full question.",
        &["question"],
    ),
    (
        "look_again",
        "A second, closer look that decides who is right. Every time the user says that something Kepler saw is different, or doubts it. seen: what Kepler said about it. user_says: what the user says instead, or - if they only doubt it. thing: which thing and where, in English.",
        &["thing", "seen", "user_says"],
    ),
    (
        "task",
        "Several steps in one request that no single tool covers, for example find something, examine it and then show something else. request is everything the user wants, in English, with all details.",
        &["request"],
    ),
    (
        "scene",
        "What is happening now and what just changed, from local sensors.",
        &[],
    ),
    (
        "who_is_here",
        "Who is present: people, distances, and the owner or friends if their face matches.",
        &[],
    ),
    (
        "where_is",
        "Whenever the user wants to know whether or where a thing is, or wants it found or shown. Searches all directions and says where it is. object is a short English description with every detail and hint they gave.",
        &["object"],
    ),
    (
        "set_follow",
        "Which person to follow, never a thing or a place: look_at keeps those in view. target is tracked (normal), nearest, owner, face, left_hand, right_hand, friend NAME, resume, or nobody to hold still.",
        &["target"],
    ),
    (
        "inventory",
        "Count the items of a group in the current view.",
        &["question"],
    ),
    (
        "compare",
        "Keep up to two seen choices for a comparison in this conversation. Use - for unused fields and topic clear to forget.",
        &["topic", "criteria", "visible"],
    ),
    ("time", "Current date and time.", &[]),
    ("remember", "Save a note the user asked to keep.", &["note"]),
    ("recall", "Find saved notes by a short keyword.", &["topic"]),
    (
        "set_reminder",
        "Spoken reminder. when is +seconds such as +300, or YYYY-MM-DD HH:MM.",
        &["text", "when"],
    ),
    (
        "teach_place",
        "Remember the current direction under a name.",
        &["name"],
    ),
    (
        "manage",
        "Edit saved things on request. action is review, list_places, alias_place, forget_place, base_moved, correct_note, forget_note or forget_reminder. name is the existing entry, value the new text. Use - for unused fields.",
        &["action", "name", "value"],
    ),
    (
        "learn_face",
        "Remember a face. Only on that person's own request, with their first name. Starts an invitation, a spoken consent follows.",
        &["name"],
    ),
    (
        "learn_face_photo",
        "Like learn_face and also keeps a reference picture. Only if asked for explicitly.",
        &["name"],
    ),
    (
        "correct_face",
        "Rename an enrolled friend on request.",
        &["old", "new"],
    ),
    (
        "forget_face",
        "Delete an enrolled face on request.",
        &["name"],
    ),
];

/// Pictures are needed to find a described thing, so pointing needs both. It
/// replaces the spoken-only `where_is`.
pub fn schemas(look: bool, laser: bool) -> Value {
    let functions = FUNCTIONS
        .iter()
        .filter(|(name, _, _)| match *name {
            "laser_off" => laser,
            "point_at" => laser && look,
            "where_is" => !(laser && look),
            "look" | "look_again" | "task" | "inventory" | "scan_room" => look,
            _ => true,
        })
        .map(|(name, description, keys)| {
            let mut props = json!({});
            for key in *keys {
                props[*key] = json!({"type":"string"});
            }
            json!({
                "type":"function", "name":name, "description":description, "strict":true,
                "parameters":{
                    "type":"object", "properties":props,
                    "required":keys, "additionalProperties":false
                }
            })
        });
    Value::Array(functions.collect())
}

pub fn arguments(name: &str, encoded: &str) -> Option<Value> {
    let (_, _, keys) = FUNCTIONS.iter().find(|(n, _, _)| *n == name)?;
    let args: Value = serde_json::from_str(encoded).ok()?;
    if args.as_object()?.len() != keys.len() {
        return None;
    }
    for key in *keys {
        let s = args[*key].as_str()?.trim();
        if s.is_empty() || s.len() > 4096 {
            return None;
        }
    }
    Some(args)
}

#[derive(Default)]
pub struct Budget {
    // All continuation responses for a question share the outer delegation id.
    delegations: HashMap<String, (Instant, u8)>,
    seen: HashSet<String>,
}

pub enum Admission {
    Duplicate,
    Refused,
    RunUntil(Instant),
}

impl Budget {
    pub fn cancel(&mut self) {
        for (_, calls) in self.delegations.values_mut() {
            *calls = 6;
        }
    }
    pub fn start(&mut self, id: String, now: Instant) {
        if id.len() > 256 || self.delegations.len() >= 1024 {
            return;
        }
        self.delegations
            .entry(id)
            .or_insert((now + Duration::from_secs(20), 0));
    }
    pub fn admit(&mut self, id: &str, call: &str, now: Instant) -> Admission {
        if call.len() > 256 || self.seen.len() >= 1024 {
            return Admission::Refused;
        }
        if !self.seen.insert(call.to_owned()) {
            return Admission::Duplicate;
        }
        let Some((deadline, count)) = self.delegations.get_mut(id) else {
            return Admission::Refused;
        };
        if *count >= 6 || now >= *deadline {
            return Admission::Refused;
        }
        *count += 1;
        Admission::RunUntil(*deadline)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancelled_delegation_cannot_be_resumed_by_a_late_event() {
        let now = Instant::now();
        let mut b = Budget::default();
        b.start("q".into(), now);
        b.cancel();
        b.start("q".into(), now);
        assert!(matches!(b.admit("q", "another", now), Admission::Refused));
    }
    #[test]
    fn continuation_cannot_reset_limits_or_repeat_an_action() {
        let mut b = Budget::default();
        let now = Instant::now();
        b.start("q".into(), now);
        for n in 0..6 {
            b.start("q".into(), now);
            assert!(matches!(
                b.admit("q", &n.to_string(), now),
                Admission::RunUntil(_)
            ));
            assert!(matches!(
                b.admit("q", &n.to_string(), now),
                Admission::Duplicate
            ));
        }
        assert!(matches!(b.admit("q", "extra", now), Admission::Refused));
        b.start("next".into(), now);
        assert!(matches!(
            b.admit("next", "late", now + Duration::from_secs(20)),
            Admission::Refused
        ));
        assert!(matches!(
            b.admit("unknown", "fake", now),
            Admission::Refused
        ));
    }
    #[test]
    fn pointing_tools_require_an_enabled_device() {
        for pictures in [true, false] {
            for enabled in [true, false] {
                let tools = schemas(pictures, enabled);
                let has = |name: &str| tools.as_array().unwrap().iter().any(|t| t["name"] == name);
                assert_eq!(has("laser_off"), enabled);
                assert_eq!(has("point_at"), enabled && pictures);
                assert_eq!(has("where_is"), !has("point_at"));
            }
        }
        assert!(
            arguments(
                "point_at",
                r#"{"target":"cup","what":"thing","position":2048}"#
            )
            .is_none()
        );
        assert!(arguments("point_at", r#"{"target":"desk","what":"thing"}"#).is_some());
        assert!(arguments("laser_off", "{}").is_some());
    }

    #[test]
    fn no_raw_position_or_extra_parameters() {
        assert!(
            arguments(
                "look_at",
                r#"{"target":"left","question":"-","position":2048}"#
            )
            .is_none()
        );
        assert!(arguments("time", "{}").is_some());
        assert!(arguments("teach_place", r#"{"name":"kitchen"}"#).is_some());
        assert!(arguments("raw_move", "{}").is_none());
    }
}
