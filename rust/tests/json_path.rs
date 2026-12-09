//! The rules for a JSON path, as the Rust port compiles them.
//!
//! A path segment ends up inside a SQL *string literal* (`'$.a.b'`,
//! `'{a,b}'`), so a segment that can end that literal can splice SQL:
//!
//!   filter({ "profile.x') OR 1=1 --": { $gt: 1 } })
//!     -> json_extract(profile, '$.x') OR 1=1 --') > 1
//!
//! The JavaScript implementation is the oracle; `tests/parity.rs` replays the
//! same corpus through both. These tests name the rules so that a change to
//! either side that breaks them says so.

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
    sql.trim_start_matches("SELECT * FROM users WHERE ")
        .to_string()
}

/// A segment that could end the SQL literal is refused, and nothing is
/// emitted.
#[test]
fn a_hostile_segment_is_refused() {
    for key in [
        "profile.x') OR 1=1 --",
        "profile.a;b",
        "profile.$x",
        "profile.a,b",
        "profile.a[b]",
        "profile.a{b}",
        "profile.a`b",
        "profile.a\\b",
    ] {
        let query = format!("{{\"{}\":{{\"$gt\":1}}}}", key);
        let result = Builder::full()
            .collection("users", Db::Sqlite)
            .unwrap()
            .find(&parse_json(&query).unwrap(), None)
            .unwrap()
            .to_sql();
        assert!(
            result.is_err(),
            "the path {:?} should have been refused, got {:?}",
            key,
            result
        );
    }
}

/// A JSON key is not an identifier, so the ordinary rules for one do not
/// apply: spaces, hyphens and non-ASCII letters are all legal.
#[test]
fn an_ordinary_key_is_legal() {
    assert_eq!(
        where_clause(r#"{"profile.a b":{"$gt":1}}"#, Db::Sqlite),
        "json_extract(profile, '$.a b') > 1"
    );
    assert_eq!(
        where_clause(r#"{"profile.a-b":{"$gt":1}}"#, Db::Sqlite),
        "json_extract(profile, '$.a-b') > 1"
    );
    assert_eq!(
        where_clause(r#"{"profile.名前":{"$gt":1}}"#, Db::Sqlite),
        "json_extract(profile, '$.名前') > 1"
    );
}

/// A numeric segment is an array index -- but only where the pattern matches
/// one, which is a dot followed by digits. `profile.0` is the key "0", and
/// SQLite reads it as `$.0`: `$.[0]` is not a path it accepts at all.
#[test]
fn a_numeric_segment_is_a_key_unless_it_follows_a_dot() {
    assert_eq!(
        where_clause(r#"{"profile.0":{"$gt":1}}"#, Db::Sqlite),
        "json_extract(profile, '$.0') > 1"
    );
    assert_eq!(
        where_clause(r#"{"profile.a.0":{"$gt":1}}"#, Db::Sqlite),
        "json_extract(profile, '$.a[0]') > 1"
    );
    assert_eq!(
        where_clause(r#"{"profile.0.1":{"$gt":1}}"#, Db::Sqlite),
        "json_extract(profile, '$.0[1]') > 1"
    );
}
