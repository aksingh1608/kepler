//! Exercise the real shell wait loop with only a slow stub child.
#[cfg(target_os = "linux")]
#[test]
fn repeated_group_interrupt_and_stop_wait_for_late_release() {
    use std::{
        io::{BufRead, BufReader},
        os::unix::process::CommandExt,
        process::{Command, Stdio},
    };
    let script = include_str!("../../../scripts/full-test.sh");
    let functions =
        &script[script.find("wait_for_phase(){").unwrap()..script.find("finish(){").unwrap()];
    for group in [true, false] {
        let mut wrapper = Command::new("bash")
            .args([
                "-c",
                &format!(
                    r#"
set -eu
{functions}
trap interrupt HUP INT TERM
setsid env --default-signal=INT,HUP,TERM bash -c '
trap "trap \"\" INT HUP TERM; echo parking; sleep 0.2; echo released; exit 0" INT
echo armed
sleep 0.05
while true; do sleep 0.05; done' &
child=$!
wait_for_phase
echo summary
"#
                ),
            ])
            .process_group(0)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut out = BufReader::new(wrapper.stdout.take().unwrap()).lines();
        assert_eq!(out.next().unwrap().unwrap(), "armed");
        let pid = wrapper.id();
        let send = || {
            assert!(
                Command::new("kill")
                    .args([
                        if group { "-INT" } else { "-TERM" },
                        "--",
                        &if group {
                            format!("-{pid}")
                        } else {
                            pid.to_string()
                        }
                    ])
                    .status()
                    .unwrap()
                    .success()
            )
        };
        send();
        assert_eq!(out.next().unwrap().unwrap(), "parking");
        send();
        std::thread::sleep(std::time::Duration::from_millis(30));
        send();
        assert_eq!(out.next().unwrap().unwrap(), "released");
        assert_eq!(out.next().unwrap().unwrap(), "summary");
        assert!(wrapper.wait().unwrap().success());
    }
}

#[cfg(target_os = "linux")]
#[test]
fn actual_stop_script_waits_for_mock_wrapper_and_requires_verified_evidence() {
    use std::{
        fs,
        io::{BufRead, BufReader},
        os::unix::fs::PermissionsExt,
        process::{Command, Stdio},
    };
    let home = std::env::temp_dir().join(format!("stop-{}", std::process::id()));
    fs::create_dir(&home).unwrap();
    fs::create_dir(home.join(".cargo")).unwrap();
    fs::write(home.join(".cargo/env"), "").unwrap();
    fs::create_dir_all(home.join("Kepler/target/release")).unwrap();
    // SSH runs only the embedded shell in the isolated fake home.
    fs::write(home.join("ssh"), "#!/bin/sh\nexec sh -s\n").unwrap();
    fs::set_permissions(home.join("ssh"), fs::Permissions::from_mode(0o700)).unwrap();
    fs::hard_link(
        env!("CARGO_BIN_EXE_kepler"),
        home.join("Kepler/target/release/kepler"),
    )
    .or_else(|_| {
        fs::copy(
            env!("CARGO_BIN_EXE_kepler"),
            home.join("Kepler/target/release/kepler"),
        )
        .map(|_| ())
    })
    .unwrap();
    for mode in ["ok", "missing", "replaced", "partial", "cut"] {
        let verified = mode == "ok";
        let mut p = Command::new("bash")
            .args([
                "-c",
                r#"
exec 9>"$HOME/.kepler.lock"
id=123456abcdef
dir="$HOME/.kepler-runs/$id"
mkdir -p "$dir"
log="$dir/run.log"
printf 'RUN %s BEGIN\nFEATURE idle ok 0\nHEAD arm attempt\n' "$id" >"$log"
echo $$ "$id" "$(stat -Lc '%d:%i' "$log")" >"$HOME/.kepler-full-test"
end(){
 sleep .1
 echo "HEAD release verified" >"$HOME/companion.log"
 if test "$MODE" != missing; then echo "HEAD release verified" >>"$log"; fi
 if test "$MODE" != partial; then echo "RUN $id END" >>"$log"; fi
 if test "$MODE" = replaced; then mv "$log" "$log.old"; cp "$log.old" "$log"; fi
 sha256sum "$log" >"$dir/complete"
 if test "$MODE" = cut; then : >"$log"; fi
 exit 0
}
trap end TERM
echo ready
for i in {1..100}; do sleep .05; done
"#,
                "fake",
                "--on-jetson",
            ])
            .env("HOME", &home)
            .env("MODE", mode)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        assert_eq!(
            BufReader::new(p.stdout.take().unwrap())
                .lines()
                .next()
                .unwrap()
                .unwrap(),
            "ready"
        );
        let s = Command::new("sh")
            .arg("../../scripts/demo-stop.sh")
            .env("PATH", format!("{}:/usr/bin:/bin", home.display()))
            .env("HOME", &home)
            .env("KEPLER_HOST", "invalid.local")
            .spawn()
            .unwrap();
        assert!(p.wait().unwrap().success());
        assert_eq!(s.wait_with_output().unwrap().status.success(), verified);
    }
    fs::remove_dir_all(&home).unwrap();
}
