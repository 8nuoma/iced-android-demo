//! Aligns the Android native library for 16 KiB memory pages.
//!
//! Android 15 can run devices with 16 KiB pages. A native library whose
//! `PT_LOAD` segments are only aligned to 4 KiB cannot be mapped on such a
//! device, and the NDK does not align for us unless the build opts in. The flag
//! has to come from a build script rather than `.cargo/config.toml`, because
//! `cargo apk` passes its own `RUSTFLAGS` and that shadows the config.
//!
//! Verify with `llvm-readelf -l libandroid_demo.so`: every `LOAD` segment must
//! report an alignment of `0x4000` instead of `0x1000`.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    let is_android =
        std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "android");

    if is_android {
        println!("cargo:rustc-link-arg=-Wl,-z,max-page-size=16384");
    }
}
