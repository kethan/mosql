//! MongoDB's NULL semantics, as the Rust port compiles them.
//!
//! SQL's three-valued logic drops NULL rows: `col != 25` is NULL -- not
//! true -- when the column is NULL, so the row disappears. MongoDB happily
//! returns it, because a null value is "not equal to 25". The JavaScript
//! implementation is the oracle here, and `tests/parity.rs` replays the same
//! corpus through both; these tests name the contract so a change to either
//! side that breaks it says so.
//!
//! The same three-valued logic is why `$not` has to admit the null rows
//! explicitly, and why `{ field: null }` needs `IS NULL` rather than
//! `= NULL` -- which is never true.

use mosql::{parse_json, Builder, Db};

/// The `WHERE` clause of a find over `users`.
fn where_clause(query: &str, db: Db) -> String {
    let sql = Builder::full()
        .collection("users", db)
        .unwrap()
        .find(&parse_json(query).unwrap(), None)
        .unwrap()
        .to_sql()
        .unwrap();
    // `SELECT * FROM users WHERE <clause>` and nothing else.
    sql.trim_start_matches("SELECT * FROM users WHERE ")
        .to_string()
}

/// `$ne` also matches the rows whose value is NULL.
#[test]
fn not_equal_keeps_the_null_rows() {
    assert_eq!(
        where_clause(r#"{"age":{"$ne":30}}"#, Db::Sqlite),
        "age IS NULL OR age != 30"
    );
    assert_eq!(
        where_clause(r#"{"age":{"$ne":30}}"#, Db::Pg),
        "age IS NULL OR age != 30"
    );
    assert_eq!(
        where_clause(r#"{"age":{"$ne":30}}"#, Db::Mysql),
        "age IS NULL OR age != 30"
    );
}

/// The other comparisons keep plain SQL semantics: NULL never satisfies
/// `>`, `<` or `=`.
#[test]
fn the_other_comparisons_keep_sql_semantics() {
    assert_eq!(
        where_clause(r#"{"age":{"$gt":30}}"#, Db::Sqlite),
        "age > 30"
    );
    assert_eq!(where_clause(r#"{"age":{"$lte":30}}"#, Db::Pg), "age <= 30");
}

/// `$nin` is "not any of these", and a null value is none of them.
#[test]
fn not_in_keeps_the_null_rows() {
    assert_eq!(
        where_clause(r#"{"age":{"$nin":[1,2]}}"#, Db::Sqlite),
        "(age IS NULL OR age NOT IN (1, 2))"
    );
}

/// A `null` member of `$nin` is an explicit exclusion, so the null rows are
/// no longer part of the answer.
#[test]
fn not_in_with_a_null_member_excludes_the_null_rows() {
    assert_eq!(
        where_clause(r#"{"age":{"$nin":[1,null]}}"#, Db::Sqlite),
        "(age IS NOT NULL AND age NOT IN (1))"
    );
    assert_eq!(
        where_clause(r#"{"age":{"$nin":[null]}}"#, Db::Sqlite),
        "age IS NOT NULL"
    );
}

/// `$in` with a `null` member matches the null rows as well.
#[test]
fn in_with_a_null_member_keeps_the_null_rows() {
    assert_eq!(
        where_clause(r#"{"age":{"$in":[1,2]}}"#, Db::Sqlite),
        "age IN (1, 2)"
    );
    assert_eq!(
        where_clause(r#"{"age":{"$in":[1,null]}}"#, Db::Sqlite),
        "(age IN (1) OR age IS NULL)"
    );
    assert_eq!(
        where_clause(r#"{"age":{"$in":[null]}}"#, Db::Sqlite),
        "age IS NULL"
    );
}

/// `{ field: null }` is MongoDB's "equals null", which also matches a
/// missing field. `= NULL` is never true.
#[test]
fn a_null_value_is_an_is_null() {
    assert_eq!(
        where_clause(r#"{"deleted_at":null}"#, Db::Sqlite),
        "deleted_at IS NULL"
    );
    assert_eq!(
        where_clause(r#"{"deleted_at":{"$eq":null}}"#, Db::Sqlite),
        "deleted_at IS NULL"
    );
}

/// `$not` is "does not match this predicate", and MongoDB reads that as
/// including the null rows.
#[test]
fn not_admits_the_null_rows() {
    assert_eq!(
        where_clause(r#"{"age":{"$not":{"$gt":30}}}"#, Db::Sqlite),
        "(age IS NULL OR NOT (age > 30))"
    );
}

/// An inner `$nin` already matches the null rows, so negating it must not
/// re-admit them: `$not{$nin:[5]}` excludes the null rows in MongoDB.
#[test]
fn not_over_not_in_does_not_admit_the_null_rows() {
    assert_eq!(
        where_clause(r#"{"age":{"$not":{"$nin":[5]}}}"#, Db::Sqlite),
        "NOT ((age IS NULL OR age NOT IN (5)))"
    );
}

/// A top-level `$not` is a plain negation: it negates whatever the filter
/// compiled to.
#[test]
fn a_top_level_not_is_a_plain_negation() {
    assert_eq!(
        where_clause(r#"{"$not":{"age":{"$gt":30}}}"#, Db::Sqlite),
        "NOT (age > 30)"
    );
}

/// A JSON path is a field too, so it names itself in the null branch.
#[test]
fn a_json_path_names_itself() {
    assert_eq!(
        where_clause(r#"{"profile.age":{"$ne":30}}"#, Db::Sqlite),
        "json_extract(profile, '$.age') IS NULL OR json_extract(profile, '$.age') != 30"
    );
}
