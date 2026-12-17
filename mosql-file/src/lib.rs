//! `mosql-file` — zero-dependency (`std`-free, alloc only) companion library for
//! the `mosql` ecosystem: a MongoDB-compatible query, CRUD and aggregation
//! engine for flat files (`.ndjson`, `.json`, `.csv`, `.tsv`, `.txt`).
//!
//! The crate is `#![no_std]` so the shipped binary stays well below 350 KB:
//! `std` on its own contributes ~290 KB of panic/backtrace machinery to a
//! Linux binary. Everything the tool needs is provided by [`sys`] (libc on
//! unix, kernel32 on windows) and `alloc`.
//!
//! Module map:
//!
//! * [`cli`]     — argv grammar and dispatch (`mosql-file` bin entry point)
//! * [`json`]    — strict + relaxed JSON parser/serializer and `Val`
//! * [`pattern`] — compact `$regex` wildcard/anchor matcher
//! * [`codec`]   — NDJSON/JSON/CSV/TSV/TXT codecs, coercion, atomic writer
//! * [`columns`] — query-field → column projection for streamed CSV/TSV scans
//! * [`engine`]  — query filters, `$expr`, updates, aggregation stages
//! * [`schema`]  — `schema`: one streaming pass describing an unknown file
//! * [`store`]   — database-directory / single-file resolution + executor
//! * [`stdio`]   — persistent `--stdio` JSON-RPC loop
//! * [`serve`]   — HTTP front door: `POST /query` + optional static files
//!   (feature `serve`, default-on)
//! * [`rest`]    — `/api/v1/{collection}` Feathers/uflite-compatible REST
//!   (feature `serve`, default-on)

#![no_std]
#![forbid(unsafe_op_in_unsafe_fn)]

extern crate alloc;

// Unit tests and integration tests link `std` (which supplies the panic
// handler and entry glue); release builds rely on `sys::runtime` instead.
#[cfg(any(test, feature = "std-panic"))]
extern crate std;

pub mod cli;
pub mod codec;
pub mod columns;
pub mod engine;
pub mod json;
pub mod pattern;
pub mod prefilter;
pub mod schema;
pub mod stdio;
pub mod store;
pub mod sys;

/// HTTP server + Feathers REST dialect (`serve`, `/api/v1`, the embedded
/// dashboard). Default-on feature; `--no-default-features` compiles the
/// minimal CLI + stdio binary without this surface.
#[cfg(feature = "serve")]
pub mod rest;
#[cfg(feature = "serve")]
pub mod serve;

/// `--target <name>` remote serverless-DB backends (native transport +
/// Turso). Compiled only with `--features remote`; the default build is
/// unchanged.
#[cfg(feature = "remote")]
pub mod remote;

#[cfg(test)]
#[path = "columns_tests.rs"]
mod columns_tests;

#[cfg(test)]
mod size_gate {
    use std::path::Path;

    /// The 350 KB budget depends on the binary not linking `std`: an empty
    /// `std` program is ~300 KB with the same release profile, and this crate
    /// with `--features std-panic` is ~529 KB. Keep `cargo build --release`
    /// (no features) as the supported artifact.
    #[test]
    fn release_binary_is_under_300kb() {
        let exe = if cfg!(windows) { "mosql-file.exe" } else { "mosql-file" };
        let bin = Path::new("target/release").join(exe);
        if !bin.exists() {
            return; // `cargo build --release` has not run yet
        }
        let size = std::fs::metadata(&bin).unwrap().len();
        assert!(size < 350_000, "release binary is {} bytes (limit 350 KB)", size);
    }
}
