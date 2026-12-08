//! Links the static libsndfile/libsamplerate that android/native/build-deps.sh
//! builds for the target being compiled.
use std::{env, path::PathBuf};

fn main() {
    let target = env::var("TARGET").unwrap_or_default();
    if !target.contains("android") {
        return;
    }
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let lib = manifest
        .join("../../android/native/prefix")
        .join(&target)
        .join("lib");
    println!("cargo:rerun-if-changed={}", lib.display());
    println!("cargo:rustc-link-search=native={}", lib.display());
}
