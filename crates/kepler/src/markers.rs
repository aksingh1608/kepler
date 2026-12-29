//! Operator ground truth never enters the scene or the conversation.
use kepler_core::{rates::percentiles, unix_ms};
use std::sync::{
    Mutex, OnceLock,
    atomic::{AtomicBool, Ordering},
};
static RUN: OnceLock<Mutex<Trial>> = OnceLock::new();
const LABELS: &str = "sitting standing left_raised right_raised both_raised lowered wave picked_up put_down turned_away facing closer left returned none fingers_near fingers_far";
#[derive(Default)]
struct Trial {
    labels: Vec<(String, u64)>,
    hits: Vec<(&'static str, u64, u64)>,
    accepted: Vec<(u64, u64)>,
    rtt: Vec<u64>,
}
pub fn start(stop: std::sync::Arc<AtomicBool>) {
    RUN.get_or_init(Default::default);
    println!("Operator labels, Enter at action onset: {LABELS}. Type end to stop.");
    std::thread::spawn(move || {
        for line in std::io::stdin().lines().map_while(Result::ok) {
            let s = line.trim();
            if s == "end" {
                stop.store(true, Ordering::Release);
                break;
            }
            if LABELS.split_whitespace().any(|k| k == s) {
                let now = unix_ms();
                let mut t = RUN.get().unwrap().lock().unwrap();
                if t.labels.len() < 256 {
                    t.labels.push((s.into(), now));
                    println!("MARK {s} at_ms={now}");
                }
            }
        }
    });
}
pub fn observe(key: &'static str, at: u64, rev: u64) {
    if let Some(lock) = RUN.get() {
        let mut t = lock.lock().unwrap();
        if t.hits.len() < 4096 {
            t.hits.push((key, at, rev));
        }
    }
}
pub fn accepted(rev: u64, delay: u64) {
    if let Some(lock) = RUN.get() {
        let mut t = lock.lock().unwrap();
        if t.accepted.len() < 4096 {
            t.accepted.push((rev, unix_ms()));
            t.rtt.push(delay);
        }
    }
}
impl Trial {
    fn score(&self, end: u64) -> String {
        use std::fmt::Write;
        let mut s = String::new();
        let mut times = vec![];
        let mut delivery = vec![];
        for (i, (key, start)) in self.labels.iter().enumerate() {
            let limit = self
                .labels
                .get(i + 1)
                .map_or(end, |x| x.1)
                .min(start + 4000);
            let hit = self.hits.iter().find(|(k, t, _)| {
                *t >= *start
                    && *t < limit
                    && (*k == key || key == "none" && LABELS.split_whitespace().any(|l| l == *k))
            });
            if key.starts_with("fingers_") {
                let _ = writeln!(s, "{key} count needs operator check");
                continue;
            }
            if key == "none" {
                let _ = writeln!(
                    s,
                    "control {}",
                    if hit.is_some() {
                        "unexpected detection"
                    } else if limit - start < 2000 {
                        "too short"
                    } else {
                        "clear"
                    }
                );
                continue;
            }
            if let Some((_, t, r)) = hit {
                times.push(t - start);
                let ack = self
                    .accepted
                    .iter()
                    .find(|(rev, at)| rev >= r && at >= t && *at < start + 8000)
                    .map(|(_, a)| a - start);
                if let Some(ms) = ack {
                    delivery.push(ms);
                }
                let _ = writeln!(
                    s,
                    "{key} match local={} ms next context ack ms={ack:?}",
                    t - start
                );
            } else {
                let _ = writeln!(s, "{key} missed or insufficient evidence");
            }
        }
        for (label, v) in [
            ("local", &times),
            ("next context", &delivery),
            ("context round trip", &self.rtt),
        ] {
            if let Some((p, q)) = percentiles(v) {
                let _ = writeln!(s, "{label} n={} p50={p} ms p95={q} ms", v.len());
            }
        }
        s + "Speech and counts unscored. Verify against the spoken answers."
    }
}
pub fn report() {
    if let Some(lock) = RUN.get() {
        println!("{}", lock.lock().unwrap().score(unix_ms()));
    }
}
#[test]
fn markers_are_independent_and_a_hit_cannot_score_twice() {
    let t = Trial {
        labels: vec![
            ("left_raised".into(), 10),
            ("left_raised".into(), 600),
            ("none".into(), 1200),
        ],
        hits: vec![("left_raised", 260, 1), ("wave", 1500, 2)],
        accepted: vec![(1, 510)],
        ..Default::default()
    };
    let r = t.score(5000);
    assert!(
        r.contains("local=250")
            && r.contains("Some(500)")
            && r.contains("missed")
            && r.contains("unexpected detection")
            && r.contains("unscored")
    );
}
