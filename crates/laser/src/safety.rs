//! Vetoes only. Passing these image checks cannot establish beam containment.
use kepler_core::{Calibration, Detection, Frame, Landmarks};

pub fn exclusion(d: &Detection, w: u32, h: u32) -> bool {
    let b = d.bbox;
    // All person and animal classes in the deployed COCO detector. Reject
    // them anywhere.
    matches!(
        d.label.trim().to_ascii_lowercase().as_str(),
        "" | "unknown"
            | "person"
            | "animal"
            | "bird"
            | "cat"
            | "dog"
            | "horse"
            | "sheep"
            | "cow"
            | "elephant"
            | "bear"
            | "zebra"
            | "giraffe"
    ) || !(b.x0 >= 0.
        && b.y0 >= 0.
        && b.x1 <= w as f32
        && b.y1 <= h as f32
        && b.x0 < b.x1
        && b.y0 < b.y1
        && (0.0..=1.0).contains(&d.confidence))
}

fn usable(frame: &Frame, now: u64) -> bool {
    (32..=8192).contains(&frame.width)
        && (32..=8192).contains(&frame.height)
        && matches!(
            now.checked_sub(frame.detections.captured_at_ms),
            Some(0..=499)
        )
}

/// Pixels of the beam line at these inverse distances in 1/m.
fn beam(cal: Calibration, w: f32, h: f32, inverse: f32) -> [f32; 2] {
    [
        (0.5 + cal.x[0] + cal.x[1] * inverse) * w,
        (0.5 + cal.y[0] + cal.y[1] * inverse) * h,
    ]
}

/// Space kept around the eyes.
const EYES_MM: f32 = 120.;
/// The same when the last pose is older than 0.3 s, up to one second.
const OLD_EYES_MM: f32 = 200.;

/// The person whose box contains this pixel, the nearest one first.
pub fn person_at(frame: &Frame, [x, y]: [f32; 2]) -> Option<&Detection> {
    frame
        .detections
        .objects
        .iter()
        .filter(|o| o.label.trim().eq_ignore_ascii_case("person"))
        .filter(|o| {
            let b = o.bbox;
            (b.x0..=b.x1).contains(&x) && (b.y0..=b.y1).contains(&y)
        })
        .min_by_key(|o| o.distance_mm.filter(|mm| *mm > 0).unwrap_or(u16::MAX))
}

/// The one rule for people: the light never goes to the eyes. Eyes come from a
/// fresh body pose. Without one they are assumed in the upper middle of the
/// person's box, which can be wrong with a raised arm. `at` is the dot and `mm` its distance. With `cal` the beam is
/// also checked where it passes each person.
pub fn eyes_clear(
    frame: &Frame,
    pose: Option<&Landmarks>,
    cal: Option<Calibration>,
    at: [f32; 2],
    mm: u16,
) -> bool {
    let (w, h) = (frame.width as f32, frame.height as f32);
    let Some(fx) = frame.intrinsics.map(|k| k.fx).filter(|f| *f > 0.) else {
        return false;
    };
    if !at.iter().all(|v| v.is_finite()) {
        return false;
    }
    let pose = pose.filter(|p| frame.detections.captured_at_ms.abs_diff(p.at) <= 1000);
    let space = match pose {
        Some(p) if frame.detections.captured_at_ms.abs_diff(p.at) > 300 => OLD_EYES_MM,
        _ => EYES_MM,
    };
    frame.detections.objects.iter().all(|o| {
        if !o.label.trim().eq_ignore_ascii_case("person") {
            return true;
        }
        let b = o.bbox;
        let far = f32::from(o.distance_mm.filter(|d| *d >= 200).unwrap_or(mm.max(200)));
        let px = fx / far;
        let mut dots = vec![at];
        dots.extend(cal.map(|cal| beam(cal, w, h, 1000. / far)));
        // The pose is known for one person only.
        let points = |ids: &[usize]| {
            pose.filter(|p| {
                let c = p.bounds;
                (b.x0..=b.x1).contains(&((c.x0 + c.x1) / 2.))
                    && (b.y0..=b.y1).contains(&((c.y0 + c.y1) / 2.))
            })
            .map(|p| {
                ids.iter()
                    .filter_map(|i| p.points[*i].map(|[x, y]| [x * w, y * h]))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
        };
        let mut eyes = points(&[1, 2, 3, 4, 5, 6]);
        if eyes.is_empty() {
            eyes = points(&[0, 7, 8]);
        }
        dots.iter().all(|d| {
            if eyes.is_empty() {
                let middle = (b.x0 + b.x1) / 2.;
                let half = (b.x1 - b.x0) * 0.3;
                return (d[0] - middle).abs() > half || d[1] < b.y0 || d[1] > b.y0 + 300. * px;
            }
            eyes.iter()
                .all(|e| (e[0] - d[0]).hypot(e[1] - d[1]) >= space * px)
        })
    })
}

/// The beam seen by the camera runs from near the emitter to the target and,
/// if it misses, on to whatever is behind. Every point of that line must stay
/// away from cats and dogs by 10% of the picture. Other animals and invalid
/// detections block the light wherever they are.
pub fn animals_clear(frame: &Frame, cal: Calibration, now: u64) -> bool {
    let (w, h) = (frame.width as f32, frame.height as f32);
    // 0.25 m to infinity in equal steps of 1/distance.
    let path: [[f32; 2]; 25] = std::array::from_fn(|i| beam(cal, w, h, 4. * i as f32 / 24.));
    usable(frame, now)
        && path.iter().flatten().all(|v| v.is_finite())
        && frame.detections.objects.iter().all(|o| {
            let b = o.bbox;
            let valid = b.x0 < b.x1 && b.y0 < b.y1;
            match o.label.trim().to_ascii_lowercase().as_str() {
                "person" => valid,
                "cat" | "dog" => {
                    valid
                        && path.iter().all(|[x, y]| {
                            *x < b.x0 - w * 0.1
                                || *x > b.x1 + w * 0.1
                                || *y < b.y0 - h * 0.1
                                || *y > b.y1 + h * 0.1
                        })
                }
                _ => !exclusion(o, frame.width, frame.height),
            }
        })
}

/// For calibration: nobody and no animal anywhere in the picture.
pub fn clear(frame: &Frame, now: u64) -> bool {
    usable(frame, now)
        && !frame
            .detections
            .objects
            .iter()
            .any(|o| exclusion(o, frame.width, frame.height))
}

/// Typical distance around a pixel. Dark, shiny and thin things leave holes
/// in the depth picture, so the window grows until enough readings exist.
pub fn depth_near(f: &Frame, x: f32, y: f32) -> Option<u16> {
    let grid = f.calibration_depth.as_ref()?;
    let (w, h) = (f.width.div_ceil(4) as usize, f.height.div_ceil(4) as usize);
    if grid.len() != w * h
        || !(0.0..f.width as f32).contains(&x)
        || !(0.0..f.height as f32).contains(&y)
    {
        return None;
    }
    let (cx, cy) = ((x / 4.) as usize, (y / 4.) as usize);
    for r in [1usize, 2, 4, 8] {
        let mut seen = Vec::new();
        let mut total = 0;
        for row in cy.saturating_sub(r)..=(cy + r).min(h - 1) {
            for col in cx.saturating_sub(r)..=(cx + r).min(w - 1) {
                total += 1;
                let mm = grid[row * w + col];
                if (200..u16::MAX).contains(&mm) {
                    seen.push(mm);
                }
            }
        }
        if seen.len() * 2 >= total {
            seen.sort_unstable();
            return Some(seen[seen.len() / 2]);
        }
    }
    None
}

#[cfg(test)]
mod body_tests {
    use super::*;
    use kepler_core::{BoundingBox, Detections, Intrinsics};
    const CAL: Calibration = Calibration {
        width: 1280,
        height: 720,
        near_mm: 700,
        far_mm: 3000,
        x: [0.01, 0.02],
        y: [-0.01, 0.04],
    };
    /// Someone at 1.5 m: nose at y 150, shoulders at 250.
    fn scene() -> (Frame, Landmarks) {
        let bounds = BoundingBox {
            x0: 500.,
            y0: 80.,
            x1: 800.,
            y1: 720.,
        };
        let frame = Frame {
            width: 1280,
            height: 720,
            rgb: vec![],
            fps: 28.,
            processed_at_ms: 1000,
            calibration_depth: None,
            centre_mm: None,
            intrinsics: Some(Intrinsics {
                fx: 690.,
                fy: 690.,
                cx: 640.,
                cy: 360.,
            }),
            detections: Detections {
                frame: 1,
                captured_at_ms: 1000,
                objects: vec![Detection {
                    label: "person".into(),
                    confidence: 0.9,
                    distance_mm: Some(1500),
                    bbox: bounds,
                }],
            },
        };
        let mut points = [None; 33];
        for (i, x, y) in [
            (0, 650., 150.),
            (7, 680., 140.),
            (11, 740., 250.),
            (12, 560., 250.),
        ] {
            points[i] = Some([x / 1280., y / 720.]);
        }
        (
            frame,
            Landmarks {
                at: 1000,
                bounds,
                points,
            },
        )
    }
    fn check(f: &Frame, l: Option<&Landmarks>, at: [f32; 2]) -> bool {
        eyes_clear(f, l, Some(CAL), at, 1500)
    }

    #[test]
    fn everything_on_a_person_is_allowed_except_the_eyes() {
        let (mut f, l) = scene();
        // Chest, shoulder, a hand beside the head, legs, and beside them.
        for at in [
            [650., 400.],
            [740., 250.],
            [520., 130.],
            [650., 700.],
            [450., 150.],
        ] {
            assert!(check(&f, Some(&l), at), "{at:?}");
        }
        for at in [[650., 150.], [660., 120.], [630., 180.], [f32::NAN, 400.]] {
            assert!(!check(&f, Some(&l), at), "{at:?}");
        }
        // No pose, an old one, or no shoulders: the box is enough.
        let mut old = l;
        old.at = 650;
        // 150 mm away: enough for a fresh pose, not for an older one.
        assert!(check(&f, Some(&l), [650., 220.]) && !check(&f, Some(&old), [650., 220.]));
        // Above the head, for example in a raised hand beside the box.
        assert!(check(&f, None, [650., 70.]));
        for pose in [None, Some(&old)] {
            assert!(check(&f, pose, [650., 400.]));
            assert!(!check(&f, pose, [650., 150.]));
        }
        let mut bare = l;
        bare.points = [None; 33];
        assert!(check(&f, Some(&bare), [650., 400.]));
        assert!(!check(&f, Some(&bare), [650., 150.]));
        // Bending down brings the eyes to the dot.
        let mut low = l;
        low.points[0] = Some([650. / 1280., 380. / 720.]);
        low.points[7] = None;
        assert!(!check(&f, Some(&low), [650., 400.]));
        // Somebody else beside them counts as well.
        let mut other = f.detections.objects[0].clone();
        other.bbox.x0 = 100.;
        other.bbox.x1 = 400.;
        f.detections.objects.push(other);
        assert!(!check(&f, Some(&l), [250., 150.]));
        assert!(check(&f, Some(&l), [250., 500.]));
        assert!(animals_clear(&f, CAL, 1050));
    }
}
