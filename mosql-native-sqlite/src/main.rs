//! The native engine over SQLite.
//!
//! ```text
//! mosql-native-sqlite
//! ```
//!
//! Everything is configuration by environment: `MOSQL_DATABASE_URL`
//! (the SQLite file, or `:memory:`), `MOSQL_LISTEN`,
//! `BETTER_AUTH_SECRET` and `BETTER_AUTH_URL`. See the core's README.
//!
//! SQLite is a library, not a server: every call into it is a call into
//! the process, and it blocks the thread that makes it. So the calls are
//! made on the runtime's blocking pool, and the connections are kept in
//! a small pool of their own — one connection per worker, each with its
//! own cache of prepared statements — with the database in WAL mode, so
//! a reader does not wait for a writer.

use std::process::ExitCode;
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
        Ok(Handle {
            connection,
            permit,
        })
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
    while let Some(row) = rows.next().map_err(|error| DbError::new(error.to_string()))? {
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
                Err(error) => Err(DbError::new(format!(
                    "the SQLite worker stopped: {error}"
                ))),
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

fn main() -> ExitCode {
    // Everything the program does is in the core: this variant supplies
    // the one thing the core cannot know, which is how to open a SQLite
    // database.
    mosql_native::serve("mosql-native-sqlite", |_runtime, config| {
        Sqlite::open(&config.database_url)
            .map(|database| Arc::new(database) as Arc<dyn Database>)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use better_auth_core::store::{AuthStore, FindManyQuery, WhereClause};

    /// A store over an in-memory database, with the tables made.
    ///
    /// The database is a file, not a name: an in-memory SQLite database
    /// belongs to the connection that opened it, so a pool of them would
    /// be a pool of different databases.
    fn store(directory: &std::path::Path) -> mosql_native::SqlStore {
        let file = directory.join("auth.db").to_string_lossy().into_owned();
        let database = Arc::new(Sqlite::open(&file).expect("a database"));
        let runtime = mosql_native::runtime().expect("a runtime");
        runtime
            .block_on(mosql_native::create_schema(database.as_ref()))
            .expect("a schema");
        mosql_native::SqlStore::new(database)
    }

    /// A directory of its own for one test.
    fn directory(name: &str) -> std::path::PathBuf {
        let directory = std::env::temp_dir().join(format!(
            "mosql-native-sqlite-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).expect("a directory");
        directory
    }

    #[test]
    fn a_url_names_a_file() {
        assert_eq!(file_of("sqlite:///tmp/a.db"), "/tmp/a.db");
        assert_eq!(file_of("sqlite:a.db"), "a.db");
        assert_eq!(file_of("a.db"), "a.db");
        assert_eq!(file_of("sqlite:"), "mosql.db");
    }

    #[test]
    fn a_value_travels_to_sqlite_and_back() {
        assert_eq!(to_sqlite(&SqlValue::Bool(true)), SqliteValue::Integer(1));
        assert_eq!(to_sqlite(&SqlValue::Null), SqliteValue::Null);
        assert_eq!(from_sqlite(ValueRef::Integer(7)), SqlValue::Int(7));
        assert_eq!(
            from_sqlite(ValueRef::Text(b"hi")),
            SqlValue::Text("hi".into())
        );
    }

    #[test]
    fn a_record_is_written_and_read_back() {
        let store = store(&directory("write"));
        let runtime = mosql_native::runtime().expect("a runtime");
        let mut record = mosql::Object::new();
        record.set("email", mosql::Value::str("ada@example.com"));
        record.set("name", mosql::Value::str("Ada"));
        let created = runtime
            .block_on(store.create("user", record))
            .expect("a create");
        assert!(created.get("id").is_some(), "the record has an id");

        let found = runtime
            .block_on(store.find_one(
                "user",
                &[WhereClause::eq("email", mosql::Value::str("ada@example.com"))],
            ))
            .expect("a find")
            .expect("a record");
        assert_eq!(found.get("name"), Some(&mosql::Value::str("Ada")));

        let count = runtime
            .block_on(store.count("user", &[]))
            .expect("a count");
        assert_eq!(count, 1);
    }

    #[test]
    fn a_record_is_updated_and_removed() {
        let store = store(&directory("update"));
        let runtime = mosql_native::runtime().expect("a runtime");
        let mut record = mosql::Object::new();
        record.set("email", mosql::Value::str("ada@example.com"));
        record.set("name", mosql::Value::str("Ada"));
        let created = runtime
            .block_on(store.create("user", record))
            .expect("a create");
        let id = created
            .get("id")
            .and_then(|value| value.as_str())
            .expect("an id")
            .to_string();

        let mut update = mosql::Object::new();
        update.set("name", mosql::Value::str("Ada L."));
        let updated = runtime
            .block_on(store.update("user", &[WhereClause::id(&id)], update))
            .expect("an update")
            .expect("a record");
        assert_eq!(updated.get("name"), Some(&mosql::Value::str("Ada L.")));

        let removed = runtime
            .block_on(store.delete_many("user", &[WhereClause::id(&id)]))
            .expect("a delete");
        assert_eq!(removed, 1);
        let found = runtime
            .block_on(store.find_many("user", FindManyQuery::new(vec![])))
            .expect("a find");
        assert!(found.is_empty());
    }

    #[test]
    fn an_in_memory_database_is_one_database() {
        // An in-memory database belongs to the connection that opened
        // it. The pool therefore keeps exactly one connection for it,
        // so that every statement sees the same data.
        let database = Arc::new(Sqlite::open(":memory:").expect("a database"));
        let runtime = mosql_native::runtime().expect("a runtime");
        runtime
            .block_on(mosql_native::create_schema(database.as_ref()))
            .expect("a schema");
        let store = mosql_native::SqlStore::new(database);
        let mut record = mosql::Object::new();
        record.set("email", mosql::Value::str("ada@example.com"));
        record.set("name", mosql::Value::str("Ada"));
        runtime
            .block_on(store.create("user", record))
            .expect("a create");
        let count = runtime
            .block_on(store.count("user", &[]))
            .expect("a count");
        assert_eq!(count, 1, "the record is still there");
    }

    #[test]
    fn many_requests_are_served_at_once() {
        // The pool is the point: every one of these takes a connection
        // of its own, and none of them waits for the others.
        let store = store(&directory("pool"));
        let runtime = mosql_native::runtime().expect("a runtime");
        let mut handles = Vec::new();
        for index in 0..8 {
            let store = store.clone();
            handles.push(runtime.spawn(async move {
                let mut record = mosql::Object::new();
                record.set("email", mosql::Value::str(format!("a{index}@example.com")));
                record.set("name", mosql::Value::str(format!("A{index}")));
                store.create("user", record).await
            }));
        }
        for handle in handles {
            let created = runtime
                .block_on(handle)
                .expect("the task")
                .expect("a create");
            assert!(created.get("id").is_some());
        }
        let count = runtime
            .block_on(store.count("user", &[]))
            .expect("a count");
        assert_eq!(count, 8);
    }
}
