//! The store: the engine's view of a database.
//!
//! This is the same contract the Worker implements over a platform
//! database, and the same contract the engine's own local store
//! implements over a SQLite file: eight operations, described as queries
//! rather than written as SQL. Here the SQL is built for the dialect the
//! driver reports, and the driver runs it.

use std::sync::Arc;

use better_auth_core::error::{AuthError, AuthResult};
use better_auth_core::models::RecordMap;
use better_auth_core::sql::{
    count_sql, delete_sql, insert_sql, row_to_record, select_one_sql, select_sql, update_sql,
};
use better_auth_core::store::{AuthStore, BoxFuture, FindManyQuery, WhereClause};
use mosql::Value;
use mosql_core::driver::{Dialect, QueryResult, SqlValue};

use crate::database::Database;

/// The store, over a database.
#[derive(Clone)]
pub struct SqlStore {
    database: Arc<dyn Database>,
    dialect: Dialect,
}

impl SqlStore {
    /// A store over the given database.
    pub fn new(database: Arc<dyn Database>) -> SqlStore {
        let dialect = database.dialect();
        SqlStore { database, dialect }
    }

    /// The dialect the statements are written in.
    pub fn dialect(&self) -> Dialect {
        self.dialect
    }

    /// Run a statement, and read what it produced.
    async fn run(&self, sql: &str, params: &[Value]) -> AuthResult<QueryResult> {
        let params: Vec<SqlValue> = params.iter().map(to_sql).collect();
        self.database
            .execute(sql, &params)
            .await
            .map_err(|error| AuthError::internal(error.to_string()))
    }

    /// Run a statement, and read the rows back as records.
    async fn records(
        &self,
        model: &str,
        sql: &str,
        params: &[Value],
    ) -> AuthResult<Vec<RecordMap>> {
        let result = self.run(sql, params).await?;
        Ok(result
            .rows
            .iter()
            .map(|row| {
                let values: Vec<Value> = row.iter().map(from_sql).collect();
                row_to_record(model, &result.columns, &values)
            })
            .collect())
    }

    /// Run a statement, and read back how many rows it changed.
    async fn changes(&self, sql: &str, params: &[Value]) -> AuthResult<u64> {
        Ok(self.run(sql, params).await?.rows_affected)
    }
}

/// A value, as the drivers want it.
pub fn to_sql(value: &Value) -> SqlValue {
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
pub fn from_sql(value: &SqlValue) -> Value {
    match value {
        SqlValue::Null => Value::Null,
        SqlValue::Bool(flag) => Value::Bool(*flag),
        SqlValue::Int(number) => Value::Int(*number),
        SqlValue::Float(number) => Value::Float(*number),
        SqlValue::Text(text) => Value::str(text.clone()),
        SqlValue::Blob(bytes) => Value::str(mosql_core::driver::encoding::base64_encode(bytes)),
    }
}

impl AuthStore for SqlStore {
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
            let result = self.run(&sql, &params).await?;
            Ok(result
                .rows
                .first()
                .and_then(|row| row.first())
                .map(|value| from_sql(value))
                .and_then(|value| value.as_f64())
                .map(|number| if number < 0.0 { 0 } else { number as u64 })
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

#[cfg(test)]
mod tests {
    use super::*;
    use mosql::Value;

    #[test]
    fn a_value_travels_to_the_driver() {
        assert_eq!(to_sql(&Value::Bool(true)), SqlValue::Bool(true));
        assert_eq!(to_sql(&Value::Int(3)), SqlValue::Int(3));
        assert_eq!(to_sql(&Value::Null), SqlValue::Null);
        assert_eq!(to_sql(&Value::str("a")), SqlValue::Text("a".into()));
    }

    #[test]
    fn a_list_travels_as_json() {
        let value = Value::Array(vec![Value::Int(1), Value::Int(2)]);
        assert_eq!(to_sql(&value), SqlValue::Text("[1,2]".into()));
    }
}
