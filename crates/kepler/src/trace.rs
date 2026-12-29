//! What happened in a conversation, in order and with times. In memory only:
//! the test mode writes it to its result file, and learning reads the words.
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use kepler_core::unix_ms;

const KEPT: usize = 4000;

#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    /// Unix milliseconds.
    pub at: u64,
    /// `user_end`, `heard`, `said`, `sound`, `handoff`, `tool`, `result`, `laser` ...
    pub kind: &'static str,
    pub text: String,
}

#[derive(Default)]
struct Inner {
    dropped: usize,
    events: VecDeque<Event>,
}

#[derive(Clone, Default)]
pub struct Trace(Arc<Mutex<Inner>>);

impl Trace {
    pub fn push(&self, kind: &'static str, text: impl Into<String>) {
        self.push_at(unix_ms(), kind, text);
    }

    pub fn push_at(&self, at: u64, kind: &'static str, text: impl Into<String>) {
        let mut t = self.0.lock().unwrap();
        // Transcripts arrive in small pieces.
        let text = text.into();
        if matches!(kind, "heard" | "said")
            && let Some(last) = t.events.back_mut()
            && last.kind == kind
        {
            last.text.push_str(&text);
            return;
        }
        if t.events.len() == KEPT {
            t.events.pop_front();
            t.dropped += 1;
        }
        t.events.push_back(Event { at, kind, text });
    }

    /// Position after the newest event, for [`Trace::since`].
    pub fn mark(&self) -> usize {
        let t = self.0.lock().unwrap();
        t.dropped + t.events.len()
    }

    pub fn since(&self, mark: usize) -> Vec<Event> {
        let t = self.0.lock().unwrap();
        let skip = mark.saturating_sub(t.dropped);
        t.events.iter().skip(skip).cloned().collect()
    }

    /// The first event of a kind after `mark`.
    pub fn first(&self, mark: usize, kind: &str) -> Option<Event> {
        self.since(mark).into_iter().find(|e| e.kind == kind)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn words_join_and_marks_survive_the_limit() {
        let t = Trace::default();
        t.push("heard", "What is ");
        t.push("heard", "this?");
        let mark = t.mark();
        t.push("said", "A cup.");
        assert_eq!(t.since(0)[0].text, "What is this?");
        assert_eq!(t.first(mark, "said").unwrap().text, "A cup.");
        for _ in 0..KEPT + 5 {
            t.push("tool", "x");
        }
        assert_eq!(t.since(t.mark() - 1).len(), 1);
        assert_eq!(t.since(0).len(), KEPT);
    }
}
