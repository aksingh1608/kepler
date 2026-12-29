//! Exercise both wrapper branches with SSH and executable stubs, no hardware.
#[test]
fn operator_modes_isolate_serial_and_audio() {
    use std::{fs, os::unix::fs::PermissionsExt, process::Command};
    let dir = std::env::temp_dir().join(format!("vision-{}", std::process::id()));
    let app = dir.join("Kepler/target/release");
    fs::create_dir_all(&app).unwrap();
    fs::create_dir(dir.join(".cargo")).unwrap();
    fs::write(dir.join(".cargo/env"), "").unwrap();
    for file in [dir.join("ssh"), app.join("kepler")] {
        fs::write(&file, "#!/bin/sh\nprintf '%s ' \"$@\"\n").unwrap();
        fs::set_permissions(file, fs::Permissions::from_mode(0o700)).unwrap();
    }
    for mode in ["--vision-local", "--vision-live"] {
        for remote in [false, true] {
            let mut cmd = Command::new("bash");
            cmd.arg("../../scripts/full-test.sh")
                .env("KEPLER_HOST", "invalid.local")
                .env("PATH", format!("{}:/usr/bin:/bin", dir.display()))
                .env("HOME", &dir);
            if remote {
                cmd.arg("--on-jetson");
            }
            let result = cmd.args([mode, "120"]).output().unwrap();
            let out = String::from_utf8(result.stdout).unwrap();
            assert!(result.status.success(), "{out}");
            if remote {
                assert_eq!(out, format!("--companion run 120 {mode} "));
            } else {
                assert!(out.contains(&format!("--on-jetson {mode} 120")));
            }
            assert!(!out.contains("neck-tool") && !out.contains("laser-tool"));
            assert!(!cmd.arg("--full-test").output().unwrap().status.success());
        }
    }
    let source = include_str!("../examples/companion_test.rs");
    assert!(
        source.contains("if no_head {\n        agent = agent.stationary();")
            && source.contains("} else if config.laser.enabled && demo {")
    );
    assert!(source.contains("let result = if no_head {\n                Ok(())"));
    assert!(source.find("if local_only {").unwrap() < source.find("voice::listen(").unwrap());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn no_physical_full_test_or_remote_laser_replay() {
    use std::{fs, os::unix::fs::PermissionsExt, process::Command};
    let dir = std::env::temp_dir().join(format!("pointer-wrapper-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    for file in ["ssh", "cargo"] {
        let path = dir.join(file);
        fs::write(&path, "#!/bin/sh\necho invoked >>\"$HOME/calls\"\nexit 0\n").unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let run = |args: &[&str]| {
        Command::new("bash")
            .arg("../../scripts/full-test.sh")
            .env("KEPLER_HOST", "invalid.local")
            .args(args)
            .env("HOME", &dir)
            .env("PATH", format!("{}:/usr/bin:/bin", dir.display()))
            .output()
            .unwrap()
    };
    for args in [
        &[][..],
        &["8", "30"],
        &["--on-jetson", "8", "30"],
        &["--on-jetson", "--simulate-laser"],
        &["--full-test"],
        &["--no-laser", "--full-test"],
        &["--simulate-laser", "--on-jetson"],
    ] {
        assert_eq!(run(args).status.code(), Some(2), "{args:?}");
    }
    assert!(!dir.join("calls").exists());
    // A renamed or filtered-out replay must never count as a pass.
    assert!(!run(&["--simulate-laser"]).status.success());
    assert_eq!(fs::read_to_string(dir.join("calls")).unwrap(), "invoked\n");
    fs::remove_dir_all(dir).unwrap();
}
