//! Measure where the dot appears at several distances and fit the parallax.
use anyhow::{Result, ensure};
use kepler_core::{AIM_MM, Calibration, Frame};

#[derive(Clone, Copy, Debug)]
pub struct Sample {
    pub mm: u16,
    /// Dot position relative to the picture centre, as a part of its size.
    pub offset: [f32; 2],
}

/// Largest distance between a measured dot and the fit, in pixels.
const TOLERANCE_PX: f32 = 8.;
/// Smallest spread of the measured distances, in 1/m.
const SPREAD: f32 = 0.15;

/// The red spot that is only there while the laser is on.
#[derive(Clone, Copy, Debug)]
pub struct Dot {
    pub at: [f32; 2],
    /// Mean rise in red, and the best rise anywhere else in the region.
    pub peak: f32,
    pub other: f32,
}

/// Compare several dark and lit frames in the middle half of the picture.
/// Averaging makes a faint dot stand out, and the brightest reading of all
/// dark frames keeps flicker and movement from looking like one. A dot on a
/// bright surface has a white core, so green and blue count only a little.
pub fn find_dot(dark: &[&Frame], on: &[&Frame]) -> Result<Dot> {
    ensure!(
        !dark.is_empty() && !on.is_empty(),
        "no picture was taken with the light on"
    );
    let (w, h) = (on[0].width as usize, on[0].height as usize);
    ensure!(
        (32..=8192).contains(&w)
            && (32..=8192).contains(&h)
            && dark.iter().chain(on).all(
                |f| (f.width as usize, f.height as usize) == (w, h) && f.rgb.len() == w * h * 3
            ),
        "pictures of different sizes"
    );
    let (x0, y0, rw, rh) = (w / 4, h / 4, w / 2, h / 2);
    let mean = |frames: &[&Frame], i: usize| {
        frames.iter().map(|f| f32::from(f.rgb[i])).sum::<f32>() / frames.len() as f32
    };
    let mut rise = vec![0f32; rw * rh];
    for y in 0..rh {
        for x in 0..rw {
            let i = ((y + y0) * w + x + x0) * 3;
            let brightest = dark.iter().map(|f| f.rgb[i]).max().unwrap_or(0);
            let red = mean(on, i) - f32::from(brightest);
            let rest =
                (mean(on, i + 1) - mean(dark, i + 1) + mean(on, i + 2) - mean(dark, i + 2)) * 0.5;
            rise[y * rw + x] = red - 0.3 * rest.max(0.);
        }
    }
    // A change of the exposure shifts the whole picture.
    let shift = (rise.iter().sum::<f32>() / rise.len() as f32).max(0.);
    let mut smooth = vec![0f32; rw * rh];
    for y in 1..rh - 1 {
        for x in 1..rw - 1 {
            let mut sum = 0.;
            for j in y - 1..=y + 1 {
                sum += rise[j * rw + x - 1..=j * rw + x + 1].iter().sum::<f32>();
            }
            smooth[y * rw + x] = sum / 9. - shift;
        }
    }
    let (top, peak) = smooth
        .iter()
        .copied()
        .enumerate()
        .fold((0, 0f32), |a, b| if b.1 > a.1 { b } else { a });
    let (px, py) = ((top % rw) as f32, (top / rw) as f32);
    let radius = (w as f32 / 90.).max(4.);
    let far = |i: usize| ((i % rw) as f32 - px).hypot((i / rw) as f32 - py) > radius;
    let other = smooth
        .iter()
        .enumerate()
        .filter(|(i, _)| far(*i))
        .fold(0f32, |a, (_, v)| a.max(*v));
    ensure!(
        peak >= 8.,
        "no red dot found, the strongest change was {peak:.1} at {:.0},{:.0}",
        px + x0 as f32,
        py + y0 as f32
    );
    ensure!(
        peak >= 1.5 * other,
        "no single dot, changes of {peak:.1} and {other:.1}"
    );
    let (mut sum, mut x, mut y) = (0., 0., 0.);
    for (i, v) in smooth.iter().enumerate() {
        if !far(i) && *v >= peak * 0.4 {
            sum += v;
            x += v * (i % rw) as f32;
            y += v * (i / rw) as f32;
        }
    }
    Ok(Dot {
        at: [x / sum + x0 as f32 + 0.5, y / sum + y0 as f32 + 0.5],
        peak,
        other,
    })
}

pub fn sample(dark: &[&Frame], on: &[&Frame]) -> Result<(Sample, Dot)> {
    let dot = find_dot(dark, on)?;
    let f = on[0];
    let mm = crate::safety::depth_near(f, dot.at[0], dot.at[1])
        .ok_or_else(|| anyhow::anyhow!("no distance reading at the dot"))?;
    ensure!(AIM_MM.contains(&mm), "the dot is at {mm} mm, out of range");
    let offset = [
        dot.at[0] / f.width as f32 - 0.5,
        dot.at[1] / f.height as f32 - 0.5,
    ];
    Ok((Sample { mm, offset }, dot))
}

/// The calibration and its largest prediction error in pixels.
pub type Fit = (Calibration, f32);

pub fn spread(points: &[Sample]) -> f32 {
    let inverse = points.iter().map(|s| 1000. / f32::from(s.mm));
    let (lo, hi) = inverse.fold((f32::MAX, 0f32), |(a, b), v| (a.min(v), b.max(v)));
    (hi - lo).max(0.)
}

fn line(width: u32, height: u32, points: &[Sample]) -> Calibration {
    let n = points.len() as f32;
    let mean = points.iter().map(|s| 1000. / f32::from(s.mm)).sum::<f32>() / n;
    let dx = |s: &Sample| 1000. / f32::from(s.mm) - mean;
    let denom = points.iter().map(|s| dx(s).powi(2)).sum::<f32>().max(1e-9);
    let axis = |axis: usize| {
        let slope = points.iter().map(|s| dx(s) * s.offset[axis]).sum::<f32>() / denom;
        let intercept = points.iter().map(|s| s.offset[axis]).sum::<f32>() / n - slope * mean;
        [intercept, slope]
    };
    Calibration {
        width,
        height,
        near_mm: points.iter().map(|s| s.mm).min().unwrap_or(0),
        far_mm: points.iter().map(|s| s.mm).max().unwrap_or(0),
        x: axis(0),
        y: axis(1),
    }
}

fn error_px(cal: Calibration, s: &Sample) -> f32 {
    cal.aim(s.mm).map_or(f32::MAX, |[x, y]| {
        ((x - 0.5 - s.offset[0]) * cal.width as f32)
            .hypot((y - 0.5 - s.offset[1]) * cal.height as f32)
    })
}

/// Fit all measurements. Each one is also predicted from the others, so a
/// wrong dot cannot confirm itself. Up to a quarter of them may be dropped.
/// Returns the calibration and the largest prediction error in pixels.
pub fn fit(width: u32, height: u32, points: &[Sample]) -> Result<Fit> {
    ensure!(
        points.len() >= 4,
        "only {} usable dots, 4 needed",
        points.len()
    );
    let mut kept = points.to_vec();
    loop {
        ensure!(
            spread(&kept) >= SPREAD,
            "all surfaces are about equally far away (spread {:.2}, {SPREAD} needed)",
            spread(&kept)
        );
        let (worst, error) = (0..kept.len())
            .map(|i| {
                let mut rest = kept.clone();
                let one = rest.remove(i);
                (i, error_px(line(width, height, &rest), &one))
            })
            .fold((0, 0f32), |a, b| if b.1 > a.1 { b } else { a });
        let cal = line(width, height, &kept);
        if error < TOLERANCE_PX && kept.iter().all(|s| error_px(cal, s) < TOLERANCE_PX) {
            return Ok((cal, error));
        }
        ensure!(
            kept.len() > 4 && (points.len() - kept.len() + 1) * 4 <= points.len(),
            "the dots do not agree, largest error {error:.0} px"
        );
        kept.remove(worst);
    }
}

/// Replace just the calibration key, backing up the exact old file first.
pub fn save(path: &std::path::Path, c: Calibration, expected: &kepler_core::Config) -> Result<()> {
    use kepler_core::Config;
    use std::{fs, io::Write, os::unix::fs::OpenOptionsExt};
    use toml_edit::{DocumentMut, InlineTable, Value, value};
    let original = fs::read_to_string(path)?;
    let mut doc = original
        .parse::<DocumentMut>()
        .map_err(|_| anyhow::anyhow!("invalid config"))?;
    let old = doc["laser"].get("calibration").map(ToString::to_string);
    let mut table = InlineTable::new();
    for (name, num) in [
        ("width", c.width),
        ("height", c.height),
        ("near_mm", c.near_mm.into()),
        ("far_mm", c.far_mm.into()),
    ] {
        table.insert(name, Value::from(i64::from(num)));
    }
    for (name, coef) in [("x", c.x), ("y", c.y)] {
        let mut a = toml_edit::Array::new();
        for f in coef {
            a.push(f64::from(f));
        }
        table.insert(name, Value::Array(a));
    }
    table.fmt();
    let line = format!("calibration = {table}");
    doc["laser"]["calibration"] = value(table);
    let nonce = kepler_core::unix_ms();
    let backup = path.with_extension(format!("toml.before-calibration-{nonce}"));
    let tmp = path.with_extension(format!("toml.new-{nonce}"));
    let write = |p: &std::path::Path, s: &str| -> Result<()> {
        let mut file = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(p)?;
        file.write_all(s.as_bytes())?;
        file.sync_all()?;
        Ok(())
    };
    write(&backup, &original)?;
    println!("Config backup {}", backup.display());
    write(&tmp, &doc.to_string())?;
    let mut new = expected.clone();
    new.laser.calibration = Some(c);
    ensure!(
        Config::load(&tmp).is_ok_and(|cfg| cfg == new) && fs::read_to_string(path)? == original,
        "config changed, leaving it untouched"
    );
    fs::rename(&tmp, path)?;
    if let Some(old) = old {
        println!("-calibration = {}", old.trim())
    }
    println!("+{line}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kepler_core::Detections;

    fn picture(seed: u32, base: [u8; 3]) -> Frame {
        let mut state = seed;
        let mut rgb = Vec::new();
        for i in 0..320 * 180 * 3 {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
            rgb.push(base[i % 3].saturating_add((state >> 16) as u8 % 7));
        }
        Frame {
            width: 320,
            height: 180,
            rgb,
            detections: Detections {
                frame: seed.into(),
                captured_at_ms: seed.into(),
                objects: vec![],
            },
            calibration_depth: Some(vec![1500; 80 * 45]),
            centre_mm: Some(1500),
            processed_at_ms: 0,
            fps: 28.,
            intrinsics: None,
        }
    }
    fn light(f: &mut Frame, x: usize, y: usize, strength: f32) {
        for j in y - 4..=y + 4 {
            for i in x - 4..=x + 4 {
                let d = (i as f32 - x as f32).hypot(j as f32 - y as f32);
                let v = strength * (-d * d / 4.).exp();
                let p = &mut f.rgb[(j * 320 + i) * 3..][..3];
                p[0] = p[0].saturating_add(v as u8);
                // A strong dot saturates the sensor and turns white inside.
                let white = (v - 120.).max(0.) as u8;
                p[1] = p[1].saturating_add(white);
                p[2] = p[2].saturating_add(white);
            }
        }
    }

    #[test]
    fn finds_faint_and_saturated_dots_on_dark_and_bright_surfaces() {
        for (base, strength) in [
            ([40, 40, 40], 60.),
            ([40, 40, 40], 250.),
            ([200, 195, 190], 250.),
            ([120, 60, 50], 90.),
        ] {
            let dark = [1, 2, 3, 4].map(|s| picture(s, base));
            let mut on = [5, 6, 7].map(|s| picture(s, base));
            assert!(
                find_dot(&dark.each_ref(), &on.each_ref()).is_err(),
                "noise is not a dot"
            );
            for f in &mut on {
                light(f, 171, 83, strength);
            }
            let (s, dot) = sample(&dark.each_ref(), &on.each_ref()).unwrap();
            assert!((dot.at[0] - 171.5).abs() < 1. && (dot.at[1] - 83.5).abs() < 1.);
            assert_eq!(s.mm, 1500);
        }
    }

    #[test]
    fn flicker_movement_and_twins_are_not_a_dot() {
        let mut dark = [1, 2].map(|s| picture(s, [60; 3]));
        let mut on = [picture(3, [75; 3])];
        assert!(find_dot(&dark.each_ref(), &on.each_ref()).is_err());
        light(&mut on[0], 150, 90, 200.);
        assert!(find_dot(&dark.each_ref(), &on.each_ref()).is_ok());
        light(&mut dark[1], 150, 90, 230.);
        assert!(find_dot(&dark.each_ref(), &on.each_ref()).is_err());
        let dark = [picture(1, [60; 3])];
        light(&mut on[0], 200, 60, 200.);
        assert!(find_dot(&dark.each_ref(), &on.each_ref()).is_err());
        assert!(find_dot(&dark.each_ref(), &[]).is_err());
    }

    #[test]
    fn fit_predicts_every_dot_and_drops_one_outlier() {
        let mut points = [600, 900, 1400, 2200, 3000].map(|mm| Sample {
            mm,
            offset: [0.02 + 0.03 * 1000. / f32::from(mm), -0.01],
        });
        let (cal, error) = fit(1280, 720, &points).unwrap();
        assert!(error < 0.1);
        assert!((cal.aim(5000).unwrap()[0] - 0.526).abs() < 1e-3);
        assert!(cal.aim(200).is_none());
        points[2].offset[0] += 0.05;
        let (cal, _) = fit(1280, 720, &points).unwrap();
        assert!((cal.aim(1000).unwrap()[0] - 0.55).abs() < 1e-3);
        points[3].offset[1] += 0.05;
        assert!(fit(1280, 720, &points).is_err());
        assert!(fit(1280, 720, &points[..3]).is_err());
        assert!(fit(1280, 720, &[points[0]; 5]).is_err());
    }
    #[test]
    fn backup_then_update_only_laser_calibration() {
        use kepler_core::Config;
        use std::fs;
        let dir = std::env::temp_dir().join(format!(
            "kepler-cal-{}-{}",
            std::process::id(),
            kepler_core::unix_ms()
        ));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("kepler.toml");
        let text = "name = 'Kepler'\n# retain me\n[devices]\nlaser_serial = 'TEST123'\n[laser]\nenabled = false\ndevice = '/dev/serial/by-id/usb-1a86_USB_Single_Serial_TEST123-if00'\n";
        fs::write(&path, text).unwrap();
        let cfg = Config::load(&path).unwrap();
        let cal = Calibration {
            width: 100,
            height: 100,
            near_mm: 500,
            far_mm: 2000,
            x: [0., 0.01],
            y: [0., -0.01],
        };
        save(&path, cal, &cfg).unwrap();
        let current = Config::load(&path).unwrap();
        assert_eq!(current.laser.calibration, Some(cal));
        assert!(!current.laser.enabled);
        assert!(fs::read_to_string(&path).unwrap().contains("# retain me"));
        let backup = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| p != &path)
            .unwrap();
        assert_eq!(fs::read_to_string(&backup).unwrap(), text);
        fs::remove_file(backup).unwrap();
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
