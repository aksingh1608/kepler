//! Optional data check. The wrapper tests use synthetic files on every checkout.
#[test]
fn local_challenge_lists_and_pictures() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../research/challenges");
    if !dir.exists() {
        eprintln!("Skipping optional challenge data check");
        return;
    }
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|s| s != "json") {
            continue;
        }
        let list: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        for case in list["challenges"].as_array().unwrap() {
            assert!(case["turns"].is_array());
            if let Some(view) = case["view"].as_str().filter(|v| v.ends_with(".jpg")) {
                assert!(!view.contains('/') && dir.join(view).is_file());
            }
        }
    }
}
