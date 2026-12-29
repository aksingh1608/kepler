//! Shared input and output contracts for the two ONNX Community COCO exports.
//! The CPU comparison and the Jetson pipeline use the same transformations.
use anyhow::{Result, ensure};
use kepler_core::{BoundingBox, Detection, DetectorKind};

pub const QUERIES: usize = 300;

#[derive(Clone, Copy)]
pub struct Detector(pub DetectorKind);

impl Detector {
    pub fn side(self) -> usize {
        match self.0 {
            DetectorKind::DfineS => 640,
            DetectorKind::RfDetrSmall => 512,
        }
    }

    pub fn classes(self) -> usize {
        match self.0 {
            DetectorKind::DfineS => 80,
            DetectorKind::RfDetrSmall => 91,
        }
    }

    fn label(self, class: usize) -> Option<&'static str> {
        let index = match self.0 {
            DetectorKind::DfineS => class,
            // RF-DETR keeps the gaps in the original COCO category IDs.
            DetectorKind::RfDetrSmall => COCO_IDS.binary_search(&class).ok()?,
        };
        COCO.get(index).copied()
    }

    pub fn decode(
        self,
        logits: &[f32],
        boxes: &[f32],
        w: u32,
        h: u32,
        threshold: f32,
    ) -> Result<Vec<Detection>> {
        ensure!(
            logits.len() == QUERIES * self.classes() && boxes.len() == QUERIES * 4,
            "unexpected output sizes for {}",
            self.0.name()
        );
        ensure!(
            w > 0 && h > 0 && (0.0..=1.0).contains(&threshold),
            "invalid image size or confidence"
        );
        let (w, h) = (w as f32, h as f32);
        Ok(logits
            .chunks_exact(self.classes())
            .zip(boxes.as_chunks::<4>().0)
            .filter_map(|(scores, &[cx, cy, bw, bh])| {
                let (class, &logit) = scores
                    .iter()
                    .enumerate()
                    .max_by(|a, b| a.1.total_cmp(b.1))?;
                let label = self.label(class)?;
                if ![logit, cx, cy, bw, bh].into_iter().all(f32::is_finite) {
                    return None;
                }
                let confidence = 1.0 / (1.0 + (-logit).exp());
                if confidence <= threshold {
                    return None;
                }
                let bbox = BoundingBox {
                    x0: ((cx - bw / 2.0) * w).clamp(0.0, w - 1.0),
                    y0: ((cy - bh / 2.0) * h).clamp(0.0, h - 1.0),
                    x1: ((cx + bw / 2.0) * w).clamp(0.0, w - 1.0),
                    y1: ((cy + bh / 2.0) * h).clamp(0.0, h - 1.0),
                };
                (bbox.area() > 0.0).then(|| Detection {
                    label: label.to_owned(),
                    confidence,
                    bbox,
                    distance_mm: None,
                })
            })
            .collect())
    }

    /// Bilinear resize from packed RGB into planar RGB, scaled to [0,1].
    pub fn preprocess(self, rgb: &[u8], w: u32, h: u32, out: &mut [f32]) -> Result<()> {
        let side = self.side();
        ensure!(
            w != 0
                && h != 0
                && (w as usize)
                    .checked_mul(h as usize)
                    .and_then(|n| n.checked_mul(3))
                    == Some(rgb.len()),
            "invalid RGB frame"
        );
        ensure!(
            out.len() == 3 * side * side,
            "invalid detector input buffer"
        );
        let (w, h) = (w as usize, h as usize);
        // Source position, next position and weight for each output column/row.
        let taps = |src: usize| -> Vec<(usize, usize, f32)> {
            let scale = src as f32 / side as f32;
            (0..side)
                .map(|i| {
                    let pos = ((i as f32 + 0.5) * scale - 0.5).clamp(0.0, (src - 1) as f32);
                    let lo = pos as usize;
                    (lo, (lo + 1).min(src - 1), pos - lo as f32)
                })
                .collect()
        };
        let (xs, ys) = (taps(w), taps(h));
        let plane = side * side;
        for (oy, &(y0, y1, wy)) in ys.iter().enumerate() {
            let (row0, row1) = (
                &rgb[y0 * w * 3..(y0 + 1) * w * 3],
                &rgb[y1 * w * 3..(y1 + 1) * w * 3],
            );
            for (ox, &(x0, x1, wx)) in xs.iter().enumerate() {
                for c in 0..3 {
                    let top = lerp(row0[x0 * 3 + c], row0[x1 * 3 + c], wx);
                    let bottom = lerp(row1[x0 * 3 + c], row1[x1 * 3 + c], wx);
                    out[c * plane + oy * side + ox] = (top + (bottom - top) * wy) / 255.0;
                }
            }
        }
        Ok(())
    }
}

fn lerp(a: u8, b: u8, t: f32) -> f32 {
    let a = f32::from(a);
    a + (f32::from(b) - a) * t
}

const COCO_IDS: [usize; 80] = [
    1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 27, 28,
    31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 46, 47, 48, 49, 50, 51, 52, 53, 54, 55,
    56, 57, 58, 59, 60, 61, 62, 63, 64, 65, 67, 70, 72, 73, 74, 75, 76, 77, 78, 79, 80, 81, 82, 84,
    85, 86, 87, 88, 89, 90,
];
/// COCO class names in the model's output order.
const COCO: [&str; 80] = [
    "person",
    "bicycle",
    "car",
    "motorcycle",
    "airplane",
    "bus",
    "train",
    "truck",
    "boat",
    "traffic light",
    "fire hydrant",
    "stop sign",
    "parking meter",
    "bench",
    "bird",
    "cat",
    "dog",
    "horse",
    "sheep",
    "cow",
    "elephant",
    "bear",
    "zebra",
    "giraffe",
    "backpack",
    "umbrella",
    "handbag",
    "tie",
    "suitcase",
    "frisbee",
    "skis",
    "snowboard",
    "sports ball",
    "kite",
    "baseball bat",
    "baseball glove",
    "skateboard",
    "surfboard",
    "tennis racket",
    "bottle",
    "wine glass",
    "cup",
    "fork",
    "knife",
    "spoon",
    "bowl",
    "banana",
    "apple",
    "sandwich",
    "orange",
    "broccoli",
    "carrot",
    "hot dog",
    "pizza",
    "donut",
    "cake",
    "chair",
    "couch",
    "potted plant",
    "bed",
    "dining table",
    "toilet",
    "tv",
    "laptop",
    "mouse",
    "remote",
    "keyboard",
    "cell phone",
    "microwave",
    "oven",
    "toaster",
    "sink",
    "refrigerator",
    "book",
    "clock",
    "vase",
    "scissors",
    "teddy bear",
    "hair drier",
    "toothbrush",
];

#[cfg(any(feature = "detect", feature = "onnx-test"))]
impl Detector {
    /// TensorRT's Rust wrapper reads buffer lengths from the engine before
    /// creating a context. Specialize symbolic dimensions in a private copy.
    pub fn fixed_onnx(self, path: &std::path::Path) -> Result<Vec<u8>> {
        use anyhow::Context;
        use onnx_protobuf::{ModelProto, ValueInfoProto};
        use protobuf::Message;

        fn fix(value: &mut ValueInfoProto, dims: &[usize]) -> Result<()> {
            let ty = value.type_.as_mut().context("missing tensor type")?;
            ensure!(
                ty.has_tensor_type() && ty.tensor_type().elem_type == 1,
                "{} must be float32",
                value.name
            );
            let shape = ty
                .mut_tensor_type()
                .shape
                .as_mut()
                .context("missing tensor shape")?;
            ensure!(
                shape.dim.len() == dims.len(),
                "wrong rank for {}",
                value.name
            );
            for (dim, &size) in shape.dim.iter_mut().zip(dims) {
                ensure!(
                    !dim.has_dim_value() || dim.dim_value() == size as i64,
                    "incompatible shape for {} (expected {dims:?})",
                    value.name
                );
                dim.set_dim_value(size as i64);
            }
            Ok(())
        }
        let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        let mut model = ModelProto::parse_from_bytes(&bytes)?;
        drop(bytes);
        let graph = model.graph.as_mut().context("missing ONNX graph")?;
        ensure!(
            graph.input.len() == 1
                && graph.input[0].name == "pixel_values"
                && graph.output.len() == 2,
            "expected pixel_values and two detector outputs"
        );
        fix(&mut graph.input[0], &[1, 3, self.side(), self.side()])?;
        for (name, width) in [("pred_boxes", 4), ("logits", self.classes())] {
            let output = graph
                .output
                .iter_mut()
                .find(|v| v.name == name)
                .with_context(|| format!("missing {name}"))?;
            fix(output, &[1, QUERIES, width])?;
        }
        Ok(model.write_to_bytes()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use DetectorKind::{DfineS, RfDetrSmall};

    #[test]
    fn both_exports_use_planar_rgb_and_distinct_resolutions() {
        for (kind, side) in [(DfineS, 640), (RfDetrSmall, 512)] {
            let detector = Detector(kind);
            let mut out = vec![0.0; 3 * side * side];
            detector.preprocess(&[255, 0, 128], 1, 1, &mut out).unwrap();
            assert_eq!(out[0], 1.0);
            assert_eq!(out[side * side], 0.0);
            assert_eq!(out[3 * side * side - 1], 128.0 / 255.);
            assert!(detector.preprocess(&[0, 0], 1, 1, &mut out).is_err());
            assert!(detector.preprocess(&[], 0, 1, &mut out).is_err());
        }
    }

    #[test]
    fn sparse_and_contiguous_coco_indices_agree() {
        let rf = Detector(RfDetrSmall);
        let df = Detector(DfineS);
        for (index, id) in COCO_IDS.into_iter().enumerate() {
            assert_eq!(df.label(index), rf.label(id));
        }
        for index in [0, 12, 26, 29, 30, 45, 66, 68, 69, 71, 83] {
            assert!(rf.label(index).is_none());
        }
        assert_eq!(rf.label(47), Some("cup"));
        assert_eq!(rf.label(90), Some("toothbrush"));
    }

    #[test]
    fn recovers_pixel_boxes_and_skips_invalid_predictions() {
        for (kind, person) in [(DfineS, 0), (RfDetrSmall, 1)] {
            let detector = Detector(kind);
            let classes = detector.classes();
            let mut logits = vec![-10.; QUERIES * classes];
            let mut boxes = [0.5, 0.5, 0.5, 0.5].repeat(QUERIES);
            logits[person] = 3.;
            logits[classes + person] = 2.;
            boxes[4] = f32::NAN;
            logits[2 * classes + person] = 1.;
            boxes[10] = -1.;
            logits[3 * classes + person] = 0.;
            if kind == RfDetrSmall {
                logits[4 * classes + 12] = 8.;
            }
            let objects = detector.decode(&logits, &boxes, 1280, 720, 0.5).unwrap();
            assert_eq!(objects.len(), 1);
            assert_eq!(objects[0].label, "person");
            assert_eq!(
                objects[0].bbox,
                BoundingBox {
                    x0: 320.,
                    y0: 180.,
                    x1: 960.,
                    y1: 540.
                }
            );
            assert!(
                detector
                    .decode(&logits[1..], &boxes, 1280, 720, 0.5)
                    .is_err()
            );
        }
    }
}
