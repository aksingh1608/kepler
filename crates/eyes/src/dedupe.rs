//! Removes duplicate detections.
//!
//! D-FINE has no non-maximum suppression step, and sometimes two of its
//! queries land on the same object: the same label reported twice with nearly
//! the same box, or a second, smaller box inside the first (a bed reported as
//! the whole bed plus a piece of it). For each label we keep the most
//! confident box and drop any weaker box that overlaps it this much.

use kepler_core::Detection;

/// Drop a weaker box whose intersection over union with a kept box of the
/// same label is at least this.
const MAX_IOU: f32 = 0.5;
/// Drop a weaker box when at least this fraction of it lies inside a kept box
/// of the same label.
const MAX_INSIDE: f32 = 0.85;

/// Returns `detections` without duplicates, most confident first.
pub fn remove_duplicates(mut detections: Vec<Detection>) -> Vec<Detection> {
    detections.sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
    let mut kept: Vec<Detection> = Vec::with_capacity(detections.len());
    for d in detections {
        if !kept
            .iter()
            .any(|k| k.label == d.label && is_duplicate(k, &d))
        {
            kept.push(d);
        }
    }
    kept
}

/// Whether `weaker` covers mostly the same object as `kept`.
fn is_duplicate(kept: &Detection, weaker: &Detection) -> bool {
    let overlap = kept.bbox.intersection(&weaker.bbox);
    if overlap <= 0.0 {
        return false;
    }
    let union = kept.bbox.area() + weaker.bbox.area() - overlap;
    let weaker_area = weaker.bbox.area();
    overlap / union >= MAX_IOU || (weaker_area > 0.0 && overlap / weaker_area >= MAX_INSIDE)
}

#[cfg(test)]
mod tests {
    use kepler_core::BoundingBox;

    use super::*;

    fn det(label: &str, confidence: f32, x0: f32, y0: f32, x1: f32, y1: f32) -> Detection {
        Detection {
            label: label.into(),
            confidence,
            bbox: BoundingBox { x0, y0, x1, y1 },
            distance_mm: None,
        }
    }

    fn labels(ds: &[Detection]) -> Vec<(&str, f32)> {
        ds.iter()
            .map(|d| (d.label.as_str(), d.confidence))
            .collect()
    }

    #[test]
    fn same_object_twice_keeps_the_most_confident() {
        let out = remove_duplicates(vec![
            det("laptop", 0.62, 102.0, 98.0, 202.0, 200.0),
            det("laptop", 0.81, 100.0, 100.0, 200.0, 200.0),
        ]);
        assert_eq!(labels(&out), [("laptop", 0.81)]);
    }

    #[test]
    fn piece_inside_a_bigger_box_is_dropped() {
        let out = remove_duplicates(vec![
            det("bed", 0.74, 0.0, 0.0, 1000.0, 400.0),
            det("bed", 0.56, 600.0, 100.0, 900.0, 380.0),
            det("bed", 0.51, 50.0, 50.0, 300.0, 390.0),
        ]);
        assert_eq!(labels(&out), [("bed", 0.74)]);
    }

    #[test]
    fn different_labels_are_kept_even_when_overlapping() {
        let out = remove_duplicates(vec![
            det("person", 0.9, 0.0, 0.0, 100.0, 200.0),
            det("laptop", 0.8, 10.0, 100.0, 90.0, 180.0),
        ]);
        assert_eq!(labels(&out), [("person", 0.9), ("laptop", 0.8)]);
    }

    #[test]
    fn two_objects_side_by_side_are_kept() {
        let out = remove_duplicates(vec![
            det("cup", 0.7, 0.0, 0.0, 50.0, 50.0),
            det("cup", 0.9, 45.0, 0.0, 95.0, 50.0),
        ]);
        assert_eq!(labels(&out), [("cup", 0.9), ("cup", 0.7)]);
    }

    #[test]
    fn empty_boxes_do_not_divide_by_zero() {
        let out = remove_duplicates(vec![
            det("cup", 0.9, 10.0, 10.0, 10.0, 10.0),
            det("cup", 0.8, 10.0, 10.0, 10.0, 10.0),
        ]);
        assert_eq!(out.len(), 2);
    }
}
