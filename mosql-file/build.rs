//! Link the prebuilt tiny-net object (C-ABI HTTPS client) when the `remote`
//! feature is on.
//!
//! The objects live in `../tiny-net/dist/` (rebuilt by `tiny-net/build.sh`)
//! and are committed because CI has no Zig. Only the active target's object
//! is packaged into a static archive, plus the libcurl it calls into (the
//! system one on glibc/macOS, a self-built static prefix on musl).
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
    // msvc's rustc looks for `{name}.lib`, unix for `lib{name}.a` — same
    // COFF archive either way (link.exe reads the `!<arch>` format too).
    let archive = out.join(if os == "windows" { "tiny_net.lib" } else { "libtiny_net.a" });
    let _ = std::fs::remove_file(&archive);
    // `ar` exists on unix toolchains; MSVC images ship `llvm-ar` (on PATH
    // there, with the absolute path as a belt-and-braces fallback).
    let ar_tools: &[&str] = if os == "windows" {
        &["llvm-ar", "ar", r"C:\Program Files\LLVM\bin\llvm-ar.exe"]
    } else {
        &["ar", "llvm-ar"]
    };
    let mut packaged = false;
    let mut last_err = String::new();
    for tool in ar_tools {
        match Command::new(tool)
            .arg("crs")
            .arg(&archive)
            .arg(&obj)
            .status()
        {
            Ok(st) if st.success() => {
                packaged = true;
                break;
            }
            Ok(st) => last_err = format!("`{}` exited with {}", tool, st),
            Err(e) => last_err = format!("`{}`: {}", tool, e),
        }
    }
    assert!(
        packaged,
        "could not package {} ({})",
        obj.display(),
        last_err
    );

    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=tiny_net");
    // Per-OS linkage of what the object actually calls: the linux objects
    // use libcurl (system dylib on glibc, a self-built static prefix on
    // musl); the macOS objects speak CFNetwork (CoreFoundation is pulled in
    // transitively, but name both frameworks explicitly); the windows object
    // uses WinHTTP + winsock2.
    match (os.as_str(), env_.as_str()) {
        ("linux", "musl") => {
            // Static musl cannot use the runner's glibc libcurl; scripts/
            // build-musl-curl.sh builds OpenSSL+libcurl with zig cc into
            // this prefix (CI caches it on that script's hash).
            println!("cargo:rerun-if-env-changed=MOSQL_CURL_MUSL");
            let root = env::var("MOSQL_CURL_MUSL").unwrap_or_else(|_| {
                panic!(
                    "--features remote on musl needs a static musl libcurl — \
                     run mosql-file/scripts/build-musl-curl.sh and set \
                     MOSQL_CURL_MUSL to its prefix"
                )
            });
            println!("cargo:rustc-link-search=native={}/lib", root);
            // Order matters: tiny_net (above) -> curl -> ssl -> crypto.
            println!("cargo:rustc-link-lib=static=curl");
            println!("cargo:rustc-link-lib=static=ssl");
            println!("cargo:rustc-link-lib=static=crypto");
            println!("cargo:rustc-link-lib=dylib=pthread");
            println!("cargo:rustc-link-lib=dylib=m");
        }
        ("linux", _) => println!("cargo:rustc-link-lib=curl"),
        ("macos", _) => {
            println!("cargo:rustc-link-lib=framework=CoreFoundation");
            println!("cargo:rustc-link-lib=framework=CFNetwork");
        }
        ("windows", _) => {
            println!("cargo:rustc-link-lib=ws2_32");
            println!("cargo:rustc-link-lib=winhttp");
        }
        _ => {}
    }
}
