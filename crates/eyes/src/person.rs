//! Picks the person to look at from one frame's detections.

use kepler_core::Detection;

/// The COCO label both detectors use for people.
pub const PERSON: &str = "person";

/// Number of people among the detections.
pub fn count_people(detections: &[Detection]) -> usize {
    detections.iter().filter(|d| d.label == PERSON).count()
}

/// The person with the largest box, ignoring empty boxes.
pub fn largest_person(detections: &[Detection]) -> Option<&Detection> {
    detections
        .iter()
        .filter(|d| d.label == PERSON && d.bbox.area() > 0.0)
        .max_by(|a, b| a.bbox.area().total_cmp(&b.bbox.area()))
}

/// Centre of a detection's box as fractions (0 to 1) of the picture's width
/// and height, measured from the left and the top.
pub fn centre_fraction(d: &Detection, width: u32, height: u32) -> (f32, f32) {
    let b = &d.bbox;
    (
        (b.x0 + b.x1) / 2.0 / width.max(1) as f32,
        (b.y0 + b.y1) / 2.0 / height.max(1) as f32,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use kepler_core::BoundingBox;

    fn det(label: &str, x0: f32, y0: f32, x1: f32, y1: f32) -> Detection {
        Detection {
            label: label.to_string(),
            confidence: 0.9,
            bbox: BoundingBox { x0, y0, x1, y1 },
            distance_mm: None,
        }
    }

    #[test]
    fn no_people() {
        let objects = [det("cup", 0.0, 0.0, 10.0, 10.0)];
        assert_eq!(count_people(&objects), 0);
        assert!(largest_person(&objects).is_none());
        assert!(largest_person(&[]).is_none());
    }

    #[test]
    fn picks_the_largest_person_not_the_largest_object() {
        let objects = [
            det("person", 0.0, 0.0, 10.0, 20.0),
            det("couch", 0.0, 0.0, 500.0, 500.0),
            det("person", 100.0, 100.0, 200.0, 300.0),
            det("person", 50.0, 50.0, 60.0, 60.0),
        ];
        assert_eq!(count_people(&objects), 3);
        let p = largest_person(&objects).unwrap();
        assert_eq!(p.bbox.x0, 100.0);
    }

    #[test]
    fn ignores_empty_boxes() {
        let objects = [det("person", 10.0, 10.0, 10.0, 50.0)];
        assert_eq!(count_people(&objects), 1);
        assert!(largest_person(&objects).is_none());
    }

    #[test]
    fn centre_as_fraction_of_the_picture() {
        let d = det("person", 320.0, 180.0, 960.0, 540.0);
        assert_eq!(centre_fraction(&d, 1280, 720), (0.5, 0.5));
        let d = det("person", 0.0, 0.0, 128.0, 720.0);
        assert_eq!(centre_fraction(&d, 1280, 720), (0.05, 0.5));
        let (x, y) = centre_fraction(&d, 0, 0);
        assert!(x.is_finite() && y.is_finite());
    }
}
