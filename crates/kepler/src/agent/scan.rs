//! An incomplete or interrupted sweep never replaces the saved room map.
use super::learn::{Seen, ago, side};
use super::*;
use kepler_openai::look::{LookCamera, PictureProvider, Task};
use memory::RoomView;
use tokio::task::JoinSet;

pub(super) fn plan(left: f32, right: f32, current: f32) -> Vec<f32> {
    let steps = ((right - left) / 45.).ceil().max(1.) as usize;
    let mut points = (0..=steps)
        .map(|i| left + (right - left) * i as f32 / steps as f32)
        .collect::<Vec<_>>();
    if (current - right).abs() < (current - left).abs() {
        points.reverse()
    }
    points
}

/// One failed picture leaves a gap in the map, not a failed scan.
fn collect(views: &mut Vec<Seen>, reply: Result<Seen>) {
    match reply {
        Ok(view) => views.push(view),
        Err(e) => println!("SCAN one view failed: {e:#}"),
    }
}

fn summary<'a>(views: impl IntoIterator<Item = &'a RoomView>) -> String {
    let mut views = views.into_iter().collect::<Vec<_>>();
    views.sort_by(|a, b| a.angles[0].total_cmp(&b.angles[0]));
    let list = views
        .iter()
        .map(|v| {
            format!(
                "{}, seen {}: {}, with {}",
                side(v.angles[0]),
                ago(v.seen_ms),
                v.place,
                v.objects.join(", ")
            )
        })
        .collect::<Vec<_>>()
        .join(". ");
    format!("From left to right. {list}. Neighbouring views overlap, so do not add things up.")
}

/// Owns the head for a scan or search. Dropping it (finished, cancelled or
/// replaced) releases only its own sweep. An unfinished turn goes back.
pub(super) struct Sweep<'a>(pub &'a Agent, pub u64);
impl Drop for Sweep<'_> {
    fn drop(&mut self) {
        let mut body = self.0.body.lock().unwrap_or_else(|e| e.into_inner());
        if !body.scanning || body.sweep != self.1 {
            return;
        }
        if let Some(turn) = &mut body.turn {
            turn.until = Instant::now();
        }
        body.end_sweep();
    }
}
impl Sweep<'_> {
    pub fn turn(&self, goal: Angles) -> Result<Angles> {
        self.0.request_turn(goal, Some(self.1))
    }
    pub fn active(&self) -> bool {
        let b = self.0.body.lock().unwrap();
        b.scanning && b.sweep == self.1
    }
}

impl Agent {
    /// Take the head over from anything else that is using it.
    pub(super) async fn take_head(&self) -> Result<Sweep<'_>> {
        ensure!(!self.stationary, "the head is disabled in this run");
        ensure!(
            !self.stopping.load(std::sync::atomic::Ordering::Acquire),
            "stopping"
        );
        ensure!(!self.privacy(), "face enrollment is running");
        if !self.dark()? {
            self.cancel_laser();
            self.wait_dark().await?;
        }
        ensure!(self.pose()?.armed, "the head is not powered yet");
        let mut body = self.body.lock().unwrap();
        body.end_sweep();
        body.scanning = true;
        let id = body.sweep;
        Ok(Sweep(self, id))
    }
    pub async fn scan(
        &self,
        camera: &LookCamera,
        provider: impl PictureProvider,
        args: &Value,
    ) -> Result<String> {
        let generation = {
            let task = self.task.lock().unwrap();
            ensure!(!task.cancelled, "cancelled");
            task.generation
        };
        match argument(args, "refresh")? {
            "if_stale" => {
                let saved = self.store.snapshot();
                if saved.mapped_base == self.base && !saved.room_map.is_empty() {
                    println!("FEATURE room_map ok 0 reused");
                    return Ok(format!("From memory. {}", summary(&saved.room_map)));
                }
                // Nothing current to read out: look around instead of refusing.
            }
            "always" => {}
            _ => bail!("invalid refresh policy"),
        }
        let sweep = self.take_head().await?;
        let pose = self.pose()?;
        let points = plan(
            self.bounded([-90., 0.])?[0],
            self.bounded([90., 0.])?[0],
            pose.angles[0],
        );
        let mut replies = JoinSet::new();
        let mut views = Vec::new();
        for pan in points {
            ensure!(
                self.task.lock().unwrap().generation == generation && !self.privacy(),
                "scan cancelled"
            );
            let goal = sweep.turn([pan, 0.])?;
            self.wait_turn(goal).await?;
            let at = unix_ms();
            let picture = camera.after(at).await?;
            let current = self.pose()?;
            ensure!(
                current.armed && settled(current, goal) && sweep.active(),
                "replaced by a newer request"
            );
            if replies.len() >= 2 {
                collect(
                    &mut views,
                    replies.join_next().await.context("missing map view")??,
                );
            }
            let client = provider.clone();
            let agent = self.clone();
            let known = self.known(current.angles);
            // Pipeline inference while travelling to the next view.
            replies.spawn(async move {
                let captured = picture.captured;
                let reply = client.inspect(Task::MapView(&known), vec![picture]).await?;
                agent.describe(&reply, current.angles, captured)
            });
        }
        drop(sweep);
        while let Some(reply) = replies.join_next().await {
            collect(&mut views, reply?);
        }
        ensure!(
            !views.is_empty(),
            "no picture of the room could be described"
        );
        self.body.lock().unwrap().searched = true;
        views.sort_by_key(|v| v.view.seen_ms);
        let text = summary(views.iter().map(|s| &s.view));
        ensure!(
            self.task.lock().unwrap().generation == generation && !self.privacy(),
            "scan interrupted"
        );
        let agent = self.clone();
        tokio::task::spawn_blocking(move || agent.keep(views)).await??;
        println!("FEATURE room_map ok 0 saved");
        Ok(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sweeps_from_nearest_end_without_crossing_limits() {
        assert_eq!(plan(-90., 90., -30.), [-90., -45., 0., 45., 90.]);
        assert_eq!(plan(-90., 90., 10.)[0], 90.);
        let small = plan(-40., 38., 0.);
        assert_eq!(small[0], 38.);
        assert_eq!(small.last(), Some(&-40.));
        assert!(small.windows(2).all(|p| (p[1] - p[0]).abs() <= 45.));
    }
    #[test]
    fn descriptions_keep_any_language_and_drop_people() {
        let agent = super::super::tests::agent();
        let v = agent
            .describe(
                r#"{"place":"Über den Dünen","same_spot":"unsure","things":[
                {"name":"Kite 47","x":1,"y":2},{"name":"風車","x":500,"y":500},
                {"name":"person","x":1,"y":1},{"name":"data:image/jpeg;base64","x":1,"y":1},
                {"name":"outside","x":1200,"y":1}]}"#,
                [5., 1.],
                50,
            )
            .unwrap();
        assert_eq!(v.view.place, "über den dünen");
        assert_eq!(v.view.objects, ["kite 47", "風車"]);
        assert!(agent.describe("{}", [0., 0.], 0).is_err());
    }

    #[derive(Clone)]
    struct Mock(Arc<AtomicU64>);
    impl PictureProvider for Mock {
        async fn inspect(
            &self,
            task: Task<'_>,
            pictures: Vec<kepler_openai::look::Picture>,
        ) -> Result<String> {
            assert!(matches!(task, Task::MapView(_)));
            assert_eq!(pictures.len(), 1);
            self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Ok(r#"{"place":"riverside amphitheatre","same_spot":"unsure","things":[{"name":"brass gyroscope","x":500,"y":500}]}"#.into())
        }
    }

    #[tokio::test]
    async fn sweep_observes_every_settled_poses_and_reuses_the_map() {
        use kepler_core::{Detections, Frame, LiveConfig, sight_channel};
        let agent = super::super::tests::agent();
        let (tx, rx) = sight_channel();
        let camera = LookCamera::new(
            &LiveConfig {
                look: true,
                ..Default::default()
            },
            rx,
            None,
        )
        .unwrap();
        let mock = Mock(Default::default());
        let empty = agent.store.snapshot();
        assert!(empty.room_map.is_empty() && empty.places.is_empty() && empty.facts.is_empty());
        let _session = agent.conversation();
        let force = serde_json::json!({"refresh":"always"});
        assert!(agent.scan(&camera, mock.clone(), &force).await.is_err());
        agent.feedback([2048, 2048], false, true);
        agent.body.lock().unwrap().laser_on = true;
        assert!(agent.scan(&camera, mock.clone(), &force).await.is_err());
        agent.body.lock().unwrap().laser_on = false;
        for _ in 0..3 {
            agent.feedback([2048, 2048], false, true);
        }
        let simulate = async {
            loop {
                tokio::time::sleep(Duration::from_millis(10)).await;
                let goal = agent.body.lock().unwrap().turn.as_ref().map(|t| t.goal);
                if let Some([pan, _]) = goal {
                    agent.feedback(
                        [(2048. + pan * 4096. / 360.).round() as u16, 2048],
                        false,
                        true,
                    );
                    let now = unix_ms();
                    tx.send_replace(Sight::Frame(Arc::new(Frame {
                        width: 2,
                        height: 2,
                        rgb: vec![0; 12],
                        fps: 30.,
                        processed_at_ms: now,
                        calibration_depth: None,
                        centre_mm: None,
                        intrinsics: None,
                        detections: Detections {
                            frame: now,
                            captured_at_ms: now,
                            objects: vec![],
                        },
                    })));
                }
            }
        };
        let report = tokio::select! {
            r=agent.scan(&camera,mock.clone(),&force)=>r.unwrap(),
            _=simulate=>unreachable!(),
            _=tokio::time::sleep(Duration::from_secs(4))=>panic!("sweep stalled")
        };
        assert!(report.contains("riverside amphitheatre"));
        let saved = agent.store.snapshot();
        assert_eq!(saved.room_map.len(), 5);
        assert!(
            saved
                .room_map
                .windows(2)
                .all(|p| p[1].seen_ms > p[0].seen_ms)
        );
        assert_eq!(
            agent
                .scan(
                    &camera,
                    mock.clone(),
                    &serde_json::json!({"refresh":"if_stale"})
                )
                .await
                .unwrap(),
            format!("From memory. {}", summary(&saved.room_map))
        );
        let mut moved = agent.clone();
        moved.base = "new-setting".into();
        assert!(
            moved
                .store
                .snapshot()
                .recall(&moved.base, "gyroscope")
                .is_empty()
        );
        assert!(
            !moved
                .local("where_is", &serde_json::json!({"object":"brass gyroscope"}))
                .unwrap()
                .contains("last saw")
        );
        assert_eq!(mock.0.load(std::sync::atomic::Ordering::Relaxed), 5);
        assert!(!agent.body.lock().unwrap().scanning);
        assert!(
            agent
                .local("where_is", &serde_json::json!({"object":"brass gyroscope"}))
                .unwrap()
                .contains("last saw brass gyroscope")
        );
    }

    #[tokio::test]
    async fn cancelled_scan_stops_sweeping_without_committing_results() {
        let agent = super::super::tests::agent();
        agent.feedback([2048, 2048], false, true);
        let (_tx, rx) = kepler_core::sight_channel();
        let camera = LookCamera::new(
            &kepler_core::LiveConfig {
                look: true,
                ..Default::default()
            },
            rx,
            None,
        )
        .unwrap();
        let scan = agent.scan(&camera, Mock(Default::default()), &Value::Null);
        assert!(scan.await.is_err());
        let args = serde_json::json!({"refresh":"always"});
        assert!(
            tokio::time::timeout(
                Duration::from_millis(5),
                agent.scan(&camera, Mock(Default::default()), &args)
            )
            .await
            .is_err()
        );
        let body = agent.body.lock().unwrap();
        assert!(!body.scanning);
        assert!(body.turn.as_ref().unwrap().until <= Instant::now());
        assert!(agent.store.snapshot().room_map.is_empty());
    }
}
