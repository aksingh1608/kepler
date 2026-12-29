//! Exercise the operator entry point with a private HOME and fake SSH,
//! binaries and process checks. No physical commands leave the fixture.
use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command};

fn write(path: &Path, text: &str) {
    fs::write(path, text).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

#[test]
fn operator_modes_check_before_motion_and_stop_on_incomplete_evidence() {
    let home = std::env::temp_dir().join(format!("kepler-demo-{}", std::process::id()));
    fs::create_dir(&home).unwrap();
    let project = home.join("Kepler");
    let app = project.join("target/release");
    for dir in [
        home.join(".cargo"),
        project.join("scripts"),
        project.join("config"),
        project.join("research/challenges"),
        app.join("examples"),
    ] {
        fs::create_dir_all(dir).unwrap();
    }
    fs::write(home.join(".cargo/env"), "").unwrap();
    fs::write(project.join("config/kepler.toml"), "").unwrap();
    for script in [
        "full-test.sh",
        "companion-demo.sh",
        "demo-stop.sh",
        "jetson-host.sh",
    ] {
        write(
            &project.join("scripts").join(script),
            &fs::read_to_string(format!("../../scripts/{script}")).unwrap(),
        );
    }
    write(
        &home.join("ssh"),
        r#"#!/bin/bash
case "${!#}" in
    "sh -s -- full") echo "$STOP_REPLY"; exit 0 ;;
    'cd ~/Kepler && exec scripts/full-test.sh --on-jetson '*|'cd ~/Kepler && KEPLER_CHALLENGES='*)
        exec bash -c "${!#}" ;;
    *) exit 88 ;;
esac
"#,
    );
    write(
        &home.join("git"),
        "#!/bin/bash\nif [[ $1 == rev-parse ]]; then printf '%040d\\n' 0; fi\n",
    );
    for cmd in ["pgrep", "fuser", "systemctl", "arecord", "aplay"] {
        write(&home.join(cmd), "#!/bin/sh\nexit 1\n");
    }
    write(&home.join("sleep"), "#!/bin/sh\nexec /bin/sleep 0.02\n");
    write(
        &app.join("kepler"),
        r#"#!/bin/sh
echo "$*" >>"$HOME/calls"
case "$1" in
    --check-companion)
        if [ "$RGBD" = saved ]; then echo 'Laser calibration saved.'; fi
        exit "$CHECK" ;;
    --check-devices|--summary) exit 0 ;;
    --torque-status) exit 0 ;;
    --run-status) exit "$RELEASE" ;;
    --companion)
        echo 'Head: waiting'
        echo 'Live voice ready.'
        echo 'FEATURE pose_model ok 0 loaded'
        echo 'FEATURE matcher ok 0 loaded'
        echo 'FEATURE preview ok 0 available'
        if [ "$RGBD" = fail ]; then echo "FEATURE perception failed 0 camera"; fi
        if [ "$RGBD" != no ]; then echo 'FEATURE perception ok 12 fresh-colour-depth-scene'; fi
        /bin/sleep .35
        if [ "$RGBD" = late ]; then echo "FEATURE perception failed 0 camera"; fi
        /bin/sleep .3 ;;
    *) exit 90 ;;
esac
"#,
    );
    write(
        &app.join("neck-tool"),
        r#"#!/bin/sh
echo "neck $*" >>"$HOME/calls"
echo "scanned IDs 1..=2: $COUNT answered"
"#,
    );
    write(
        &app.join("examples/laser_calibrate"),
        r#"#!/bin/sh
echo "preview $*" >>"$HOME/calls"
if [ "$*" != --check-view ]; then
 echo "LASER connection attempt"
 echo "LASER controller verified OFF"
 if [ "$RGBD" = skip ]; then echo "CALIBRATION safe fallback: unusable fit"; exit 1; fi
 echo valid >"$KEPLER_RUN_DIR/calibrated"
fi
"#,
    );
    for file in ["laser-tool", "examples/companion_test"] {
        write(&app.join(file), "#!/bin/sh\nexit 88\n");
    }
    for file in [
        "kepler",
        "neck-tool",
        "laser-tool",
        "examples/companion_test",
        "examples/laser_calibrate",
    ] {
        let hash = Command::new("sha256sum")
            .arg(app.join(file))
            .output()
            .unwrap();
        fs::write(
            app.join(format!("{file}.build-id")),
            format!(
                "{:040} {}",
                0,
                std::str::from_utf8(&hash.stdout)
                    .unwrap()
                    .split_whitespace()
                    .next()
                    .unwrap()
            ),
        )
        .unwrap();
    }
    let invoke =
        |args: &[&str], check: &str, count: &str, rgbd: &str, release: &str, stop: &str| {
            let calls = home.join("calls");
            fs::write(&calls, "").unwrap();
            let r = Command::new(project.join("scripts/companion-demo.sh"))
                .env_clear()
                .env("PATH", format!("{}:/usr/bin:/bin", home.display()))
                .env("HOME", &home)
                .env("KEPLER_HOST", "invalid.local")
                .env("COUNT", count)
                .env("CHECK", check)
                .env("RGBD", rgbd)
                .env("RELEASE", release)
                .env("STOP_REPLY", stop)
                .args(args)
                .output()
                .unwrap();
            (
                r.status.success(),
                fs::read_to_string(calls).unwrap(),
                format!(
                    "{}{}",
                    String::from_utf8_lossy(&r.stdout),
                    String::from_utf8_lossy(&r.stderr)
                ),
            )
        };
    for args in [
        &["--run", "--laser"][..],
        &["--check", "--run"],
        &["--flash"],
    ] {
        let (ok, calls, _) = invoke(args, "0", "2", "yes", "0", "");
        assert!(!ok && calls.is_empty());
    }
    let (ok, calls, log) = invoke(&["--check"], "0", "2", "yes", "0", "");
    assert!(ok, "{log}");
    assert_eq!(calls, "--check-companion\n");
    let (ok, calls, log) = invoke(&[], "0", "2", "saved", "0", "");
    assert!(ok && log.contains("saved laser calibration"), "{log}");
    assert!(!calls.contains("--watch-wires"), "{calls}");
    assert!(
        calls.contains("--companion run 3600 --pan-deg 90 --supervised"),
        "{calls}"
    );
    // The test mode is the same run with a list. Other paths are refused.
    fs::write(project.join("research/challenges/robot.json"), "{}").unwrap();
    let (ok, calls, log) = invoke(&["--test"], "0", "2", "saved", "0", "");
    assert!(ok, "{log}");
    assert!(
        calls.contains("--supervised --challenges research/challenges/robot.json"),
        "{calls}"
    );
    for list in [
        "../x.json",
        "research/challenges/none.json",
        "research/challenges/a;b.json",
    ] {
        let (ok, calls, _) = invoke(&["--test", list], "0", "2", "saved", "0", "");
        assert!(!ok && calls.is_empty(), "{list}");
    }
    let run = |check, count, depth, release| invoke(&["--run"], check, count, depth, release, "");
    let (ok, calls, _) = run("1", "2", "yes", "0");
    assert!(!ok && !calls.contains("neck "));
    for (count, reason) in [("0", "Neither servo"), ("1", "Only one servo")] {
        let (ok, calls, log) = run("0", count, "yes", "0");
        assert!(!ok && log.contains(reason), "{log}");
        assert!(!calls.contains("--companion run") && !calls.contains("preview"));
    }
    for (depth, release) in [("yes", "0"), ("no", "0"), ("yes", "1")] {
        let (ok, calls, log) = run("0", "2", depth, release);
        assert_eq!(ok, depth == "yes" && release == "0", "{log}");
        assert_eq!(log.contains("Companion ready."), depth == "yes", "{log}");
        assert!(
            calls.contains("--companion run 3600 --pan-deg 90 --supervised"),
            "{calls}"
        );
    }
    for failure in ["fail", "late"] {
        let (ok, _, log) = run("0", "2", failure, "0");
        assert!(!ok, "{log}");
    }
    let (ok, calls, log) = invoke(&["--run", "6", "60"], "0", "2", "skip", "0", "");
    assert!(
        ok && calls.contains("--companion run 360 --pan-deg 60 --full-test-no-laser"),
        "{log}"
    );
    let (ok, calls, log) = invoke(&["--calibrate"], "0", "2", "yes", "0", "");
    assert!(ok && !calls.contains("--companion run"), "{log}");
    fs::write(app.join("neck-tool.build-id"), "wrong").unwrap();
    let (ok, calls, log) = run("0", "2", "yes", "0");
    assert!(!ok && calls.is_empty() && log.contains("mismatch"), "{log}");
    for (reply, expected) in [
        ("", false),
        ("ok", false),
        ("Head was never armed in this run", false),
        (
            "Torque off confirmed on both servos.\nLaser controller OFF confirmed. Optical output unmeasured.",
            true,
        ),
        (
            "Parked: pan 2050 tilt 2070, torque off on both servos.\nLaser not opened. Physical state unverified.",
            true,
        ),
    ] {
        let (ok, calls, log) = invoke(&["--stop"], "1", "0", "no", "1", reply);
        assert_eq!(ok, expected, "{log}");
        assert!(calls.is_empty());
    }
    fs::remove_dir_all(home).unwrap();
}
