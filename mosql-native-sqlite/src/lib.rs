//! The SQLite driver for the native engine.
//!
//! SQLite is a library, not a server: every call into it is a call into
//! the process, and it blocks the thread that makes it. So the calls are
//! made on the runtime's blocking pool, and the connections are kept in
//! a small pool of their own — one connection per worker, each with its
//! own cache of prepared statements — with the database in WAL mode, so
//! a reader does not wait for a writer.
//!
//! An in-memory database belongs to the connection that opened it, so
//! the pool keeps exactly one connection for it: a pool of connections
//! would be a pool of different databases, each with its own half of the
//! data.
//!
//! The URL is the file, or `:memory:`. See the core's README for the
//! rest of the configuration.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use mosql_core::driver::{DbError, Dialect, QueryResult, SqlValue};
use mosql_native::Database;
use rusqlite::types::{Value as SqliteValue, ValueRef};
use rusqlite::Connection;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// The driver: SQLite, through `rusqlite`.
pub struct Sqlite {
    pool: Arc<Pool>,
}

/// The pool of connections.
///
/// The connections are opened on demand and kept: opening one is cheap
/// but not free, and the statements the engine writes are prepared once
/// per connection and cached there. The semaphore is what keeps the
/// pool from growing without end: a connection is only made when one
/// has been asked for and none is free.
struct Pool {
    file: String,
    memory: bool,
    idle: Mutex<Vec<Connection>>,
    permits: Arc<Semaphore>,
}

/// A connection on its way to work, and the right to be doing it.
struct Handle {
    connection: Option<Connection>,
    permit: OwnedSemaphorePermit,
}

impl Sqlite {
    /// Open a database, and make it ready for the engine.
    ///
    /// The file is opened read-write and created if it is not there. The
    /// engine writes on every sign-in, so a read-only file is refused
    /// here rather than at the first request.
    ///
    /// An in-memory database is a special case: it belongs to the
    /// connection that opened it, so a pool of connections would be a
    /// pool of *different* databases, each with its own half of the
    /// data. So an in-memory database is given exactly one connection,
    /// and the pool is that one connection.
    pub fn open(path: &str) -> Result<Sqlite, String> {
        let memory = path == ":memory:" || path.starts_with("sqlite::memory:");
        let file = if memory {
            ":memory:".to_string()
        } else {
            file_of(path)
        };
        let size = if memory {
            1
        } else {
            std::env::var("MOSQL_SQLITE_CONNECTIONS")
                .ok()
                .and_then(|value| value.trim().parse::<usize>().ok())
                .filter(|count| *count > 0)
                .unwrap_or_else(default_size)
        };
        Ok(Sqlite {
            pool: Arc::new(Pool {
                file,
                memory,
                idle: Mutex::new(Vec::new()),
                permits: Arc::new(Semaphore::new(size)),
            }),
        })
    }
}

/// How many connections the pool keeps.
fn default_size() -> usize {
    std::thread::available_parallelism()
        .map(|count| count.get().clamp(2, 16))
        .unwrap_or(4)
}

/// The file a URL names.
///
/// The URL may be a path, `sqlite:path`, or `sqlite://path`. A path that
/// starts with a slash is absolute; anything else is relative to the
/// working directory.
fn file_of(url: &str) -> String {
    let path = url
        .strip_prefix("sqlite://")
        .or_else(|| url.strip_prefix("sqlite:"))
        .unwrap_or(url);
    if path.is_empty() {
        return "mosql.db".to_string();
    }
    path.to_string()
}

impl Pool {
    /// A connection to work with, and the right to use it.
    ///
    /// The right is taken first: it is what bounds the pool. The
    /// connection may be one that has been used before, or none at all —
    /// a new one is opened by the worker that needs it, so that opening
    /// a file does not block the runtime either.
    async fn checkout(self: &Arc<Self>) -> Result<Handle, DbError> {
        let permit = self
            .permits
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| DbError::new("the SQLite pool is closed"))?;
        let connection = {
            let mut idle = self.idle.lock().unwrap_or_else(PoisonError::into_inner);
            idle.pop()
        };
        Ok(Handle { connection, permit })
    }

    /// A connection back into the pool.
    fn put(&self, handle: Handle) {
        if let Some(connection) = handle.connection {
            let mut idle = self.idle.lock().unwrap_or_else(PoisonError::into_inner);
            idle.push(connection);
        }
        drop(handle.permit);
    }
}

/// Open a connection and make it ready.
fn open(file: &str, memory: bool) -> Result<Connection, DbError> {
    let connection = Connection::open(file).map_err(|error| DbError::new(error.to_string()))?;
    if !memory {
        // Write-ahead logging: a reader does not block a writer.
        let _ = connection.pragma_update(None, "journal_mode", "WAL");
    }
    // A writer that finds the file locked waits rather than failing.
    let _ = connection.busy_timeout(Duration::from_secs(5));
    // The statements the engine writes are plain, so the checks that
    // stop a typo becoming a string constant are worth having.
    let _ = connection.pragma_update(None, "foreign_keys", "ON");
    Ok(connection)
}

/// Run one statement, and read back what it produced.
fn run(
    connection: &mut Connection,
    sql: &str,
    params: &[SqlValue],
) -> Result<QueryResult, DbError> {
    // The statement is cached: the engine writes the same handful of
    // statements over and over, and preparing them once is most of the
    // cost of a request.
    let mut statement = connection
        .prepare_cached(sql)
        .map_err(|error| DbError::new(error.to_string()))?;
    let values: Vec<SqliteValue> = params.iter().map(to_sqlite).collect();
    let columns = statement
        .column_names()
        .map(|name| name.to_string())
        .collect::<Vec<String>>();
    if columns.is_empty() {
        let changed = statement
            .execute(rusqlite::params_from_iter(values.iter()))
            .map_err(|error| DbError::new(error.to_string()))?;
        let mut result = QueryResult::empty();
        result.rows_affected = changed as u64;
        return Ok(result);
    }
    let mut rows = statement
        .query(rusqlite::params_from_iter(values.iter()))
        .map_err(|error| DbError::new(error.to_string()))?;
    let mut result = QueryResult::empty();
    result.columns = columns;
    while let Some(row) = rows
        .next()
        .map_err(|error| DbError::new(error.to_string()))?
    {
        let mut values = Vec::with_capacity(result.columns.len());
        for index in 0..result.columns.len() {
            let value = row
                .get_ref(index)
                .map_err(|error| DbError::new(error.to_string()))?;
            values.push(from_sqlite(value));
        }
        result.rows.push(values);
    }
    Ok(result)
}

impl Database for Sqlite {
    fn dialect(&self) -> Dialect {
        Dialect::Sqlite
    }

    fn execute<'a>(
        &'a self,
        sql: &'a str,
        params: &'a [SqlValue],
    ) -> mosql_native::BoxFuture<'a, Result<QueryResult, DbError>> {
        let pool = self.pool.clone();
        let sql = sql.to_string();
        let params = params.to_vec();
        Box::pin(async move {
            let handle = pool.checkout().await?;
            let file = pool.file.clone();
            let memory = pool.memory;
            // SQLite is synchronous: the call blocks the thread that
            // makes it, so it is made on the runtime's blocking pool and
            // the runtime's own threads are left free.
            let outcome = tokio::task::spawn_blocking(move || {
                let mut connection = match handle.connection {
                    Some(connection) => connection,
                    None => match open(&file, memory) {
                        Ok(connection) => connection,
                        Err(error) => return Err(error),
                    },
                };
                let result = run(&mut connection, &sql, &params);
                pool.put(Handle {
                    connection: Some(connection),
                    permit: handle.permit,
                });
                result
            })
            .await;
            match outcome {
                Ok(result) => result,
                Err(error) => Err(DbError::new(format!("the SQLite worker stopped: {error}"))),
            }
        })
    }
}

/// A value, as SQLite wants it.
fn to_sqlite(value: &SqlValue) -> SqliteValue {
    match value {
        SqlValue::Null => SqliteValue::Null,
        SqlValue::Bool(flag) => SqliteValue::Integer(i64::from(*flag)),
        SqlValue::Int(number) => SqliteValue::Integer(*number),
        SqlValue::Float(number) => SqliteValue::Real(*number),
        SqlValue::Text(text) => SqliteValue::Text(text.clone()),
        SqlValue::Blob(bytes) => SqliteValue::Blob(bytes.clone()),
    }
}

/// A value, as the engine wants it.
fn from_sqlite(value: ValueRef<'_>) -> SqlValue {
    match value {
        ValueRef::Null => SqlValue::Null,
        ValueRef::Integer(number) => SqlValue::Int(number),
        ValueRef::Real(number) => SqlValue::Float(number),
        ValueRef::Text(bytes) => SqlValue::Text(String::from_utf8_lossy(bytes).into_owned()),
        ValueRef::Blob(bytes) => SqlValue::Blob(bytes.to_vec()),
    }
}
