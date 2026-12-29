//! OpenCV Zoo MediaPipe Pose. RGB NHWC in, 39 rows of x,y,z and two logits out.
use anyhow::{Result, ensure};
use kepler_core::{BoundingBox, Frame, Landmarks as Estimate, unix_ms};
use ort::{session::Session, value::TensorRef};
use std::sync::{
    Arc, Mutex,
    mpsc::{SyncSender, sync_channel},
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Joint {
    Face,
    Left,
    Right,
}
impl Joint {
    pub fn label(self) -> &'static str {
        match self {
            Self::Face => "face",
            Self::Left => "left_hand",
            Self::Right => "right_hand",
        }
    }
}

#[derive(Clone)]
pub struct Worker {
    failed: Arc<std::sync::atomic::AtomicBool>,
    send: SyncSender<(Arc<Frame>, BoundingBox)>,
    latest: Arc<Mutex<Option<Estimate>>>,
}

pub const MODEL_PATH: &str = "models/pose/pose_estimation_mediapipe_2023mar.onnx";

fn model(runtime: &str) -> Result<Session> {
    if !runtime.is_empty() {
        ort::init_from(runtime)?.commit();
    }
    let path = MODEL_PATH;
    #[cfg(test)]
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(path);
    Ok(Session::builder()?
        .with_intra_threads(1)?
        .with_memory_pattern(false)?
        .commit_from_file(path)?)
}
fn infer(net: &mut Session, f: &Frame, b: BoundingBox) -> Result<Estimate> {
    let (w, h) = (f.width as f32, f.height as f32);
    ensure!(
        f.rgb.len() == f.width as usize * f.height as usize * 3 && w > 0. && h > 0.,
        "invalid frame"
    );
    let side = ((b.x1 - b.x0) * w).max((b.y1 - b.y0) * h) * 1.25;
    let x0 = ((b.x0 + b.x1) * w - side) / 2.;
    let y0 = ((b.y0 + b.y1) * h - side) / 2.;
    let mut data = vec![0f32; 256 * 256 * 3];
    for (i, p) in data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        let x = x0 + (i % 256) as f32 * side / 256.;
        let y = y0 + (i / 256) as f32 * side / 256.;
        if x >= 0. && y >= 0. && x < w && y < h {
            let j = 3 * (y as usize * f.width as usize + x as usize);
            for c in 0..3 {
                p[c] = f.rgb[j + c] as f32 / 255.;
            }
        }
    }
    let input = TensorRef::from_array_view(([1, 256, 256, 3], data.as_slice()))?;
    let out = net.run(ort::inputs![input])?;
    let coords = out[0].try_extract_tensor::<f32>()?.1;
    let confidence = out[1].try_extract_tensor::<f32>()?.1;
    ensure!(
        coords.len() == 195 && confidence.len() == 1,
        "unexpected pose model"
    );
    let points = std::array::from_fn(|i| {
        let p = &coords[5 * i..5 * i + 5];
        let x = (x0 + p[0] * side / 256.) / w;
        let y = (y0 + p[1] * side / 256.) / h;
        (confidence[0] >= 0.65
            && p[3] >= 0.6
            && p[4] >= 0.6
            && (0.0..=1.).contains(&x)
            && (0.0..=1.).contains(&y))
        .then_some([x, y])
    });
    Ok(Estimate {
        at: f.detections.captured_at_ms,
        bounds: b,
        points,
    })
}
impl Worker {
    pub fn healthy(&self) -> bool {
        !self.failed.load(std::sync::atomic::Ordering::Acquire)
    }
    pub fn start(runtime: &str) -> Result<Self> {
        let mut net = model(runtime)?;
        let (send, recv) = sync_channel::<(Arc<Frame>, BoundingBox)>(0);
        let latest = Arc::new(Mutex::new(None));
        let output = latest.clone();
        let failed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let fault = failed.clone();
        std::thread::Builder::new()
            .name("pose".into())
            .spawn(move || {
                let mut seen = false;
                let mut last = None;
                while let Ok((f, b)) = recv.recv() {
                    if last == Some(f.detections.frame) {
                        continue;
                    }
                    last = Some(f.detections.frame);
                    let result = infer(&mut net, &f, b);
                    kepler_core::rates::pose();
                    if !seen
                        && result
                            .as_ref()
                            .is_ok_and(|e| e.points.iter().flatten().count() >= 3)
                    {
                        seen = true;
                        println!("FEATURE pose ok 0 landmarks-seen");
                    }
                    if result.is_err() {
                        fault.store(true, std::sync::atomic::Ordering::Release);
                        eprintln!("FEATURE pose failed 0 inference");
                    }
                    *output.lock().unwrap() = result.ok();
                    std::thread::sleep(std::time::Duration::from_millis(45));
                }
            })?;
        Ok(Self {
            send,
            latest,
            failed,
        })
    }
    pub fn target(&self, f: &Arc<Frame>, b: BoundingBox, joint: Joint) -> Option<([f32; 2], u64)> {
        let e = self.sample(f, b)?;
        Some((e.points[[0, 15, 16][joint as usize]]?, e.at))
    }
    pub fn sample(&self, f: &Arc<Frame>, b: BoundingBox) -> Option<Estimate> {
        if let Err(std::sync::mpsc::TrySendError::Disconnected(_)) =
            self.send.try_send((f.clone(), b))
        {
            if !self.failed.swap(true, std::sync::atomic::Ordering::AcqRel) {
                eprintln!("FEATURE pose failed 0 disconnected");
            }
            return None;
        }
        let guard = self.latest.lock().ok()?;
        let e = guard.as_ref()?;
        if unix_ms().abs_diff(e.at) >= 250
            || e.bounds.intersection(&b) < 0.6 * e.bounds.area().max(b.area())
        {
            return None;
        }
        Some(*e)
    }
}
#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "requires local pose model and runtime"]
    fn blank_pose() {
        use super::*;
        let f = Frame {
            width: 256,
            height: 256,
            rgb: vec![0; 256 * 256 * 3],
            fps: 0.,
            processed_at_ms: 0,
            calibration_depth: None,
            centre_mm: None,
            intrinsics: None,
            detections: kepler_core::Detections {
                frame: 0,
                captured_at_ms: 0,
                objects: vec![],
            },
        };
        let mut m = model(&std::env::var("ORT_DYLIB_PATH").unwrap()).unwrap();
        let mut times = vec![];
        for i in 0..41 {
            let at = std::time::Instant::now();
            let e = infer(
                &mut m,
                &f,
                BoundingBox {
                    x0: 0.,
                    y0: 0.,
                    x1: 1.,
                    y1: 1.,
                },
            )
            .unwrap();
            assert_eq!(e.points, [None; 33]);
            if i > 0 {
                times.push(at.elapsed().as_micros() as u64);
            }
        }
        let (p, q) = kepler_core::rates::percentiles(&times).unwrap();
        println!("Blank pose isolated inference n=40 p50={p}us p95={q}us");
    }
}
