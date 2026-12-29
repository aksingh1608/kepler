use anyhow::Result;
use brain::{Assistant, run_assistant};
use kepler_core::{
    BoundingBox, Bus, Detection, Detections, Frame, Intelligence, Monitor, Scene, Sight, Worker,
    commands, sight_channel, unix_ms,
};
use memory::Store;
use std::sync::Arc;

struct Provider;

impl Intelligence for Provider {
    async fn reply(
        &self,
        instructions: &str,
        history: &[(String, String)],
        question: &str,
    ) -> Result<String> {
        assert!(instructions.contains("Quietly funny"));
        match question {
            "What am I holding?" => {
                assert!(instructions.contains("possible held item"));
                assert!(!instructions.contains("private pixels"));
            }
            "Scan the kitchen." => assert!(instructions.contains("cup (left, 0.8 m)")),
            "Show printer help on my monitor" => {
                assert!(instructions.contains("printer telemetry"));
                assert!(history[0].0.contains("Printer is blue"));
                assert!(!instructions.contains("Printer is blue"));
                assert!(instructions.contains("Do not correct German"));
            }
            _ => panic!("a local command reached the provider: {question}"),
        }
        Ok("A short reply".into())
    }
}

struct Speaker(Vec<String>, bool);

impl Worker<()> for Speaker {
    async fn handle(&mut self, text: String) -> Result<()> {
        if self.1 {
            self.1 = false;
            anyhow::bail!("playback failed")
        }
        assert_eq!(text, self.0.remove(0));
        Ok(())
    }
}

fn frame(now: u64, count: usize) -> Sight {
    let objects = (0..=count)
        .map(|id| Detection {
            label: if id == 0 { "person" } else { "cup" }.into(),
            confidence: 0.98,
            distance_mm: Some(800),
            bbox: BoundingBox {
                x0: 0.,
                x1: if id == 0 { 80. } else { 30. },
                y0: 0.,
                y1: 80.,
            },
        })
        .collect();
    Sight::Frame(Arc::new(Frame {
        width: 100,
        height: 100,
        rgb: b"private pixels".to_vec(),
        detections: Detections {
            frame: now,
            captured_at_ms: now,
            objects,
        },
        processed_at_ms: now,
        fps: 30.,
        calibration_depth: None,
        centre_mm: None,
        intrinsics: None,
    }))
}

#[tokio::test]
async fn visit_with_object_watch_location_and_camera_loss() {
    let bus = Bus::new(1);
    let monitor = Monitor::default();
    let scene = Scene::default();
    let (tx, rx) = sight_channel();
    let tracking = tokio::spawn(scene.clone().track(bus.clone(), rx));
    let assistant = Assistant::new(
        Store::default(),
        Some(monitor.clone()),
        Some(scene.clone()),
        Some("Quietly funny".into()),
        true,
    );
    let (ask, inbox) = commands();
    let brain = tokio::spawn(run_assistant(
        bus.clone(),
        "K".into(),
        Provider,
        inbox,
        assistant.clone(),
    ));
    let (say, voice) = commands();
    let playback = tokio::spawn(voice.serve(
        bus,
        Speaker(
            vec!["Found it. In the camera view, on the left, about 0.8 metres from me.".into()],
            false,
        ),
    ));
    ask.request(["Tell", "me when you see a cup"].join(" "))
        .await
        .unwrap();
    let now = unix_ms();
    tx.send_replace(frame(now, 1));
    tokio::task::yield_now().await;
    assert_eq!(scene.snapshot().visible(now).count(), 2);
    assistant.announce(&say, now).await.unwrap();
    assistant.announce(&say, now + 1).await.unwrap();
    for question in ["What am I holding?", "Scan the kitchen."] {
        ask.request(question.into()).await.unwrap();
    }
    let reply = ask.request("Zeig auf die Tasse".into()).await.unwrap();
    assert!(reply.contains("links") && reply.contains("Laser ist aus"));
    assert_eq!(monitor.read(now).unwrap().marker, Some((0.15, 0.4)));
    assert!(monitor.read(now + 30000).is_none());
    tx.send_replace(frame(now, 2));
    tokio::task::yield_now().await;
    assert!(
        ask.request("Where is my cup?".into())
            .await
            .unwrap()
            .contains("several")
    );
    tx.send_replace(Sight::NoPicture("offline".into()));
    tokio::task::yield_now().await;
    assert!(
        ask.request("Where is my cup?".into())
            .await
            .unwrap()
            .contains("last saw")
    );
    assert_eq!(scene.snapshot().recent(now + 120001).count(), 0);
    drop(ask);
    drop(say);
    brain.await.unwrap().unwrap();
    playback.await.unwrap().unwrap();
    tracking.abort();
}

#[tokio::test]
async fn visit_memory_tutoring_monitor_and_confirmed_forgetting() {
    let bus = Bus::new(1);
    let assistant = Assistant::new(
        Store::default(),
        Some(Monitor::default()),
        None,
        Some("Quietly funny".into()),
        true,
    );
    let (ask, inbox) = commands();
    let task = tokio::spawn(run_assistant(
        bus,
        "K".into(),
        Provider,
        inbox,
        assistant.clone(),
    ));
    for text in [
        "Hey K, remember that Printer is blue.",
        "Pause corrections",
        "Practice German",
        "Der Schlüssel.",
        "Show printer help on my monitor",
    ] {
        ask.request(text.into()).await.unwrap();
    }
    let monitor = assistant.monitor.as_ref().unwrap();
    assert_eq!(monitor.read(unix_ms()).unwrap().text, "A short reply");
    assert_eq!(assistant.store.snapshot().study.score(), (1, 1));
    assert_eq!(assistant.store.snapshot().history.len(), 1);
    ask.request("Forget everything".into()).await.unwrap();
    assert!(
        ask.request("What do you remember?".into())
            .await
            .unwrap()
            .contains("Printer is blue")
    );
    ask.request("Forget everything".into()).await.unwrap();
    ask.request("Confirm deletion".into()).await.unwrap();
    assert!(assistant.store.snapshot().facts.is_empty());
    assert_eq!(assistant.store.snapshot().study.score(), (0, 0));
    assert!(monitor.read(unix_ms()).is_none());
    drop(ask);
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn reminder_retries_after_failed_playback_and_stops_after_success() {
    let bus = Bus::new(1);
    let assistant = Assistant::new(Store::default(), None, None, None, true);
    let (ask, inbox) = commands();
    let task = tokio::spawn(run_assistant(
        bus.clone(),
        "K".into(),
        Provider,
        inbox,
        assistant.clone(),
    ));
    let (say, voice) = commands();
    let speech = tokio::spawn(voice.serve(
        bus,
        Speaker(vec!["Reminder. check the printer".into()], true),
    ));
    ask.request("Remind me in five minutes to check the printer.".into())
        .await
        .unwrap();
    let due = assistant.store.snapshot().reminders[0].due_ms;
    assistant.announce(&say, due - 1).await.unwrap();
    assert!(assistant.announce(&say, due).await.is_err());
    assert!(assistant.store.due(due).is_some());
    assistant.announce(&say, due + 100).await.unwrap();
    assert!(assistant.store.due(due + 100).is_none());
    drop(ask);
    drop(say);
    task.await.unwrap().unwrap();
    speech.await.unwrap().unwrap();
}

#[tokio::test]
async fn stale_voice_match_prompts_once_without_disclosing_the_task() {
    let a = Assistant::default();
    a.store
        .update(|p| {
            p.schedule(memory::Reminder {
                due_ms: 100,
                message: "Reminder. private task".into(),
            })
        })
        .unwrap();
    let (say, voice) = commands();
    let playback = tokio::spawn(voice.serve(
        Bus::new(1),
        Speaker(
            vec![
                "A reminder is due. Speak to me to hear it.".into(),
                "Reminder. private task".into(),
            ],
            false,
        ),
    ));
    a.prompt_for_voice(&say, 100).await.unwrap();
    a.prompt_for_voice(&say, 101).await.unwrap();
    assert!(a.store.due(101).is_some());
    a.announce(&say, 102).await.unwrap();
    assert!(a.store.due(102).is_none());
    drop(say);
    playback.await.unwrap().unwrap();
}
