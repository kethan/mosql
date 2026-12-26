//! fastmongo — embedded, crash-safe, single-file document database.
//!
//! See `SPEC.md` in this directory for the normative contract. This crate is
//! the v0.1 skeleton: modules are stubs with their public shapes and error
//! types in place, so the spec's gates (deps, size, lints) are testable from
//! day one.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::indexing_slicing)]

pub mod columns;
pub mod engine;
pub mod index;
pub mod json;
pub mod lock;
pub mod store;
pub mod tx;
pub mod wal;

use std::fmt;
use std::path::PathBuf;

/// Every failure mode the database can report. There is deliberately no
/// `Panic` variant: external input and disk bytes never reach a panic path
/// (SPEC §2 C3).
#[derive(Debug)]
pub enum DbError {
    Io(std::io::Error),
    /// Header or snapshot failed validation: fatal, the file is unusable.
    Corrupt(String),
    /// Another process (or handle) holds the sidecar flock.
    DatabaseLocked { path: PathBuf },
    /// `_id` already present among live rows (SPEC §3.5).
    DuplicateId(String),
    /// `updateOne`/`deleteOne` matched nothing.
    NotFound(String),
    /// Filter cannot be compiled (e.g. empty `$and`).
    InvalidFilter(String),
    /// Stage order/combination the v1 engine does not execute (SPEC §5.4).
    UnsupportedPipeline(String),
    /// Nested object / array / oversized field: v1 rejects at insert time.
    UnsupportedField(String),
    /// A field's type changed; the value is stored as null (SPEC §3.1).
    TypeConflict { field: String },
}

impl fmt::Display for DbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DbError::Io(e) => write!(f, "io: {}", e),
            DbError::Corrupt(m) => write!(f, "corrupt database: {}", m),
            DbError::DatabaseLocked { path } => {
                write!(f, "DatabaseLocked: {} is held by another writer", path.display())
            }
            DbError::DuplicateId(id) => write!(f, "duplicate _id: {}", id),
            DbError::NotFound(id) => write!(f, "not found: {}", id),
            DbError::InvalidFilter(m) => write!(f, "invalid filter: {}", m),
            DbError::UnsupportedPipeline(m) => write!(f, "unsupported pipeline: {}", m),
            DbError::UnsupportedField(m) => write!(f, "unsupported field: {}", m),
            DbError::TypeConflict { field } => {
                write!(f, "type conflict on field {}: stored as null", field)
            }
        }
    }
}

impl std::error::Error for DbError {}

impl From<std::io::Error> for DbError {
    fn from(e: std::io::Error) -> DbError {
        DbError::Io(e)
    }
}
