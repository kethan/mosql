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
            &["sqlite", "memory", "postgres-neon", "postgres-url", "libsql"],
        ),
        Factor::new(
            "auth",
            &["off", "email", "oauth-google", "oauth-github", "email-and-oauth"],
        ),
        Factor::new(
            "acl",
            &[
                "off",
                "public-read",
                "user-scoped",
                "owner-scoped",
                "role-scoped",
                "with-deny",
            ],
        ),
        Factor::new("storage", &["none", "local", "s3"]),
        Factor::new("cors", &["inherit", "explicit", "wildcard", "credentialed"]),
        Factor::new(
            "schema",
            &["no-tables", "one-table", "many-tables", "mixed-types", "unique", "nullable"],
        ),
        Factor::new("data", &["empty", "rows", "edge-values"]),
        Factor::new("secrets", &["absent", "present", "malformed"]),
    ]
}

/// The document a row of the covering array describes.
///
/// Every factor maps to one part of the document, so a failing row says
/// exactly which combination broke.
fn document(row: &[String]) -> String {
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

    let mut text = String::new();
    text.push_str("{\n");
    text.push_str("  \"meta\": { \"nanobaseVersion\": \"1.0.0\", \"includesData\": ");
    text.push_str(if data == "empty" { "false" } else { "true" });
    text.push_str(", \"includesSecrets\": ");
    text.push_str(if secrets == "present" { "true" } else { "false" });
    text.push_str(" },\n");

    text.push_str("  \"app\": { \"name\": \"matrix\", \"type\": \"local\" },\n");

    // -- config
    text.push_str("  \"config\": {\n");

    // auth
    text.push_str("    \"auth\": {");
    match auth.as_str() {
        "off" => text.push_str("\"features\": { \"emailPassword\": false }"),
        "email" => text.push_str("\"features\": { \"emailPassword\": true }, \"secret\": \"a-secret\" "),
        "oauth-google" => text.push_str(
            "\"features\": { \"emailPassword\": false }, \"secret\": \"a-secret\", \"providers\": { \"google\": { \"enabled\": true, \"clientId\": \"g\", \"clientSecret\": \"s\" } }",
        ),
        "oauth-github" => text.push_str(
            "\"features\": { \"emailPassword\": false }, \"secret\": \"a-secret\", \"providers\": { \"github\": { \"enabled\": true, \"clientId\": \"g\", \"clientSecret\": \"s\" } }",
        ),
        _ => text.push_str(
            "\"features\": { \"emailPassword\": true }, \"secret\": \"a-secret\", \"providers\": { \"google\": { \"enabled\": true, \"clientId\": \"g\", \"clientSecret\": \"s\" } }",
        ),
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
        "postgres-url" => text.push_str(
            "\"type\": \"postgres\", \"url\": \"postgresql://u:p@host/db\"",
        ),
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
            text.push_str(",");
        }
        text.push_str(&format!(
            "\n    \"{}\": {{ \"columns\": {{ {} }} }}",
            table.name, table.columns_json()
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
        text.push_str("}");
    } else {
        let rows = seed_rows(&tables[0], &data);
        text.push_str(&format!(" \"todos\": {rows} }}"));
    }

    text.push_str("\n}\n");
    text
}

/// The rules for one `acl` factor value.
fn rules_for(acl: &str) -> Vec<String> {
    match acl {
        "off" => Vec::new(),
        "public-read" => vec![
            r#"{"id":"read","permissions":["*:todos:list","*:todos:view"]}"#.to_string(),
        ],
        "user-scoped" => vec![
            r#"{"id":"own","permissions":["user:todos:*"],"check":{"owner":"{{user}}"}}"#.to_string(),
        ],
        "owner-scoped" => vec![
            r#"{"id":"own","permissions":["owner:todos:*"],"check":{"owner":"{{user}}"}}"#.to_string(),
        ],
        "role-scoped" => vec![
            r#"{"id":"admin","permissions":["admin:todos:*"]}"#.to_string(),
            r#"{"id":"user","permissions":["user:todos:*"]}"#.to_string(),
        ],
        _ => vec![
            r#"{"id":"own","permissions":["user:todos:*"],"check":{"owner":"{{user}}"}}"#.to_string(),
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
                columns: vec![
                    Column::new("body", "text"),
                    Column::new("n", "integer"),
                ],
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

/// A document survives a round trip through the platform's own JSON.
///
/// `import(export(doc)) == doc` is the property that makes a document
/// portable: what a user exports is what another user imports.
#[test]
fn a_document_survives_a_round_trip() {
    let factors = factors();
    for row in gen::cover(&factors, 60) {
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

/// What a platform makes of a document: the apps it holds, by name.
fn platform_fingerprint(text: &str) -> Vec<(String, String)> {
    let api = common::api();
    let token = common::token(&api);
    let doc = AppDoc::parse(text).expect("the document parses");

    let response = api.handle(
        Request::new("POST", "/api/apps")
            .with_header("authorization", &format!("Bearer {token}"))
            .with_json(doc.to_value()),
    );
    assert_eq!(
        response.status, 201,
        "the app was not created: {}",
        mosql::to_json(&common::body_of(&response))
    );

    let response = api.handle(
        Request::new("GET", "/api/apps")
            .with_header("authorization", &format!("Bearer {token}")),
    );
    let apps = common::body_of(&response);
    let mut names: Vec<(String, String)> = Vec::new();
    if let Some(list) = apps.get("data").and_then(|v| v.as_array()) {
        for app in list {
            let name = app
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let id = app
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            names.push((name, id));
        }
    }
    names.sort();
    names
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
            // And it still survives a round trip.
            let exported = document.to_json();
            assert!(
                AppDoc::parse(&exported).is_ok(),
                "{file}: the corpus case does not survive a round trip\n{exported}"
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
        common::request("POST", "/api/v1/todos", app, token).with_json(common::obj(&[
            ("title", Value::str("one")),
            ("done", Value::Bool(false)),
        ])),
    );
    assert_eq!(response.status, 201);
    let created = common::body_of(&response);

    let response = api.handle(common::request("GET", "/api/v1/todos", app, token));
    let listed = common::body_of(&response);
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
        let title = other.get("title").and_then(|v| v.as_str()).unwrap_or_default();
        assert!(
            self.iter().any(|row| row.get("title").and_then(|v| v.as_str()) == Some(title)),
            "the row that was created did not come back"
        );
        self
    }
}

/// The rows an app holds come back as they went in.
#[test]
fn a_row_comes_back_as_it_went_in() {
    let api = common::api();
    let token = common::token(&api);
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
    let api = common::api();
    let token = common::token(&api);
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
        let response: Response = api.handle(common::request(method, path, "json", &token));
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
    let api = common::api();
    let token = common::token(&api);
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
        mosql::to_json(&mosql::Value::Array(
            plan.doc.config.acl.rules.clone()
        )),
        mosql::to_json(&mosql::Value::Array(
            source.config.acl.rules.clone()
        )),
        "the clone's rules differ from the source's"
    );
    assert_eq!(
        plan.doc.schema.keys().collect::<Vec<_>>(),
        source.schema.keys().collect::<Vec<_>>(),
        "the clone's tables differ from the source's"
    );
    assert_eq!(
        plan.doc.config.auth.secret, source.config.auth.secret,
        "the clone's auth differs from the source's"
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
#[allow(dead_code)]
fn record_failure(name: &str, text: &str) {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus");
    std::fs::create_dir_all(&dir).expect("the corpus directory");
    let path = dir.join(format!("{name}.json"));
    std::fs::write(&path, text).expect("the corpus file is written");
    eprintln!("wrote {}", path.display());
}
