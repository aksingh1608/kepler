//! With the `jetson` feature, embeds the Orbbec SDK library folder as an
//! rpath so the binary finds `libOrbbecSDK.so` without `LD_LIBRARY_PATH`.
//! (The eyes crate's build script can only do this for its own examples.)

fn main() {
    println!("cargo:rerun-if-env-changed=OB_SDK_ROOT");
    // The robot has both TRT 10 and 11. Its cached C++ wrapper was built
    // with 10.16.2. Honour the local linker directory for test targets too,
    // where a cargo rustc -- -L argument on the example has no effect.
    if std::env::var_os("CARGO_FEATURE_JETSON").is_some()
        || std::env::var_os("CARGO_FEATURE_VIDEO_PROOF").is_some()
    {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/trt-10.16.2");
        let lib = dir.join("libnvinfer.so");
        if dir.is_dir() {
            println!("cargo:rerun-if-changed={}", lib.display());
            let path = lib.canonicalize().expect("broken local TensorRT link");
            assert!(
                path.ends_with("libnvinfer.so.10.16.2"),
                "unexpected TensorRT link target"
            );
            println!("cargo:rustc-link-search=native={}", dir.display());
        }
    }
    if std::env::var_os("CARGO_FEATURE_JETSON").is_none() {
        return;
    }
    // Same default as the orbbec-sys crate.
    let root = std::env::var("OB_SDK_ROOT").unwrap_or_else(|_| "/usr/local".to_string());
    println!("cargo:rustc-link-arg-bins=-Wl,-rpath,{root}/lib");
}
