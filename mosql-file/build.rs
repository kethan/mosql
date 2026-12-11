//! Link the prebuilt tiny-net object (C-ABI HTTPS client) when the `remote`
//! feature is on.
//!
//! The objects live in `../tiny-net/dist/` (rebuilt by `tiny-net/build.sh`)
//! and are committed because CI has no Zig. Only the active target's object
//! is packaged into a static archive, plus the system libcurl it calls into.
//! With the feature off this script does nothing: the shipped binary keeps
//! its zero-dependency, zero-extra-link story and its 350 KB gate.

use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if env::var_os("CARGO_FEATURE_REMOTE").is_none() {
        return;
    }

    let os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let obj_name = match os.as_str() {
        "linux" => "tiny_net_linux.o",
        "macos" => "tiny_net_mac.o",
        // P1: packaged for completeness; the MSVC toolchain has no `ar`, so a
        // `--features remote` build on Windows needs llvm-ar on PATH.
        "windows" => "tiny_net_win.o",
        other => panic!("--features remote is not supported on '{}'", other),
    };

    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let obj = manifest.join("../tiny-net/dist").join(obj_name);
    println!("cargo:rerun-if-changed={}", obj.display());
    assert!(
        obj.exists(),
        "missing {} — run tiny-net/build.sh to rebuild the tiny-net objects",
        obj.display()
    );

    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let archive = out.join("libtiny_net.a");
    let _ = std::fs::remove_file(&archive);
    let status = Command::new("ar")
        .arg("crs")
        .arg(&archive)
        .arg(&obj)
        .status()
        .expect("failed to run `ar` (needed to package the tiny-net object)");
    assert!(status.success(), "`ar` failed packaging {}", obj.display());

    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=tiny_net");
    println!("cargo:rustc-link-lib=curl");
}
