//! The PostgreSQL driver for the native engine.
//!
//! `tokio-postgres` speaks the wire protocol, `deadpool` keeps the
//! connections, and `rustls` carries the TLS — the machine has no OpenSSL
//! headers, so the TLS is Rustls'.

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
///
/// The provider is named rather than looked for, because another crate
/// in the tree may ask for a different one: a client that cannot say
/// which provider it wants has no provider at all.
///
/// The provider is *ring*, and it is named rather than taken from the
/// crate's features, because the engine links no C library: rustls'
/// other provider is `aws-lc-rs`, which is a C library and an
/// assembler. Since rustls 0.23.48 the call that builds a ring
/// provider is marked deprecated — *ring* does not offer the
/// post-quantum key exchange, and rustls would rather say so than
/// pretend. There is no other way to build a ring provider from
/// outside: the parts that make one are private. So the deprecation is
/// allowed here, with the reason written down, and the day rustls
/// drops the call this becomes a name to change.
#[allow(deprecated)]
fn tls_config() -> Result<rustls::ClientConfig, String> {
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let builder = rustls::ClientConfig::builder_with_provider(std::sync::Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|error| format!("the TLS versions are not usable: {error}"))?;
    Ok(builder.with_root_certificates(roots).with_no_client_auth())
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
///
/// PostgreSQL names its types in lower case — `int8`, `bool`, `text` —
/// so the name is compared in upper case, where it reads the same as
/// the SQL it came from.
fn from_row(
    row: &tokio_postgres::Row,
    index: usize,
    kind: &tokio_postgres::types::Type,
) -> SqlValue {
    let name = kind.name().to_ascii_uppercase();
    match name.as_str() {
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
