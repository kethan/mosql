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
    let arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let env_ = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if env_ == "musl" {
        // The object itself is portable, but linking needs a musl-built
        // libcurl.a (the runner's dev package is glibc) — not vendored yet.
        panic!("--features remote is not supported on musl (needs a static musl libcurl)");
    }
    let obj_name = match (os.as_str(), arch.as_str()) {
        ("linux", "x86_64") => "tiny_net_linux.o",
        ("linux", "aarch64") => "tiny_net_linux_arm.o",
        ("macos", "aarch64") => "tiny_net_mac.o",
        ("macos", "x86_64") => "tiny_net_mac_x64.o",
        // P1: packaged for completeness; the MSVC toolchain has no `ar`, so a
        // `--features remote` build on Windows needs llvm-ar on PATH, and the
        // mingw object's `___chkstk_ms` needs the mingw runtime (ship Windows
        // remote via a windows-gnu build or an MSVC-target object).
        ("windows", _) => "tiny_net_win.o",
        (os, arch) => panic!("--features remote is not supported on '{}/{}'", os, arch),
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
    // Per-OS linkage of what the object actually calls: the linux objects
    // use libcurl; the macOS objects speak CFNetwork (CoreFoundation is
    // pulled in transitively, but name both frameworks explicitly); the
    // windows object uses WinHTTP + winsock2 (still gated behind the
    // mingw-runtime follow-up above).
    match os.as_str() {
        "linux" => println!("cargo:rustc-link-lib=curl"),
        "macos" => {
            println!("cargo:rustc-link-lib=framework=CoreFoundation");
            println!("cargo:rustc-link-lib=framework=CFNetwork");
        }
        "windows" => {
            println!("cargo:rustc-link-lib=ws2_32");
            println!("cargo:rustc-link-lib=winhttp");
        }
        _ => {}
    }
}
