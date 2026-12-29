//! Process counters only. No raw frames, speech, or identities.
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
static TOTALS: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];
pub fn capture(n: u64) {
    TOTALS[0].fetch_add(n, Relaxed);
}
pub fn detected() {
    TOTALS[1].fetch_add(1, Relaxed);
}
pub fn pose() {
    TOTALS[2].fetch_add(1, Relaxed);
}
pub fn video() {
    TOTALS[3].fetch_add(1, Relaxed);
}
pub fn note() {
    TOTALS[4].fetch_add(1, Relaxed);
}
pub fn observed() {
    TOTALS[5].fetch_add(1, Relaxed);
}
#[derive(Default)]
pub struct Rates([u64; 6]);
impl Rates {
    pub fn report(&mut self, sec: f64) {
        let n = std::array::from_fn(|i| TOTALS[i].load(Relaxed));
        let d: [u64; 6] = std::array::from_fn(|i| n[i].saturating_sub(self.0[i]));
        self.0 = n;
        let [c, f, p, v, s, o] = d.map(|n| n as f64 / sec.max(0.001));
        let rss = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
        let ram = rss
            .lines()
            .find(|l| l.starts_with("VmRSS:"))
            .unwrap_or("RSS unknown");
        println!(
            "RATES window={sec:.1}s capture_index={c:.1} detection={f:.1} pose={p:.1} video={v:.1} context={s:.2} observed={o:.1} capture_gaps={} latest_skips={} {ram}",
            d[0].saturating_sub(d[1]),
            d[1].saturating_sub(d[5])
        );
    }
}
pub fn percentiles(samples: &[u64]) -> Option<(u64, u64)> {
    if samples.is_empty() {
        return None;
    }
    let mut sorted = samples.to_vec();
    sorted.sort_unstable();
    let p = |v: usize| sorted[(sorted.len() * v).div_ceil(100) - 1];
    Some((p(50), p(95)))
}
