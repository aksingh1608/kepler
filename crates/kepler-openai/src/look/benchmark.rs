//! Generated pixels, no files or hardware. Paid diagnostics require explicit opt-in.
//! This measures the network and model on a known input, not camera accuracy.
use super::*;

fn synthetic(fingers: i32) -> Vec<u8> {
    let mut noise = 1u32;
    let mut rgb = Vec::with_capacity(1280 * 720 * 3);
    for y in 0i32..720 {
        for x in 0i32..1280 {
            // A palm, folded thumb, wrist and one or three narrow raised fingers.
            let (dx, dy) = (x - 640, y - 360);
            let raised = (0..fingers).any(|i| {
                let centre = (2 * i + 1 - fingers) * (10 + (-dy - 30).max(0) / 20);
                let top = if i == 1 { -116 } else { -103 };
                (dx - centre).pow(2) + (dy - dy.clamp(top, -25)).pow(2) < 81
            });
            let hand = raised
                || (dx.abs() < 42 && dy.abs() < 47)
                || (dx.abs() < 27 && dy > 40)
                || ((dx - 42).pow(2) + (dy - 6).pow(2) < 16 * 16);
            noise = noise.wrapping_mul(1664525).wrapping_add(1013904223);
            let shade = (noise >> 27) as u8;
            let colour = if hand { [203, 139, 92] } else { [42, 67, 86] };
            rgb.extend(colour.map(|c| c + shade));
        }
    }
    rgb
}

#[tokio::test]
#[ignore = "paid OpenAI benchmark with synthetic hand shapes"]
async fn synthetic_counts() -> Result<()> {
    anyhow::ensure!(
        std::env::var("KEPLER_PAID_SYNTHETIC").as_deref() == Ok("yes"),
        "requires explicit opt-in to a paid synthetic test"
    );
    let client = Client::from_env(Default::default())?;
    for fingers in [3, 1] {
        let rgb = synthetic(fingers);
        for (width, quality) in [(1280, 85), (1280, 70), (960, 65), (768, 65)] {
            let start = Instant::now();
            let (jpeg, width, height) = encode(&rgb, 1280, 720, Profile { width, quality })?;
            let timing = Timing {
                width,
                height,
                quality,
                encode: start.elapsed(),
                ..Default::default()
            };
            let picture = Picture {
                jpeg,
                facts: String::new(),
                area: [0.; 4],
                captured: unix_ms(),
                owner: None,
                timing,
            };
            let mut log = Log::start("synthetic");
            log.start = start;
            let answer = tokio::time::timeout(
                Duration::from_secs(18),
                client.inspect_logged(
                    Task::Answer("How many fingers are raised? Reply only with a digit."),
                    vec![picture],
                    &mut log,
                ),
            )
            .await;
            log.status = match &answer {
                Ok(Ok(_)) => "ok",
                Err(_) => "timeout",
                _ => "failed",
            };
            let correct = matches!(&answer,Ok(Ok(text)) if text.trim()==fingers.to_string());
            println!("synthetic expected={fingers} correct={correct}");
            if matches!(answer, Ok(Err(_))) {
                anyhow::bail!("benchmark request failed");
            }
        }
    }
    Ok(())
}

#[tokio::test]
#[ignore = "paid synthetic scene and crop check, no camera or microphone"]
async fn synthetic_crops_and_scene() -> Result<()> {
    anyhow::ensure!(
        std::env::var("KEPLER_PAID_SYNTHETIC").as_deref() == Ok("yes"),
        "paid test disabled"
    );
    check_crops(Client::from_env(Default::default())?, false).await
}

// Inspect the actual JPEG on a loopback server. Count separated red runs
// above the synthetic palm. This only tests preservation of pixel detail.
#[tokio::test]
async fn crops_preserve_separate_fingers_and_scene_uses_one_small_view() -> Result<()> {
    use axum::{Json, Router, routing::post};
    async fn inspect(Json(body): Json<Value>) -> Json<Value> {
        assert_eq!(body["store"], false);
        let parts = body["input"][0]["content"].as_array().unwrap();
        let mut images = parts.iter().filter(|v| v["type"] == "input_image");
        let image = images.next().unwrap();
        assert!(images.next().is_none());
        let encoded = image["image_url"]
            .as_str()
            .unwrap()
            .strip_prefix("data:image/jpeg;base64,")
            .unwrap();
        let jpeg = image::load_from_memory(&STANDARD.decode(encoded).unwrap())
            .unwrap()
            .to_rgb8();
        let text = if image["detail"] == "low" {
            assert_eq!(jpeg.dimensions(), (384, 216));
            let facts = parts[0]["text"].as_str().unwrap();
            assert!(facts.contains("Raised hand") && facts.contains("Previously seated"));
            "One hand raised.".to_string()
        } else {
            assert_eq!(jpeg.width(), jpeg.height());
            assert!((511..=512).contains(&jpeg.width()));
            let mut rows = jpeg
                .rows()
                .map(|row| {
                    let mut last = false;
                    let mut n = 0;
                    for p in row {
                        let red = p[0] > p[2].saturating_add(55);
                        n += usize::from(red && !last);
                        last = red;
                    }
                    n
                })
                .skip_while(|n| *n == 0)
                .skip(10)
                .take(9)
                .collect::<Vec<_>>();
            // Use the middle of the finger shafts, excluding fingertips and
            // the folded thumb sticking out beside the palm further down.
            rows.sort_unstable();
            rows[4].to_string()
        };
        Json(
            json!({"status":"completed","usage":{"input_tokens":303,"output_tokens":5},
            "output":[{"type":"message","role":"assistant","content":[{"type":"output_text","text":text}]}]}),
        )
    }
    let server = Router::new().route("/v1/responses", post(inspect));
    check_crops(crate::tests::local_client(server).await, true).await
}

async fn check_crops(client: Client, mock: bool) -> Result<()> {
    use kepler_core::{BoundingBox, Detection, Detections, Frame, Landmarks, Sight, sight_channel};
    use std::sync::Arc;
    let (tx, rx) = sight_channel();
    let (pose_tx, pose_rx) = watch::channel(None);
    let camera = LookCamera::new(
        &LiveConfig {
            look: true,
            ..Default::default()
        },
        rx,
        None,
    )
    .unwrap()
    .with_pose(pose_rx);
    for fingers in [3, 1] {
        let raw = image::RgbImage::from_raw(1280, 720, synthetic(fingers)).unwrap();
        for (width, mm) in [(8, 1200), (6, 1600), (5, 2000)] {
            let part = image::imageops::resize(
                &raw,
                1280 * width / 17,
                720 * width / 17,
                image::imageops::FilterType::Triangle,
            );
            let mut rgb = image::RgbImage::from_pixel(1280, 720, image::Rgb([57, 82, 101]));
            image::imageops::replace(
                &mut rgb,
                &part,
                640 - i64::from(part.width() / 2),
                360 - i64::from(part.height() / 2),
            );
            let now = unix_ms();
            let frame = Arc::new(Frame {
                width: 1280,
                height: 720,
                rgb: rgb.into_raw(),
                fps: 28.,
                intrinsics: None,
                centre_mm: None,
                calibration_depth: None,
                processed_at_ms: now,
                detections: Detections {
                    frame: now,
                    captured_at_ms: now,
                    objects: vec![Detection {
                        label: "person".into(),
                        confidence: 0.99,
                        distance_mm: Some(mm),
                        bbox: BoundingBox {
                            x0: 0.,
                            x1: 1280.,
                            y0: 0.,
                            y1: 720.,
                        },
                    }],
                },
            });
            let mut points = [None; 33];
            points[15] = Some([0.5, 0.54]);
            pose_tx.send_replace(Some(Landmarks {
                at: now,
                points,
                bounds: BoundingBox {
                    x0: 0.,
                    x1: 1.,
                    y0: 0.,
                    y1: 1.,
                },
            }));
            if width == 8 {
                let (_, input, output) = client
                    .describe_scene(frame.clone(), "Raised hand", "Previously seated")
                    .await?;
                if mock {
                    assert_eq!((input, output), (303, 5));
                }
                println!("synthetic narrator input={input} output={output}");
            }
            // Refresh the artificial capture clock after any network wait.
            let now = unix_ms();
            let mut frame = Arc::try_unwrap(frame)
                .ok()
                .context("shared synthetic frame")?;
            frame.detections.captured_at_ms = now;
            tx.send_replace(Sight::Frame(Arc::new(frame)));
            pose_tx.send_modify(|p| p.as_mut().unwrap().at = now);
            let answer = client
                .look(
                    Some(&camera),
                    Some("How many fingers are raised? Reply only with a digit."),
                )
                .await;
            let response: Value = serde_json::from_str(&answer)?;
            let ok = response["answer"]
                .as_str()
                .is_some_and(|s| s.trim() == fingers.to_string());
            println!("synthetic width_px={width} expected={fingers} correct={ok}");
            if mock {
                assert!(ok, "lost detail at {width}px for {fingers} fingers");
            }
        }
    }
    Ok(())
}
