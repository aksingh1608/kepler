//! References belong to one conversation. Only opaque call IDs survive a reconnect.
use super::*;
use std::collections::VecDeque;
use std::sync::atomic::Ordering;
type Comparison = (String, String, VecDeque<(u64, String)>);
#[derive(Default)]
pub(super) struct Task {
    pub request: String,
    pub person: Option<u64>,
    pub place: Option<String>,
    pub object: Option<(String, u64, u64)>,
    pub comparison: Option<Comparison>,
    pub step: String,
    pub previous: Option<Follow>,
    pub cancelled: bool,
    pub generation: u64,
    pub calls: VecDeque<String>,
    pub active: bool,
}
pub struct SessionGuard(Agent);
impl Drop for SessionGuard {
    fn drop(&mut self) {
        self.0.end_session();
    }
}
impl Agent {
    pub fn conversation(&self) -> SessionGuard {
        let mut t = self.task.lock().unwrap();
        self.awareness.reset_session();
        t.active = true;
        t.cancelled = false;
        t.generation = t.generation.wrapping_add(1);
        SessionGuard(self.clone())
    }
    fn end_session(&self) {
        self.cancel_request(false);
        self.body.lock().unwrap().owner_at = None;
        let mut t = self.task.lock().unwrap();
        let calls = std::mem::take(&mut t.calls);
        *t = Task {
            calls,
            generation: t.generation,
            cancelled: true,
            ..Default::default()
        };
        self.awareness.reset_session();
    }
    pub fn cancel_request(&self, hold: bool) {
        self.cancel_laser();
        let mut t = self.task.lock().unwrap();
        t.cancelled = true;
        t.generation = t.generation.wrapping_add(1);
        t.step.clear();
        let mut b = self.body.lock().unwrap();
        b.turn = None;
        // An interrupted automatic search may run again.
        b.searched &= !b.scanning;
        b.end_sweep();
        if hold {
            b.follow = Follow::Nobody;
        }
    }
    pub fn request_text(&self, text: &str) {
        let mut t = self.task.lock().unwrap();
        if t.cancelled && !text.trim().is_empty() {
            t.cancelled = false;
        }
        t.request = text.chars().take(512).collect();
    }
    pub fn admit(&self, id: &str, step: &str) -> Option<u64> {
        let mut t = self.task.lock().ok()?;
        if t.cancelled
            || !t.active
            || id.is_empty()
            || id.len() > 256
            || t.calls.iter().any(|s| s == id)
            || self.stopping.load(Ordering::Acquire)
        {
            return None;
        }
        if t.calls.len() >= 1024 {
            return None;
        }
        t.calls.push_back(id.to_owned());
        t.step = step.to_owned();
        Some(t.generation)
    }
    pub fn valid(&self, g: u64) -> bool {
        let t = self.task.lock().unwrap();
        t.active && !t.cancelled && t.generation == g && !self.stopping.load(Ordering::Acquire)
    }
    pub fn privacy(&self) -> bool {
        self.faces.pending()
    }
    pub fn route_scene(&self, q: &str) -> String {
        if self.privacy() {
            return "Private enrollment in progress. Scene unavailable.".into();
        }
        self.keep_view();
        let mut result = self.awareness.current(unix_ms());
        if let Some(place) = self.task.lock().unwrap().place.clone() {
            result +=
                &format!(" Last requested place: {place}. Verify current view independently.");
        }
        let q = q.to_lowercase();
        if q.contains("just")
            || q.contains("gerade")
            || q.contains("changed")
            || q.contains("verändert")
        {
            result += " Answer in chronological order. Distinguish missing intervals.";
        } else {
            result += " Use the freshest evidence for now. Past changes are context only.";
        }
        result
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use kepler_openai::live::{LiveEvent, LiveReceiver, LiveSender, MediaCommand, parse_event};
    #[tokio::test]
    async fn silent_gesture_through_the_actual_media_channel_and_tool_return() {
        let a = super::super::tests::agent().stationary();
        let _session = a.conversation();
        let base = unix_ms() - 1600;
        for i in 0..=30 {
            let at = base + i * 50;
            let Sight::Frame(mut frame) = super::super::tests::frame(at) else {
                panic!()
            };
            let f = Arc::get_mut(&mut frame).unwrap();
            f.detections.frame = i;
            f.detections.objects.remove(1);
            let mut points = [None; 33];
            points[11] = Some([0.24, 0.36]);
            points[15] = Some([0.27, if (7..15).contains(&i) { 0.12 } else { 0.6 }]);
            let pose = kepler_core::Landmarks {
                at,
                points,
                bounds: f.detections.objects[0].bbox,
            };
            assert!(
                a.select_at(&Sight::Frame(frame), None, at + 30, Some(pose))
                    .is_none()
            );
        }
        let (send, mut outgoing) = tokio::sync::mpsc::channel(2);
        let mut tx = LiveSender::Media(send);
        let (reply, received) = tokio::sync::mpsc::channel(2);
        let mut rx = LiveReceiver::Media(received);
        let text = a.awareness.current(unix_ms());
        tx.thinking("scene_1", &text).await.unwrap();
        let MediaCommand::Event(raw) = outgoing.recv().await.unwrap() else {
            panic!()
        };
        let msg: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(msg["type"], "session.thinking.append");
        assert_eq!(msg["delegation_id"], Value::Null);
        assert!(outgoing.is_empty());
        for packet in [
            r#"{"type":"session.thinking.appended","client_event_id":"scene_1"}"#,
            r#"{"type":"response.event","delegation_id":"outer","event":{"type":"response.output_item.done","item":{"type":"function_call","name":"scene","arguments":"{}","call_id":"c"}}}"#,
        ] {
            reply.send(parse_event(packet)).await.unwrap();
        }
        assert!(matches!(
            rx.next().await.unwrap().unwrap(),
            LiveEvent::ContextAccepted(_)
        ));
        a.request_text("Welche Hand habe ich gerade gehoben?");
        let LiveEvent::Function {
            name,
            call_id,
            args,
            ..
        } = rx.next().await.unwrap().unwrap()
        else {
            panic!()
        };
        let g = a.admit(&call_id, &name).unwrap();
        let report = a.call(&name, args.unwrap()).await.unwrap();
        assert!(a.valid(g));
        assert!(report.find("left raised").unwrap() < report.find("left hand lowered").unwrap());
        tx.finish_tool(&call_id, &report).await.unwrap();
        assert!(tx.thinking("scene_2", "overloaded").await.is_err());
        for kind in ["response.item.create", "response.create"] {
            let MediaCommand::Event(raw) = outgoing.recv().await.unwrap() else {
                panic!()
            };
            assert_eq!(serde_json::from_str::<Value>(&raw).unwrap()["type"], kind);
        }
        drop(reply);
        assert!(rx.next().await.is_none());
        assert!(a.route_scene("what just happened").contains("lowered"));
    }
    #[tokio::test]
    async fn delegated_scene_reconnect_cancel_and_late_results() {
        let a = super::super::tests::agent();
        let guard = a.conversation();
        a.select(&super::super::tests::frame(unix_ms()), None);
        let LiveEvent::Function{name,call_id,args,..}=parse_event(r#"{"type":"response.event","delegation_id":"outer","event":{"type":"response.output_item.done","item":{"type":"function_call","name":"scene","arguments":"{}","call_id":"c"}}}"#).unwrap() else {panic!()};
        let g = a.admit(&call_id, &name).unwrap();
        assert!(a.call(&name, args.unwrap()).await.unwrap().contains("cup"));
        assert!(a.valid(g));
        a.cancel_request(true);
        assert!(!a.valid(g));
        assert!(a.admit("late", "set_follow").is_none());
        drop(guard);
        let _guard = a.conversation();
        assert!(a.admit("c", "look_at").is_none());
        assert!(!a.valid(g));
        assert!(a.admit("new", "scene").is_some());
        a.stopping.store(true, Ordering::Release);
        assert!(
            a.call("set_follow", serde_json::json!({"target":"nearest"}))
                .await
                .is_err()
        );
    }
}
