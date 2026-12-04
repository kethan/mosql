//! `mosql-file` — zero-dependency (`std`-free, alloc only) companion library for
//! the `mosql` ecosystem: a MongoDB-compatible query, CRUD and aggregation
//! engine for flat files (`.ndjson`, `.json`, `.csv`, `.tsv`, `.txt`).
//!
//! The crate is `#![no_std]` so the shipped binary stays well below 300 KB:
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
//! * [`engine`]  — query filters, `$expr`, updates, aggregation stages
//! * [`store`]   — database-directory / single-file resolution + executor
//! * [`stdio`]   — persistent `--stdio` JSON-RPC loop

#![no_std]
#![forbid(unsafe_op_in_unsafe_fn)]

extern crate alloc;

// Unit tests and integration tests link `std` (which supplies the panic
// handler and entry glue); release builds rely on `sys::runtime` instead.
#[cfg(any(test, feature = "std-panic"))]
extern crate std;

pub mod cli;
pub mod codec;
pub mod engine;
pub mod json;
pub mod pattern;
pub mod stdio;
pub mod store;
pub mod sys;
