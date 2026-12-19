//! Link what the native transport (`src/remote/native.rs`) calls when the
//! `remote` feature is on: system libcurl on Linux (musl gets a
//! self-built static prefix), CFNetwork on macOS, WinHTTP on Windows.
//!
//! The zig object from `../tiny-net/` is NOT part of Rust builds — it
//! serves the Node/Bun binding (`tiny-net/tiny-net.js`). With the feature
//! off this script does nothing: the shipped binary keeps its
//! zero-dependency, zero-extra-link story and its 350 KB gate.

use std::env;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if env::var_os("CARGO_FEATURE_REMOTE").is_none() {
        return;
    }

    let os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let env_ = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();

    // Per-OS linkage of what the transport calls: libcurl (system dylib
    // on glibc, a self-built static prefix on musl); CFNetwork
    // (CoreFoundation is pulled in transitively, but name both
    // frameworks explicitly); WinHTTP + winsock2 on Windows.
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
            // Order matters: curl -> ssl -> crypto.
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
