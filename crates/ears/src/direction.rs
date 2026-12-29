//! Direction of a voice from the four raw microphones of a square array.
//!
//! Opposite microphones hear a voice at slightly different times. The two
//! pairs stand at right angles, so both delays together give the angle. Every
//! 20 ms frame adds its cross-correlations, weighted equally, and a whole
//! sentence is evaluated at once.
use crate::FRAME_BYTES;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Largest delay looked at, in samples. 65 mm at 16 kHz is about 3.
const LAGS: usize = 5;
const WIDTH: usize = 2 * LAGS + 1;
const KEEP: Duration = Duration::from_secs(25);

type Cross = [[f32; WIDTH]; 2];

/// Normalised cross-correlation of both microphone pairs in one frame.
/// `raw` has six interleaved 16-bit channels, 1 to 4 are the microphones.
fn cross(raw: &[u8]) -> Option<(Cross, f32)> {
    if raw.len() != FRAME_BYTES * 6 {
        return None;
    }
    let n = FRAME_BYTES / 2;
    let sample = |ch: usize, i: usize| {
        let at = (i * 6 + ch) * 2;
        f32::from(i16::from_le_bytes([raw[at], raw[at + 1]]))
    };
    // The difference of neighbours weakens room rumble, where delays are vague.
    let mics: [Vec<f32>; 4] = std::array::from_fn(|m| {
        (1..n)
            .map(|i| sample(m + 1, i) - sample(m + 1, i - 1))
            .collect()
    });
    let energy = |v: &[f32]| v.iter().map(|x| x * x).sum::<f32>();
    let mut out = [[0.; WIDTH]; 2];
    let mut total = 0.;
    for (pair, line) in out.iter_mut().enumerate() {
        let (a, b) = (&mics[pair], &mics[pair + 2]);
        let norm = (energy(a) * energy(b)).sqrt();
        total += norm;
        if norm < 1. {
            return None;
        }
        for (k, v) in line.iter_mut().enumerate() {
            let lag = k as isize - LAGS as isize;
            *v = (LAGS..a.len() - LAGS)
                .map(|i| a[i] * b[(i as isize + lag) as usize])
                .sum::<f32>()
                / norm;
        }
    }
    Some((out, total))
}

/// Delay of the strongest correlation with a parabola through its neighbours.
fn delay(line: &[f32; WIDTH]) -> f32 {
    let k = (1..WIDTH - 1)
        .max_by(|a, b| line[*a].total_cmp(&line[*b]))
        .unwrap_or(LAGS);
    let (l, m, r) = (line[k - 1], line[k], line[k + 1]);
    let curve = l - 2. * m + r;
    let part = if curve < 0. {
        0.5 * (l - r) / curve
    } else {
        0.
    };
    k as f32 - LAGS as f32 + part.clamp(-0.5, 0.5)
}

#[derive(Default)]
pub struct Direction(VecDeque<(Instant, Cross, f32)>);

impl Direction {
    pub fn push(&mut self, raw: &[u8], now: Instant) {
        if let Some((lines, energy)) = cross(raw) {
            self.0.push_back((now, lines, energy));
        }
        while self
            .0
            .front()
            .is_some_and(|(t, _, _)| now.duration_since(*t) > KEEP)
        {
            self.0.pop_front();
        }
    }

    /// Angle of the voice between two times in degrees, in the frame of the
    /// array, and the measured delay in samples as a measure of trust.
    pub fn between(&self, from: Instant, to: Instant) -> Option<(f32, f32)> {
        let frames = self
            .0
            .iter()
            .filter(|(t, _, _)| (from..=to).contains(t))
            .collect::<Vec<_>>();
        let mut levels = frames.iter().map(|f| f.2).collect::<Vec<_>>();
        levels.sort_by(f32::total_cmp);
        // The louder half is speech, the rest pauses.
        let speech = *levels.get(levels.len() / 2)?;
        let mut sum = [[0.; WIDTH]; 2];
        for (_, lines, _) in frames.iter().filter(|f| f.2 >= speech) {
            for (total, line) in sum.iter_mut().zip(lines) {
                for (a, b) in total.iter_mut().zip(line) {
                    *a += b;
                }
            }
        }
        let [x, y] = [delay(&sum[0]), delay(&sum[1])];
        let strength = x.hypot(y);
        (strength > 0.7).then(|| (y.atan2(x).to_degrees(), strength))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_angle_of_a_delayed_voice_in_noise() {
        let start = Instant::now();
        for angle in [-170f32, -90., -45., 0., 30., 100.] {
            let mut d = Direction::default();
            let (s, c) = angle.to_radians().sin_cos();
            let shift = [-c, -s, c, s].map(|v| v * 1.5);
            let mut seed = 7u32;
            for f in 0..40 {
                let mut raw = Vec::new();
                for i in 0..FRAME_BYTES / 2 {
                    for ch in 0..6usize {
                        let mut v = 0.;
                        if (1..=4).contains(&ch) {
                            let t = (f * 320 + i) as f32 - shift[ch - 1];
                            v = [0.11, 0.27, 0.53, 0.83]
                                .iter()
                                .map(|w| (t * w).sin() * 500.)
                                .sum();
                        }
                        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                        v += ((seed >> 16) % 200) as f32 - 100.;
                        raw.extend((v as i16).to_le_bytes());
                    }
                }
                d.push(&raw, start + Duration::from_millis(20 * f as u64));
            }
            let (got, _) = d.between(start, start + Duration::from_secs(1)).unwrap();
            let error = (got - angle + 540.).rem_euclid(360.) - 180.;
            assert!(error.abs() < 12., "{angle} measured as {got}");
        }
        assert!(
            Direction::default()
                .between(start, start + Duration::from_secs(1))
                .is_none()
        );
    }
}
