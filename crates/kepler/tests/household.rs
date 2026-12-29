//! Offline replay across the same Live schemas, argument parser and Agent as the companion.
use kepler::agent::Agent;
use kepler_core::{
    AxisConfig, BoundingBox, Detection, Detections, Frame, Intrinsics, NeckConfig, OwnerPresence,
    Sight, unix_ms,
};
use kepler_openai::live::{self, LiveEvent};
use memory::Store;
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::sync::watch;

fn fixture(store: Store, owner: Option<watch::Receiver<OwnerPresence>>) -> Agent {
    let axis = |min_deg, max_deg, reversed| AxisConfig {
        center: 2048,
        min_deg,
        max_deg,
        reversed,
    };
    Agent::new(
        NeckConfig {
            device: "fake".into(),
            pan: axis(-90, 90, false),
            tilt: axis(-13, 39, true),
        },
        owner,
        store,
    )
}
fn observe(agent: &Agent, at: u64, label: &str, x: f32) {
    let sight = Sight::Frame(Arc::new(Frame {
        width: 100,
        height: 100,
        rgb: vec![],
        fps: 28.,
        processed_at_ms: at,
        centre_mm: None,
        calibration_depth: None,
        intrinsics: Some(Intrinsics {
            fx: 50.,
            fy: 50.,
            cx: 50.,
            cy: 50.,
        }),
        detections: Detections {
            frame: at,
            captured_at_ms: at,
            objects: vec![Detection {
                label: label.into(),
                bbox: BoundingBox {
                    x0: x - 9.,
                    x1: x + 9.,
                    y0: 40.,
                    y1: 60.,
                },
                confidence: 0.91,
                distance_mm: Some(1100),
            }],
        },
    }));
    agent.select(&sight, None);
}
async fn route(a: &Agent, id: &str, name: &str, args: Value) -> String {
    let packet = json!({"type":"response.event","delegation_id":"outer","event":{"type":"response.output_item.done","item":{"type":"function_call","name":name,"arguments":args.to_string(),"call_id":id}}});
    let LiveEvent::Function {
        call_id,
        name,
        args,
        ..
    } = live::parse_event(&packet.to_string()).unwrap()
    else {
        panic!()
    };
    let g = a.admit(&call_id, &name).unwrap();
    let r = a.call(&name, args.unwrap()).await.unwrap();
    assert!(a.valid(g));
    r
}
#[tokio::test]
async fn restart_review_correct_revoke_and_refuse_unknown_listener() {
    let path = std::env::temp_dir().join(format!("household-{}-{}", std::process::id(), unix_ms()));
    std::fs::create_dir(&path).unwrap();
    let (tx, rx) = watch::channel(OwnerPresence::default());
    for pass in 0..3 {
        let mut a = fixture(Store::open(&path).unwrap(), Some(rx.clone())).stationary();
        a.profile = Some(kepler_core::faces::Owner {
            name: "Sam Green".into(),
            relationship: "builder and owner".into(),
        });
        let _g = a.conversation();
        tx.send_replace(OwnerPresence::default());
        let now = unix_ms();
        observe(&a, now - 30, "person", 50.);
        let r = route(&a, "guest", "who_is_here", json!({})).await;
        assert!(
            r.contains("Sam Green")
                && r.contains("Speaker unknown")
                && !r.contains("likely visible")
        );
        let query = json!({"topic":"spare"});
        assert!(
            !route(&a, "visitor", "recall", query.clone())
                .await
                .contains("drawer")
        );
        let mut p = OwnerPresence::default();
        for t in [now - 610, now - 310, now - 10] {
            p.observe(true, t);
        }
        p.location = Some([0.5, 0.5]);
        tx.send_replace(p);
        let r = route(&a, "alone", "who_is_here", json!({})).await;
        assert!(r.contains("likely visible") && r.contains("Speaker unknown"));
        if pass == 0 {
            route(&a, "store", "remember", json!({"note":"spare in drawer"})).await;
            route(
                &a,
                "alarm",
                "set_reminder",
                json!({"text":"tea","when":"+50"}),
            )
            .await;
        }
        let review = route(
            &a,
            "list",
            "manage",
            json!({"action":"review","name":"-","value":"-"}),
        )
        .await;
        assert_eq!(review.contains("spare in drawer"), pass < 2);
        assert_eq!(review.contains("tea"), pass < 2);
        if pass == 1 {
            for (action, name, value) in [
                ("correct_note", "spare in drawer", "spare on desk"),
                ("forget_note", "spare on desk", "-"),
                ("forget_reminder", "tea", "-"),
            ] {
                route(
                    &a,
                    action,
                    "manage",
                    json!({"action":action,"name":name,"value":value}),
                )
                .await;
            }
        }
        assert!(a.store.snapshot().history.is_empty());
    }
    std::fs::remove_dir_all(path).unwrap();
}
