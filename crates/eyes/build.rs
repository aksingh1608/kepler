//! With the `orbbec` feature, embeds the Orbbec SDK library folder as an rpath
//! so the examples and test binaries find `libOrbbecSDK.so` without
//! `LD_LIBRARY_PATH`.

fn main() {
    println!("cargo:rerun-if-env-changed=OB_SDK_ROOT");
    if std::env::var_os("CARGO_FEATURE_ORBBEC").is_none() {
        return;
    }
    // Same default as the orbbec-sys crate.
    let root = std::env::var("OB_SDK_ROOT").unwrap_or_else(|_| "/usr/local".to_string());
    println!("cargo:rustc-link-arg=-Wl,-rpath,{root}/lib");
}
