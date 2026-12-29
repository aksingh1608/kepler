//! Detail views use the original pixels. Never use an old person's hand.
use super::*;
use kepler_core::{BoundingBox, Frame, Landmarks};

#[derive(Clone, Copy)]
pub(super) struct Region {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}
impl Region {
    fn new(f: &Frame, x: f32, y: f32, radius: f32) -> Self {
        let side = (radius * 2.).round().max(1.) as u32;
        let (w, h) = (side.min(f.width), side.min(f.height));
        let x = ((x - w as f32 / 2.) as u32).min(f.width - w);
        let y = ((y - h as f32 / 2.) as u32).min(f.height - h);
        Self { x, y, w, h }
    }
    fn union(self, b: Self) -> Self {
        let x = self.x.min(b.x);
        let y = self.y.min(b.y);
        Self {
            x,
            y,
            w: (self.x + self.w).max(b.x + b.w) - x,
            h: (self.y + self.h).max(b.y + b.h) - y,
        }
    }
    pub(super) fn touches_edge(self, f: &Frame) -> bool {
        self.x == 0 || self.y == 0 || self.x + self.w == f.width || self.y + self.h == f.height
    }
    pub(super) fn encode(self, f: &Frame) -> Result<(Vec<u8>, u32, u32)> {
        let image =
            image::ImageBuffer::<image::Rgb<u8>, _>::from_raw(f.width, f.height, f.rgb.as_slice())
                .context("invalid frame")?;
        let crop = image::RgbImage::from_fn(self.w, self.h, |x, y| {
            *image.get_pixel(self.x + x, self.y + y)
        });
        let size = self.w.max(self.h);
        let enlarged = if size < 512 {
            let ratio = (512. / size as f32).min(3.);
            image::imageops::resize(
                &crop,
                (self.w as f32 * ratio) as u32,
                (self.h as f32 * ratio) as u32,
                image::imageops::FilterType::CatmullRom,
            )
        } else {
            crop
        };
        encode(
            enlarged.as_raw(),
            enlarged.width(),
            enlarged.height(),
            Profile {
                width: 1280,
                quality: 84,
            },
        )
    }
}
pub(super) fn relevant(f: &Frame, q: &str, pose: Option<Landmarks>) -> Option<Region> {
    let q = q.to_lowercase();
    let finger = q.contains("finger") || q.contains("daumen");
    let hands = finger
        || [
            "hand", "händ", "hold", "halte", "hält", "grasp", "carrying", "trage",
        ]
        .iter()
        .any(|w| q.contains(w));
    let objects = || {
        f.detections.objects.iter().filter(|o| {
            o.label != "person"
                && o.confidence >= 0.60
                && o.bbox.area() > 0.
                && o.bbox.x0 >= 0.
                && o.bbox.y0 >= 0.
                && o.bbox.x1 <= f.width as f32
                && o.bbox.y1 <= f.height as f32
        })
    };
    let around = |b: BoundingBox| {
        Region::new(
            f,
            (b.x0 + b.x1) * 0.5,
            (b.y0 + b.y1) * 0.5,
            ((b.x1 - b.x0).max(b.y1 - b.y0) * 0.85).max(85.),
        )
    };
    if !hands {
        if ["count", "how many", "wie viel", "wieviel", "zähl"]
            .iter()
            .any(|s| q.contains(s))
        {
            return None;
        }
        let text = ["read", "text", "schrift", "lies", "lesen", "steht", "label"]
            .iter()
            .any(|w| q.contains(w));
        // A question about a thing can also be about what is around it.
        if !text {
            return None;
        }
        let mut named = objects().filter(|o| {
            q.split(|c: char| !c.is_alphanumeric())
                .any(|w| w == o.label)
        });
        let object = match named.next() {
            Some(object) => object,
            None => {
                let mut pages = objects().filter(|o| {
                    matches!(o.label.as_str(), "book" | "cell phone" | "laptop" | "tv")
                });
                let first = pages.next()?;
                return pages.next().is_none().then(|| around(first.bbox));
            }
        };
        return named.next().is_none().then(|| around(object.bbox));
    }
    let pose = pose.filter(|l| f.detections.captured_at_ms.abs_diff(l.at) < 250)?;
    let (w, h) = (f.width as f32, f.height as f32);
    let mut people = f.detections.objects.iter().filter(|o| o.label == "person");
    let person = people.next()?;
    if people.next().is_some() {
        return None;
    }
    let b = person.bbox;
    let normalized = BoundingBox {
        x0: b.x0 / w,
        x1: b.x1 / w,
        y0: b.y0 / h,
        y1: b.y1 / h,
    };
    if pose.bounds.intersection(&normalized) < 0.6 * normalized.area().max(pose.bounds.area()) {
        return None;
    }
    let radius = (f.intrinsics.map_or(w * 0.54, |k| k.fx) * 255.
        / f32::from(person.distance_mm.unwrap_or(1200)))
    .clamp(110., 300.);
    let mut candidates = vec![];
    for i in 0..2 {
        if i == 0 && (q.contains("right hand") || q.contains("rechte"))
            || i == 1 && (q.contains("left hand") || q.contains("linke"))
        {
            continue;
        }
        let Some([x, y]) = pose.points[15 + i] else {
            continue;
        };
        let (u, v) = (x * w, y * h);
        let [cx, cy] = pose.points[19 + i]
            .map(|[a, b]| [a * w, b * h])
            .or_else(|| {
                pose.points[13 + i].map(|[a, b]| [u + 0.33 * (u - a * w), v + 0.33 * (v - b * h)])
            })
            .unwrap_or([u, v - radius * 0.32]);
        let mut area = Region::new(f, cx, cy, radius);
        let mut score = y;
        if !finger
            && let Some(obj) = objects()
                .filter(|o| {
                    let b = o.bbox;
                    b.area() < w * h * 0.14
                        && (cx - cx.clamp(b.x0, b.x1)).hypot(cy - cy.clamp(b.y0, b.y1))
                            < radius * 0.45
                })
                .max_by(|a, b| a.confidence.total_cmp(&b.confidence))
        {
            area = area.union(around(obj.bbox));
            score -= 1.;
        }
        candidates.push((score, area));
    }
    candidates.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (score, mut area) = *candidates.first()?;
    if let Some((other, b)) = candidates.get(1)
        && (other - score < 0.20 || q.contains("both") || q.contains("beide"))
    {
        area = area.union(*b);
    }
    Some(area)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kepler_core::{Detection, Detections};
    #[test]
    fn crop_stays_in_frame_and_rejects_stale_or_ambiguous_wrists() {
        let person = Detection {
            label: "person".into(),
            confidence: 0.95,
            distance_mm: Some(1200),
            bbox: BoundingBox {
                x0: 0.,
                x1: 1280.,
                y0: 0.,
                y1: 720.,
            },
        };
        let mut f = Frame {
            width: 1280,
            height: 720,
            rgb: vec![80; 1280 * 720 * 3],
            fps: 28.,
            intrinsics: None,
            calibration_depth: None,
            centre_mm: None,
            processed_at_ms: 1100,
            detections: Detections {
                frame: 1,
                captured_at_ms: 1000,
                objects: vec![person.clone()],
            },
        };
        let mut l = Landmarks {
            at: 950,
            bounds: BoundingBox {
                x0: 0.,
                x1: 1.,
                y0: 0.,
                y1: 1.,
            },
            points: [None; 33],
        };
        l.points[15] = Some([0.98, 0.06]);
        let q = "Wie viele Finger halte ich hoch?";
        let area = relevant(&f, q, Some(l)).unwrap();
        assert_eq!(area.x + area.w, 1280);
        assert_eq!(area.y, 0);
        assert!(area.w < 400);
        let (_, w, h) = area.encode(&f).unwrap();
        assert_eq!((w, h), (512, 512));
        assert!(relevant(&f, q, Some(Landmarks { at: 750, ..l })).is_none());
        f.detections.objects.push(person);
        assert!(relevant(&f, q, Some(l)).is_none());
    }
}
