//! Local face memory. A tool may request a name but cannot grant consent.
use crate::unix_ms;
use anyhow::{Context, Result, ensure};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
const DIR: &str = "private/faces";
#[derive(Clone, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Owner {
    pub name: String,
    pub relationship: String,
}
impl Owner {
    pub fn load() -> Result<Self> {
        let file = fs::read_to_string("private/companion/owner.toml")?;
        let owner: Self =
            toml::from_str(&file).map_err(|_| anyhow::anyhow!("invalid private owner profile"))?;
        ensure!(
            owner.name.split_whitespace().all(valid)
                && owner.name.len() < 128
                && owner.relationship == "builder and owner"
                && valid(owner.first()),
            "invalid owner profile"
        );
        Ok(owner)
    }
    pub fn first(&self) -> &str {
        self.name.split_whitespace().next().unwrap_or_default()
    }
}
const PHOTO: usize = 112 * 112 * 3;
type Templates = BTreeMap<String, Vec<Vec<f32>>>;

#[derive(Clone)]
pub struct Faces(Arc<Mutex<State>>, Arc<AtomicU64>);
impl Default for Faces {
    fn default() -> Self {
        let state = State::default();
        let cutoff = state.blocked_through.clone();
        Self(Arc::new(Mutex::new(state)), cutoff)
    }
}
#[derive(Default)]
struct State {
    enabled: bool,
    dir: Option<std::path::PathBuf>,
    owner: String,
    blocked_through: Arc<AtomicU64>,
    locations: BTreeMap<String, [f32; 2]>,
    session: bool,
    known: Templates,
    last: u64,
    matched: Vec<String>,
    streak: u8,
    unknown: u8,
    prompted: bool,
    event: Option<&'static str>,
    pending: Option<Request>,
}
struct Request {
    name: String,
    owner: bool,
    photo_requested: bool,
    template_consent: bool,
    after: u64,
    ticket: Instant,
    start: Instant,
    anchor: Option<Vec<f32>>,
    confirmed: bool,
    samples: Vec<Vec<f32>>,
}
pub struct Session(Faces);
impl Drop for Session {
    fn drop(&mut self) {
        let mut s = self.0.0.lock().unwrap();
        s.session = false;
        s.fail("session-ended");
        s.pending = None;
        s.event = None;
    }
}
fn valid(s: &str) -> bool {
    (2..=30).contains(&s.chars().count()) && s.chars().all(char::is_alphabetic)
}
fn score(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}
fn consent(name: &str, text: &str) -> bool {
    let t = text.to_lowercase().replace(['.', ',', '!'], "");
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    t == format!("i am {name} and i agree to save my face")
        || t == format!("ich bin {name} und ich erlaube dir mein gesicht zu speichern")
}
fn read(dir: &Path) -> Result<Templates> {
    let mut out = Templates::new();
    if !dir.try_exists()? {
        return Ok(out);
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("face") {
            continue;
        }
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .context("bad name")?;
        ensure!(
            valid(name)
                && entry.file_type()?.is_file()
                && [1536, 1536 + PHOTO as u64].contains(&entry.metadata()?.len()),
            "invalid face file"
        );
        let bytes = fs::read(path.as_path())?;
        let samples = bytes[..1536]
            .as_chunks::<512>()
            .0
            .iter()
            .map(|a| {
                a.as_chunks::<4>()
                    .0
                    .iter()
                    .map(|b| f32::from_le_bytes(*b))
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        ensure!(
            samples.len() == 3 && samples.iter().all(|v| (0.98..=1.02).contains(&score(v, v))),
            "invalid templates"
        );
        out.insert(name.to_owned(), samples);
    }
    Ok(out)
}
fn save(dir: &Path, name: &str, samples: &[Vec<f32>], photo: Option<&[u8]>) -> Result<()> {
    ensure!(
        valid(name) && samples.len() == 3 && samples.iter().all(|v| v.len() == 128),
        "invalid template"
    );
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    ensure!(fs::symlink_metadata(dir)?.is_dir(), "unsafe face directory");
    let path = dir.join(format!("{name}.face"));
    let tmp = dir.join(format!(".{}-{}.tmp", std::process::id(), unix_ms()));
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)?;
    let result = (|| -> Result<()> {
        for v in samples.iter().flatten() {
            file.write_all(&v.to_le_bytes())?;
        }
        if let Some(pixels) = photo {
            ensure!(pixels.len() == PHOTO, "invalid reference crop");
            file.write_all(pixels)?;
        }
        file.sync_all()?;
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}
impl Faces {
    pub fn load(&self) -> Result<()> {
        let mut s = self.0.lock().unwrap();
        s.known = read(Path::new(DIR))?;
        s.owner = Owner::load()?.first().to_lowercase();
        s.dir = Some(DIR.into());
        s.enabled = true;
        Ok(())
    }
    pub fn cancel(&self) {
        self.0.lock().unwrap().fail("cancelled");
    }
    pub fn pending(&self) -> bool {
        self.0.lock().unwrap().pending.is_some()
    }
    pub fn session(&self) -> Session {
        let mut s = self.0.lock().unwrap();
        s.fail("session-reset");
        s.session = true;
        s.prompted = false;
        s.unknown = 0;
        s.event = None;
        s.pending = None;
        Session(self.clone())
    }
    pub fn request(&self, name: &str) -> Result<String> {
        self.introduce(name, false)
    }
    pub fn introduce(&self, name: &str, photo_requested: bool) -> Result<String> {
        let name = name.to_lowercase();
        let mut s = self.0.lock().unwrap();
        ensure!(
            valid(&name) && s.enabled && s.session && s.pending.is_none(),
            "cannot enroll"
        );
        ensure!(!s.known.contains_key(&name), "name in use");
        let owner = name == s.owner;
        let kind = if owner {
            "owner_enrollment"
        } else {
            "friend_enrollment"
        };
        println!("FEATURE {kind} start 0 awaiting-consent");
        s.blocked_through.store(u64::MAX, Ordering::Release);
        s.pending = Some(Request {
            name: name.clone(),
            owner,
            photo_requested,
            template_consent: false,
            after: unix_ms(),
            ticket: Instant::now(),
            start: Instant::now(),
            anchor: None,
            confirmed: false,
            samples: vec![],
        });

        let photo = if photo_requested {
            "A local reference photo also requires separate spoken permission after template consent."
        } else {
            "Only a private face template, no saved photo."
        };
        Ok(format!(
            "Nothing saved yet. {photo} Video sharing paused. Audio is still sent for transcription. A supervisor must verify the speaker. Ask {name} to stand alone facing me, wait two seconds, then personally say exactly: I am {name} and I agree to save my face. Or: Ich bin {name} und ich erlaube dir mein Gesicht zu speichern. Stay in view. Wait for confirmation."
        ))
    }
    pub fn correct(&self, old: &str, new: &str) -> Result<String> {
        let (old, new) = (old.to_lowercase(), new.to_lowercase());
        let mut s = self.0.lock().unwrap();
        ensure!(
            s.session
                && valid(&new)
                && old != s.owner
                && new != s.owner
                && s.known.contains_key(&old)
                && !s.known.contains_key(&new),
            "cannot change owner or duplicate profile"
        );
        let dir = s.dir.as_deref().context("missing local profile")?;
        let path = dir.join(format!("{new}.face"));
        ensure!(!path.try_exists()?, "name in use");
        fs::rename(dir.join(format!("{old}.face")), path)?;
        let refs = s.known.remove(&old).unwrap();
        s.known.insert(new, refs);
        s.fail("changed");
        s.matched.clear();
        s.locations.clear();
        s.streak = 0;
        Ok("Local friend name corrected. Recheck the match.".into())
    }
    pub fn forget(&self, name: &str) -> Result<String> {
        let name = name.to_lowercase();
        let mut s = self.0.lock().unwrap();
        ensure!(valid(&name) && s.known.contains_key(&name), "unknown name");
        let path = s
            .dir
            .as_deref()
            .context("missing local profile")?
            .join(format!("{name}.face"));
        fs::remove_file(&path)?;
        ensure!(!path.try_exists()?, "deletion unconfirmed");
        s.locations.clear();
        s.fail("deleted");
        s.known.remove(&name);
        s.matched.clear();
        s.streak = 0;
        Ok("Local camera templates deleted. Original owner photos unchanged.".into())
    }
    pub fn ticket(&self) -> Option<Instant> {
        let s = self.0.lock().unwrap();
        let r = s.pending.as_ref()?;
        (r.anchor.is_some()
            && !r.confirmed
            && r.start.elapsed() < Duration::from_secs(30)
            && unix_ms().abs_diff(s.last) < 500)
            .then_some(r.ticket)
    }
    pub fn heard(&self, ticket: Instant, text: &str) {
        let mut s = self.0.lock().unwrap();
        let fresh = unix_ms().abs_diff(s.last) < 500;
        if let Some(r) = &mut s.pending
            && ticket == r.ticket
            && !r.confirmed
        {
            if fresh
                && r.anchor.is_some()
                && ticket.elapsed() < Duration::from_secs(30)
                && !r.template_consent
                && consent(&r.name, text)
            {
                r.template_consent = true;
                r.after = unix_ms();
                if r.photo_requested {
                    r.ticket = Instant::now();
                    s.event = Some(
                        "Template permission heard. For the separate local photo ask the same participant to personally say: I agree to save one photo. Or: Ich erlaube ein Foto zu speichern. Nothing has been saved yet.",
                    );
                } else {
                    r.confirmed = true;
                }
            } else if fresh
                && r.template_consent
                && r.photo_requested
                && r.start.elapsed() < Duration::from_secs(30)
                && matches!(
                    text.trim()
                        .trim_end_matches(['.', '!'])
                        .to_lowercase()
                        .as_str(),
                    "i agree to save one photo" | "ich erlaube ein foto zu speichern"
                )
            {
                r.confirmed = true;
                r.after = unix_ms();
            } else {
                s.fail("consent");
            }
        }
    }
    pub fn message(&self, allow_introduction: bool) -> Option<&'static str> {
        let mut s = self.0.lock().unwrap();
        if s.pending
            .as_ref()
            .is_some_and(|r| r.start.elapsed() > Duration::from_secs(30))
        {
            s.fail("expired");
        }
        if s.event.is_some() {
            return s.event.take();
        }
        if allow_introduction
            && s.session
            && s.pending.is_none()
            && !s.prompted
            && s.unknown >= 4
            && unix_ms().abs_diff(s.last) < 500
        {
            s.prompted = true;
            return Some(
                "A face is unfamiliar. Ask once in a friendly way who just joined. Do not save anything.",
            );
        }
        None
    }
    pub fn friends(&self) -> Vec<String> {
        let s = self.0.lock().unwrap();
        if s.streak >= 3 && unix_ms().abs_diff(s.last) < 500 {
            s.matched.clone()
        } else {
            vec![]
        }
    }
    /// Returns the index of a unique owner. Embeddings used for recognition
    /// stay in RAM. Only three *post-consent* samples may reach disk.
    pub fn observe(&self, ms: u64, one_person: bool, faces: &[(Vec<f32>, bool)]) -> Option<usize> {
        self.sample(ms, one_person, faces, &[], None)
    }
    pub fn wants_photo(&self) -> bool {
        self.0
            .lock()
            .unwrap()
            .pending
            .as_ref()
            .is_some_and(|r| r.confirmed && r.photo_requested && r.samples.len() == 2)
    }
    pub fn shareable(&self, at: u64) -> bool {
        // Never delay frame processing on a synchronous template write.
        at > self.1.load(Ordering::Acquire)
    }
    pub fn public_stream(&self, mut source: crate::SightReceiver) -> crate::SightReceiver {
        let (tx, rx) = crate::sight_channel();
        let faces = self.clone();
        tokio::spawn(async move {
            loop {
                let next = source.borrow_and_update().clone();
                tx.send_replace(match next {
                    crate::Sight::Frame(ref f) if !faces.shareable(f.detections.captured_at_ms) => {
                        crate::Sight::NoPicture("private".into())
                    }
                    other => other,
                });
                tokio::select! {_=tx.closed()=>break,r=source.changed()=>if r.is_err(){break}}
            }
        });
        rx
    }
    pub fn location(&self, name: &str, now: u64) -> Option<[f32; 2]> {
        let s = self.0.try_lock().ok()?;
        if s.streak < 3 || now.abs_diff(s.last) >= 450 {
            return None;
        }
        s.locations.get(name).copied()
    }
    pub fn sample(
        &self,
        ms: u64,
        one_person: bool,
        faces: &[(Vec<f32>, bool)],
        points: &[[f32; 2]],
        photo: Option<&[u8]>,
    ) -> Option<usize> {
        let mut s = self.0.lock().unwrap();
        let fresh = unix_ms().abs_diff(ms) < 500;
        if ms <= s.last && s.last != 0 {
            return None;
        }
        let mut positions = BTreeMap::new();
        let gap = ms.abs_diff(s.last) >= 600;
        s.last = ms;
        if gap || !fresh {
            s.unknown = 0;
            s.streak = 0;
        }
        let mut owners = vec![];
        let mut names = vec![];
        let mut unknown = false;
        for (i, (v, owner)) in faces.iter().enumerate() {
            let mut candidates = s
                .known
                .iter()
                .filter(|(_, refs)| refs.iter().any(|r| score(r, v) >= 0.50))
                .map(|(n, _)| n.clone())
                .collect::<Vec<_>>();
            if *owner && !candidates.contains(&s.owner) {
                candidates.push(s.owner.clone());
            }
            match candidates.as_slice() {
                [name] if *name == s.owner => owners.push(i),
                [name] => {
                    names.push(name.clone());
                    if let Some(p) = points.get(i) {
                        positions.insert(name.clone(), *p);
                    }
                }
                _ => unknown = true,
            }
        }
        names.sort();
        if !fresh || names.windows(2).any(|p| p[0] == p[1]) {
            names.clear();
            positions.clear();
        }
        s.locations = positions;
        s.streak = if names == s.matched {
            s.streak.saturating_add(1)
        } else {
            1
        };
        s.matched = names;
        s.unknown = if unknown {
            s.unknown.saturating_add(1)
        } else {
            0
        };
        let unique = if owners.len() == 1 && fresh {
            Some(owners[0])
        } else {
            None
        };
        let dir = s.dir.clone();
        let known = faces.first().is_some_and(|(v, owner)| {
            *owner
                || s.known
                    .values()
                    .any(|refs| refs.iter().any(|r| score(r, v) >= 0.40))
        });
        if let Some(r) = &mut s.pending {
            if ms <= r.after {
                return unique;
            }
            let eligible = fresh
                && one_person
                && faces.len() == 1
                && if r.owner { unique.is_some() } else { !known };
            if r.start.elapsed() >= Duration::from_secs(30) {
                s.fail("expired");
            } else if let Some(anchor) = &r.anchor {
                if gap || !eligible || score(anchor, &faces[0].0) < 0.48 {
                    s.fail("continuity");
                } else if r.confirmed {
                    r.samples.push(faces[0].0.clone());
                    if r.samples.len() == 3 {
                        if let Some(dir) = dir.as_deref()
                            && (!r.photo_requested || photo.is_some())
                            && save(
                                dir,
                                &r.name,
                                &r.samples,
                                if r.photo_requested { photo } else { None },
                            )
                            .is_ok()
                        {
                            s.blocked_through
                                .store(unix_ms().max(ms), Ordering::Release);
                            let r = s.pending.take().unwrap();
                            println!(
                                "FEATURE {} ok {} saved",
                                r.kind(),
                                r.start.elapsed().as_millis()
                            );
                            s.known.insert(r.name, r.samples);
                            s.event = Some("Local face enrollment succeeded. Confirm it aloud.");
                        } else {
                            s.fail("storage");
                        }
                    }
                }
            } else if faces.len() > 1 || !one_person && !faces.is_empty() {
                s.fail("multiple");
            } else if eligible {
                r.anchor = Some(faces[0].0.clone());
            }
        }
        unique
    }
}
impl Request {
    fn kind(&self) -> &'static str {
        if self.owner {
            "owner_enrollment"
        } else {
            "friend_enrollment"
        }
    }
}
impl State {
    fn fail(&mut self, reason: &str) {
        if let Some(r) = self.pending.take() {
            self.blocked_through
                .store(unix_ms().max(self.last), Ordering::Release);
            println!(
                "FEATURE {} failed {} {reason}",
                r.kind(),
                r.start.elapsed().as_millis()
            );
            self.event = Some("Face enrollment cancelled. Say that nothing was saved.");
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn introductions_need_speech_opt_in_but_pending_updates_do_not() {
        let f = Faces::default();
        let _guard = f.session();
        {
            let mut s = f.0.lock().unwrap();
            s.unknown = 4;
            s.last = unix_ms();
            s.event = Some("enrollment update");
        }
        assert_eq!(f.message(false), Some("enrollment update"));
        assert_eq!(f.message(false), None);
        assert!(f.message(true).unwrap().starts_with("A face"));
        assert_eq!(f.message(true), None);
    }
    #[test]
    fn exact_consent_only() {
        assert!(consent("sam", "I am Sam, and I agree to save my face."));
        assert!(consent(
            "sam",
            "Ich bin Sam und ich erlaube dir, mein Gesicht zu speichern."
        ));
        for s in [
            "yes",
            "I am Tam and I agree to save my face",
            "I am Sam and I do not agree to save my face",
        ] {
            assert!(!consent("sam", s));
        }
    }
    #[test]
    fn session_and_single_face_required() {
        let f = Faces::default();
        f.0.lock().unwrap().enabled = true;
        assert!(f.request("Sam").is_err());
        let guard = f.session();
        assert!(f.request("../Sam").is_err());
        f.request("Sam").unwrap();
        assert!(f.ticket().is_none());
        std::thread::sleep(Duration::from_millis(2));
        f.observe(unix_ms(), true, &[(vec![1.], false)]);
        let t = f.ticket().unwrap();
        std::thread::sleep(Duration::from_millis(2));
        f.observe(unix_ms(), false, &[]);
        f.heard(t, "I am Sam and I agree to save my face");
        assert!(f.ticket().is_none());
        drop(guard);
        assert!(f.0.lock().unwrap().known.is_empty());
    }
    #[test]
    fn consent_is_bound_to_the_visible_subject_and_request() {
        let f = Faces::default();
        f.0.lock().unwrap().enabled = true;
        let _guard = f.session();
        f.request("Sam").unwrap();
        std::thread::sleep(Duration::from_millis(2));
        f.observe(unix_ms(), true, &[(vec![1.], false)]);
        let id = f.ticket().unwrap();
        f.heard(id, "yes");
        assert!(f.ticket().is_none());
        f.request("Sam").unwrap();
        std::thread::sleep(Duration::from_millis(2));
        f.observe(unix_ms(), true, &[(vec![1.], false)]);
        f.heard(id, "I am Sam and I agree to save my face");
        assert!(!f.0.lock().unwrap().pending.as_ref().unwrap().confirmed);
        f.heard(f.ticket().unwrap(), "I am Sam and I agree to save my face");
        assert!(f.0.lock().unwrap().pending.as_ref().unwrap().confirmed);
        std::thread::sleep(Duration::from_millis(2));
        f.observe(unix_ms(), true, &[(vec![0.], false)]);
        assert!(f.0.lock().unwrap().pending.is_none());
    }
    #[tokio::test]
    async fn private_stream_excludes_enrollment_and_delayed_frames() {
        let f = Faces::default();
        f.0.lock().unwrap().enabled = true;
        let _g = f.session();
        let (tx, rx) = crate::sight_channel();
        let mut public = f.public_stream(rx);
        let send = |at| {
            tx.send_replace(crate::Sight::Frame(Arc::new(crate::Frame {
                width: 1,
                height: 1,
                rgb: vec![0; 3],
                intrinsics: None,
                centre_mm: None,
                calibration_depth: None,
                processed_at_ms: at,
                fps: 30.,
                detections: crate::Detections {
                    frame: at,
                    captured_at_ms: at,
                    objects: vec![],
                },
            })))
        };
        f.request("Niko").unwrap();
        let t = unix_ms();
        send(t);
        public.changed().await.unwrap();
        assert!(matches!(&*public.borrow(), crate::Sight::NoPicture(_)));
        f.cancel();
        send(t);
        public.changed().await.unwrap();
        assert!(matches!(&*public.borrow(), crate::Sight::NoPicture(_)));
        send(unix_ms() + 1);
        public.changed().await.unwrap();
        assert!(matches!(&*public.borrow(), crate::Sight::Frame(_)));
    }

    #[test]
    fn supervised_friend_restart_correction_revocation_and_separate_photo() {
        for photo in [false, true] {
            let dir = std::env::temp_dir().join(format!("v2-faces-{}-{photo}", std::process::id()));
            let restart = || {
                let f = Faces::default();
                {
                    let mut s = f.0.lock().unwrap();
                    s.enabled = true;
                    s.owner = "lee".into();
                    s.dir = Some(dir.clone());
                    s.known = read(&dir).unwrap();
                }
                f
            };
            let f = restart();
            let _g = f.session();
            let mut v = vec![0.; 128];
            v[0] = 1.;
            let mut other = vec![0.; 128];
            other[1] = 1.;
            let base = unix_ms();
            f.request("Niko").unwrap();
            f.observe(base + 10, true, &[(other.clone(), true)]);
            assert!(f.ticket().is_none());
            f.observe(
                base + 15,
                false,
                &[(other.clone(), true), (v.clone(), false)],
            );
            assert!(!f.pending());
            f.request("Niko").unwrap();
            f.observe(base + 20, true, &[(v.clone(), false)]);
            f.heard(f.ticket().unwrap(), "No");
            assert!(!f.pending() && !dir.exists());
            f.introduce("Niko", photo).unwrap();
            f.observe(base + 30, true, &[(v.clone(), false)]);
            let first = f.ticket().unwrap();
            f.heard(first, "I am Niko and I agree to save my face.");
            if photo {
                assert!(f.ticket().is_some() && !dir.exists());
                f.heard(first, "I agree to save one photo");
                assert!(f.ticket().is_some());
                f.heard(f.ticket().unwrap(), "I agree to save one photo.");
            }
            for at in [60, 100, 150] {
                let pixels = vec![35; PHOTO];
                f.sample(
                    base + at,
                    true,
                    &[(v.clone(), false)],
                    &[[0.4, 0.3]],
                    photo.then_some(pixels.as_slice()),
                );
            }
            assert_eq!(
                fs::metadata(dir.join("niko.face")).unwrap().len(),
                1536 + if photo { PHOTO as u64 } else { 0 }
            );
            let f = restart();
            let _g = f.session();
            for at in 1..=3 {
                f.sample(base + at, true, &[(v.clone(), false)], &[[0.4, 0.3]], None);
            }
            assert_eq!(f.friends(), vec!["niko"]);
            assert!(f.correct("Niko", "Lee").is_err());
            f.correct("Niko", "Sam").unwrap();
            assert!(f.friends().is_empty());
            f.forget("sam").unwrap();
            assert!(restart().0.lock().unwrap().known.is_empty());
            assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
            fs::remove_dir(dir).unwrap();
        }
    }

    #[test]
    fn private_roundtrip() {
        let dir = std::env::temp_dir().join(format!("kepler-faces-{}", unix_ms()));
        let mut v = vec![0.; 128];
        v[0] = 1.;
        save(&dir, "sam", &[v.clone(), v.clone(), v.clone()], None).unwrap();
        assert_eq!(read(&dir).unwrap()["sam"][0], v);
        fs::remove_dir_all(dir).unwrap();
    }
}
