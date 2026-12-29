//! Optional local owner matching. This is a conversational cue only.
//! A photo can fool it. Never authorize hardware or private data with it.
use anyhow::{Context, Result, ensure};
use ort::{session::Session, value::TensorRef};

const SIDE: usize = 640;
const FACE: usize = 112;
const MATCH: f32 = 0.50;
const DETECTOR: &str = "models/owner/face_detection_yunet_2023mar.onnx";
const ENCODER: &str = "models/owner/face_recognition_sface_2021dec.onnx";

/// Check metadata only. Never decode a reference or print its name.
pub fn assets_present() -> bool {
    [DETECTOR, ENCODER]
        .iter()
        .all(|p| std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() > 0))
        && references()
            .and_then(|dir| reference_paths(&dir))
            .is_ok_and(|paths| {
                paths
                    .iter()
                    .all(|p| p.metadata().is_ok_and(|m| m.len() > 0))
            })
}
fn references() -> Result<std::path::PathBuf> {
    Ok(std::path::Path::new("private").join(kepler_core::faces::Owner::load()?.first()))
}

fn reference_paths(dir: &std::path::Path) -> Result<Vec<std::path::PathBuf>> {
    let mut selected = Vec::new();
    for entry in std::fs::read_dir(dir).context("open the private owner directory")? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_file()
            && let Some(ext) = path.extension().and_then(|s| s.to_str())
            && matches!(ext.to_ascii_lowercase().as_str(), "jpg" | "jpeg" | "png")
        {
            ensure!(
                selected.len() < 5,
                "keep at most five owner photos in the private owner directory"
            );
            selected.push(path);
        }
    }
    ensure!(
        !selected.is_empty(),
        "add JPG or PNG photos of the owner alone in the private owner directory"
    );
    selected.sort();
    Ok(selected)
}
type Points = [[f32; 2]; 5];

pub struct Matcher {
    detector: Session,
    encoder: Session,
    input: Vec<f32>,
    references: Vec<Vec<f32>>,
}

impl Matcher {
    pub fn load(runtime: &str) -> Result<Self> {
        if !runtime.is_empty() {
            ort::init_from(runtime)?.commit();
        }
        // The full CPU rewrites and the reused allocation plan fail now and
        // then on the Jetson: SFace in BatchNormalization, YuNet in FusedConv.
        let load = |file: &str| {
            Session::builder()?
                .with_intra_threads(1)?
                .with_optimization_level(ort::session::builder::GraphOptimizationLevel::Level1)?
                .with_memory_pattern(false)?
                .commit_from_file(file)
        };
        Ok(Self {
            detector: load(DETECTOR)?,
            encoder: load(ENCODER)?,
            input: vec![0.; 3 * SIDE * SIDE],
            references: Vec::new(),
        })
    }

    pub fn enroll(&mut self) -> Result<usize> {
        self.references.clear();
        let paths = reference_paths(&references()?)?;
        let mut refs = Vec::new();
        for (i, path) in paths.iter().enumerate() {
            refs.push(
                self.reference(path)
                    .with_context(|| format!("reference photo {}", i + 1))?,
            );
        }
        // Each owner-supplied pose is a separate trusted reference.
        // Extreme profiles need not resemble the frontal embedding.
        self.references = refs;
        Ok(self.references.len())
    }

    fn photo(path: &std::path::Path) -> Result<image::RgbImage> {
        let mut reader = image::ImageReader::open(path)?.with_guessed_format()?;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(16384);
        limits.max_image_height = Some(16384);
        reader.limits(limits);
        use image::ImageDecoder;
        let mut decoder = reader.into_decoder()?;
        let orientation = decoder.orientation()?;
        let mut image = image::DynamicImage::from_decoder(decoder)?;
        image.apply_orientation(orientation);
        Ok(image.into_rgb8())
    }

    fn reference(&mut self, path: &std::path::Path) -> Result<Vec<f32>> {
        let photo = Self::photo(path)?;
        let (w, h) = photo.dimensions();
        let faces = self.detect(&photo, w as usize, h as usize)?;
        ensure!(
            faces.len() == 1,
            "use a clear, upright photo of the owner alone"
        );
        self.encode(&photo, w as usize, h as usize, faces[0])
    }

    /// Local smoke test for sensitivity to camera resolution. This uses
    /// the enrollment images and cannot establish real-world accuracy.
    pub fn check_resized(&mut self) -> Result<usize> {
        let mut hits = 0;
        for path in reference_paths(&references()?)? {
            let frame = Self::photo(&path)?;
            let resized = image::imageops::resize(
                &frame,
                frame.width() * 3 / 4,
                frame.height() * 3 / 4,
                image::imageops::FilterType::Triangle,
            );
            hits += usize::from(self.matches(
                &resized,
                resized.width() as usize,
                resized.height() as usize,
            )?);
        }
        Ok(hits)
    }

    /// True only when a single face matches an enrolled view.
    pub fn matches(&mut self, rgb: &[u8], w: usize, h: usize) -> Result<bool> {
        Ok(self.locate(rgb, w, h)?.is_some())
    }

    fn locate(&mut self, rgb: &[u8], w: usize, h: usize) -> Result<Option<[f32; 2]>> {
        ensure!(!self.references.is_empty(), "missing enrollment");
        let faces = self.detect(rgb, w, h)?;
        if faces.len() > 4 {
            return Ok(None);
        }
        let mut matched = None;
        for face in faces {
            let v = self.encode(rgb, w, h, face)?;
            if self.references.iter().any(|r| cosine(r, &v) >= MATCH) {
                if matched.is_some() {
                    return Ok(None);
                }
                matched = Some([face[2][0] / w as f32, face[2][1] / h as f32]);
            }
        }
        Ok(matched)
    }

    // YuNet expects BGR planes, 0..255. Pad on the bottom and right.
    fn detect(&mut self, rgb: &[u8], w: usize, h: usize) -> Result<Vec<Points>> {
        ensure!(
            w > 0 && h > 0 && w <= 16384 && h <= 16384 && rgb.len() == w * h * 3,
            "invalid RGB frame"
        );
        let scale = w.max(h) as f32 / SIDE as f32;
        self.input.fill(0.);
        for y in 0..(h as f32 / scale).round() as usize {
            let row = ((y as f32 + 0.5) * scale) as usize;
            for x in 0..(w as f32 / scale).round() as usize {
                let col = ((x as f32 + 0.5) * scale) as usize;
                let i = (row.min(h - 1) * w + col.min(w - 1)) * 3;
                for c in 0..3 {
                    self.input[(c * SIDE + y) * SIDE + x] = rgb[i + 2 - c] as f32;
                }
            }
        }
        let tensor = TensorRef::from_array_view(([1, 3, SIDE, SIDE], self.input.as_slice()))?;
        let inference = self.detector.run(ort::inputs![tensor]);
        self.input.fill(0.);
        let out = inference?;
        let mut proposals = Vec::new();
        // Tensor layout per OpenCV FaceDetectorYN, strides 8, 16, 32.
        for stride in [8, 16, 32] {
            let cols = SIDE / stride;
            let data = |key: &str| -> Result<&[f32]> {
                Ok(out
                    .get(format!("{key}_{stride}"))
                    .context("unexpected YuNet output")?
                    .try_extract_tensor::<f32>()?
                    .1)
            };
            let (cls, obj, points) = (data("cls")?, data("obj")?, data("kps")?);
            let boxes = data("bbox")?;
            ensure!(
                cls.len() == cols * cols
                    && obj.len() == cls.len()
                    && points.len() == 10 * cls.len()
                    && boxes.len() == 4 * cls.len(),
                "unexpected YuNet shapes"
            );
            for i in 0..cls.len() {
                let score = cls[i].clamp(0., 1.) * obj[i].clamp(0., 1.);
                if !score.is_finite() || score < 0.85 * 0.85 {
                    continue;
                }
                let unit = scale * stride as f32;
                let p: Points = std::array::from_fn(|j| {
                    [
                        (points[i * 10 + 2 * j] + (i % cols) as f32) * unit,
                        (points[i * 10 + 2 * j + 1] + (i / cols) as f32) * unit,
                    ]
                });
                if p.iter()
                    .all(|[x, y]| (0.0..w as f32).contains(x) && (0.0..h as f32).contains(y))
                    && eye_distance(&p) >= 16.
                {
                    let b = &boxes[4 * i..][..4];
                    let cx = (b[0] + (i % cols) as f32) * unit;
                    let cy = (b[1] + (i / cols) as f32) * unit;
                    let dx = b[2].exp() * unit / 2.;
                    let dy = b[3].exp() * unit / 2.;
                    let bbox = kepler_core::BoundingBox {
                        x0: cx - dx,
                        y0: cy - dy,
                        x1: cx + dx,
                        y1: cy + dy,
                    };
                    if bbox.area().is_finite() && bbox.area() > 0. {
                        proposals.push((score, bbox, p));
                    }
                }
            }
        }
        proposals.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
        let mut faces = Vec::new();
        let mut kept: Vec<kepler_core::BoundingBox> = Vec::new();
        for (_, bbox, p) in proposals {
            // Profile views have small apparent eye separation. Suppress
            // duplicates by intersection over union of the face boxes.
            if kept.iter().all(|other| {
                let intersection = bbox.intersection(other);
                intersection <= 0.3 * (bbox.area() + other.area() - intersection)
            }) {
                kept.push(bbox);
                faces.push(p);
                if faces.len() == 5 {
                    break;
                }
            }
        }
        Ok(faces)
    }

    fn encode(&mut self, rgb: &[u8], w: usize, h: usize, p: Points) -> Result<Vec<f32>> {
        let crop = aligned(rgb, w, h, p);
        let tensor = TensorRef::from_array_view(([1, 3, FACE, FACE], crop.as_slice()))?;
        let out = self.encoder.run(ort::inputs![tensor])?;
        let (_, v) = out[0].try_extract_tensor::<f32>()?;
        let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        ensure!(
            v.len() == 128 && norm.is_finite() && norm > 0.,
            "invalid SFace output"
        );
        Ok(v.iter().map(|x| x / norm).collect())
    }

    /// Exercise both models without an enrollment, photograph or camera.
    pub fn self_test(&mut self) -> Result<()> {
        let blank = vec![0; FACE * FACE * 3];
        ensure!(
            self.detect(&blank, FACE, FACE)?.is_empty(),
            "face in blank image"
        );
        self.encode(&blank, FACE, FACE, TEMPLATE)?;
        Ok(())
    }
}

fn cosine(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

fn eye_distance(p: &Points) -> f32 {
    (p[0][0] - p[1][0]).hypot(p[0][1] - p[1][1])
}

// OpenCV FaceRecognizerSF five-point alignment template in 112x112 pixels.
const TEMPLATE: Points = [
    [38.2946, 51.6963],
    [73.5318, 51.5014],
    [56.0252, 71.7366],
    [41.5493, 92.3655],
    [70.7299, 92.2041],
];

// Fit the inverse similarity transform by least squares, then bilinearly
// sample the original full-resolution RGB frame for SFace.
fn aligned(rgb: &[u8], w: usize, h: usize, p: Points) -> Vec<f32> {
    let center = |q: Points| -> [f32; 2] {
        std::array::from_fn(|i| q.iter().map(|v| v[i]).sum::<f32>() / 5.)
    };
    let [tx, ty] = center(TEMPLATE);
    let [px, py] = center(p);
    let (mut a, mut b, mut den) = (0., 0., 0.);
    for ([u, v], [x, y]) in TEMPLATE.into_iter().zip(p) {
        let (u, v, x, y) = (u - tx, v - ty, x - px, y - py);
        den += u * u + v * v;
        a += u * x + v * y;
        b += u * y - v * x;
    }
    a /= den;
    b /= den;
    let mut crop = vec![0.; 3 * FACE * FACE];
    for y in 0..FACE {
        for x in 0..FACE {
            let (u, v) = (x as f32 - tx, y as f32 - ty);
            let (sx, sy) = (px + a * u - b * v, py + b * u + a * v);
            if sx < 0. || sy < 0. || sx >= w as f32 || sy >= h as f32 {
                continue;
            }
            let (i, j) = (sx as usize, sy as usize);
            let (dx, dy) = (sx.fract(), sy.fract());
            for c in 0..3 {
                let at = |x: usize, y: usize| rgb[(y.min(h - 1) * w + x.min(w - 1)) * 3 + c] as f32;
                crop[(c * FACE + y) * FACE + x] = (1. - dy)
                    * ((1. - dx) * at(i, j) + dx * at(i + 1, j))
                    + dy * ((1. - dx) * at(i, j + 1) + dx * at(i + 1, j + 1));
            }
        }
    }
    crop
}

/// Run independently of camera capture and neck control. At most four
/// samples per second, always from the latest frame, with no image queue.
pub fn start(
    sight: kepler_core::SightReceiver,
    runtime: String,
) -> tokio::sync::watch::Receiver<kepler_core::OwnerPresence> {
    start_with(sight, runtime, Default::default())
}
pub fn start_with(
    sight: kepler_core::SightReceiver,
    runtime: String,
    faces: kepler_core::faces::Faces,
) -> tokio::sync::watch::Receiver<kepler_core::OwnerPresence> {
    use kepler_core::{OwnerPresence, Sight, unix_ms};
    use std::{thread, time::Duration};
    let (tx, rx) = tokio::sync::watch::channel(OwnerPresence::default());
    let status = tx.clone();
    let failed = tx.clone();
    let work = move |state: &mut OwnerPresence| -> Result<()> {
        let mut model = Matcher::load(&runtime)?;
        model.enroll()?;
        faces.load()?;
        tracing::info!("Owner reference loaded locally");
        state.available = true;
        println!("FEATURE matcher ok 0 loaded");
        tx.send_replace(*state);
        let mut last = None;
        while !tx.is_closed() {
            thread::sleep(Duration::from_millis(250));
            let current = sight.borrow().clone();
            let Sight::Frame(frame) = current else {
                state.observe(false, unix_ms());
                tx.send_replace(*state);
                continue;
            };
            let ms = frame.detections.captured_at_ms;
            if last == Some(ms) {
                continue;
            }
            last = Some(ms);
            let fresh = unix_ms().abs_diff(ms) < 500;
            let people = frame
                .detections
                .objects
                .iter()
                .filter(|d| d.label == "person")
                .count();
            let (w, h) = (frame.width as usize, frame.height as usize);
            let points = if fresh && people > 0 {
                model.detect(&frame.rgb, w, h)?
            } else {
                vec![]
            };
            let mut observed = vec![];
            if points.len() <= 4 {
                for &p in &points {
                    let v = model.encode(&frame.rgb, w, h, p)?;
                    let owner = model.references.iter().any(|r| cosine(r, &v) >= MATCH);
                    observed.push((v, owner));
                }
            }
            let centers = points
                .iter()
                .map(|p| [p[2][0] / w as f32, p[2][1] / h as f32])
                .collect::<Vec<_>>();
            let mut reference = None;
            let good = if let [p] = points.as_slice() {
                let crop = aligned(&frame.rgb, w, h, *p);
                let mean = crop.iter().sum::<f32>() / crop.len() as f32;
                let variance =
                    crop.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / crop.len() as f32;
                let ok = eye_distance(p) >= 18. && (32.0..225.).contains(&mean) && variance > 180.;
                if ok && faces.wants_photo() {
                    let mut rgb = Vec::with_capacity(crop.len());
                    for i in 0..FACE * FACE {
                        for channel in 0..3 {
                            rgb.push(crop[channel * FACE * FACE + i] as u8);
                        }
                    }
                    reference = Some(rgb);
                }
                ok
            } else {
                true
            };
            if !good {
                observed.clear();
            }
            let stranger = good && matches!(observed.as_slice(), [(_, false)]);
            let location = faces
                .sample(ms, people == 1, &observed, &centers, reference.as_deref())
                .map(|i| [points[i][2][0] / w as f32, points[i][2][1] / h as f32]);
            state.observe(location.is_some(), ms);
            state.location = location;
            if location.is_some() || people == 0 {
                state.other_faces = 0;
            } else if stranger {
                state.other_faces = state.other_faces.saturating_add(1);
            }
            tx.send_replace(*state);
        }
        Ok(())
    };
    if let Err(e) = thread::Builder::new().name("owner".into()).spawn(move || {
        let mut state = OwnerPresence::default();
        while !status.is_closed() {
            match work(&mut state) {
                Ok(()) => break,
                // Nobody uses the result any more.
                Err(_) if status.is_closed() => break,
                Err(e) => {
                    state.failed();
                    status.send_replace(state);
                    eprintln!("FEATURE matcher failed 0 worker");
                    tracing::warn!("Owner matching unavailable: {e:#}");
                    thread::sleep(Duration::from_secs(state.failures.min(10)));
                }
            }
        }
    }) {
        failed.send_modify(OwnerPresence::failed);
        tracing::warn!("Owner worker unavailable: {e}");
    }
    rx
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn identity_alignment_preserves_rgb_channels() {
        let mut rgb = vec![0; FACE * FACE * 3];
        let index = 60 * FACE + 50;
        rgb[3 * index..3 * index + 3].copy_from_slice(&[50, 100, 150]);
        let result = aligned(&rgb, FACE, FACE, TEMPLATE);
        for c in 0..3 {
            assert!((result[c * FACE * FACE + index] - rgb[3 * index + c] as f32).abs() < 0.01);
        }
    }
}
