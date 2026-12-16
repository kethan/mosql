//! The store, over the database the deployment bound.
//!
//! There are two kinds of database a Worker can have, and they differ in
//! *who* speaks the provider's protocol:
//!
//! * **D1.** The platform holds the binding, so the host runs the
//!   statement: the engine hands over the SQL and the parameters, and
//!   reads back the rows.
//! * **A serverless database.** The engine speaks the protocol itself —
//!   libSQL's pipeline, Neon's `/sql`, TiDB's proxy, Vitess' `Execute` —
//!   and asks the host to carry the request. The host makes one `fetch`
//!   and hands back the answer.
//!
//! Either way the statements are the same ones the native SQLite store
//! uses: they are built by `better_auth_core::sql`, for the dialect the
//! provider speaks, and the rows are read back the same way.
//!
//! What is different is how a statement is run. There is no connection to
//! hold and no call to make: the engine asks the host, stops there, and
//! is continued when the answer comes back.

use better_auth_core::error::{AuthError, AuthResult};
use better_auth_core::models::{RecordMap, MODEL_SESSION};
use better_auth_core::sql::{
    count_sql, delete_sql, insert_sql, row_to_record, select_one_sql, select_sql, update_sql,
};
use better_auth_core::store::{AuthStore, BoxFuture, FilterOp, FindManyQuery, WhereClause};
use mosql::Value;
use mosql_core::driver::{AnyServerlessDriver, Dialect, ServerlessDriver, SqlValue};

use crate::bus::Bus;
use crate::transport::BusTransport;

/// A row of a result set: the columns, in order, and their values.
type Row = (Vec<String>, Vec<Value>);

/// What a statement produced.
#[derive(Debug, Default)]
struct Answer {
    rows: Vec<Row>,
    changes: u64,
}

/// How a statement is run.
enum Runner {
    /// The host runs it, against a D1 binding.
    D1 {
        /// The name of the binding on the host.
        binding: String,
    },
    /// The engine speaks the provider's protocol, and the host carries
    /// the request.
    Serverless(Box<AnyServerlessDriver<BusTransport>>),
}

/// The store, over the platform's database.
pub struct DbStore {
    bus: Bus,
    dialect: Dialect,
    runner: Runner,
}

impl DbStore {
    /// A store that asks the host to run its statements against D1.
    pub fn d1(bus: Bus, binding: impl Into<String>) -> DbStore {
        DbStore {
            bus,
            dialect: Dialect::Sqlite,
            runner: Runner::D1 {
                binding: binding.into(),
            },
        }
    }

    /// A store that speaks a serverless provider's protocol itself.
    ///
    /// The URL says which provider it is; the host carries the request.
    pub fn serverless(bus: Bus, url: &str) -> Result<DbStore, String> {
        let driver = AnyServerlessDriver::from_url(url, BusTransport::new(bus.clone()))
            .map_err(|e| format!("the database URL is not usable: {e}"))?;
        let dialect = driver.dialect();
        Ok(DbStore {
            bus,
            dialect,
            runner: Runner::Serverless(Box::new(driver)),
        })
    }

    /// The dialect the statements are written in.
    pub fn dialect(&self) -> Dialect {
        self.dialect
    }

    /// Run a statement, and read back what it produced.
    async fn run(
        &self,
        sql: &str,
        params: &[Value],
        wants_rows: bool,
    ) -> Result<Answer, AuthError> {
        match &self.runner {
            Runner::D1 { binding } => {
                let mut op = mosql::Object::new();
                op.set("kind", Value::str("query"));
                op.set("database", Value::str(binding));
                op.set("sql", Value::str(sql));
                op.set("params", Value::Array(params.to_vec()));
                op.set("rows", Value::Bool(wants_rows));
                let answer = self
                    .bus
                    .call(Value::Object(op))
                    .await
                    .map_err(AuthError::internal)?;
                decode(&answer)
            }
            Runner::Serverless(driver) => {
                let params: Vec<SqlValue> = params.iter().map(to_sql).collect();
                let result = driver
                    .execute(sql, &params)
                    .await
                    .map_err(|e| AuthError::internal(e.to_string()))?;
                Ok(Answer {
                    rows: result
                        .rows
                        .iter()
                        .map(|row| (result.columns.clone(), row.iter().map(from_sql).collect()))
                        .collect(),
                    changes: result.rows_affected,
                })
            }
        }
    }

    /// The rows a statement produced, as records.
    async fn records(
        &self,
        model: &str,
        sql: &str,
        params: &[Value],
    ) -> AuthResult<Vec<RecordMap>> {
        let answer = self.run(sql, params, true).await?;
        Ok(answer
            .rows
            .iter()
            .map(|(columns, values)| row_to_record(model, columns, values))
            .collect())
    }

    /// How many rows a statement changed.
    async fn changes(&self, sql: &str, params: &[Value]) -> AuthResult<u64> {
        Ok(self.run(sql, params, false).await?.changes)
    }
}

/// Read the host's answer.
fn decode(answer: &Value) -> Result<Answer, AuthError> {
    if let Some(message) = answer.get("error").and_then(|v| v.as_str()) {
        return Err(AuthError::internal(message.to_string()));
    }
    let mut rows = Vec::new();
    if let Some(items) = answer.get("rows").and_then(|v| v.as_array()) {
        for item in items {
            let columns = item
                .get("columns")
                .and_then(|v| v.as_array())
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let values = item
                .get("values")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            rows.push((columns, values));
        }
    }
    let changes = answer
        .get("changes")
        .and_then(|v| v.as_f64())
        .map(|n| if n < 0.0 { 0 } else { n as u64 })
        .unwrap_or(0);
    Ok(Answer { rows, changes })
}

/// A value, as the drivers want it.
fn to_sql(value: &Value) -> SqlValue {
    match value {
        Value::Null => SqlValue::Null,
        Value::Bool(flag) => SqlValue::Bool(*flag),
        Value::Int(number) => SqlValue::Int(*number),
        Value::Float(number) => SqlValue::Float(*number),
        Value::Str(text) => SqlValue::Text(text.clone()),
        // A list or an object has no column of its own, so it travels as
        // the JSON it is.
        other => SqlValue::Text(mosql::to_json(other)),
    }
}

/// A value, as the engine wants it.
fn from_sql(value: &SqlValue) -> Value {
    match value {
        SqlValue::Null => Value::Null,
        SqlValue::Bool(flag) => Value::Bool(*flag),
        SqlValue::Int(number) => Value::Int(*number),
        SqlValue::Float(number) => Value::Float(*number),
        SqlValue::Text(text) => Value::str(text.clone()),
        SqlValue::Blob(bytes) => Value::str(mosql_core::driver::encoding::base64_encode(bytes)),
    }
}

/// The tokens a clause names, when it names exactly one.
///
/// The cache is keyed by token, so a clause that names one can be
/// invalidated precisely. A clause that does not names none, and the
/// caller falls back to invalidating everything.
pub fn named_tokens(r#where: &[WhereClause]) -> Vec<String> {
    r#where
        .iter()
        .filter(|clause| clause.field == "token" && clause.op == FilterOp::Eq)
        .filter_map(|clause| clause.value.as_str().map(str::to_string))
        .collect()
}

/// The store, over the platform's database.
impl AuthStore for DbStore {
    fn create<'a>(
        &'a self,
        model: &'a str,
        data: RecordMap,
    ) -> BoxFuture<'a, AuthResult<RecordMap>> {
        Box::pin(async move {
            let record = better_auth_core::store::prepare_create(model, data)?;
            let (sql, params) = insert_sql(self.dialect, model, &record)?;
            self.changes(&sql, &params).await?;
            Ok(record)
        })
    }

    fn find_one<'a>(
        &'a self,
        model: &'a str,
        r#where: &'a [WhereClause],
    ) -> BoxFuture<'a, AuthResult<Option<RecordMap>>> {
        Box::pin(async move {
            let (sql, params) = select_one_sql(self.dialect, model, r#where)?;
            Ok(self.records(model, &sql, &params).await?.into_iter().next())
        })
    }

    fn find_many<'a>(
        &'a self,
        model: &'a str,
        query: FindManyQuery,
    ) -> BoxFuture<'a, AuthResult<Vec<RecordMap>>> {
        Box::pin(async move {
            let (sql, params) = select_sql(self.dialect, model, &query)?;
            self.records(model, &sql, &params).await
        })
    }

    fn count<'a>(
        &'a self,
        model: &'a str,
        r#where: &'a [WhereClause],
    ) -> BoxFuture<'a, AuthResult<u64>> {
        Box::pin(async move {
            let (sql, params) = count_sql(self.dialect, model, r#where)?;
            let answer = self.run(&sql, &params, true).await?;
            Ok(answer
                .rows
                .first()
                .and_then(|(_, values)| values.first())
                .and_then(|v| v.as_f64())
                .map(|n| if n < 0.0 { 0 } else { n as u64 })
                .unwrap_or(0))
        })
    }

    fn update<'a>(
        &'a self,
        model: &'a str,
        r#where: &'a [WhereClause],
        update: RecordMap,
    ) -> BoxFuture<'a, AuthResult<Option<RecordMap>>> {
        Box::pin(async move {
            let changed = self.update_many(model, r#where, update).await?;
            if changed == 0 {
                return Ok(None);
            }
            let (sql, params) = select_one_sql(self.dialect, model, r#where)?;
            Ok(self.records(model, &sql, &params).await?.into_iter().next())
        })
    }

    fn update_many<'a>(
        &'a self,
        model: &'a str,
        r#where: &'a [WhereClause],
        update: RecordMap,
    ) -> BoxFuture<'a, AuthResult<u64>> {
        Box::pin(async move {
            let Some((sql, params)) = update_sql(self.dialect, model, r#where, &update)? else {
                return Ok(0);
            };
            self.changes(&sql, &params).await
        })
    }

    fn delete<'a>(
        &'a self,
        model: &'a str,
        r#where: &'a [WhereClause],
    ) -> BoxFuture<'a, AuthResult<()>> {
        Box::pin(async move {
            self.delete_many(model, r#where).await?;
            Ok(())
        })
    }

    fn delete_many<'a>(
        &'a self,
        model: &'a str,
        r#where: &'a [WhereClause],
    ) -> BoxFuture<'a, AuthResult<u64>> {
        Box::pin(async move {
            let (sql, params) = delete_sql(self.dialect, model, r#where)?;
            self.changes(&sql, &params).await
        })
    }
}

/// A statement the store would run for a count, without running it.
///
/// The cache uses this to decide whether a lookup is worth making at all:
/// a clause that cannot match anything is answered without a round trip.
pub fn is_empty_clause(r#where: &[WhereClause]) -> bool {
    r#where.iter().any(|clause| {
        clause.op == FilterOp::In
            && clause
                .value
                .as_array()
                .map(|items| items.is_empty())
                .unwrap_or(false)
    })
}

/// The session model's name, for the cache.
pub const SESSION_MODEL: &str = MODEL_SESSION;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_with_rows_is_read() {
        let answer = mosql::parse_json(
            r#"{"rows":[{"columns":["n","name"],"values":[1,"ada"]}],"changes":0}"#,
        )
        .expect("json");
        let answer = decode(&answer).expect("decode");
        assert_eq!(answer.rows.len(), 1);
        assert_eq!(answer.rows[0].0, vec!["n".to_string(), "name".to_string()]);
        assert_eq!(answer.rows[0].1[0], Value::Int(1));
        assert_eq!(answer.rows[0].1[1], Value::str("ada"));
    }

    #[test]
    fn an_answer_with_an_error_is_an_error() {
        let answer = mosql::parse_json(r#"{"error":"no such table: user"}"#).expect("json");
        let error = decode(&answer).expect_err("decode");
        assert!(error.to_string().contains("no such table"), "{error}");
    }

    #[test]
    fn the_changes_are_read() {
        let answer = mosql::parse_json(r#"{"rows":[],"changes":3}"#).expect("json");
        assert_eq!(decode(&answer).expect("decode").changes, 3);
    }

    #[test]
    fn a_value_travels_to_the_driver_and_back() {
        assert_eq!(to_sql(&Value::Bool(true)), SqlValue::Bool(true));
        assert_eq!(to_sql(&Value::Int(3)), SqlValue::Int(3));
        assert_eq!(from_sql(&SqlValue::Bool(false)), Value::Bool(false));
        assert_eq!(from_sql(&SqlValue::Text("a".into())), Value::str("a"));
    }
}
