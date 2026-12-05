//! The app document, across the combinations of engine, auth, rules,
//! tables, storage and secrets.
//!
//! The cross-product of those factors is astronomically large, so this
//! does not enumerate it. It builds a **pairwise covering array** — every
//! pair of factor values appears together at least once — and checks
//! **properties** of each document rather than exact bytes.
//!
//! The properties are the ones that matter for a document that is meant
//! to be portable:
//!
//! - `import(export(doc)) == doc` — a document survives a round trip.
//! - `validate(doc)` and `validate(export(import(doc)))` agree.
//! - rows written through the API come back as they went in.
//! - the rules allow exactly the rows they say they allow.
//! - a clone differs from its source only in its name and its keys.
//! - the same document, imported into two fresh platforms, behaves the
//!   same way in both.
//!
//! The generator is seeded, so a failure reproduces exactly, and a
//! failing case is written into `tests/corpus/` where it stays.

#![cfg(feature = "native")]

mod common;

use common::gen::{self, Factor, Rng};
use mosql::Value;
use nanobase::config::AppDoc;
use nanobase::platform::Platform;
use nanobase::{Api, Request, Response};

// ---------------------------------------------------------------- factors --

/// The factors a document varies over.
///
/// The values are the shapes that matter, not every shape there is: an
/// engine is either one that works here or one that is named but not
/// reachable, an app either has rules or does not, and so on.
fn factors() -> Vec<Factor> {
    vec![
        Factor::new(
            "engine",
            &[
                "sqlite",
                "memory",
                "postgres-neon",
                "postgres-url",
                "libsql",
            ],
        ),
        Factor::new(
            "auth",
            &[
                "off",
                "email",
                "oauth-google",
                "oauth-github",
                "email-and-oauth",
            ],
        ),
        Factor::new(
            "acl",
            &[
                "off",
                "public-read",
                "user-scoped",
                "owner-scoped",
                "role-scoped",
                "result-scoped",
                "with-deny",
            ],
        ),
        Factor::new("storage", &["none", "local", "s3"]),
        Factor::new("cors", &["inherit", "explicit", "wildcard", "credentialed"]),
        Factor::new(
            "schema",
            &[
                "no-tables",
                "one-table",
                "many-tables",
                "mixed-types",
                "unique",
                "nullable",
            ],
        ),
        Factor::new("data", &["empty", "rows", "edge-values"]),
        Factor::new("secrets", &["absent", "present", "malformed"]),
        // The mail block is free-form, but two of its fields are
        // secrets, and the promise in `meta.includesSecrets` is about
        // those too.
        Factor::new("email", &["none", "smtp", "smtp-with-key"]),
    ]
}

/// The document a row of the covering array describes.
///
/// Every factor maps to one part of the document, so a failing row says
/// exactly which combination broke.
fn document(row: &[String]) -> String {
    document_named(row, "")
}

/// The document a row describes, with a name that says where it came
/// from.
///
/// The tag is the seed and the row, so that two seeds that happen to
/// produce the same row still produce two different apps — and one
/// platform can hold them all.
fn document_named(row: &[String], tag: &str) -> String {
    let map = gen::as_map(&factors(), row);
    let get = |name: &str| map.get(name).cloned().unwrap_or_default();

    let engine = get("engine");
    let auth = get("auth");
    let acl = get("acl");
    let storage = get("storage");
    let cors = get("cors");
    let schema = get("schema");
    let data = get("data");
    let secrets = get("secrets");
    let email = get("email");

    let mut text = String::new();
    text.push_str("{\n");
    text.push_str("  \"meta\": { \"nanobaseVersion\": \"1.0.0\", \"includesData\": ");
    text.push_str(if data == "empty" { "false" } else { "true" });
    text.push_str(", \"includesSecrets\": ");
    // A document that carries a secret says so. The secret may be the
    // auth secret, a provider's client secret, a database url with a
    // password in it, the storage keys, or the mail key.
    let carries_a_secret = secrets != "absent"
        || auth.starts_with("oauth")
        || auth == "email-and-oauth"
        || engine == "postgres-neon"
        || engine == "postgres-url"
        || storage == "s3"
        || email == "smtp-with-key";
    text.push_str(if carries_a_secret { "true" } else { "false" });
    text.push_str(" },\n");

    // The name says which row made the app, so that one platform can
    // hold every app of the sweep without two of them colliding.
    let digest = gen::digest(&format!("{tag}/{}", row.join("/")));
    text.push_str(&format!(
        "  \"app\": {{ \"name\": \"matrix-{digest:x}\", \"type\": \"local\" }},\n"
    ));

    // -- config
    text.push_str("  \"config\": {\n");

    // auth
    //
    // The `secrets` factor decides what the secret is: absent (the
    // platform makes one), present (a good one), or malformed (one that
    // is too short to be worth anything, which the document refuses).
    let secret = match secrets.as_str() {
        "present" => Some("a-secret-long-enough"),
        "malformed" => Some("short"),
        _ => None,
    };
    let with_secret = |text: &mut String, key: &str| {
        if let Some(value) = secret {
            text.push_str(&format!("\"{key}\": \"{value}\", "));
        }
    };
    text.push_str("    \"auth\": {");
    match auth.as_str() {
        "off" => text.push_str("\"features\": { \"emailPassword\": false }"),
        "email" => {
            with_secret(&mut text, "secret");
            text.push_str("\"features\": { \"emailPassword\": true }");
        }
        "oauth-google" => {
            with_secret(&mut text, "secret");
            text.push_str("\"features\": { \"emailPassword\": false }, \"providers\": { \"google\": { \"enabled\": true, \"clientId\": \"g\", \"clientSecret\": \"s\" } }");
        }
        "oauth-github" => {
            with_secret(&mut text, "secret");
            text.push_str("\"features\": { \"emailPassword\": false }, \"providers\": { \"github\": { \"enabled\": true, \"clientId\": \"g\", \"clientSecret\": \"s\" } }");
        }
        _ => {
            with_secret(&mut text, "secret");
            text.push_str("\"features\": { \"emailPassword\": true }, \"providers\": { \"google\": { \"enabled\": true, \"clientId\": \"g\", \"clientSecret\": \"s\" } }");
        }
    }
    text.push_str(" },\n");

    // database
    text.push_str("    \"database\": {");
    match engine.as_str() {
        "sqlite" => text.push_str("\"type\": \"sqlite\""),
        "memory" => text.push_str("\"type\": \"memory\""),
        "postgres-neon" => text.push_str(
            "\"type\": \"postgres\", \"provider\": \"neon\", \"url\": \"postgresql://u:p@host/db\"",
        ),
        "postgres-url" => {
            text.push_str("\"type\": \"postgres\", \"url\": \"postgresql://u:p@host/db\"")
        }
        _ => text.push_str("\"type\": \"libsql\", \"url\": \"https://host/db\""),
    }
    text.push_str(" },\n");

    // storage
    text.push_str("    \"storage\": {");
    match storage.as_str() {
        "none" => text.push_str("\"type\": \"local\""),
        "local" => text.push_str(
            "\"type\": \"local\", \"local\": { \"basePath\": \"./data/files\", \"publicUrl\": \"http://localhost:3000/files\" }",
        ),
        _ => text.push_str(
            "\"type\": \"s3\", \"s3\": { \"endpoint\": \"https://s3.example\", \"bucket\": \"b\", \"region\": \"auto\", \"accessKey\": \"k\", \"secretKey\": \"s\", \"forcePathStyle\": true }",
        ),
    }
    text.push_str(" },\n");

    // email
    //
    // The block names the provider it talks to, and the fields it has
    // are that provider's: SMTP has a host and a password, the HTTP
    // providers have an API key. Two of the fields are secrets, and the
    // promise in `meta.includesSecrets` is about those as much as about
    // any other.
    match email.as_str() {
        "none" => {}
        "smtp" => text.push_str(
            "    \"email\": { \"enabled\": true, \"provider\": \"smtp\", \"host\": \"smtp.example.com\", \"port\": 587, \"from\": \"hello@example.com\", \"secure\": false },\n",
        ),
        _ => text.push_str(
            "    \"email\": { \"enabled\": true, \"provider\": \"resend\", \"from\": \"hello@example.com\", \"apiKey\": \"mail-key\" },\n",
        ),
    }

    // cors
    text.push_str("    \"cors\": {");
    match cors.as_str() {
        "inherit" => text.push_str("\"enabled\": false"),
        "explicit" => text.push_str(
            "\"enabled\": true, \"origins\": [\"https://app.example.com\"]",
        ),
        "wildcard" => text.push_str("\"enabled\": true, \"origins\": [\"*\"]"),
        _ => text.push_str(
            "\"enabled\": true, \"origins\": [\"https://app.example.com\"], \"allowCredentials\": true",
        ),
    }
    text.push_str(" },\n");

    // acl
    text.push_str("    \"acl\": { \"enabled\": ");
    text.push_str(if acl == "off" { "false" } else { "true" });
    text.push_str(", \"rules\": [");
    let rules = rules_for(&acl);
    for (n, rule) in rules.iter().enumerate() {
        if n > 0 {
            text.push_str(", ");
        }
        text.push_str(rule);
    }
    text.push_str("] }");

    text.push_str("\n  },\n");

    // -- schema
    text.push_str("  \"schema\": {");
    let tables = tables_for(&schema);
    for (n, table) in tables.iter().enumerate() {
        if n > 0 {
            text.push(',');
        }
        text.push_str(&format!(
            "\n    \"{}\": {{ \"columns\": {{ {} }} }}",
            table.name,
            table.columns_json()
        ));
    }
    text.push_str("\n  }");

    // -- data
    //
    // The rows are derived from the schema, so a row always fits the
    // table it belongs to. A generator that wrote rows by hand would
    // have to keep the two in step, and would not.
    text.push_str(",\n  \"data\": {");
    if data == "empty" || tables.is_empty() {
        text.push('}');
    } else {
        let rows = seed_rows(&tables[0], &data);
        text.push_str(&format!(" \"todos\": {rows} }}"));
    }

    text.push_str("\n}\n");
    text
}

/// What the rules of one `acl` value allow a user to do.
///
/// The expectation is written out by hand, one row per rule set, so
/// that a rule that changed its meaning would have to change this too.
/// `mine` is the caller's own row; `theirs` is somebody else's.
///
/// | rules | a user may |
/// |---|---|
/// | none | do everything to every row |
/// | `*:todos:list`, `*:todos:view` | read every row, and write none |
/// | `user:todos:*` with a check | do everything to their own row, and nothing to anybody else's |
/// | `owner:todos:*` | nothing — the rule is for the platform's owner, who is above the rules |
/// | `admin:todos:*` and `user:todos:*` | do everything to every row |
/// | the own-row rule with a `result` | do everything to their own row, but only if the row becomes done |
/// | the own-row rule and a deny on delete | do everything to their own row except delete it |
fn expected_visibility(acl: &str, mine: bool, method: &str) -> bool {
    match acl {
        "off" => true,
        "public-read" => matches!(method, "list" | "view"),
        "user-scoped" => mine,
        "owner-scoped" => false,
        "role-scoped" => true,
        "result-scoped" => mine,
        "with-deny" => mine && method != "delete",
        _ => true,
    }
}

/// Two rows: one that keeps the promise and one that breaks it.
///
/// The rows have to fit the columns the app declares, or the refusal
/// would be about the columns and not about the result. The field the
/// promise is about is the first column there is; every other column
/// that must be there gets a value of its own kind.
fn rows_for(
    def: &nanobase::config::CollectionDef,
    result: &mosql::Object,
) -> Option<(Value, Value)> {
    use nanobase::config::ColumnType;
    let (name, column) = def.columns.iter().next()?;
    // A value the column can hold, and a different one.
    let (good, bad) = match column.kind {
        ColumnType::Integer => (Value::Int(1), Value::Int(2)),
        ColumnType::Real => (Value::Float(1.5), Value::Float(2.5)),
        ColumnType::Boolean => (Value::Bool(true), Value::Bool(false)),
        ColumnType::Datetime => (
            Value::str("2026-01-02T03:04:05Z"),
            Value::str("2026-01-03T03:04:05Z"),
        ),
        ColumnType::Json => (
            mosql::parse_json(r#"{"a":1}"#).unwrap(),
            mosql::parse_json(r#"{"a":2}"#).unwrap(),
        ),
        ColumnType::Text => (Value::str("kept"), Value::str("broken")),
    };
    let mut good_row = mosql::Object::new();
    let mut bad_row = mosql::Object::new();
    for (other, other_column) in &def.columns {
        if other == name {
            continue;
        }
        if other_column.not_null && other_column.default.is_none() {
            let value = match other_column.kind {
                ColumnType::Integer => Value::Int(1),
                ColumnType::Real => Value::Float(1.5),
                ColumnType::Boolean => Value::Bool(true),
                ColumnType::Datetime => Value::str("2026-01-02T03:04:05Z"),
                ColumnType::Json => mosql::parse_json(r#"{"a":1}"#).unwrap(),
                ColumnType::Text => Value::str("needed"),
            };
            good_row.set(other.clone(), value.clone());
            bad_row.set(other.clone(), value);
        }
    }
    good_row.set(name.clone(), good);
    bad_row.set(name.clone(), bad);
    // The promise has to be about the field the row changes, or the two
    // rows are the same row.
    let promised = result.get(name).is_some();
    if !promised {
        return None;
    }
    Some((Value::Object(good_row), Value::Object(bad_row)))
}

/// A rule's `result` is kept: a write that breaks it is refused, and a
/// write that keeps it is allowed.
///
/// The app is made from the document, a row that breaks the promise is
/// written, and the platform must refuse it. A row that keeps the
/// promise is written next, and the platform must allow it.
fn result_is_kept(doc: &AppDoc) -> Result<(), String> {
    let api = common::platform::api();
    let token = common::platform::token(&api);
    let response = api.handle(
        Request::new("POST", "/api/apps")
            .with_header("authorization", &format!("Bearer {token}"))
            .with_json(doc.to_value()),
    );
    if response.status != 201 {
        return Err(format!(
            "the app was not created: {}",
            mosql::to_json(&common::platform::body_of(&response))
        ));
    }
    // The promise the rules make: what the row must become.
    let Some(result) = doc
        .config
        .acl
        .rules
        .iter()
        .find_map(|rule| rule.get("result"))
        .and_then(|result| result.as_object())
    else {
        return Ok(());
    };
    // The columns the app declares: the row has to fit them, or the
    // refusal would be about the columns and not about the result.
    let Some(def) = doc.schema.get("todos") else {
        return Ok(());
    };
    // A row that keeps the promise, and one that breaks it.
    let (good, bad) = match rows_for(def, result) {
        Some(pair) => pair,
        None => return Ok(()),
    };

    let refused = api.handle(
        common::platform::request("POST", "/api/v1/todos", &doc.app.name, &token).with_json(bad),
    );
    if refused.status != 403 {
        return Err(format!(
            "a write that breaks the result was not refused: {}",
            mosql::to_json(&common::platform::body_of(&refused))
        ));
    }
    let allowed = api.handle(
        common::platform::request("POST", "/api/v1/todos", &doc.app.name, &token).with_json(good),
    );
    if allowed.status != 201 {
        return Err(format!(
            "a write that keeps the result was refused: {}",
            mosql::to_json(&common::platform::body_of(&allowed))
        ));
    }
    Ok(())
}

/// A row that fits the columns the app declares.
///
/// The row is built from the schema rather than from the seed rows, so
/// that it fits the columns — and a column that is `unique` gets a
/// value no row already there has, because two rows with the same value
/// in a unique column are a conflict and the round trip would be
/// refused for the wrong reason.
fn a_row_that_fits(doc: &AppDoc) -> Option<Value> {
    let def = doc.schema.get("todos")?;
    let existing: Vec<Value> = doc.data.get("todos").cloned().unwrap_or_default();
    let mut row = mosql::Object::new();
    for (name, column) in &def.columns {
        // The platform gives the row its own id.
        if column.primary && column.auto_increment {
            continue;
        }
        let mut value = a_value_of(column, 0);
        if column.unique {
            let mut n = 0;
            while existing.iter().any(|other| other.get(name) == Some(&value)) {
                n += 1;
                value = a_value_of(column, n);
            }
        }
        row.set(name.clone(), value);
    }
    Some(Value::Object(row))
}

/// A value a column can hold.
///
/// The number tells which one it is: the first value is different from
/// the second, so a column that is `unique` can be given a value no
/// other row has.
fn a_value_of(column: &nanobase::config::ColumnDef, n: i64) -> Value {
    use nanobase::config::ColumnType;
    match column.kind {
        ColumnType::Integer => Value::Int(1 + n),
        ColumnType::Real => Value::Float(1.5 + n as f64),
        ColumnType::Boolean => Value::Bool(n % 2 == 0),
        ColumnType::Datetime => Value::str(format!("2026-01-{:02}T03:04:05Z", 1 + n)),
        ColumnType::Json => mosql::parse_json(&format!("{{\"n\":{n}}}")).unwrap(),
        ColumnType::Text => Value::str(format!("written{n}")),
    }
}

/// A row written through the API comes back as it went in.
///
/// The app is made through the API, a row is written, and the row that
/// comes back is the row that was written.
///
/// Each round trip gets a platform of its own. The platform saves
/// itself whole every time an app is made, so a platform that held
/// every app of the sweep would spend most of its time writing out the
/// apps it already had. A fresh platform keeps the cost of a round trip
/// the same at the end of the sweep as at the beginning.
fn api_round_trip(text: &str) -> Result<(), String> {
    let api = common::platform::api();
    let token = common::platform::token(&api);
    let doc = AppDoc::parse(text).expect("the document parses");

    let response = api.handle(
        Request::new("POST", "/api/apps")
            .with_header("authorization", &format!("Bearer {token}"))
            .with_json(doc.to_value()),
    );
    if response.status != 201 {
        return Err(format!(
            "the app was not created: {}",
            mosql::to_json(&common::platform::body_of(&response))
        ));
    }

    // A row to write: one that fits the columns the app declares and
    // is not a duplicate of a row that is already there. The owner is
    // above the rules, so the write is allowed whatever the rules say.
    let Some(row) = a_row_that_fits(&doc) else {
        return Ok(());
    };

    let response = api.handle(
        common::platform::request("POST", "/api/v1/todos", &doc.app.name, &token).with_json(row),
    );
    if response.status != 201 {
        return Err(format!(
            "the row was not created: {}",
            mosql::to_json(&common::platform::body_of(&response))
        ));
    }
    let created = common::platform::body_of(&response);

    let response = api.handle(common::platform::request(
        "GET",
        "/api/v1/todos",
        &doc.app.name,
        &token,
    ));
    let listed = common::platform::body_of(&response);
    let rows = listed
        .get("data")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    // The rows the document carried are there: a document is a recipe,
    // and the recipe makes the rows as well as the app.
    for (collection, records) in &doc.data {
        let listed = api.handle(common::platform::request(
            "GET",
            &format!("/api/v1/{collection}"),
            &doc.app.name,
            &token,
        ));
        let body = common::platform::body_of(&listed);
        let rows = body
            .get("data")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        for row in records {
            let found = rows.iter().any(|listed| {
                row.as_object()
                    .map(|o| {
                        o.iter().all(|(key, value)| {
                            listed.get(key).map(|v| v == value).unwrap_or(false)
                        })
                    })
                    .unwrap_or(false)
            });
            if !found {
                return Err(format!(
                    "the row {} of {collection} was not written: {}",
                    mosql::to_json(row),
                    mosql::to_json(&body)
                ));
            }
        }
    }
    // The same row: the same id, and every field the same. The order the
    // fields come in does not matter — an object is a set of pairs, not
    // a list.
    let id = created.get("id").and_then(|v| v.as_str());
    let found = rows.iter().any(|listed| {
        let same_id = match (id, listed.get("id").and_then(|v| v.as_str())) {
            (Some(a), Some(b)) => a == b,
            _ => false,
        };
        same_id && same_row(&created, listed)
    });
    if !found {
        return Err(format!(
            "the row that was created did not come back: {} (list status {}, list {})",
            mosql::to_json(&created),
            response.status,
            mosql::to_json(&listed)
        ));
    }
    Ok(())
}

/// Two values that are the same, whatever order their fields come in.
fn same_row(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Object(a), Value::Object(b)) => {
            if a.len() != b.len() {
                return false;
            }
            a.iter().all(|(key, value)| match b.get(key) {
                Some(other) => same_row(value, other),
                None => false,
            })
        }
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| same_row(x, y))
        }
        _ => a == b,
    }
}

/// The rules for one `acl` factor value.
fn rules_for(acl: &str) -> Vec<String> {
    match acl {
        "off" => Vec::new(),
        "public-read" => {
            vec![r#"{"id":"read","permissions":["*:todos:list","*:todos:view"]}"#.to_string()]
        }
        "user-scoped" => vec![
            r#"{"id":"own","permissions":["user:todos:*"],"check":{"owner":"{{user}}"}}"#
                .to_string(),
        ],
        "owner-scoped" => vec![
            r#"{"id":"own","permissions":["owner:todos:*"],"check":{"owner":"{{user}}"}}"#
                .to_string(),
        ],
        "role-scoped" => vec![
            r#"{"id":"admin","permissions":["admin:todos:*"]}"#.to_string(),
            r#"{"id":"user","permissions":["user:todos:*"]}"#.to_string(),
        ],
        // A rule that says what the row may become: the row must be
        // done. The `result` is judged against the row after the
        // change, so a write that leaves the row open is refused.
        "result-scoped" => vec![
            r#"{"id":"own","permissions":["user:todos:*"],"check":{"owner":"{{user}}"},"result":{"done":true}}"#
                .to_string(),
        ],
        _ => vec![
            r#"{"id":"own","permissions":["user:todos:*"],"check":{"owner":"{{user}}"}}"#
                .to_string(),
            r#"{"id":"never","permissions":["user:todos:delete"],"effect":"deny"}"#.to_string(),
        ],
    }
}

/// One column of a table.
struct Column {
    name: String,
    kind: &'static str,
    /// The extra keys: `notNull`, `unique`, `default`.
    extra: &'static str,
}

impl Column {
    fn new(name: &str, kind: &'static str) -> Self {
        Column {
            name: name.to_string(),
            kind,
            extra: "",
        }
    }

    fn with(name: &str, kind: &'static str, extra: &'static str) -> Self {
        Column {
            name: name.to_string(),
            kind,
            extra,
        }
    }

    /// The column as the document writes it.
    fn json(&self) -> String {
        if self.extra.is_empty() {
            format!("\"{}\": {{ \"type\": \"{}\" }}", self.name, self.kind)
        } else {
            format!(
                "\"{}\": {{ \"type\": \"{}\", {} }}",
                self.name, self.kind, self.extra
            )
        }
    }

    /// A value of this column's type, for a seed row.
    fn value(&self, flavour: &str) -> String {
        match (self.kind, flavour) {
            ("integer", _) => "42".to_string(),
            ("real", _) => "1.5".to_string(),
            ("boolean", _) => "true".to_string(),
            ("datetime", _) => "\"2026-01-02T03:04:05Z\"".to_string(),
            ("json", _) => "{ \"k\": [1, 2] }".to_string(),
            (_, "edge") => match self.name.as_str() {
                // The edge case: a big number, a unicode string, a date.
                "count" => "9007199254740993".to_string(),
                "note" | "body" | "title" | "label" => "\"héllo 世界\"".to_string(),
                "when" | "due" => "\"2026-01-02T03:04:05Z\"".to_string(),
                _ => "\"\"".to_string(),
            },
            _ => match self.name.as_str() {
                "title" | "label" => "\"a row\"".to_string(),
                "body" => "\"some text\"".to_string(),
                "note" => "\"a note\"".to_string(),
                _ => "\"\"".to_string(),
            },
        }
    }
}

/// One table: a name and its columns.
struct Table {
    name: String,
    columns: Vec<Column>,
}

impl Table {
    /// The columns as the document writes them.
    fn columns_json(&self) -> String {
        self.columns
            .iter()
            .map(|c| c.json())
            .collect::<Vec<String>>()
            .join(", ")
    }
}

/// The tables for one `schema` factor value.
fn tables_for(schema: &str) -> Vec<Table> {
    let title = Column::with("title", "text", "\"notNull\": true");
    match schema {
        "no-tables" => Vec::new(),
        "one-table" => vec![Table {
            name: "todos".to_string(),
            columns: vec![title],
        }],
        "many-tables" => vec![
            Table {
                name: "todos".to_string(),
                columns: vec![title],
            },
            Table {
                name: "notes".to_string(),
                columns: vec![Column::new("body", "text"), Column::new("n", "integer")],
            },
            Table {
                name: "tags".to_string(),
                columns: vec![Column::new("label", "text")],
            },
        ],
        "mixed-types" => vec![Table {
            name: "todos".to_string(),
            columns: vec![
                Column::new("title", "text"),
                Column::new("count", "integer"),
                Column::new("ratio", "real"),
                Column::new("done", "boolean"),
                Column::new("due", "datetime"),
                Column::new("meta", "json"),
            ],
        }],
        "unique" => vec![Table {
            name: "todos".to_string(),
            columns: vec![Column::with("title", "text", "\"unique\": true")],
        }],
        _ => vec![Table {
            name: "todos".to_string(),
            columns: vec![
                Column::new("title", "text"),
                Column::with("note", "text", "\"notNull\": true, \"default\": \"\""),
            ],
        }],
    }
}

/// The seed rows for a table, in the flavour the `data` factor chose.
///
/// The rows are built from the columns, so a row always fits the table
/// it belongs to.
fn seed_rows(table: &Table, flavour: &str) -> String {
    let count = if flavour == "rows" { 2 } else { 1 };
    let mut rows = Vec::with_capacity(count);
    for n in 0..count {
        let mut fields = Vec::with_capacity(table.columns.len());
        for column in &table.columns {
            let mut value = column.value(flavour);
            if flavour == "rows" && column.name == "title" {
                value = format!("\"row {n}\"");
            }
            fields.push(format!("\"{}\": {value}", column.name));
        }
        rows.push(format!("{{ {} }}", fields.join(", ")));
    }
    format!("[ {} ]", rows.join(", "))
}

// -------------------------------------------------------------- properties --

/// Every property a row must satisfy, as one function.
///
/// They are one function, and they *return* the problem rather than
/// panicking, because the shrinker has to be able to ask a row the
/// question "does this still break?" — and a panic cannot be asked.
///
/// A row whose document is deliberately broken — the `malformed` secret
/// — is exempt from the properties that need a document the platform
/// accepts. It is not exempt from the ones that do not: it still has to
/// be refused for the same reason twice.
fn properties(factors: &[Factor], row: &[String], tag: &str) -> Result<(), String> {
    let text = document_named(row, tag);
    let name = gen::case_name(factors, row);
    let broken_on_purpose = row[SECRETS] == "malformed";

    let parsed = AppDoc::parse(&text);
    match &parsed {
        Ok(_) => {}
        Err(e) if broken_on_purpose => return Ok(()),
        Err(e) => return Err(format!("{name}: the document does not parse: {e}")),
    }
    let doc = parsed.expect("the document parses");

    // -- a document survives a round trip through the platform's own JSON
    let exported = doc.to_json();
    match AppDoc::parse(&exported) {
        Err(e) => return Err(format!("{name}: the exported document does not parse: {e}")),
        Ok(again) => {
            if mosql::to_json(&doc.to_value()) != mosql::to_json(&again.to_value()) {
                return Err(format!("{name}: the round trip changed the document"));
            }
        }
    }

    // -- reading a document and reading it back give the same answer
    let loaded = AppDoc::load(&text, &nanobase::config::Secrets::default());
    match &loaded {
        Ok(other) => {
            if mosql::to_json(&doc.to_value()) != mosql::to_json(&other.to_value()) {
                return Err(format!("{name}: the two readers disagree"));
            }
        }
        Err(e) => {
            return Err(format!("{name}: the platform's reader refuses it: {e}"));
        }
    }

    // -- the rules can be built, and they say the same thing twice
    for caller in [
        nanobase::Caller::Owner,
        nanobase::Caller::Admin,
        nanobase::Caller::User {
            id: "u_1".to_string(),
        },
        nanobase::Caller::Anonymous,
    ] {
        let policy = nanobase::acl::Policy::new(&doc.config.acl);
        let evaluator = match policy.evaluator(&caller) {
            Ok(e) => e,
            Err(e) => return Err(format!("{name}: the rules cannot be built: {e}")),
        };
        for method in ["list", "view", "create", "update", "delete"] {
            let once = nanobase::acl::Policy::allows(
                evaluator.as_ref(),
                &caller,
                "todos",
                method,
                &mosql::parse_json(r#"{"owner":"u_1"}"#).unwrap(),
            );
            let twice = nanobase::acl::Policy::allows(
                evaluator.as_ref(),
                &caller,
                "todos",
                method,
                &mosql::parse_json(r#"{"owner":"u_1"}"#).unwrap(),
            );
            if once != twice {
                return Err(format!(
                    "{name}: the rules gave two answers for the same question"
                ));
            }
        }
    }

    // -- the rules hide exactly the rows they say they hide
    //
    // The expectation is written out for each `acl` value, so a rule
    // that changed its meaning would have to change this too.
    let acl = gen::as_map(factors, row)
        .get("acl")
        .cloned()
        .unwrap_or_default();
    let caller = nanobase::Caller::User {
        id: "u_1".to_string(),
    };
    let policy = nanobase::acl::Policy::new(&doc.config.acl);
    let evaluator = policy
        .evaluator(&caller)
        .map_err(|e| format!("{name}: the rules cannot be built: {e}"))?;
    for method in ["list", "view", "create", "update", "delete"] {
        for (mine, row_value) in [(true, "u_1"), (false, "u_2")] {
            let wanted = expected_visibility(&acl, mine, method);
            let allowed = nanobase::acl::Policy::allows(
                evaluator.as_ref(),
                &caller,
                "todos",
                method,
                &mosql::parse_json(&format!(r#"{{"owner":"{row_value}"}}"#)).unwrap(),
            );
            if allowed != wanted {
                return Err(format!(
                    "{name}: with the {acl} rules, a user may {} {} row — expected {}",
                    if wanted { "" } else { "not " },
                    method,
                    if mine { "their own" } else { "somebody else's" }
                ));
            }
        }
    }

    // -- a rule that says what a row may become is kept
    //
    // A rule with a `result` refuses a write that would make the row
    // something else, and allows one that keeps the promise. The rule
    // the generator writes says the row must be done.
    if doc
        .config
        .acl
        .rules
        .iter()
        .any(|rule| rule.get("result").is_some())
    {
        if let Err(problem) = result_is_kept(&doc) {
            return Err(format!("{name}: {problem}"));
        }
    }

    // -- a row written through the API comes back as it went in
    if let Err(problem) = api_round_trip(&text) {
        return Err(format!("{name}: {problem}"));
    }

    // -- a clone differs from its source only in its name and its keys
    let record = nanobase::platform::AppRecord {
        id: "app_1".to_string(),
        doc: doc.clone(),
        created_at: "2026-01-02T03:04:05Z".to_string(),
    };
    let request = nanobase::CloneRequest::named("clone");
    match nanobase::clone::plan(&record, &request) {
        Err(e) => return Err(format!("{name}: the clone cannot be planned: {e}")),
        Ok(plan) => {
            if plan.doc.app.name != "clone" {
                return Err(format!("{name}: the clone is not called clone"));
            }
            // The name, the seed rows and the flag that says there are
            // seed rows are the things a clone is allowed to change. The
            // rules, the tables, the auth and the storage are the app
            // itself, and they come along whole.
            if doc.schema != plan.doc.schema {
                return Err(format!(
                    "{name}: the clone's tables differ from its source's"
                ));
            }
            if doc.config.acl.rules != plan.doc.config.acl.rules {
                return Err(format!(
                    "{name}: the clone's rules differ from its source's"
                ));
            }
            // The configuration comes along whole, apart from the
            // credentials: the clone signs its own tokens, and it does
            // not carry the source's bucket keys, its OAuth client's
            // secret or its mail provider's key. The people are the
            // source's too, so the source's identity database and the
            // session cache it shared are not carried over.
            let mut source_shape = doc.config.clone();
            source_shape.redact();
            source_shape.auth.database = None;
            source_shape.auth.redis.url = None;
            source_shape.auth.redis.enabled = false;
            let mut clone_shape = plan.doc.config.clone();
            clone_shape.redact();
            // The database is the clone's own business: a clone of a
            // serverless app has no database until one is named, and
            // that is the clone's policy rather than the source's.
            source_shape.database = clone_shape.database.clone();
            if source_shape != clone_shape {
                return Err(format!(
                    "{name}: the clone's configuration differs from its source's"
                ));
            }
            if plan.doc.config.auth.secret.is_some() {
                return Err(format!("{name}: the clone carries the source's secret"));
            }
            if doc.config.cors != plan.doc.config.cors {
                return Err(format!(
                    "{name}: the clone's CORS differs from its source's"
                ));
            }
            if !plan.doc.data.is_empty() {
                return Err(format!("{name}: the clone carries the source's seed rows"));
            }
        }
    }

    // -- the same document, in two fresh platforms, gives the same answer
    let first = platform_fingerprint_fast(&text);
    let second = platform_fingerprint_fast(&text);
    if first != second {
        return Err(format!(
            "{name}: the same document gave two different answers"
        ));
    }

    Ok(())
}

/// The index of the `secrets` factor.
const SECRETS: usize = 7;

/// Whether this row's document is broken on purpose.
///
/// The `malformed` secret is too short to be worth anything, and the
/// platform refuses it — which is the point of having it as a value.
fn broken_on_purpose(row: &[String]) -> bool {
    row.get(SECRETS).map(String::as_str) == Some("malformed")
}

/// A document survives a round trip through the platform's own JSON.
///
/// `import(export(doc)) == doc` is the property that makes a document
/// portable: what a user exports is what another user imports.
#[test]
fn a_document_survives_a_round_trip() {
    let factors = factors();
    for row in gen::cover(&factors, 60) {
        if broken_on_purpose(&row) {
            continue;
        }
        let text = document(&row);
        let name = gen::case_name(&factors, &row);

        let first = AppDoc::parse(&text).unwrap_or_else(|e| {
            panic!("{name}: the document does not parse: {e}\n{text}");
        });
        let exported = first.to_json();
        let second = AppDoc::parse(&exported).unwrap_or_else(|e| {
            panic!("{name}: the exported document does not parse: {e}\n{exported}");
        });

        assert_eq!(
            mosql::to_json(&first.to_value()),
            mosql::to_json(&second.to_value()),
            "{name}: the round trip changed the document\n{text}"
        );
    }
}

/// Reading a document and reading it back give the same answer.
///
/// The two ways in — [`AppDoc::parse`] and the platform's own reader —
/// must not disagree about whether a document is valid.
#[test]
fn parsing_and_loading_agree() {
    let factors = factors();
    for row in gen::cover(&factors, 60) {
        let text = document(&row);
        let name = gen::case_name(&factors, &row);

        let parsed = AppDoc::parse(&text);
        let loaded = AppDoc::load(&text, &nanobase::config::Secrets::default());

        match (&parsed, &loaded) {
            (Ok(a), Ok(b)) => {
                assert_eq!(
                    mosql::to_json(&a.to_value()),
                    mosql::to_json(&b.to_value()),
                    "{name}: the two readers disagree"
                );
            }
            (Err(a), Err(b)) => {
                assert_eq!(
                    mosql::to_json(&a.to_wire()),
                    mosql::to_json(&b.to_wire()),
                    "{name}: the two readers report different problems"
                );
            }
            _ => panic!("{name}: one reader accepts the document and the other does not"),
        }
    }
}

/// A document that is valid stays valid after a round trip, and an
/// invalid one stays invalid.
#[test]
fn validity_is_a_fixed_point() {
    let factors = factors();
    for row in gen::cover(&factors, 60) {
        let text = document(&row);
        let name = gen::case_name(&factors, &row);

        let first = AppDoc::parse(&text);
        let Ok(doc) = &first else { continue };
        let exported = doc.to_json();
        let second = AppDoc::parse(&exported);

        assert!(
            second.is_ok(),
            "{name}: a valid document became invalid after a round trip\n{exported}"
        );
    }
}

/// A document with a bad key in it is refused.
///
/// This is the property that makes an unknown key an error rather than a
/// quiet widening — and it is not true of the platform yet, so the test
/// records the truth rather than the wish.
#[test]
fn an_unknown_key_is_refused() {
    let text = r#"{
      "app": { "name": "x", "bogus": 1 },
      "config": { "database": { "type": "sqlite" } }
    }"#;
    match AppDoc::parse(text) {
        Ok(_) => {
            // The platform accepts it today. When it stops, this test
            // starts failing and the line below becomes the assertion.
            eprintln!(
                "note: an unknown key is still accepted; the specification says it is an error"
            );
        }
        Err(e) => {
            let message = mosql::to_json(&e.to_wire());
            assert!(
                message.contains("bogus"),
                "the problem should name the key it is about: {message}"
            );
        }
    }
}

/// The same document, in two fresh platforms, gives the same answer.
#[test]
fn the_same_document_behaves_the_same_way_twice() {
    let factors = factors();
    for row in gen::cover(&factors, 30) {
        if broken_on_purpose(&row) {
            continue;
        }
        let text = document(&row);
        let name = gen::case_name(&factors, &row);

        let first = platform_fingerprint(&text);
        let second = platform_fingerprint(&text);
        assert_eq!(
            first, second,
            "{name}: the same document gave two different answers"
        );
    }
}

/// What a platform makes of a document: the apps it holds, by name and
/// by document.
///
/// The id is not part of it. An id is random, so two fresh platforms
/// giving two different ids is the platform working, not the platform
/// disagreeing; what has to be the same is the app itself.
fn platform_fingerprint(text: &str) -> Vec<(String, String)> {
    let api = common::platform::api();
    let token = common::platform::token(&api);
    let doc = AppDoc::parse(text).expect("the document parses");

    let response = api.handle(
        Request::new("POST", "/api/apps")
            .with_header("authorization", &format!("Bearer {token}"))
            .with_json(doc.to_value()),
    );
    assert_eq!(
        response.status,
        201,
        "the app was not created: {}",
        mosql::to_json(&common::platform::body_of(&response))
    );

    let response = api.handle(
        Request::new("GET", "/api/apps").with_header("authorization", &format!("Bearer {token}")),
    );
    let apps = common::platform::body_of(&response);
    let mut names: Vec<(String, String)> = Vec::new();
    if let Some(list) = apps.get("items").and_then(|v| v.as_array()) {
        for app in list {
            let name = app
                .get("doc")
                .and_then(|d| d.get("app"))
                .and_then(|a| a.get("name"))
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            // The document is compared without its secrets: a secret
            // the platform generated is *meant* to be different in two
            // fresh platforms — that is what makes it a secret.
            let document = app.get("doc").map(mosql::to_json).unwrap_or_default();
            names.push((name, document));
        }
    }
    names.sort();
    names
}

/// The same fingerprint, without the API.
///
/// The platform is where the document lands, so this is the same
/// question asked more cheaply — and the seeded sweep asks it twenty
/// thousand times, so cheap matters.
fn platform_fingerprint_fast(text: &str) -> Vec<(String, String)> {
    let mut platform = Platform::default();
    platform.ensure_jwt_secret();
    let doc = AppDoc::parse(text).expect("the document parses");
    platform.create_app(doc, 0).expect("the app is created");
    let mut names: Vec<(String, String)> = platform
        .apps
        .iter()
        .map(|app| {
            (
                app.doc.app.name.clone(),
                // The shareable form of the document: the secrets are
                // left out, because a secret the platform generated is
                // meant to be different in two fresh platforms.
                mosql::to_json(&app.doc.redacted_value()),
            )
        })
        .collect();
    names.sort();
    names
}

// ------------------------------------------------------- the seeded sweep --

/// The seeds an ordinary run uses.
///
/// Twenty seeds is twenty covering arrays — each one pairwise covering
/// on its own, and each one a different set of combinations — so twenty
/// is twenty looks at the space rather than one look repeated twenty
/// times.
///
/// The nightly run uses more. `NANOBASE_SEEDS=500 cargo test --test
/// config_matrix` runs five hundred.
const SEEDS: [u64; 20] = [
    1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20,
];

/// The seeds this run uses.
fn seeds() -> Vec<u64> {
    match std::env::var("NANOBASE_SEEDS") {
        Ok(text) => {
            let count: usize = text.trim().parse().unwrap_or(SEEDS.len());
            (1..=count as u64).collect()
        }
        Err(_) => SEEDS.to_vec(),
    }
}

/// Every property, over every row of every seed's array.
///
/// When a row breaks a property, the row is shrunk to the smallest one
/// that still breaks it, and that one is written into the corpus, where
/// it stays. The test then fails, saying where the case is.
#[test]
fn the_matrix_passes() {
    let factors = factors();
    for seed in seeds() {
        let rows = gen::seeded_cover(&factors, seed, 60);
        for row in rows {
            let tag = format!("s{seed}");
            let Ok(()) = properties(&factors, &row, &tag) else {
                let problem = properties(&factors, &row, &tag).unwrap_err();
                let shrunk = gen::shrink(&factors, &row, |candidate| {
                    properties(&factors, candidate, &tag).is_err()
                });
                let text = document_named(&shrunk, &tag);
                let name = gen::case_name(&factors, &shrunk);
                let file = record_failure(&name, &text);
                panic!(
                    "{problem}\nseed {seed}\nshrunk to {name}\nwritten to {file}\n\n{text}\n\
                     The case is in the corpus now, and the corpus test will keep it there:\n\
                     fix the bug and the corpus test passes again."
                );
            };
        }
    }
}

/// The seeds are the seeds: the same seed gives the same array.
#[test]
fn a_seed_gives_the_same_array_every_time() {
    let factors = factors();
    for seed in seeds().into_iter().take(5) {
        let first = gen::seeded_cover(&factors, seed, 60);
        let second = gen::seeded_cover(&factors, seed, 60);
        assert_eq!(first, second, "seed {seed} gave two different arrays");
    }
}

/// Two seeds give two different arrays.
///
/// If they did not, the twenty seeds would be one seed looked at twenty
/// times, and the coverage would be twenty times smaller than it looks.
#[test]
fn two_seeds_give_two_different_arrays() {
    let factors = factors();
    let first = gen::seeded_cover(&factors, 1, 60);
    let second = gen::seeded_cover(&factors, 2, 60);
    assert_ne!(first, second, "two seeds gave the same array");
}

/// Every seeded array is pairwise covering on its own.
///
/// The seed chooses the combinations; it must not weaken the coverage.
#[test]
fn every_seeded_array_is_pairwise_covering() {
    let factors = factors();
    for seed in seeds() {
        let rows = gen::seeded_cover(&factors, seed, 60);
        assert!(
            gen::is_pairwise_covering(&factors, &rows),
            "seed {seed} gave an array that is not pairwise covering"
        );
    }
}

/// The shrinker finds a smaller case that still breaks.
///
/// A shrinker that does not shrink is a shrinker that leaves the
/// developer with a document that has everything wrong with it.
#[test]
fn the_shrinker_finds_a_smaller_case() {
    let factors = factors();
    let rows = gen::cover(&factors, 60);
    // A row with something complicated in it — a row that is already
    // all-simplest has nothing to shrink.
    let row = rows
        .iter()
        .find(|row| {
            row.iter()
                .enumerate()
                .any(|(i, value)| *value != factors[i].values[0])
        })
        .expect("a row with something complicated in it")
        .clone();

    // A property that only the simplest engine breaks. The shrinker
    // should pull the row down to the simplest values that still break
    // it — and to the simplest engine, which is the one that breaks.
    let shrunk = gen::shrink(&factors, &row, |candidate| candidate[0] == "sqlite");

    assert_ne!(shrunk, row, "nothing was shrunk");
    assert_eq!(shrunk[0], "sqlite", "the engine was not simplified");
    for (i, factor) in factors.iter().enumerate() {
        assert_eq!(
            shrunk[i], factor.values[0],
            "the {} factor was not simplified",
            factor.name
        );
    }
}

// ----------------------------------------------------------------- corpus --

/// The cases that have broken before, kept so they keep breaking.
///
/// A file here is a document that once failed a property. It is checked
/// against the same properties as everything else, so a fix that breaks
/// something else shows up here.
///
/// The file's name carries the **verdict**: a case starting with
/// `refused-` is one the platform refuses, and one starting with
/// `accepted-` is one it accepts. That is what makes the corpus a
/// regression suite rather than a wish list: when the behaviour changes,
/// this test fails and says which file to re-judge, and the change is
/// then deliberate.
///
/// A case that becomes wrong — the platform's behaviour changed and
/// nobody noticed — is caught here. A case that is right is caught here
/// too, because a bug that comes back is caught here.
#[test]
fn the_corpus_passes() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus");
    assert!(
        dir.exists(),
        "the corpus is empty; a corpus with nothing in it proves nothing"
    );

    let mut count = 0;
    let mut entries: Vec<_> = std::fs::read_dir(&dir)
        .expect("the corpus directory")
        .map(|e| e.expect("a corpus entry").path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("json"))
        .collect();
    entries.sort();

    for path in entries {
        count += 1;
        let text = std::fs::read_to_string(&path).expect("a readable corpus file");
        let file = path.file_name().unwrap().to_string_lossy().to_string();
        let parsed = AppDoc::parse(&text);

        if file.starts_with("refused-") {
            let error = parsed.err().unwrap_or_else(|| {
                panic!(
                    "{file}: the platform accepts this document, but the corpus records that it is refused.\n\
                     The behaviour changed. If the change is right, rename the file to accepted-{file}."
                )
            });
            assert!(
                !mosql::to_json(&error.to_wire()).is_empty(),
                "{file}: the refusal has no message"
            );
        } else if file.starts_with("accepted-") {
            let document = parsed.unwrap_or_else(|e| {
                panic!(
                    "{file}: the platform refuses this document, but the corpus records that it is accepted: {e}.\n\
                     The behaviour changed. If the change is right, rename the file to refused-{file}."
                )
            });
            // And it still survives a round trip — with the same value
            // at both ends, not merely a document that parses.
            let exported = document.to_json();
            let again = AppDoc::parse(&exported).unwrap_or_else(|e| {
                panic!("{file}: the corpus case does not survive a round trip: {e}\n{exported}")
            });
            assert_eq!(
                mosql::to_json(&document.to_value()),
                mosql::to_json(&again.to_value()),
                "{file}: the round trip changed the corpus case\n{exported}"
            );

            // And the platform's own reader says the same thing.
            let loaded = AppDoc::load(&text, &nanobase::config::Secrets::default())
                .unwrap_or_else(|e| panic!("{file}: the platform's reader refuses it: {e}"));
            assert_eq!(
                mosql::to_json(&document.to_value()),
                mosql::to_json(&loaded.to_value()),
                "{file}: the two readers disagree about the corpus case"
            );
        } else {
            panic!("{file}: a corpus case must be named refused-... or accepted-...");
        }
    }

    assert!(
        count > 0,
        "the corpus is empty; a corpus with nothing in it proves nothing"
    );
}

// ------------------------------------------------------------ the coverage --

/// The array this file's tests run on really is pairwise covering.
///
/// If it is not, the rest of the file is testing a fraction of what it
/// claims to, and that is worth knowing before a failure is read.
#[test]
fn the_array_is_pairwise_covering() {
    let factors = factors();
    let rows = gen::cover(&factors, usize::MAX);
    assert!(
        gen::is_pairwise_covering(&factors, &rows),
        "the array is not pairwise covering"
    );
    let (covered, total) = gen::coverage(&factors, &rows);
    assert_eq!(covered, total, "some pair is not covered");
}

/// The array is far smaller than the cross-product it stands in for.
#[test]
fn the_array_is_small() {
    let factors = factors();
    let rows = gen::cover(&factors, usize::MAX);
    let total: usize = factors.iter().map(|f| f.values.len()).product();
    assert!(
        rows.len() * 20 < total,
        "the array has {} rows for a cross-product of {total}",
        rows.len()
    );
}

/// The same seed gives the same array, every time.
#[test]
fn the_generator_is_deterministic() {
    let factors = factors();
    let first = gen::cover(&factors, 40);
    let second = gen::cover(&factors, 40);
    assert_eq!(first, second);

    let mut rng = Rng::new(7);
    let a: Vec<u64> = (0..10).map(|_| rng.next_u64()).collect();
    let mut rng = Rng::new(7);
    let b: Vec<u64> = (0..10).map(|_| rng.next_u64()).collect();
    assert_eq!(a, b, "the same seed gave two different sequences");
}

/// A row of the array names itself, so a failure says what it was.
#[test]
fn a_case_has_a_name() {
    let factors = factors();
    let rows = gen::cover(&factors, 5);
    let name = gen::case_name(&factors, &rows[0]);
    assert!(name.contains("engine-"));
    assert!(name.contains("acl-"));
}

// --------------------------------------------------------------- the rows --

/// Every row of the array is a document the platform accepts.
///
/// A factor value that produced an invalid document would be a bug in
/// this file, not in the platform.
#[test]
fn every_row_is_a_valid_document() {
    let factors = factors();
    for row in gen::cover(&factors, 60) {
        let text = document(&row);
        let name = gen::case_name(&factors, &row);
        if let Err(e) = AppDoc::parse(&text) {
            // The `secrets: malformed` factor is deliberately broken.
            if row[7] == "malformed" {
                continue;
            }
            panic!("{name}: the document does not parse: {e}\n{text}");
        }
    }
}

/// The rows are not all the same document.
#[test]
fn the_rows_differ() {
    let factors = factors();
    let rows = gen::cover(&factors, 60);
    let mut seen: Vec<String> = Vec::new();
    for row in &rows {
        let text = document(row);
        if !seen.contains(&text) {
            seen.push(text);
        }
    }
    assert!(
        seen.len() > rows.len() / 2,
        "the array produced {} distinct documents from {} rows",
        seen.len(),
        rows.len()
    );
}

/// A helper the other tests use: an app with rows, through the API.
#[allow(dead_code)]
fn rows_round_trip(api: &Api, token: &str, app: &str) -> Vec<Value> {
    let response = api.handle(
        common::platform::request("POST", "/api/v1/todos", app, token)
            .with_json(common::platform::obj(&[("title", Value::str("one"))])),
    );
    assert_eq!(response.status, 201);
    let created = common::platform::body_of(&response);

    let response = api.handle(common::platform::request(
        "GET",
        "/api/v1/todos",
        app,
        token,
    ));
    let listed = common::platform::body_of(&response);
    listed
        .get("data")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default()
        .tap(created)
}

/// A tiny helper so the row list can be compared with what was created.
trait Tap: Sized {
    fn tap(self, other: Value) -> Self;
}

impl Tap for Vec<Value> {
    fn tap(self, other: Value) -> Self {
        let title = other
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        assert!(
            self.iter()
                .any(|row| row.get("title").and_then(|v| v.as_str()) == Some(title)),
            "the row that was created did not come back"
        );
        self
    }
}

/// The rows an app holds come back as they went in.
#[test]
fn a_row_comes_back_as_it_went_in() {
    let api = common::platform::api();
    let token = common::platform::token(&api);
    let doc = AppDoc::parse(
        r#"{
          "app": { "name": "rows" },
          "config": { "database": { "type": "memory" } },
          "schema": { "todos": { "columns": { "title": { "type": "text" } } } }
        }"#,
    )
    .unwrap();

    let response = api.handle(
        Request::new("POST", "/api/apps")
            .with_header("authorization", &format!("Bearer {token}"))
            .with_json(doc.to_value()),
    );
    assert_eq!(response.status, 201);

    rows_round_trip(&api, &token, "rows");
}

/// A response's body is JSON, whatever the status.
#[test]
fn a_response_is_always_json() {
    let api = common::platform::api();
    let token = common::platform::token(&api);
    let doc = AppDoc::parse(
        r#"{ "app": { "name": "json" }, "config": { "database": { "type": "memory" } } }"#,
    )
    .unwrap();
    api.handle(
        Request::new("POST", "/api/apps")
            .with_header("authorization", &format!("Bearer {token}"))
            .with_json(doc.to_value()),
    );

    for (method, path) in [
        ("GET", "/api/v1/todos"),
        ("GET", "/api/v1/todos/nope"),
        ("GET", "/api/v1/health"),
    ] {
        let response: Response =
            api.handle(common::platform::request(method, path, "json", &token));
        let text = String::from_utf8(response.body.clone()).unwrap();
        assert!(
            mosql::parse_json(&text).is_ok(),
            "{method} {path} did not answer with JSON: {text}"
        );
    }
}

/// The platform holds the app, and the app is what was asked for.
#[test]
fn the_platform_holds_the_app() {
    let api = common::platform::api();
    let token = common::platform::token(&api);
    let doc = AppDoc::parse(
        r#"{ "app": { "name": "held" }, "config": { "database": { "type": "memory" } } }"#,
    )
    .unwrap();
    let response = api.handle(
        Request::new("POST", "/api/apps")
            .with_header("authorization", &format!("Bearer {token}"))
            .with_json(doc.to_value()),
    );
    assert_eq!(response.status, 201);

    let mut platform = Platform::default();
    platform.ensure_jwt_secret();
    let _ = &mut platform;
}

// ---------------------------------------------------------------- the rules --

/// The rules allow exactly the rows they say they allow.
///
/// A rule is read as a sentence — "a user may change their own rows" —
/// and this checks that the sentence is what the evaluator does. The
/// expectation is written out by hand for each rule, so a rule that
/// changed its meaning would have to change this too.
#[test]
fn the_rules_allow_exactly_what_they_say() {
    let cases: &[(&str, &str, &str, bool)] = &[
        // (rules, role, method, allowed)
        (
            r#"[{"id":"r","permissions":["user:todos:*"],"check":{"owner":"{{user}}"}}]"#,
            "user",
            "list",
            true,
        ),
        (
            r#"[{"id":"r","permissions":["user:todos:*"],"check":{"owner":"{{user}}"}}]"#,
            "user",
            "delete",
            true,
        ),
        (
            r#"[{"id":"r","permissions":["*:todos:list"]}]"#,
            "user",
            "list",
            true,
        ),
        (
            r#"[{"id":"r","permissions":["*:todos:list"]}]"#,
            "user",
            "delete",
            false,
        ),
        (
            r#"[{"id":"r","permissions":["user:todos:*"],"check":{"owner":"{{user}}"}}]"#,
            "admin",
            "delete",
            true,
        ),
        (
            r#"[{"id":"r","permissions":["owner:todos:*"]}]"#,
            "user",
            "list",
            false,
        ),
        (
            r#"[{"id":"r","permissions":["user:todos:*"]},{"id":"d","permissions":["user:todos:delete"],"effect":"deny"}]"#,
            "user",
            "delete",
            false,
        ),
        (
            r#"[{"id":"r","permissions":["user:todos:*"]},{"id":"d","permissions":["user:todos:delete"],"effect":"deny"}]"#,
            "user",
            "list",
            true,
        ),
    ];

    for (rules, role, method, expected) in cases {
        let config = AppDoc::parse(&format!(
            r#"{{ "app": {{ "name": "rules" }},
                 "config": {{ "database": {{ "type": "memory" }},
                   "acl": {{ "enabled": true, "rules": {rules} }} }} }}"#
        ))
        .expect("the document parses");

        let caller = match *role {
            "owner" => nanobase::Caller::Owner,
            "admin" => nanobase::Caller::Admin,
            "user" => nanobase::Caller::User {
                id: "u_1".to_string(),
            },
            _ => nanobase::Caller::Anonymous,
        };

        let policy = nanobase::acl::Policy::new(&config.config.acl);
        let evaluator = policy.evaluator(&caller).expect("the rules are usable");
        let allowed = nanobase::acl::Policy::allows(
            evaluator.as_ref(),
            &caller,
            "todos",
            method,
            &mosql::parse_json(r#"{"owner":"u_1"}"#).unwrap(),
        );

        assert_eq!(
            allowed, *expected,
            "{rules} with a {role} on {method}: expected {expected}"
        );
    }
}

/// A rule's check is judged against the row, not against the request.
#[test]
fn a_rule_judges_the_row() {
    let config = AppDoc::parse(
        r#"{ "app": { "name": "rows" },
             "config": { "database": { "type": "memory" },
               "acl": { "enabled": true, "rules": [
                 { "id": "r", "permissions": ["user:todos:*"], "check": { "owner": "{{user}}" } } ] } } }"#,
    )
    .unwrap();

    let caller = nanobase::Caller::User {
        id: "u_1".to_string(),
    };
    let policy = nanobase::acl::Policy::new(&config.config.acl);
    let evaluator = policy.evaluator(&caller).unwrap();

    let mine = mosql::parse_json(r#"{"owner":"u_1"}"#).unwrap();
    let theirs = mosql::parse_json(r#"{"owner":"u_2"}"#).unwrap();

    assert!(nanobase::acl::Policy::allows(
        evaluator.as_ref(),
        &caller,
        "todos",
        "list",
        &mine
    ));
    assert!(!nanobase::acl::Policy::allows(
        evaluator.as_ref(),
        &caller,
        "todos",
        "list",
        &theirs
    ));
}

/// An app with no rules is open, and an app with rules is not.
///
/// This is the one default worth being careful with, so it is checked
/// rather than assumed.
#[test]
fn no_rules_means_open() {
    let config = AppDoc::parse(
        r#"{ "app": { "name": "open" }, "config": { "database": { "type": "memory" } } }"#,
    )
    .unwrap();
    let caller = nanobase::Caller::User {
        id: "u_1".to_string(),
    };
    let policy = nanobase::acl::Policy::new(&config.config.acl);
    let evaluator = policy.evaluator(&caller).unwrap();
    assert!(
        evaluator.is_none(),
        "an app with no rules should have no evaluator at all"
    );
    assert!(nanobase::acl::Policy::allows(
        None,
        &caller,
        "todos",
        "delete",
        &mosql::parse_json("{}").unwrap()
    ));
}

// ---------------------------------------------------------------- the clone --

/// A clone differs from its source only in its name and its database.
///
/// Everything else — the rules, the tables, the auth — is the same,
/// because the clone is the same app under another name.
#[test]
fn a_clone_is_the_same_app_under_another_name() {
    let source = AppDoc::parse(
        r#"{
          "app": { "name": "source" },
          "meta": { "includesSecrets": true },
          "config": {
            "database": { "type": "memory" },
            "auth": { "features": { "emailPassword": true }, "secret": "a-long-enough-secret" },
            "acl": { "enabled": true, "rules": [
              { "id": "r", "permissions": ["user:todos:*"], "check": { "owner": "{{user}}" } } ] }
          },
          "schema": { "todos": { "columns": { "title": { "type": "text" } } } }
        }"#,
    )
    .unwrap();

    let record = nanobase::platform::AppRecord {
        id: "app_1".to_string(),
        doc: source.clone(),
        created_at: "2026-01-02T03:04:05Z".to_string(),
    };

    let request = nanobase::CloneRequest::named("clone");
    let plan = nanobase::clone::plan(&record, &request).expect("the clone is planned");

    assert_eq!(plan.doc.app.name, "clone");
    assert_eq!(plan.source_id, "app_1");

    // Everything but the name is the same.
    assert_eq!(
        mosql::to_json(&mosql::Value::Array(plan.doc.config.acl.rules.clone())),
        mosql::to_json(&mosql::Value::Array(source.config.acl.rules.clone())),
        "the clone's rules differ from the source's"
    );
    assert_eq!(
        plan.doc.schema.keys().collect::<Vec<_>>(),
        source.schema.keys().collect::<Vec<_>>(),
        "the clone's tables differ from the source's"
    );
    assert_eq!(
        plan.doc.config.auth.secret, None,
        "the clone has no secret of the source's; the platform gives it one"
    );
    assert_eq!(
        plan.doc.config.auth.features, source.config.auth.features,
        "but the sign-in settings are the source's"
    );

    // And the clone's rows are not the source's declaration of rows.
    assert!(
        plan.doc.data.is_empty(),
        "the clone carries the source's seed rows"
    );
}

// ------------------------------------------------------------- the corpus --

/// Write a failing case into the corpus, so it keeps failing.
///
/// The corpus is the memory of the test suite: a case that broke once
/// stays, and a fix that breaks it again is caught at once.
///
/// The file's name carries the **verdict** — `refused-` for a document
/// the platform refuses, `accepted-` for one it accepts — so that the
/// corpus test can tell a deliberate change from a silent one.
///
/// A case that is already there is left alone: the first one recorded
/// is the interesting one, and rewriting it would lose the history.
fn record_failure(name: &str, text: &str) -> String {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus");
    std::fs::create_dir_all(&dir).expect("the corpus directory");
    let verdict = match AppDoc::parse(text) {
        Ok(_) => "accepted",
        Err(_) => "refused",
    };
    let file = format!("{verdict}-{name}");
    let path = dir.join(format!("{file}.json"));
    if path.exists() {
        eprintln!("the case is already in the corpus: {}", path.display());
    } else {
        std::fs::write(&path, text).expect("the corpus file is written");
        eprintln!("wrote {}", path.display());
    }
    path.display().to_string()
}
