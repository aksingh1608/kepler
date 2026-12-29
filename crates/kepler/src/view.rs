//! Read-only detector diagnostics and the start of a run.
use kepler_core::{Detection, Frame};

/// Startup evidence only. A single aligned depth sample does not certify
/// a target, a physical path or a calibration.
pub fn integrated_frame(f: &Frame, now: u64) -> bool {
    matches!(now.checked_sub(f.detections.captured_at_ms), Some(0..=249))
        && (1..=8192).contains(&f.width)
        && (1..=8192).contains(&f.height)
        && f.rgb.len() == f.width as usize * f.height as usize * 3
        && f.intrinsics.is_some_and(|k| {
            k.fx > 0.
                && k.fy > 0.
                && k.fx.is_finite()
                && k.fy.is_finite()
                && (0.0..f.width as f32).contains(&k.cx)
                && (0.0..f.height as f32).contains(&k.cy)
        })
        && f.calibration_depth.as_ref().is_some_and(|d| {
            d.len() == (f.width.div_ceil(4) * f.height.div_ceil(4)) as usize
                && d.iter().any(|&v| v > 0 && v < u16::MAX)
        })
}

/// Startup authorization is one-way. Never promote buffered or future targets.
#[derive(Default)]
pub struct StartGate(Option<u64>);
impl StartGate {
    pub fn allow(&mut self, ready: bool, healthy: bool, now: u64, capture: u64) -> bool {
        if !ready || !healthy {
            return false;
        }
        let after = *self.0.get_or_insert(now);
        capture > after && matches!(now.checked_sub(capture), Some(0..=249))
    }
}
fn person(d: &Detection) -> bool {
    d.label.eq_ignore_ascii_case("person")
}
fn details(d: &Detection, w: u32) -> String {
    let b = d.bbox;
    let x = (b.x0 + b.x1) * 0.5 / w as f32;
    let side = if x < 1. / 3. {
        "left"
    } else if x > 2. / 3. {
        "right"
    } else {
        "centre"
    };
    let distance = d.distance_mm.map_or_else(
        || "distance unknown".into(),
        |mm| format!("{:.1} m", f32::from(mm) / 1000.),
    );
    format!(
        "{} at {side}, {distance}, box=({:.0},{:.0})-({:.0},{:.0}) px, confidence={:.3}",
        d.label, b.x0, b.y0, b.x1, b.y1, d.confidence
    )
}
pub fn describe(f: &Frame, now: u64, all: bool) -> String {
    let mut objects = f
        .detections
        .objects
        .iter()
        .filter(|o| all || laser::safety::exclusion(o, f.width, f.height))
        .map(|d| details(d, f.width))
        .collect::<Vec<_>>();
    let ms = f.detections.captured_at_ms;
    let age = i128::from(now) - i128::from(ms);
    let status = if !(0..500).contains(&age) {
        "stale frame"
    } else if f.width == 0 || f.height == 0 {
        "invalid image"
    } else {
        "fresh frame"
    };
    if f.detections.objects.iter().any(person) {
        objects.insert(0, "person in view".into())
    } else if f
        .detections
        .objects
        .iter()
        .any(|o| laser::safety::exclusion(o, f.width, f.height))
    {
        objects.insert(0, "blocked by animal or invalid detection".into())
    } else {
        objects.insert(0, "no person detected".into())
    }
    format!(
        "{status} age={age} ms, {}x{}, {}",
        f.width,
        f.height,
        objects.join(" | ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use kepler_core::{BoundingBox, Detections};
    use laser::safety::clear;
    fn frame(seq: u64) -> Frame {
        Frame {
            width: 100,
            height: 100,
            rgb: vec![],
            detections: Detections {
                frame: seq,
                captured_at_ms: 1000 + 100 * seq,
                objects: vec![],
            },
            processed_at_ms: 0,
            fps: 10.,
            centre_mm: None,
            calibration_depth: None,
            intrinsics: None,
        }
    }
    fn object(x: f32) -> Detection {
        Detection {
            label: "person".into(),
            confidence: 0.91,
            distance_mm: Some(1400),
            bbox: BoundingBox {
                x0: x,
                x1: x + 10.,
                y0: 3.,
                y1: 80.,
            },
        }
    }
    #[test]
    fn only_a_post_ready_capture_can_arm_and_failure_wins() {
        let mut gate = StartGate::default();
        for (ready, healthy, now, stamp, expected) in [
            (false, true, 5, 4, false),
            (true, false, 10, 9, false),
            (true, true, 12, 11, false),
            (true, true, 13, 12, false),
            (true, true, 14, 13, true),
            (true, false, 15, 14, false),
            (true, true, 301, 17, false),
            (true, true, 302, 309, false),
        ] {
            assert_eq!(gate.allow(ready, healthy, now, stamp), expected);
        }
    }
    #[test]
    fn ready_requires_aligned_fresh_depth_rgb_and_lens() {
        let mut f = frame(0);
        f.rgb = vec![0; 30_000];
        f.intrinsics = Some(kepler_core::Intrinsics {
            fx: 50.,
            fy: 50.,
            cx: 50.,
            cy: 50.,
        });
        assert!(!integrated_frame(&f, 1005));
        f.calibration_depth = Some(vec![0; 625]);
        assert!(!integrated_frame(&f, 1005));
        f.calibration_depth.as_mut().unwrap()[10] = 700;
        assert!(integrated_frame(&f, 1005));
        assert!(!integrated_frame(&f, 999));
        assert!(!integrated_frame(&f, 1250));
        f.rgb.pop();
        assert!(!integrated_frame(&f, 1005));
    }
    #[test]
    fn diagnostic_includes_every_person_even_when_stale() {
        let mut f = frame(0);
        f.detections.objects = vec![object(0.), object(80.)];
        f.detections.objects[1].distance_mm = None;
        let msg = describe(&f, 1500, false);
        for expected in [
            "stale frame age=500 ms",
            "person in view",
            "left, 1.4 m",
            "right, distance unknown",
            "box=(80,3)-(90,80)",
            "confidence=0.910",
        ] {
            assert!(msg.contains(expected), "{msg}");
        }
        assert!(!clear(&f, 1001));
        assert!(!describe(&f, 1001, false).contains("stale"));
        f.detections.objects.clear();
        assert!(clear(&f, 1499));
        assert!(!clear(&f, 1500));
        assert!(!clear(&f, 999));
        assert!(!describe(&f, 1500, false).contains("person in view"));
    }
    #[test]
    fn animals_and_invalid_boxes_at_the_edge_block_calibration() {
        for label in [
            "bird", "cat", "dog", "horse", "sheep", "cow", "elephant", "bear", "zebra", "giraffe",
            "unknown", "",
        ] {
            let mut f = frame(0);
            let mut d = object(0.);
            d.label = label.into();
            f.detections.objects.push(d);
            assert!(!clear(&f, 1000));
            assert!(describe(&f, 1000, false).contains("blocked"));
        }
        let mut f = frame(0);
        let mut d = object(f32::NAN);
        d.label = "book".into();
        f.detections.objects.push(d);
        assert!(!clear(&f, 1000));
    }
}
