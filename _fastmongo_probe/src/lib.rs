//! Feasibility probe for `fastmongo`.
//!
//! This is not the product; it is the smallest crate that exercises the parts
//! of the spec whose feasibility is actually in question: a hand-written JSON
//! parser, a schemaless columnar store with 1024-bit masks, a crash-safe WAL +
//! atomic compaction, and a POSIX flock. Numbers from `bench` and `size` are
//! what the feasibility verdict cites.

pub mod columns;
pub mod engine;
pub mod json;
pub mod lock;
pub mod store;
pub mod wal;
