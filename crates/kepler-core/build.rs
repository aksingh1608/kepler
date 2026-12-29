use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}
fn main() {
    for file in ["HEAD", "refs/heads"] {
        println!("cargo:rerun-if-changed=../../.git/{file}");
    }
    for path in [
        "../../Cargo.lock",
        "../../Cargo.toml",
        "../../crates",
        "../../scripts",
    ] {
        println!("cargo:rerun-if-changed={path}");
    }
    let id = git(&["rev-parse", "HEAD"])
        .filter(|_| git(&["status", "--porcelain", "--untracked-files=no"]).as_deref() == Some(""))
        .unwrap_or_else(|| "unversioned".into());
    println!("cargo:rustc-env=KEPLER_BUILD_ID={id}");
}
