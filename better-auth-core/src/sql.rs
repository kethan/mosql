//! The SQL the store speaks, and the rows it reads back.
//!
//! Nothing in this module knows how a statement is run. It turns a query
//! description into a parameterised statement and its parameters, and turns
//! a row of columns and values back into a record. That split is what lets
//! the same engine sit on a local SQLite file, on a platform database and
//! on a PostgreSQL or MySQL server: the local store runs the statement,
//! the platform store hands it to a remote service, and all of them read
//! the row the same way.
//!
//! # One statement, three dialects
//!
//! The models are declared once, and the statements are built for the
//! dialect the store speaks. There are three of them, and they differ in
//! four ways — all of them handled here, so that a store only has to say
//! which dialect it is talking to:
//!
//! | | SQLite | PostgreSQL | MySQL |
//! | --- | --- | --- | --- |
//! | identifiers | `"name"` | `"name"` | `` `name` `` |
//! | placeholders | `?` | `$1`, `$2`, … | `?` |
//! | booleans | `1` and `0` | `true` and `false` | `1` and `0` |
//! | `LIKE` | `LIKE ? ESCAPE '\'` | `LIKE $1 ESCAPE '\'` | `LIKE ?` |
//!
//! The booleans are worth a word, because they are the one that bites.
//! SQLite and MySQL have no boolean type — a `BOOLEAN` column is an
//! integer — so a boolean travels as `1` or `0`. PostgreSQL has a real
//! boolean type, and comparing a boolean column with a number is an
//! error there, so a boolean stays a boolean and the server infers the
//! type from the comparison.
//!
//! The placeholders are worth a word too, because the numbering is not
//! per clause: PostgreSQL numbers the parameters of the whole statement,
//! from one, in the order they appear. An `UPDATE` sets its columns
//! first and filters second, so the filter's first parameter is `$3`,
//! not `$1`. Every builder here therefore appends to one list, and the
//! number comes from how long that list is.
//!
//! Two details are worth stating, because they are easy to get wrong:
//!
//! * **Identifiers are quoted.** A column name is part of the statement,
//!   so it is quoted the way the dialect quotes. A field name is checked
//!   against the model's declared columns first, so nothing that is not a
//!   column can reach the statement.
//! * **The extra column holds what the table does not declare.** A record
//!   may carry fields the model has no column for; they travel as JSON in
//!   one extra column and are spread back over the record on the way out.

use mosql::Value;
use mosql_core::driver::Dialect;

use crate::error::{AuthError, AuthResult};
use crate::models::{self, RecordMap, EXTRA_COLUMN};
use crate::store::{FilterOp, FindManyQuery, WhereClause};

/// An identifier, quoted the way this dialect quotes them.
///
/// MySQL quotes with backticks; PostgreSQL and SQLite quote with double
/// quotes. The name is never checked here — it is checked before it
/// reaches this function, against the model's declared columns.
pub fn quote(dialect: Dialect, name: &str) -> String {
    match dialect {
        Dialect::Mysql => format!("`{name}`"),
        _ => format!("\"{name}\""),
    }
}

/// The placeholder for the parameter at `index`.
///
/// `index` counts from one, over the whole statement.
fn mark(dialect: Dialect, index: usize) -> String {
    match dialect {
        Dialect::Postgres => format!("${index}"),
        _ => "?".to_string(),
    }
}

/// A value as bound to a parameter.
///
/// SQLite and MySQL keep booleans as 0 and 1, because that is what their
/// `BOOLEAN` columns are. PostgreSQL has a boolean type of its own, and a
/// boolean column compared with a number is an error there, so the
/// boolean stays a boolean and the server reads the text.
pub fn param(dialect: Dialect, value: &Value) -> Value {
    match value {
        Value::Bool(flag) if dialect != Dialect::Postgres => Value::Int(i64::from(*flag)),
        other => other.clone(),
    }
}

/// Bind a value, and say where it goes.
///
/// The value goes on the end of the list, and the placeholder is numbered
/// by where it ended up: `$3` for the third parameter of the statement,
/// whichever clause it is in.
fn bind(dialect: Dialect, params: &mut Vec<Value>, value: &Value) -> String {
    params.push(param(dialect, value));
    mark(dialect, params.len())
}

/// `WHERE …` or empty. Clause groups are joined exactly as the in-memory
/// store groups them: AND binds tighter than OR.
pub fn where_sql(
    dialect: Dialect,
    model: &str,
    r#where: &[WhereClause],
) -> AuthResult<(String, Vec<Value>)> {
    let mut params = Vec::new();
    let sql = where_into(dialect, model, r#where, &mut params)?;
    Ok((sql, params))
}

/// `WHERE …`, with the parameters going on the end of a list that is
/// already there.
///
/// This is what keeps PostgreSQL's numbering right: the filter of an
/// `UPDATE` continues the list the `SET` clause started, so the filter's
/// first parameter is not `$1`.
fn where_into(
    dialect: Dialect,
    model: &str,
    r#where: &[WhereClause],
    params: &mut Vec<Value>,
) -> AuthResult<String> {
    if r#where.is_empty() {
        return Ok(String::new());
    }
    let mut sql = String::from("WHERE ");
    for (index, clause) in r#where.iter().enumerate() {
        clause.check(model)?;
        if index > 0 {
            sql.push_str(if clause.connector_or { " OR " } else { " AND " });
        }
        let column = quote(dialect, &clause.field);
        match clause.op {
            FilterOp::Eq if clause.value.is_null() => sql.push_str(&format!("{column} IS NULL")),
            FilterOp::Ne if clause.value.is_null() => {
                sql.push_str(&format!("{column} IS NOT NULL"))
            }
            FilterOp::Eq => {
                let mark = bind(dialect, params, &clause.value);
                sql.push_str(&format!("{column} = {mark}"));
            }
            FilterOp::Ne => {
                let mark = bind(dialect, params, &clause.value);
                sql.push_str(&format!("{column} != {mark}"));
            }
            FilterOp::Lt => {
                let mark = bind(dialect, params, &clause.value);
                sql.push_str(&format!("{column} < {mark}"));
            }
            FilterOp::Lte => {
                let mark = bind(dialect, params, &clause.value);
                sql.push_str(&format!("{column} <= {mark}"));
            }
            FilterOp::Gt => {
                let mark = bind(dialect, params, &clause.value);
                sql.push_str(&format!("{column} > {mark}"));
            }
            FilterOp::Gte => {
                let mark = bind(dialect, params, &clause.value);
                sql.push_str(&format!("{column} >= {mark}"));
            }
            FilterOp::In => {
                let items = clause.value.as_array().cloned().unwrap_or_default();
                if items.is_empty() {
                    // `IN ()` is a syntax error; an empty list matches nothing.
                    sql.push_str("1 = 0");
                } else {
                    let marks: Vec<String> = items
                        .iter()
                        .map(|item| bind(dialect, params, item))
                        .collect();
                    sql.push_str(&format!("{column} IN ({})", marks.join(", ")));
                }
            }
            FilterOp::Contains | FilterOp::StartsWith | FilterOp::EndsWith => {
                let pattern = match clause.op {
                    FilterOp::Contains => format!("%{}%", like_escape(&clause.value)),
                    FilterOp::StartsWith => format!("{}%", like_escape(&clause.value)),
                    FilterOp::EndsWith => format!("%{}", like_escape(&clause.value)),
                    _ => unreachable!(),
                };
                let mark = bind(dialect, params, &Value::str(pattern));
                // MySQL has no `ESCAPE` clause: the backslash is the escape
                // character there anyway, so the pattern means the same
                // thing without it.
                match dialect {
                    Dialect::Mysql => sql.push_str(&format!("{column} LIKE {mark}")),
                    _ => sql.push_str(&format!("{column} LIKE {mark} ESCAPE '\\'")),
                }
            }
        }
    }
    Ok(sql)
}

/// Escapes the three characters `LIKE` gives a meaning to.
fn like_escape(value: &Value) -> String {
    let text = value.as_str().unwrap_or("");
    text.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

/// `INSERT INTO …` for a record that has already been prepared.
///
/// The fields the table declares become columns; the rest travel as JSON in
/// the extra column.
pub fn insert_sql(
    dialect: Dialect,
    model: &str,
    record: &RecordMap,
) -> AuthResult<(String, Vec<Value>)> {
    check_model(model)?;
    let declared = models::columns(model).expect("checked");
    let mut columns = Vec::new();
    let mut params = Vec::new();
    let mut extra = RecordMap::new();
    for (key, value) in record.iter() {
        if declared.contains(&key.as_str()) {
            columns.push(quote(dialect, key));
            params.push(param(dialect, value));
        } else {
            extra.set(key.clone(), value.clone());
        }
    }
    columns.push(quote(dialect, EXTRA_COLUMN));
    params.push(Value::str(mosql::to_json(&Value::Object(extra))));
    let marks = (1..=columns.len())
        .map(|index| mark(dialect, index))
        .collect::<Vec<_>>()
        .join(", ");
    Ok((
        format!(
            "INSERT INTO {} ({}) VALUES ({marks})",
            quote(dialect, model),
            columns.join(", ")
        ),
        params,
    ))
}

/// `SELECT * FROM …`, with the ordering and the window the query asks for.
pub fn select_sql(
    dialect: Dialect,
    model: &str,
    query: &FindManyQuery,
) -> AuthResult<(String, Vec<Value>)> {
    let mut params = Vec::new();
    let where_sql = where_into(dialect, model, &query.r#where, &mut params)?;
    let mut sql = format!("SELECT * FROM {} {where_sql}", quote(dialect, model));
    if let Some((field, ascending)) = &query.sort_by {
        check_field(model, field)?;
        sql.push_str(&format!(
            " ORDER BY {} {}",
            quote(dialect, field),
            if *ascending { "ASC" } else { "DESC" }
        ));
    }
    if let Some(limit) = query.limit {
        let mark = bind(dialect, &mut params, &Value::Int(limit as i64));
        sql.push_str(&format!(" LIMIT {mark}"));
    }
    if let Some(offset) = query.offset {
        let mark = bind(dialect, &mut params, &Value::Int(offset as i64));
        sql.push_str(&format!(" OFFSET {mark}"));
    }
    Ok((sql, params))
}

/// `SELECT * FROM … LIMIT 1`.
pub fn select_one_sql(
    dialect: Dialect,
    model: &str,
    r#where: &[WhereClause],
) -> AuthResult<(String, Vec<Value>)> {
    let (where_sql, params) = where_sql(dialect, model, r#where)?;
    let sql = format!(
        "SELECT * FROM {} {where_sql} LIMIT 1",
        quote(dialect, model)
    );
    Ok((sql, params))
}

/// `SELECT COUNT(*) AS n FROM …`.
pub fn count_sql(
    dialect: Dialect,
    model: &str,
    r#where: &[WhereClause],
) -> AuthResult<(String, Vec<Value>)> {
    let (where_sql, params) = where_sql(dialect, model, r#where)?;
    let sql = format!(
        "SELECT COUNT(*) AS n FROM {} {where_sql}",
        quote(dialect, model)
    );
    Ok((sql, params))
}

/// `UPDATE … SET … WHERE …`.
///
/// `None` means there is nothing to set: the caller should report that no
/// row changed rather than run a statement that sets nothing.
pub fn update_sql(
    dialect: Dialect,
    model: &str,
    r#where: &[WhereClause],
    update: &RecordMap,
) -> AuthResult<Option<(String, Vec<Value>)>> {
    check_update(model, update)?;
    let declared = models::columns(model).expect("checked");
    let mut sets = Vec::new();
    let mut params = Vec::new();
    for (key, value) in update.iter() {
        let mark = bind(dialect, &mut params, value);
        sets.push(format!("{} = {mark}", quote(dialect, key)));
    }
    if declared.contains(&"updatedAt") && update.get("updatedAt").is_none() {
        let mark = bind(dialect, &mut params, &Value::str(models::now_iso()));
        sets.push(format!("{} = {mark}", quote(dialect, "updatedAt")));
    }
    if sets.is_empty() {
        return Ok(None);
    }
    // The filter's parameters come after the ones the `SET` clause bound,
    // so the numbering runs on.
    let where_sql = where_into(dialect, model, r#where, &mut params)?;
    let sql = format!(
        "UPDATE {} SET {} {where_sql}",
        quote(dialect, model),
        sets.join(", ")
    );
    Ok(Some((sql, params)))
}

/// `DELETE FROM … WHERE …`.
pub fn delete_sql(
    dialect: Dialect,
    model: &str,
    r#where: &[WhereClause],
) -> AuthResult<(String, Vec<Value>)> {
    let (where_sql, params) = where_sql(dialect, model, r#where)?;
    let sql = format!("DELETE FROM {} {where_sql}", quote(dialect, model));
    Ok((sql, params))
}

/// A row as a record.
///
/// The extra column is spread over the record, but only for names the
/// record does not already have: a declared column always wins. A declared
/// boolean column that came back as `0` or `1` becomes a boolean — and so
/// does one that came back as PostgreSQL's `t` or `f`.
pub fn row_to_record(model: &str, columns: &[String], values: &[Value]) -> RecordMap {
    let mut record = RecordMap::new();
    let booleans = models::boolean_columns(model);
    for (column, value) in columns.iter().zip(values.iter()) {
        if column == EXTRA_COLUMN {
            if let Some(text) = value.as_str() {
                if let Ok(Value::Object(extra)) = mosql::parse_json(text) {
                    for (key, value) in extra.iter() {
                        if record.get(key).is_none() {
                            record.set(key.clone(), value.clone());
                        }
                    }
                }
            }
            continue;
        }
        let value = if booleans.contains(&column.as_str()) {
            match value {
                Value::Int(i) => Value::Bool(*i != 0),
                Value::Str(text) => match text.as_str() {
                    "t" | "true" | "TRUE" | "1" => Value::Bool(true),
                    "f" | "false" | "FALSE" | "0" => Value::Bool(false),
                    _ => value.clone(),
                },
                other => other.clone(),
            }
        } else {
            value.clone()
        };
        record.set(column.clone(), value);
    }
    record
}

/// A field the model does not declare cannot be compared.
pub fn check_field(model: &str, field: &str) -> AuthResult<()> {
    let declared = models::columns(model)
        .ok_or_else(|| AuthError::internal(format!("unknown model {model}")))?;
    if !declared.contains(&field) {
        return Err(AuthError::internal(format!(
            "{model} has no field {field:?}"
        )));
    }
    Ok(())
}

/// A model nobody has heard of cannot be queried.
pub fn check_model(model: &str) -> AuthResult<()> {
    if models::columns(model).is_none() {
        return Err(AuthError::internal(format!("unknown model {model}")));
    }
    Ok(())
}

/// An update may only set fields the model declares.
pub fn check_update(model: &str, update: &RecordMap) -> AuthResult<()> {
    for (key, _) in update.iter() {
        let declared = models::columns(model)
            .ok_or_else(|| AuthError::internal(format!("unknown model {model}")))?;
        if !declared.contains(&key.as_str()) {
            return Err(AuthError::internal(format!(
                "{model} has no field {key:?}; undeclared fields can only be set at create time"
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::object;

    /// The clauses a session lookup is made of.
    fn clauses() -> Vec<WhereClause> {
        vec![WhereClause::eq("token", Value::str("t1"))]
    }

    #[test]
    fn a_boolean_binds_as_a_number() {
        assert_eq!(param(Dialect::Sqlite, &Value::Bool(true)), Value::Int(1));
        assert_eq!(param(Dialect::Mysql, &Value::Bool(false)), Value::Int(0));
        assert_eq!(param(Dialect::Sqlite, &Value::Int(3)), Value::Int(3));
    }

    #[test]
    fn a_boolean_stays_a_boolean_for_postgres() {
        // PostgreSQL has a boolean type, and comparing a boolean column
        // with a number is an error there.
        assert_eq!(
            param(Dialect::Postgres, &Value::Bool(true)),
            Value::Bool(true)
        );
    }

    #[test]
    fn a_like_pattern_escapes_the_wildcards() {
        assert_eq!(like_escape(&Value::str("a%b_c")), "a\\%b\\_c");
    }

    #[test]
    fn the_extra_column_carries_what_the_table_does_not_declare() {
        let record = object! { "email" => Value::str("a@b.test"), "nickname" => Value::str("Ada") };
        let (sql, params) = insert_sql(Dialect::Sqlite, "user", &record).expect("insert");
        assert!(sql.starts_with("INSERT INTO \"user\" ("), "{sql}");
        assert!(sql.contains("\"email\""), "{sql}");
        assert!(sql.contains("\"data\""), "{sql}");
        // The extra column holds the undeclared field, as JSON.
        let extra = params.last().and_then(|v| v.as_str()).unwrap_or("");
        assert!(extra.contains("nickname"), "{extra}");
    }

    #[test]
    fn a_row_expands_the_extra_column_and_turns_integers_into_booleans() {
        let columns = vec![
            "id".to_string(),
            "emailVerified".to_string(),
            "data".to_string(),
        ];
        let values = vec![
            Value::str("u1"),
            Value::Int(1),
            Value::str(r#"{"nickname":"Ada"}"#),
        ];
        let record = row_to_record("user", &columns, &values);
        assert_eq!(record.get("emailVerified"), Some(&Value::Bool(true)));
        assert_eq!(record.get("nickname").and_then(|v| v.as_str()), Some("Ada"));
    }

    #[test]
    fn a_postgres_boolean_reads_back_as_a_boolean() {
        let columns = vec!["id".to_string(), "emailVerified".to_string()];
        let values = vec![Value::str("u1"), Value::str("t")];
        let record = row_to_record("user", &columns, &values);
        assert_eq!(record.get("emailVerified"), Some(&Value::Bool(true)));
    }

    #[test]
    fn sqlite_quotes_with_double_quotes_and_binds_with_a_question_mark() {
        let (sql, params) = select_one_sql(Dialect::Sqlite, "session", &clauses()).expect("select");
        assert_eq!(sql, "SELECT * FROM \"session\" WHERE \"token\" = ? LIMIT 1");
        assert_eq!(params, vec![Value::str("t1")]);
    }

    #[test]
    fn postgres_quotes_with_double_quotes_and_numbers_its_parameters() {
        let (sql, params) =
            select_one_sql(Dialect::Postgres, "session", &clauses()).expect("select");
        assert_eq!(
            sql,
            "SELECT * FROM \"session\" WHERE \"token\" = $1 LIMIT 1"
        );
        assert_eq!(params, vec![Value::str("t1")]);
    }

    #[test]
    fn mysql_quotes_with_backticks() {
        let (sql, params) = select_one_sql(Dialect::Mysql, "session", &clauses()).expect("select");
        assert_eq!(sql, "SELECT * FROM `session` WHERE `token` = ? LIMIT 1");
        assert_eq!(params, vec![Value::str("t1")]);
    }

    #[test]
    fn an_update_numbers_its_parameters_over_the_whole_statement() {
        let update = object! { "ipAddress" => Value::str("10.0.0.1") };
        let (sql, params) = update_sql(Dialect::Postgres, "session", &clauses(), &update)
            .expect("update")
            .expect("something to set");
        assert!(
            sql.starts_with("UPDATE \"session\" SET \"ipAddress\" = $1"),
            "{sql}"
        );
        // The timestamp is the second parameter, and the filter's is the
        // third: the numbering runs over the whole statement.
        assert!(sql.contains("\"updatedAt\" = $2"), "{sql}");
        assert!(sql.contains("WHERE \"token\" = $3"), "{sql}");
        assert_eq!(params.len(), 3);
        assert_eq!(params[0], Value::str("10.0.0.1"));
    }

    #[test]
    fn mysql_has_no_escape_clause_in_a_like() {
        let clause = WhereClause::new("identifier", FilterOp::Contains, Value::str("a"));
        let (sql, _) = where_sql(Dialect::Mysql, "verification", &[clause]).expect("where");
        assert_eq!(sql, "WHERE `identifier` LIKE ?");
        let clause = WhereClause::new("identifier", FilterOp::Contains, Value::str("a"));
        let (sql, _) = where_sql(Dialect::Postgres, "verification", &[clause]).expect("where");
        assert_eq!(sql, "WHERE \"identifier\" LIKE $1 ESCAPE '\\'");
    }

    #[test]
    fn a_list_of_values_is_numbered_in_order() {
        let clause = WhereClause::new(
            "id",
            FilterOp::In,
            Value::Array(vec![Value::str("a"), Value::str("b")]),
        );
        let (sql, params) = where_sql(Dialect::Postgres, "session", &[clause]).expect("where");
        assert_eq!(sql, "WHERE \"id\" IN ($1, $2)");
        assert_eq!(params.len(), 2);
    }
}
