//! The MySQL driver for the native engine.
//!
//! `mysql_async` speaks the wire protocol over `tokio`, and the TLS is
//! `rustls`' — the machine has no OpenSSL headers — with the `ring`
//! provider, so nothing is linked from the system's TLS library.

use mosql_core::driver::{DbError, Dialect, QueryResult, SqlValue};
use mosql_native::Database;
use mysql_async::prelude::Queryable;
use mysql_async::{Opts, Params, Pool};

/// The driver: MySQL, through `mysql_async`.
pub struct MySql {
    pool: Pool,
}

impl MySql {
    /// Open a pool of connections.
    ///
    /// The URL says which server, which user and which database. The
    /// `require_ssl` in the URL asks for TLS; without it the connection
    /// is made in the clear, which is what a local server wants.
    pub fn connect(url: &str, max_size: usize) -> Result<MySql, String> {
        let opts = Opts::from_url(url)
            .map_err(|error| format!("the database URL is not usable: {error}"))?;
        // The pool's own settings: how many connections it keeps, and
        // how long a connection may sit unused before it is closed.
        let constraints = mysql_async::PoolConstraints::new(0, max_size.max(1))
            .ok_or("the pool size is not usable")?;
        let pool_opts = mysql_async::PoolOpts::new()
            .with_constraints(constraints)
            .with_inactive_connection_ttl(std::time::Duration::from_secs(300));
        let opts: Opts = mysql_async::OptsBuilder::from_opts(opts)
            .pool_opts(pool_opts)
            .into();
        Ok(MySql {
            pool: Pool::new(opts),
        })
    }
}

/// A value, as MySQL wants it.
fn to_mysql(value: &SqlValue) -> mysql_async::Value {
    match value {
        SqlValue::Null => mysql_async::Value::NULL,
        SqlValue::Bool(flag) => mysql_async::Value::Int(i64::from(*flag)),
        SqlValue::Int(number) => mysql_async::Value::Int(*number),
        SqlValue::Float(number) => mysql_async::Value::Double(*number),
        SqlValue::Text(text) => mysql_async::Value::Bytes(text.clone().into_bytes()),
        SqlValue::Blob(bytes) => mysql_async::Value::Bytes(bytes.clone()),
    }
}

/// A value, as the engine wants it.
fn from_mysql(value: &mysql_async::Value) -> SqlValue {
    match value {
        mysql_async::Value::NULL => SqlValue::Null,
        mysql_async::Value::Int(number) => SqlValue::Int(*number),
        mysql_async::Value::UInt(number) => SqlValue::Int(*number as i64),
        mysql_async::Value::Float(number) => SqlValue::Float(f64::from(*number)),
        mysql_async::Value::Double(number) => SqlValue::Float(*number),
        mysql_async::Value::Bytes(bytes) => {
            SqlValue::Text(String::from_utf8_lossy(bytes).into_owned())
        }
        other => SqlValue::Text(format!("{other:?}")),
    }
}

impl Database for MySql {
    fn dialect(&self) -> Dialect {
        Dialect::Mysql
    }

    fn execute<'a>(
        &'a self,
        sql: &'a str,
        params: &'a [SqlValue],
    ) -> mosql_native::BoxFuture<'a, Result<QueryResult, DbError>> {
        Box::pin(async move {
            let mut connection = self
                .pool
                .get_conn()
                .await
                .map_err(|error| DbError::new(format!("no connection is free: {error}")))?;
            let values: Vec<mysql_async::Value> = params.iter().map(to_mysql).collect();
            let mut answer = connection
                .exec_iter(sql, Params::Positional(values))
                .await
                .map_err(|error| DbError::new(error.to_string()))?;
            let mut result = QueryResult::empty();
            result.rows_affected = answer.affected_rows();
            result.last_insert_id = answer.last_insert_id().map(|id| id as i64);
            result.columns = answer
                .columns_ref()
                .iter()
                .map(|column| column.name_str().to_string())
                .collect();
            while let Some(row) = answer
                .next()
                .await
                .map_err(|error| DbError::new(error.to_string()))?
            {
                let values = row.unwrap().iter().map(from_mysql).collect();
                result.rows.push(values);
            }
            Ok(result)
        })
    }
}
