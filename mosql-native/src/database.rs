//! The database boundary: the one thing the three native variants share.
//!
//! The core never names a database. It asks for one through [`Database`],
//! which is a single operation — run a statement, read what it produced —
//! and the variant answers: `rusqlite` for SQLite, `tokio-postgres` for
//! PostgreSQL, `mysql_async` for MySQL.
//!
//! The trait is deliberately small. The statements are built by
//! `better_auth_core::sql` for the dialect the driver reports, so the
//! differences between the three databases are settled before a statement
//! reaches here, and the driver only has to know how to run one.

use std::future::Future;
use std::pin::Pin;

use mosql_core::driver::{DbError, Dialect, QueryResult, SqlValue};

/// A future the caller owns.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// A database the engine can talk to.
///
/// The statements arrive ready to run: they are built for the dialect the
/// driver reports, with the placeholders that dialect numbers its
/// parameters with.
pub trait Database: Send + Sync {
    /// The dialect this database speaks.
    fn dialect(&self) -> Dialect;

    /// Run one statement, and read back what it produced.
    ///
    /// A statement that changes rows reports how many it changed; a
    /// statement that reads rows reports the columns and the values.
    fn execute<'a>(
        &'a self,
        sql: &'a str,
        params: &'a [SqlValue],
    ) -> BoxFuture<'a, Result<QueryResult, DbError>>;
}
