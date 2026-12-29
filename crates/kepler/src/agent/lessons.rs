//! What Kepler learned about how the user talks: their names for things,
//! their corrections, what they asked before. In its own file, so older
//! versions of the program still read the household profile.
use super::*;
use crate::trace::Event;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The last turns count as the same conversation for this long.
const RECENT: u64 = 10 * 60 * 1000;

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    lessons: Vec<String>,
    last: String,
    ended_ms: u64,
}

/// `None`: nothing is kept, as in tests and local-only runs.
#[derive(Clone, Default)]
pub struct Lessons(Option<Arc<(PathBuf, Mutex<Saved>)>>);

/// User and robot turns as text, the newest `limit` characters.
pub fn transcript(events: &[Event], limit: usize) -> String {
    let mut lines: Vec<String> = events
        .iter()
        .filter_map(|e| match e.kind {
            "heard" => Some(format!("User: {}", e.text.trim())),
            "said" => Some(format!("Kepler: {}", e.text.trim())),
            _ => None,
        })
        .collect();
    let mut size = 0;
    let keep = lines
        .iter()
        .rev()
        .take_while(|l| {
            size += l.len();
            size <= limit
        })
        .count();
    lines.drain(..lines.len() - keep);
    lines.join("\n")
}

impl Lessons {
    pub fn open(dir: &Path) -> Self {
        let path = dir.join("lessons.json");
        let saved = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Self(Some(Arc::new((path, Mutex::new(saved)))))
    }

    pub fn known(&self) -> Vec<String> {
        self.0
            .as_ref()
            .map_or(Vec::new(), |s| s.1.lock().unwrap().lessons.clone())
    }

    /// What a new conversation is told. Empty when there is nothing.
    pub fn context(&self, now: u64) -> String {
        let Some(s) = &self.0 else {
            return String::new();
        };
        let s = s.1.lock().unwrap();
        let mut out = String::new();
        if !s.lessons.is_empty() {
            out = format!(
                "\nWhat you learned about how this user talks: {}",
                s.lessons.join(" ")
            );
        }
        if !s.last.is_empty() && now.saturating_sub(s.ended_ms) < RECENT {
            out += &format!(
                "\nThe end of your last conversation, a moment ago:\n{}",
                s.last
            );
        }
        out
    }

    /// Remember the end of this conversation at once.
    pub fn ended(&self, events: &[Event], now: u64) {
        let Some(s) = &self.0 else { return };
        let last = transcript(events, 1200);
        if !last.is_empty() {
            let mut saved = s.1.lock().unwrap();
            saved.last = last;
            saved.ended_ms = now;
        }
    }

    pub fn save(&self, lessons: Vec<String>) -> Result<()> {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let Some(s) = &self.0 else { return Ok(()) };
        let bytes = {
            let mut saved = s.1.lock().unwrap();
            saved.lessons = lessons;
            serde_json::to_vec_pretty(&*saved)?
        };
        let new = s.0.with_extension("new");
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(0o600)
            .open(&new)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        std::fs::rename(new, &s.0)?;
        Ok(())
    }

    /// Learn from a finished conversation. Runs beside everything else.
    pub async fn learn(&self, client: &kepler_openai::Client, events: &[Event]) -> Result<()> {
        if self.0.is_none() || !events.iter().any(|e| e.kind == "heard") {
            return Ok(());
        }
        let known = self.known();
        let new = client.lessons(&known, &transcript(events, 12_000)).await?;
        println!("LESSONS {} known, {} now", known.len(), new.len());
        if new != known {
            self.save(new)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lessons_survive_a_restart_and_the_last_words_do_not_stay_for_ever() {
        let dir = std::env::temp_dir().join(format!("kepler-lessons-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let l = Lessons::open(&dir);
        assert_eq!(l.context(1), "");
        let said = |kind, text: &str| Event {
            at: 1,
            kind,
            text: text.into(),
        };
        l.ended(
            &[
                said("heard", "Where is Gustav?"),
                said("tool", "x"),
                said("said", "On the desk."),
            ],
            1000,
        );
        l.save(vec!["Gustav is the green lamp.".into()]).unwrap();
        let again = Lessons::open(&dir);
        let soon = again.context(2000);
        assert!(
            soon.contains("Gustav is the green lamp.") && soon.contains("Kepler: On the desk.")
        );
        assert!(!soon.contains("tool"));
        let later = again.context(1000 + RECENT);
        assert!(later.contains("green lamp") && !later.contains("On the desk"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
