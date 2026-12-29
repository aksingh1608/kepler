//! Bounded, single-writer local profile. No audio, camera frames or credentials.
mod map;
use anyhow::{Context, Result, ensure};
pub use map::{Map, Thing, known, name_for};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reminder {
    pub due_ms: u64,
    pub message: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoomView {
    pub angles: [f32; 2],
    pub seen_ms: u64,
    pub place: String,
    pub objects: Vec<String>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    #[serde(default)]
    pub room_map: Vec<RoomView>,
    #[serde(default)]
    pub things: Vec<Thing>,
    /// Maps of other spots, the newest last.
    #[serde(default)]
    pub old_maps: Vec<Map>,
    /// Calibrated pan and tilt angles in degrees, never raw motor positions.
    #[serde(default)]
    pub places: std::collections::BTreeMap<String, [f32; 2]>,
    #[serde(default)]
    pub place_names: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub bearings: std::collections::BTreeMap<String, (String, u64)>,
    #[serde(default)]
    pub aliases: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub mapped_base: String,
    pub facts: Vec<String>,
    pub history: Vec<(String, String)>,
    pub language: Option<String>,
    pub study: teacher::Progress,
    pub reminders: Vec<Reminder>,
}

impl Profile {
    pub fn remember(&mut self, fact: String) -> Result<()> {
        ensure!(
            !fact.trim().is_empty() && fact.chars().count() <= 300,
            "invalid note"
        );
        if !self.facts.contains(&fact) {
            ensure!(self.facts.len() < 32, "note limit reached");
            self.facts.push(fact);
        }
        Ok(())
    }

    pub fn record(&mut self, question: String, answer: String) {
        self.history.push((question, answer));
        self.history.drain(..self.history.len().saturating_sub(6));
    }

    pub fn schedule(&mut self, reminder: Reminder) -> Result<()> {
        ensure!(self.reminders.len() < 32, "reminder limit reached");
        self.reminders.push(reminder);
        self.reminders.sort_by_key(|r| r.due_ms);
        Ok(())
    }
}

struct Disk {
    path: PathBuf,
    _lock: File,
}

impl Disk {
    fn save(&self, data: &Profile) -> Result<()> {
        let temp = self.path.with_extension("tmp");
        if temp.try_exists()? {
            fs::remove_file(&temp)?;
        }
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temp)?;
        file.write_all(&serde_json::to_vec(data)?)?;
        file.sync_all()?;
        fs::rename(temp, &self.path)?;
        Ok(())
    }
}

#[derive(Clone, Default)]
pub struct Store {
    data: Arc<Mutex<Profile>>,
    disk: Option<Arc<Disk>>,
}

impl Store {
    /// Same parser as open, without creating directories, lock files or records.
    pub fn check(dir: &Path) -> Result<()> {
        Self::read_profile(&dir.join("profile.json")).map(|_| ())
    }

    fn read_profile(path: &Path) -> Result<Profile> {
        if !path.try_exists()? {
            return Ok(Profile::default());
        }
        serde_json::from_slice(&fs::read(path)?)
            .map_err(|_| anyhow::anyhow!("invalid profile, refusing to overwrite it"))
    }

    pub fn open(dir: &Path) -> Result<Self> {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .open(dir.join("profile.lock"))?;
        lock.try_lock()
            .context("another Kepler session owns this profile")?;
        let path = dir.join("profile.json");
        let data = Self::read_profile(&path)?;
        Ok(Self {
            data: Arc::new(Mutex::new(data)),
            disk: Some(Arc::new(Disk { path, _lock: lock })),
        })
    }

    pub fn persistent(&self) -> bool {
        self.disk.is_some()
    }

    pub fn snapshot(&self) -> Profile {
        self.data.lock().expect("profile lock").clone()
    }

    pub fn update<T>(&self, change: impl FnOnce(&mut Profile) -> Result<T>) -> Result<T> {
        let mut data = self.data.lock().expect("profile lock");
        let mut next = data.clone();
        let reply = change(&mut next)?;
        if let Some(disk) = &self.disk {
            disk.save(&next)?;
        }
        *data = next;
        Ok(reply)
    }

    pub fn due(&self, now: u64) -> Option<Reminder> {
        self.data
            .lock()
            .expect("profile lock")
            .reminders
            .first()
            .filter(|r| r.due_ms <= now)
            .cloned()
    }

    pub fn delivered(&self, item: &Reminder) -> Result<()> {
        self.update(|p| {
            if let Some(index) = p.reminders.iter().position(|r| r == item) {
                p.reminders.remove(index);
            }
            Ok(())
        })
    }
}

#[test]
fn survives_restart_without_replaying_acknowledged_reminders() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!(
        "kepler-store-{}-{}",
        std::process::id(),
        kepler_core::unix_ms()
    ));
    let store = Store::open(&dir).unwrap();
    assert!(Store::open(&dir).is_err());
    store
        .update(|p| {
            p.remember("My printer is blue".into())?;
            for i in 0..10 {
                p.record(i.to_string(), "answer".into());
            }
            for due_ms in [20, 10] {
                p.schedule(Reminder {
                    due_ms,
                    message: "Check printer".into(),
                })?;
            }
            Ok(())
        })
        .unwrap();
    assert_eq!(
        fs::metadata(dir.join("profile.json"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    assert!(store.due(9).is_none());
    store.delivered(&store.due(10).unwrap()).unwrap();
    drop(store);
    let store = Store::open(&dir).unwrap();
    assert_eq!(store.snapshot().facts, ["My printer is blue"]);
    assert_eq!(store.snapshot().history[0].0, "4");
    assert!(store.due(10).is_none());
    assert_eq!(store.due(20).unwrap().due_ms, 20);
    drop(store);
    fs::write(dir.join("profile.json"), b"broken").unwrap();
    assert!(Store::open(&dir).is_err());
    fs::remove_dir_all(dir).unwrap();
}
