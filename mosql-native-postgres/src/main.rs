//! The native engine over PostgreSQL.
//!
//! ```text
//! mosql-native-postgres
//! ```
//!
//! Everything is configuration by environment: `MOSQL_DATABASE_URL` (a
//! `postgres://` URL), `MOSQL_LISTEN`, `BETTER_AUTH_SECRET` and
//! `BETTER_AUTH_URL`. See the core's README.

use std::process::ExitCode;
use std::sync::Arc;

use deadpool_postgres::{Manager, Pool};
use mosql_core::driver::{DbError, Dialect, QueryResult, SqlValue};
use mosql_native::Database;
use tokio_postgres::config::SslMode;
use tokio_postgres::types::ToSql;
use tokio_postgres_rustls::MakeRustlsConnect;

/// The driver: PostgreSQL, through `tokio-postgres`.
pub struct Postgres {
    pool: Pool,
}

impl Postgres {
    /// Open a pool of connections.
    ///
    /// The URL says which server, which user and which database. The
    /// `sslmode` in the URL is honoured; without one, TLS is preferred:
    /// the server is asked for it, and a server that does not offer it is
    /// still reached.
    pub async fn connect(url: &str, max_size: usize) -> Result<Postgres, String> {
        let mut config: tokio_postgres::Config = url
            .parse()
            .map_err(|error| format!("the database URL is not usable: {error}"))?;
        if !url.contains("sslmode=") {
            config.ssl_mode(SslMode::Prefer);
        }
        let tls = tls_config()?;
        let manager = Manager::new(config, MakeRustlsConnect::new(tls));
        let pool = Pool::builder(manager)
            .max_size(max_size.max(1))
            .build()
            .map_err(|error| format!("cannot build the pool: {error}"))?;
        Ok(Postgres { pool })
    }
}

/// The TLS the connections use: the roots the world trusts.
fn tls_config() -> Result<rustls::ClientConfig, String> {
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    Ok(rustls::ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth())
}

/// A parameter, as PostgreSQL wants it.
///
/// A null is typed as text: the columns the engine writes that may be
/// null are text, and PostgreSQL reads a null as the type it was sent
/// as.
enum Param {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
    Bytes(Vec<u8>),
}

/// The null every null parameter is sent as.
static NULL: Option<String> = None;

impl Param {
    /// The parameter, as the driver takes it.
    fn as_sql(&self) -> &(dyn ToSql + Sync) {
        match self {
            Param::Null => &NULL,
            Param::Bool(value) => value,
            Param::Int(value) => value,
            Param::Float(value) => value,
            Param::Text(value) => value,
            Param::Bytes(value) => value,
        }
    }
}

/// A value, as PostgreSQL wants it.
fn to_param(value: &SqlValue) -> Param {
    match value {
        SqlValue::Null => Param::Null,
        SqlValue::Bool(flag) => Param::Bool(*flag),
        SqlValue::Int(number) => Param::Int(*number),
        SqlValue::Float(number) => Param::Float(*number),
        SqlValue::Text(text) => Param::Text(text.clone()),
        SqlValue::Blob(bytes) => Param::Bytes(bytes.clone()),
    }
}

/// A value, as the engine wants it.
fn from_row(
    row: &tokio_postgres::Row,
    index: usize,
    kind: &tokio_postgres::types::Type,
) -> SqlValue {
    match kind.name() {
        "BOOL" => match row.try_get::<_, Option<bool>>(index) {
            Ok(Some(flag)) => SqlValue::Bool(flag),
            Ok(None) => SqlValue::Null,
            Err(_) => SqlValue::Null,
        },
        "INT2" | "INT4" | "INT8" => match row.try_get::<_, Option<i64>>(index) {
            Ok(Some(number)) => SqlValue::Int(number),
            Ok(None) => SqlValue::Null,
            Err(_) => SqlValue::Null,
        },
        "FLOAT4" | "FLOAT8" => match row.try_get::<_, Option<f64>>(index) {
            Ok(Some(number)) => SqlValue::Float(number),
            Ok(None) => SqlValue::Null,
            Err(_) => SqlValue::Null,
        },
        "BYTEA" => match row.try_get::<_, Option<Vec<u8>>>(index) {
            Ok(Some(bytes)) => SqlValue::Blob(bytes),
            Ok(None) => SqlValue::Null,
            Err(_) => SqlValue::Null,
        },
        _ => match row.try_get::<_, Option<String>>(index) {
            Ok(Some(text)) => SqlValue::Text(text),
            Ok(None) => SqlValue::Null,
            Err(_) => SqlValue::Null,
        },
    }
}

impl Database for Postgres {
    fn dialect(&self) -> Dialect {
        Dialect::Postgres
    }

    fn execute<'a>(
        &'a self,
        sql: &'a str,
        params: &'a [SqlValue],
    ) -> mosql_native::BoxFuture<'a, Result<QueryResult, DbError>> {
        Box::pin(async move {
            let client = self
                .pool
                .get()
                .await
                .map_err(|error| DbError::new(format!("no connection is free: {error}")))?;
            // The statement is prepared first, because the answer says
            // whether it reads rows or changes them, and the two are run
            // differently.
            let statement = client
                .prepare(sql)
                .await
                .map_err(|error| DbError::new(error.to_string()))?;
            let owned: Vec<Param> = params.iter().map(to_param).collect();
            let borrowed: Vec<&(dyn ToSql + Sync)> = owned.iter().map(Param::as_sql).collect();
            if statement.columns().is_empty() {
                let affected = client
                    .execute(&statement, &borrowed)
                    .await
                    .map_err(|error| DbError::new(error.to_string()))?;
                let mut result = QueryResult::empty();
                result.rows_affected = affected;
                return Ok(result);
            }
            let rows = client
                .query(&statement, &borrowed)
                .await
                .map_err(|error| DbError::new(error.to_string()))?;
            let mut result = QueryResult::empty();
            result.columns = statement
                .columns()
                .iter()
                .map(|column| column.name().to_string())
                .collect();
            for row in rows {
                let values = statement
                    .columns()
                    .iter()
                    .enumerate()
                    .map(|(index, column)| from_row(&row, index, column.type_()))
                    .collect();
                result.rows.push(values);
            }
            Ok(result)
        })
    }
}

fn main() -> ExitCode {
    // Everything the program does is in the core: this variant supplies
    // the one thing the core cannot know, which is how to open a
    // PostgreSQL database.
    mosql_native::serve("mosql-native-postgres", |runtime, config| {
        runtime
            .block_on(Postgres::connect(&config.database_url, config.pool_size))
            .map(|database| Arc::new(database) as Arc<dyn Database>)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_travels_to_postgres() {
        assert!(matches!(to_param(&SqlValue::Null), Param::Null));
        assert!(matches!(to_param(&SqlValue::Bool(true)), Param::Bool(true)));
        assert!(matches!(to_param(&SqlValue::Int(3)), Param::Int(3)));
        assert!(matches!(
            to_param(&SqlValue::Text("a".into())),
            Param::Text(text) if text == "a"
        ));
    }

    #[test]
    fn the_dialect_is_postgres() {
        assert_eq!(Dialect::Postgres.as_str(), "postgres");
    }
}
