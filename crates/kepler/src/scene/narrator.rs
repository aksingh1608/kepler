use super::*;
use kepler_core::SightReceiver;
use kepler_openai::Client;
use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use tokio::task::JoinSet;

// USD 0.10/M input, 0.50/M output. Reserve conservatively for one small
// image, bounded text and 80 output tokens. Unknown usage keeps its charge.
const RESERVE: u64 = 400_000; // nanodollars
const HOUR: u64 = 3_600_000;
#[derive(Default)]
struct Ledger {
    entries: VecDeque<(u64, u64)>,
    loaded: bool,
    spent: u64,
    uncertain: u64,
    calls: u64,
    successes: u64,
    blocked: bool,
}
impl Ledger {
    fn reserve(&mut self, now: u64, cap: u64) -> bool {
        self.entries
            .retain(|(at, _)| now.saturating_sub(*at) < HOUR);
        let spent = self
            .entries
            .iter()
            .fold(0u64, |sum, (_, n)| sum.saturating_add(*n));
        if spent.saturating_add(RESERVE) > cap {
            return false;
        }
        self.entries.push_back((now, RESERVE));
        self.calls += 1;
        self.uncertain += RESERVE;
        true
    }
    fn settle(&mut self, at: u64, input: u64, output: u64) {
        if let Some((_, n)) = self.entries.iter_mut().rev().find(|(t, _)| *t == at) {
            *n = input
                .saturating_mul(100)
                .saturating_add(output.saturating_mul(500));
            self.spent = self.spent.saturating_add(*n);
            self.successes += 1;
            self.uncertain = self.uncertain.saturating_sub(RESERVE);
        }
    }
    // Only timestamp and charge survive process restarts. Fail closed if
    // storage is unavailable or invalid, without blocking tracking or voice.
    fn persist(&self, path: &Path) -> anyhow::Result<()> {
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_vec(&self.entries)?)?;
        std::fs::rename(tmp, path)?;
        Ok(())
    }
    fn permit(&mut self, now: u64, cap: u64, path: &Path) -> anyhow::Result<bool> {
        if !self.loaded {
            if path.try_exists()? {
                self.entries = serde_json::from_slice(&std::fs::read(path)?)?;
            }
            self.loaded = true;
        }
        if !self.reserve(now, cap) {
            if !self.blocked {
                println!("WATCH hourly cap reached");
            }
            self.blocked = true;
            return Ok(false);
        }
        self.blocked = false;
        self.persist(path)?;
        Ok(true)
    }
}
#[derive(Default, Clone)]
pub struct Narrator(Arc<Mutex<Ledger>>);
impl Narrator {
    pub fn report(&self, seconds: f64) {
        let s = self.0.lock().unwrap();
        let cost = s.spent as f64 / 1e9;
        println!(
            "Scene narrator {} of {} replies, usage USD {cost:.6}, unresolved reserve USD {:.6}, observed USD {:.4}/run-hour",
            s.successes,
            s.calls,
            s.uncertain as f64 / 1e9,
            cost * 3600. / seconds.max(1.)
        );
    }
    pub fn start(
        &self,
        client: Client,
        sight: SightReceiver,
        awareness: Awareness,
        cap: f64,
        stop: Arc<AtomicBool>,
    ) -> JoinSet<()> {
        let mut jobs = JoinSet::new();
        let ledger = self.0.clone();
        let opened = unix_ms();
        jobs.spawn(async move {
            let path = Path::new("private/companion/watch-cost.json");
            let mut last = None;

            let mut previous = String::new();
            let mut checked = 0;
            let mut retry_after = 0;
            while !stop.load(Ordering::Acquire) {
                tokio::time::sleep(Duration::from_millis(100)).await;
                let now = unix_ms();
                if now < retry_after || client.picture_uploads().active() {
                    continue;
                }
                let version = awareness.revision();
                if now.saturating_sub(checked) < 2000 {
                    continue;
                }

                if sight.has_changed().is_err() {
                    break;
                }
                let kepler_core::Sight::Frame(frame) = sight.borrow().clone() else {
                    continue;
                };
                let at = frame.detections.captured_at_ms;
                if at < opened || now.abs_diff(at) > 400 || frame.fps < 25.0 {
                    continue;
                }
                let signature = signature(&frame);
                checked = now;
                if last.as_ref().is_some_and(|s| !changed(s, &signature)) {
                    continue;
                }
                let facts = {
                    let state = awareness.state.lock().unwrap();
                    if state.at < opened || state.at.abs_diff(at) > 200 {
                        continue;
                    }
                    state.facts.clone()
                };
                let allowed = ledger.lock().unwrap().permit(now, (cap * 1e9) as u64, path);
                match allowed {
                    Ok(true) => {}
                    Ok(false) => {
                        retry_after = now + 5000;
                        continue;
                    }
                    Err(_) => {
                        println!("WATCH stopped: cost ledger unavailable");
                        break;
                    }
                }
                if stop.load(Ordering::Acquire) {
                    break;
                }

                last = Some(signature);
                match client.describe_scene(frame, &facts, &previous).await {
                    Ok((text, input, output)) => {
                        let mut bill = ledger.lock().unwrap();
                        bill.settle(now, input, output);
                        if bill.persist(path).is_err() {
                            println!("WATCH stopped: cost ledger unavailable");
                            break;
                        }
                        drop(bill);
                        let mut state = awareness.state.lock().unwrap();
                        if state.revision != version
                            || state.at.abs_diff(at) > 2500
                            || unix_ms().abs_diff(at) > 2500
                            || unix_ms().abs_diff(state.at) > 500
                        {
                            println!("WATCH late result discarded");
                            continue;
                        }
                        if text != previous {
                            state.push(at, text.clone(), None, "picture inferred", "low");
                            state.description = Some((at, text.clone()));
                            previous = text;
                        } else {
                            state.description = Some((at, text));
                        }
                        println!(
                            "WATCH ready age_ms={} at_ms={at}",
                            unix_ms().saturating_sub(at)
                        );
                    }
                    Err(_) => {
                        retry_after = unix_ms() + 2000;
                        println!("WATCH unavailable, local scene continues");
                    }
                }
            }
        });
        jobs
    }
}
// Sparse block means ignore single-pixel noise. Never serialize this array.
fn signature(f: &Frame) -> [u8; 192] {
    let (w, h) = (f.width as usize, f.height as usize);
    std::array::from_fn(|i| {
        let mut sum = 0u32;
        for j in 0..16 {
            let x = (i % 16 * 8 + j % 4 * 2 + 1) * w / 128;
            let y = (i / 16 * 8 + j / 4 * 2 + 1) * h / 96;
            let pos = (y * w + x) * 3;
            if let Some(rgb) = f.rgb.get(pos..pos + 3) {
                sum += rgb.iter().map(|n| u32::from(*n)).sum::<u32>();
            }
        }
        (sum / 48) as u8
    })
}
fn changed(a: &[u8; 192], b: &[u8; 192]) -> bool {
    a.iter()
        .zip(b)
        .filter(|(x, y)| x.abs_diff(**y) > 18)
        .count()
        >= 3
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rolling_cap_keeps_unknown_charges_and_refunds_only_known_usage() {
        let mut l = Ledger::default();
        assert!(!l.reserve(1, 0));
        assert!(l.reserve(2, RESERVE));
        assert!(!l.reserve(3, RESERVE));
        l.settle(2, 500, 10);
        assert!(l.reserve(4, RESERVE + 55_000));
        assert!(!l.reserve(HOUR + 3, RESERVE));
        assert!(l.reserve(HOUR + 4, RESERVE));
    }
    #[test]
    fn unchanged_or_noisy_views_do_not_upload() {
        let a = [12; 192];
        let mut b = [14; 192];
        assert!(!changed(&a, &b));
        b[..4].fill(90);
        assert!(changed(&a, &b));
    }
}
