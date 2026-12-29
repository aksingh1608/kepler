//! A second look when the user contradicts what Kepler saw. The picture
//! decides, not who said it.
use super::pointing::{bearing_of, camera_ray, to_room};
use super::*;
use kepler_openai::look::{Judged, LookCamera, Picture, PictureProvider, Task};

/// Turn towards the thing if it is further than this from the middle.
const OFF_CENTRE: f32 = 9.;

impl Agent {
    pub async fn look_again(
        &self,
        args: &Value,
        camera: &LookCamera,
        provider: impl PictureProvider,
    ) -> Result<String> {
        let thing = argument(args, "thing")?;
        let seen = argument(args, "seen")?;
        let user = argument(args, "user_says")?;
        let user = if user == "-" {
            format!("not true: {seen}")
        } else {
            user.to_owned()
        };
        // No side may profit from its place in the question.
        let swapped = unix_ms().is_multiple_of(2);
        let (a, b) = if swapped {
            (user.as_str(), seen)
        } else {
            (seen, user.as_str())
        };
        let question = format!("Thing: {thing}\nStatement A: {a}\nStatement B: {b}");
        let ask = async |picture: Picture| {
            Judged::parse(
                &provider
                    .inspect(Task::Verify(&question), vec![picture])
                    .await?,
            )
        };
        let before = self.pose().ok().map(|p| p.angles);
        let first = camera.full(unix_ms(), None).await?;
        let mut judged = ask(first).await?;
        let sure = |j: &Judged| j.clear && j.right != "unclear";
        if !sure(&judged) {
            // Closer: the thing in the middle, at full resolution.
            let around = match self.face(judged.at, before, camera).await {
                Ok(at) => at,
                Err(e) => {
                    println!("CHECK without a turn: {e:#}");
                    judged.at.and_then(|at| pixel(camera, at))
                }
            };
            let closer = camera.full(unix_ms(), around).await?;
            match ask(closer).await {
                Ok(second) if second.right != "unclear" || judged.right == "unclear" => {
                    judged = second;
                }
                Ok(_) => {}
                Err(e) => println!("CHECK second picture failed: {e:#}"),
            }
        }
        let user_right = match judged.right.as_str() {
            "a" => Some(swapped),
            "b" => Some(!swapped),
            _ => None,
        };
        println!(
            "CHECK verdict {}",
            match (user_right, judged.right.as_str()) {
                (Some(true), _) => "changed",
                (Some(false), _) => "held",
                (_, "neither") => "neither",
                _ => "unclear",
            }
        );
        let seen_now = judged.seen.trim();
        Ok(match (user_right, judged.right.as_str()) {
            (Some(true), _) => format!(
                "RESULT: YES. The picture shows: {seen_now} So what the user said is correct and what Kepler said before is not. Kepler now corrects itself in one sentence that names what the picture shows."
            ),
            (Some(false), _) => format!(
                "RESULT: NO. The picture shows: {seen_now} So what the user said is not correct. Kepler does not agree with it and stays with its answer, friendly, in one sentence that starts with no and names what the picture shows."
            ),
            (_, "neither") => format!(
                "RESULT: NO. The picture shows: {seen_now} So what the user said is not correct, and what Kepler said before was not correct either. Kepler says so in one sentence that names what the picture shows."
            ),
            _ => format!(
                "RESULT: UNDECIDED. The picture shows: {seen_now} Kepler says in one sentence that it cannot tell from here and what would help, such as bringing it closer."
            ),
        })
    }

    /// Turn so that a spot of the last picture is in the middle. Returns the
    /// pixel to look at closely.
    async fn face(
        &self,
        at: Option<[f32; 2]>,
        from: Option<Angles>,
        camera: &LookCamera,
    ) -> Result<Option<[f32; 2]>> {
        let at = at.context("the thing is not in view")?;
        let from = from.context("the head is off")?;
        let kepler_core::Sight::Frame(frame) = camera.sight().borrow().clone() else {
            bail!("no picture")
        };
        let k = frame.intrinsics.context("no camera calibration")?;
        let spot = pixel(camera, at).context("no picture")?;
        let goal = self.bounded(bearing_of(to_room(camera_ray(k, spot), from)))?;
        if delta(goal, from).iter().all(|d| d.abs() < OFF_CENTRE) {
            return Ok(Some(spot));
        }
        self.wait_dark().await?;
        self.begin_turn(goal)?;
        self.wait_turn(goal).await?;
        // Beyond the limits it is not in the middle, so keep the whole view.
        let wanted = bearing_of(to_room(camera_ray(k, spot), from));
        Ok((delta(goal, wanted).iter().all(|d| d.abs() < 1.)).then_some([k.cx, k.cy]))
    }
}

fn pixel(camera: &LookCamera, [x, y]: [f32; 2]) -> Option<[f32; 2]> {
    match &*camera.sight().borrow() {
        kepler_core::Sight::Frame(f) => {
            Some([x / 1000. * f.width as f32, y / 1000. * f.height as f32])
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kepler_core::{Detections, Frame, LiveConfig, Sight, sight_channel};
    use serde_json::json;
    use std::sync::atomic::{AtomicU8, Ordering};

    /// Knows the truth. The first picture is too small to be sure.
    #[derive(Clone)]
    struct Eye {
        truth: &'static str,
        looks: Arc<AtomicU8>,
    }
    impl PictureProvider for Eye {
        async fn inspect(&self, task: Task<'_>, pictures: Vec<Picture>) -> Result<String> {
            let Task::Verify(q) = task else {
                panic!("other task")
            };
            // The question must not reveal who said what.
            assert!(!q.contains("user") && !q.contains("Kepler"));
            assert_eq!(pictures.len(), 1);
            if self.looks.fetch_add(1, Ordering::Relaxed) == 0 {
                return Ok(json!({"right":"unclear","seen":"something round","clear":false,"x":700,"y":400}).to_string());
            }
            assert!(pictures[0].area[2] < 1280.);
            let a = q.lines().nth(1).unwrap().contains(self.truth);
            Ok(json!({"right": if a {"a"} else {"b"},"seen":format!("It is {}.", self.truth),"clear":true,"x":500,"y":500}).to_string())
        }
    }

    #[tokio::test]
    async fn holds_when_right_and_changes_when_wrong() {
        let (tx, rx) = sight_channel();
        tokio::spawn(async move {
            loop {
                let at = unix_ms();
                tx.send_replace(Sight::Frame(Arc::new(Frame {
                    width: 1280,
                    height: 720,
                    rgb: vec![0; 1280 * 720 * 3],
                    fps: 30.,
                    calibration_depth: None,
                    centre_mm: None,
                    intrinsics: None,
                    processed_at_ms: at,
                    detections: Detections {
                        frame: at,
                        captured_at_ms: at,
                        objects: vec![],
                    },
                })));
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        });
        let config = LiveConfig {
            look: true,
            ..Default::default()
        };
        let camera = LookCamera::new(&config, rx, None).unwrap();
        let agent = super::super::tests::agent().stationary();
        for (truth, expect) in [("a ball", "RESULT: YES"), ("an orange", "RESULT: NO")] {
            let eye = Eye {
                truth,
                looks: Default::default(),
            };
            let args = json!({"thing":"round thing","seen":"an orange","user_says":"a ball"});
            let reply = agent.look_again(&args, &camera, eye.clone()).await.unwrap();
            assert!(reply.contains(expect), "{reply}");
            assert_eq!(eye.looks.load(Ordering::Relaxed), 2);
        }
    }
}
