//! Shared helpers for the nanobase tests.
//!
//! Each `tests/*.rs` is its own crate, so this is included with
//! `mod common;` and may leave helpers unused.
//!
//! The generator and the schema validator are here, because they do not
//! need the platform: a document is a document in every edition. The
//! platform helpers are behind the `native` feature, because the
//! serverless edition has no API to talk to.

#![allow(dead_code)]

pub mod gen;
pub mod schema;

#[cfg(feature = "native")]
pub mod platform;
