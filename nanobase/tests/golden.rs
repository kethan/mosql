//! The golden set: the documents that matter, written out by hand.
//!
//! The pairwise matrix in `config_matrix.rs` covers the combinations. It
//! cannot tell you that the *interesting* ones work, because coverage is
//! about pairs of values and the interesting cases are whole documents
//! that someone meant.
//!
//! So these are the ones that are written out: the empty app, the full
//! stack, the provider matrix, a clone round trip, and the shapes a
//! model is most likely to produce. Each one is checked for the same
//! properties as everything else — and the expected answer is written
//! down, so a change in behaviour is visible rather than merely
//! detected.

#![cfg(feature = "native")]

mod common;

use mosql::Value;
use nanobase::config::AppDoc;
use nanobase::platform::Platform;
use nanobase::Request;

/// A golden case: a document, and what the platform should say about it.
struct Case {
    name: &'static str,
    document: &'static str,
    /// Whether the platform should accept it.
    accepted: bool,
    /// What the platform should say, for the ones it refuses. A
    /// substring is enough: the message names the field, and the field
    /// is what matters.
    message: Option<&'static str>,
}

/// The golden set.
fn cases() -> Vec<Case> {
    vec![
        Case {
            name: "the empty app",
            document: r#"{ "app": { "name": "empty" } }"#,
            accepted: true,
            message: None,
        },
        Case {
            name: "the full stack",
            document: r#"{
              "meta": { "nanobaseVersion": "1.0.0", "includesData": true, "includesSecrets": true },
              "app": { "name": "full", "type": "local" },
              "config": {
                "auth": {
                  "features": { "emailPassword": true },
                  "providers": { "google": { "enabled": true, "clientId": "g", "clientSecret": "s" } },
                  "secret": "a-long-enough-secret"
                },
                "database": { "type": "sqlite" },
                "storage": {
                  "type": "local",
                  "local": { "basePath": "./data/files", "publicUrl": "http://localhost:3000/files" }
                },
                "email": { "enabled": true, "provider": "smtp", "host": "smtp.example.com", "port": 587, "from": "a@b.c" },
                "acl": {
                  "enabled": true,
                  "rules": [
                    { "id": "own", "permissions": ["user:todos:*"], "check": { "owner": "{{user}}" } }
                  ]
                },
                "cors": { "enabled": true, "origins": ["https://app.example.com"], "allowCredentials": true, "maxAge": 600 }
              },
              "schema": {
                "todos": { "columns": {
                  "title": { "type": "text", "notNull": true },
                  "done": { "type": "boolean", "default": false },
                  "due": { "type": "datetime" }
                } }
              },
              "data": { "todos": [ { "title": "write the spec", "done": false } ] }
            }"#,
            accepted: true,
            message: None,
        },
        Case {
            name: "a todo app with rules",
            document: r#"{
              "app": { "name": "todos" },
              "config": {
                "database": { "type": "memory" },
                "acl": { "enabled": true, "rules": [
                  { "id": "own", "name": "a user may do everything to their own tasks",
                    "permissions": ["user:todos:*"], "check": { "owner": "{{user}}" } },
                  { "id": "read", "permissions": ["*:todos:list", "*:todos:view"] }
                ] }
              },
              "schema": { "todos": { "columns": {
                "title": { "type": "text", "notNull": true },
                "owner": { "type": "text" }
              } } }
            }"#,
            accepted: true,
            message: None,
        },
        Case {
            name: "a public read-only app",
            document: r#"{
              "app": { "name": "prices" },
              "config": {
                "database": { "type": "memory" },
                "acl": { "enabled": false, "rules": [] }
              },
              "schema": { "prices": { "columns": {
                "sku": { "type": "text" }, "price": { "type": "real" }
              } } }
            }"#,
            accepted: true,
            message: None,
        },
        // -- the provider matrix
        Case {
            name: "one provider",
            document: r#"{
              "app": { "name": "one-provider" },
              "meta": { "includesSecrets": true },
              "config": {
                "auth": { "providers": { "google": { "enabled": true, "clientId": "g", "clientSecret": "s" } } },
                "database": { "type": "memory" }
              }
            }"#,
            accepted: true,
            message: None,
        },
        Case {
            name: "several providers",
            document: r#"{
              "app": { "name": "many-providers" },
              "meta": { "includesSecrets": true },
              "config": {
                "auth": { "providers": {
                  "google": { "enabled": true, "clientId": "g", "clientSecret": "s" },
                  "github": { "enabled": true, "clientId": "gh", "clientSecret": "ghs" },
                  "discord": { "enabled": false }
                } },
                "database": { "type": "memory" }
              }
            }"#,
            accepted: true,
            message: None,
        },
        Case {
            name: "a provider with no credentials",
            document: r#"{
              "app": { "name": "bare-provider" },
              "config": {
                "auth": { "providers": { "google": { "enabled": true } } },
                "database": { "type": "memory" }
              }
            }"#,
            accepted: true,
            message: None,
        },
        // -- the refusals
        Case {
            name: "an app with no name",
            document: r#"{ "app": { } }"#,
            accepted: false,
            message: Some("app.name"),
        },
        Case {
            name: "a document that is not an object",
            document: r#"[1, 2, 3]"#,
            accepted: false,
            message: Some("must be a JSON object"),
        },
        Case {
            name: "an unknown column type",
            document: r#"{
              "app": { "name": "bad-type" },
              "config": { "database": { "type": "memory" } },
              "schema": { "todos": { "columns": { "due": { "type": "date-time" } } } }
            }"#,
            accepted: false,
            message: Some("unknown column type"),
        },
        Case {
            name: "an unknown database provider",
            document: r#"{
              "app": { "name": "bad-provider" },
              "config": { "database": { "type": "postgres", "provider": "neon-postgres" } }
            }"#,
            accepted: false,
            message: Some("unknown provider"),
        },
        Case {
            name: "a provider that disagrees with the type",
            document: r#"{
              "app": { "name": "disagree" },
              "config": { "database": { "type": "postgres", "provider": "turso", "url": "https://x/y" } }
            }"#,
            accepted: false,
            message: Some("provider"),
        },
        Case {
            name: "an autoIncrement that is not a key",
            document: r#"{
              "app": { "name": "bad-autoincrement" },
              "config": { "database": { "type": "memory" } },
              "schema": { "todos": { "columns": { "n": { "type": "text", "primary": true, "autoIncrement": true } } } }
            }"#,
            accepted: false,
            message: Some("autoIncrement"),
        },
        Case {
            name: "two primary keys",
            document: r#"{
              "app": { "name": "two-keys" },
              "config": { "database": { "type": "memory" } },
              "schema": { "todos": { "columns": {
                "a": { "type": "integer", "primary": true }, "b": { "type": "integer", "primary": true }
              } } }
            }"#,
            accepted: false,
            message: Some("primary keys"),
        },
        Case {
            name: "a row that does not fit its column",
            document: r#"{
              "app": { "name": "bad-row" },
              "config": { "database": { "type": "memory" } },
              "schema": { "todos": { "columns": { "n": { "type": "integer" } } } },
              "data": { "todos": [ { "n": "not a number" } ] }
            }"#,
            accepted: false,
            message: Some("does not fit"),
        },
        Case {
            name: "auth without a secret",
            document: r#"{
              "app": { "name": "no-secret" },
              "config": {
                "auth": { "features": { "emailPassword": true } },
                "database": { "type": "memory" }
              }
            }"#,
            accepted: true,
            message: None,
        },
        Case {
            name: "a secret that is too short",
            document: r#"{
              "app": { "name": "short-secret" },
              "config": {
                "auth": { "features": { "emailPassword": true }, "secret": "short" },
                "database": { "type": "memory" }
              }
            }"#,
            accepted: false,
            message: Some("config.auth.secret"),
        },
    ]
}

/// Every golden case says what the platform should say about it.
#[test]
fn the_golden_cases_are_judged_as_written() {
    for case in cases() {
        let parsed = AppDoc::parse(case.document);
        match (&parsed, case.accepted) {
            (Ok(_), true) => {}
            (Ok(_), false) => panic!(
                "{}: the platform accepts this document, but it should be refused",
                case.name
            ),
            (Err(e), true) => panic!("{}: the platform refuses this document: {e}", case.name),
            (Err(e), false) => {
                let message = mosql::to_json(&e.to_wire());
                if let Some(want) = case.message {
                    assert!(
                        message.contains(want),
                        "{}: the refusal does not mention {want:?}: {message}",
                        case.name
                    );
                }
            }
        }
    }
}

/// Every golden case that should be accepted survives a round trip.
#[test]
fn the_golden_cases_survive_a_round_trip() {
    for case in cases() {
        if !case.accepted {
            continue;
        }
        let doc = AppDoc::parse(case.document).expect("the case is accepted");
        let exported = doc.to_json();
        let again = AppDoc::parse(&exported).unwrap_or_else(|e| {
            panic!(
                "{}: the exported document does not parse: {e}\n{exported}",
                case.name
            )
        });
        assert_eq!(
            mosql::to_json(&doc.to_value()),
            mosql::to_json(&again.to_value()),
            "{}: the round trip changed the document",
            case.name
        );
    }
}

/// The golden set is worth having: it is not all the same document.
#[test]
fn the_golden_set_is_not_all_the_same() {
    let documents: Vec<String> = cases().iter().map(|c| c.document.to_string()).collect();
    let mut unique = documents.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(
        unique.len(),
        documents.len(),
        "the golden set has a duplicate"
    );
    assert!(
        documents.len() >= 12,
        "the golden set has {} cases, which is too few to be worth much",
        documents.len()
    );
}

/// A golden case is created, and the app it names is the app that exists.
#[test]
fn a_golden_app_is_created() {
    let api = common::platform::api();
    let token = common::platform::token(&api);
    for case in cases() {
        if !case.accepted {
            continue;
        }
        let doc = AppDoc::parse(case.document).expect("the case is accepted");
        let response = api.handle(
            Request::new("POST", "/api/apps")
                .with_header("authorization", &format!("Bearer {token}"))
                .with_json(doc.to_value()),
        );
        assert_eq!(
            response.status,
            201,
            "{}: the app was not created: {}",
            case.name,
            mosql::to_json(&common::platform::body_of(&response))
        );
    }
}

/// The columns an app declares are kept when a row is written.
///
/// A field that is not a column, a value that does not fit its column
/// and a `notNull` column that is missing are all refused — the schema
/// is a promise, and the promise is kept at the API and not only in the
/// document.
#[test]
fn the_columns_are_kept_when_a_row_is_written() {
    let api = common::platform::api();
    let token = common::platform::token(&api);
    let auth = format!("Bearer {token}");
    let doc = r#"{
      "app": { "name": "columns" },
      "config": { "database": { "type": "memory" } },
      "schema": { "todos": { "columns": {
        "title": { "type": "text", "notNull": true },
        "count": { "type": "integer" }
      } } }
    }"#;
    let doc = nanobase::config::AppDoc::parse(doc).expect("the document is valid");
    let created = api.handle(
        Request::new("POST", "/api/apps")
            .with_header("Authorization", &auth)
            .with_json(doc.to_value()),
    );
    assert_eq!(created.status, 201);

    // A row that fits.
    let good = api.handle(
        common::platform::request("POST", "/api/v1/todos", "columns", &token).with_json(
            common::platform::obj(&[("title", Value::str("one")), ("count", Value::Int(3))]),
        ),
    );
    assert_eq!(
        good.status,
        201,
        "the good row was refused: {}",
        mosql::to_json(&common::platform::body_of(&good))
    );

    // A field that is not a column.
    let unknown = api.handle(
        common::platform::request("POST", "/api/v1/todos", "columns", &token).with_json(
            common::platform::obj(&[("title", Value::str("two")), ("nope", Value::Int(1))]),
        ),
    );
    assert_eq!(unknown.status, 400);
    assert!(
        common::platform::body_of(&unknown)
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .contains("nope"),
        "the refusal does not name the field"
    );

    // A value that does not fit its column.
    let wrong = api.handle(
        common::platform::request("POST", "/api/v1/todos", "columns", &token).with_json(
            common::platform::obj(&[
                ("title", Value::str("three")),
                ("count", Value::str("three")),
            ]),
        ),
    );
    assert_eq!(wrong.status, 400);

    // A `notNull` column that is missing.
    let missing = api.handle(
        common::platform::request("POST", "/api/v1/todos", "columns", &token)
            .with_json(common::platform::obj(&[("count", Value::Int(1))])),
    );
    assert_eq!(missing.status, 400);
}

/// A replacement is the whole row, so the whole row is checked.
///
/// The row as it will be — and not the fields that changed — has to fit
/// the columns the app declares: a `notNull` column the body leaves
/// out is a column the row will not have, and a field that is not a
/// column is a field the row may not hold.
#[test]
fn a_replacement_is_checked_against_the_columns() {
    let api = common::platform::api();
    let token = common::platform::token(&api);
    let doc = r#"{
      "app": { "name": "columns" },
      "config": { "database": { "type": "memory" } },
      "schema": { "todos": { "columns": {
        "title": { "type": "text", "notNull": true },
        "count": { "type": "integer" }
      } } }
    }"#;
    let doc = nanobase::config::AppDoc::parse(doc).expect("the document is valid");
    let created = api.handle(
        Request::new("POST", "/api/apps")
            .with_header("authorization", &format!("Bearer {token}"))
            .with_json(doc.to_value()),
    );
    assert_eq!(created.status, 201);

    let made = api.handle(
        common::platform::request("POST", "/api/v1/todos", "columns", &token).with_json(
            common::platform::obj(&[("title", Value::str("one")), ("count", Value::Int(3))]),
        ),
    );
    assert_eq!(made.status, 201);
    let id = common::platform::body_of(&made)
        .get("id")
        .and_then(|v| v.as_str())
        .expect("an id")
        .to_string();

    // A replacement that fits: the row as it will be has both columns.
    let good = api.handle(
        common::platform::request("PUT", &format!("/api/v1/todos/{id}"), "columns", &token)
            .with_json(common::platform::obj(&[
                ("title", Value::str("two")),
                ("count", Value::Int(4)),
            ])),
    );
    assert_eq!(
        good.status,
        200,
        "{}",
        mosql::to_json(&common::platform::body_of(&good))
    );

    // A replacement that leaves out a `notNull` column: the row would
    // not have it, and so it is refused.
    let missing = api.handle(
        common::platform::request("PUT", &format!("/api/v1/todos/{id}"), "columns", &token)
            .with_json(common::platform::obj(&[("count", Value::Int(5))])),
    );
    assert_eq!(missing.status, 400);

    // A field that is not a column.
    let unknown = api.handle(
        common::platform::request("PUT", &format!("/api/v1/todos/{id}"), "columns", &token)
            .with_json(common::platform::obj(&[
                ("title", Value::str("three")),
                ("nope", Value::Int(1)),
            ])),
    );
    assert_eq!(unknown.status, 400);
}

/// A column that is `unique` is a promise: two rows may not have the
/// same value in it.
#[test]
fn a_unique_column_holds() {
    let api = common::platform::api();
    let token = common::platform::token(&api);
    let doc = r#"{
      "app": { "name": "unique" },
      "config": { "database": { "type": "memory" } },
      "schema": { "todos": { "columns": {
        "title": { "type": "text", "unique": true }
      } } }
    }"#;
    let doc = nanobase::config::AppDoc::parse(doc).expect("the document is valid");
    let created = api.handle(
        Request::new("POST", "/api/apps")
            .with_header("authorization", &format!("Bearer {token}"))
            .with_json(doc.to_value()),
    );
    assert_eq!(created.status, 201);

    let first = api.handle(
        common::platform::request("POST", "/api/v1/todos", "unique", &token)
            .with_json(common::platform::obj(&[("title", Value::str("one"))])),
    );
    assert_eq!(first.status, 201);

    // The same value again is a conflict.
    let second = api.handle(
        common::platform::request("POST", "/api/v1/todos", "unique", &token)
            .with_json(common::platform::obj(&[("title", Value::str("one"))])),
    );
    assert_eq!(second.status, 409);

    // A different value is fine.
    let third = api.handle(
        common::platform::request("POST", "/api/v1/todos", "unique", &token)
            .with_json(common::platform::obj(&[("title", Value::str("two"))])),
    );
    assert_eq!(third.status, 201);
}

/// The rows a document carries are written when the app is made.
///
/// A document is a recipe, not a copy: applying it creates the app, its
/// tables, its rules and its rows.
#[test]
fn the_rows_a_document_carries_are_written() {
    let api = common::platform::api();
    let token = common::platform::token(&api);
    let document = r#"{
      "app": { "name": "seeded", "type": "local" },
      "config": { "database": { "type": "sqlite" } },
      "schema": { "todos": { "columns": { "title": { "type": "text" } } } },
      "data": { "todos": [ { "title": "one" }, { "title": "two" } ] }
    }"#;
    let doc = AppDoc::parse(document).expect("the document is valid");
    let response = api.handle(
        Request::new("POST", "/api/apps")
            .with_header("authorization", &format!("Bearer {token}"))
            .with_json(doc.to_value()),
    );
    assert_eq!(response.status, 201);
    let listed = api.handle(common::platform::request(
        "GET",
        "/api/v1/todos",
        "seeded",
        &token,
    ));
    assert_eq!(listed.status, 200);
    let body = common::platform::body_of(&listed);
    assert_eq!(body.get("total").and_then(|v| v.as_f64()), Some(2.0));
    let titles: Vec<String> = body
        .get("data")
        .and_then(|v| v.as_array())
        .map(|rows| {
            rows.iter()
                .filter_map(|r| r.get("title").and_then(|v| v.as_str()).map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(titles, vec!["one".to_string(), "two".to_string()]);
}

/// A clone of a golden app is the same app under another name.
#[test]
fn a_golden_app_clones() {
    for case in cases() {
        if !case.accepted {
            continue;
        }
        let source = AppDoc::parse(case.document).expect("the case is accepted");
        let record = nanobase::platform::AppRecord {
            id: "app_1".to_string(),
            doc: source.clone(),
            created_at: "2026-01-02T03:04:05Z".to_string(),
        };
        let request = nanobase::CloneRequest::named("the-clone");
        let plan = nanobase::clone::plan(&record, &request)
            .unwrap_or_else(|e| panic!("{}: the clone was not planned: {e}", case.name));
        assert_eq!(plan.doc.app.name, "the-clone");
        assert_eq!(
            plan.doc.config.database.raw_type, source.config.database.raw_type,
            "{}: the clone talks to a different database",
            case.name
        );
    }
}

/// The platform holds an app it was given, and its document is the one
/// that was asked for.
#[test]
fn the_platform_keeps_the_document_it_was_given() {
    let api = common::platform::api();
    let token = common::platform::token(&api);
    let doc = AppDoc::parse(
        r#"{
          "app": { "name": "kept" },
          "config": {
            "database": { "type": "memory" },
            "acl": { "enabled": true, "rules": [
              { "id": "r", "permissions": ["user:todos:*"], "check": { "owner": "{{user}}" } } ] }
          }
        }"#,
    )
    .unwrap();

    let response = api.handle(
        Request::new("POST", "/api/apps")
            .with_header("authorization", &format!("Bearer {token}"))
            .with_json(doc.to_value()),
    );
    assert_eq!(response.status, 201);

    let response = api.handle(
        Request::new("GET", "/api/apps/kept")
            .with_header("authorization", &format!("Bearer {token}")),
    );
    let body = common::platform::body_of(&response);
    let stored = body.get("doc").expect("the app has a document");
    let rules = stored
        .get("config")
        .and_then(|c| c.get("acl"))
        .and_then(|a| a.get("rules"))
        .and_then(|r| r.as_array())
        .expect("the rules are kept");
    assert_eq!(rules.len(), 1, "the rules were not kept");
}

/// An unknown key is an error, everywhere — the document is executable
/// policy, and a key that is quietly ignored is a policy that is quietly
/// wider than it looks like.
#[test]
fn an_unknown_key_is_an_error_at_every_level() {
    let cases = [
        (
            r#"{ "app": { "name": "a" }, "extra": 1 }"#,
            "extra",
            "at the top of the document",
        ),
        (
            r#"{ "app": { "name": "a" }, "config": { "rulez": {} } }"#,
            "config.rulez",
            "in the config",
        ),
        (
            r#"{ "app": { "name": "a", "kind": "x" } }"#,
            "app.kind",
            "in the app",
        ),
        (
            r#"{ "app": { "name": "a" }, "config": { "acl": { "enabled": true, "rulez": [] } } }"#,
            "config.acl.rulez",
            "in the rules block",
        ),
        (
            r#"{ "app": { "name": "a" }, "schema": { "t": { "colums": {} } } }"#,
            "schema.t.colums",
            "in a collection",
        ),
        (
            r#"{ "app": { "name": "a" }, "schema": { "t": { "columns": { "n": { "type": "text", "nulll": true } } } } }"#,
            "schema.t.columns.n.nulll",
            "in a column",
        ),
        (
            r#"{ "app": { "name": "a" }, "config": { "auth": { "providrs": {} } } }"#,
            "config.auth.providrs",
            "in the auth block",
        ),
    ];
    for (document, path, where_) in cases {
        let err = AppDoc::parse(document).expect_err("the document is refused");
        let message = mosql::to_json(&err.to_wire());
        assert!(
            message.contains(path),
            "{where_}: the refusal does not mention {path:?}: {message}"
        );
    }
}

/// The API answers an unknown route the same way whatever the app.
#[test]
fn an_unknown_route_is_a_404() {
    let api = common::platform::api();
    let token = common::platform::token(&api);
    let response = api.handle(common::platform::request(
        "GET",
        "/api/v1/nope",
        "x",
        &token,
    ));
    assert_eq!(response.status, 404);
    let body = common::platform::body_of(&response);
    assert_eq!(body.get("name").and_then(|v| v.as_str()), Some("NotFound"));
    assert_eq!(body.get("code").and_then(|v| v.as_f64()), Some(404.0));
}

/// The health check is open, and says what it is.
#[test]
fn the_health_check_is_open() {
    let api = common::platform::api();
    let response = api.handle(Request::new("GET", "/api/v1/health"));
    assert_eq!(response.status, 200);
    let body = common::platform::body_of(&response);
    assert_eq!(body.get("ok").and_then(|v| v.as_bool()), Some(true));
}

/// A collection with no rows is an empty list, not a 404.
///
/// The app is schemaless: a collection exists once something is written
/// to it, and reading one that has nothing in it is an empty page. A 404
/// is for a name the platform owns — `auth`, `storage`, `health` — and
/// for a row that is not there.
#[test]
fn a_collection_with_no_rows_is_an_empty_list() {
    let api = common::platform::api();
    let token = common::platform::token(&api);
    let doc = AppDoc::parse(
        r#"{ "app": { "name": "empty-app" }, "config": { "database": { "type": "memory" } } }"#,
    )
    .unwrap();
    api.handle(
        Request::new("POST", "/api/apps")
            .with_header("authorization", &format!("Bearer {token}"))
            .with_json(doc.to_value()),
    );
    let response = api.handle(common::platform::request(
        "GET",
        "/api/v1/nothing",
        "empty-app",
        &token,
    ));
    assert_eq!(response.status, 200);
    let body = common::platform::body_of(&response);
    assert_eq!(body.get("total").and_then(|v| v.as_f64()), Some(0.0));
    assert!(body.get("data").and_then(|v| v.as_array()).is_some());
}

/// A list is the envelope the specification says it is.
#[test]
fn a_list_is_the_envelope() {
    let api = common::platform::api();
    let token = common::platform::token(&api);
    let doc = AppDoc::parse(
        r#"{
          "app": { "name": "envelope" },
          "config": { "database": { "type": "memory" } },
          "schema": { "todos": { "columns": { "title": { "type": "text" } } } }
        }"#,
    )
    .unwrap();
    api.handle(
        Request::new("POST", "/api/apps")
            .with_header("authorization", &format!("Bearer {token}"))
            .with_json(doc.to_value()),
    );

    let response = api.handle(common::platform::request(
        "GET",
        "/api/v1/todos",
        "envelope",
        &token,
    ));
    assert_eq!(response.status, 200);
    let body = common::platform::body_of(&response);
    for key in ["total", "limit", "skip", "data"] {
        assert!(
            body.get(key).is_some(),
            "the list envelope has no {key}: {}",
            mosql::to_json(&body)
        );
    }
    assert_eq!(body.get("limit").and_then(|v| v.as_f64()), Some(20.0));
    assert_eq!(body.get("skip").and_then(|v| v.as_f64()), Some(0.0));
}

/// A limit above the cap is refused, not quietly clamped.
#[test]
fn a_limit_above_the_cap_is_refused() {
    let api = common::platform::api();
    let token = common::platform::token(&api);
    let doc = AppDoc::parse(
        r#"{ "app": { "name": "capped" }, "config": { "database": { "type": "memory" } } }"#,
    )
    .unwrap();
    api.handle(
        Request::new("POST", "/api/apps")
            .with_header("authorization", &format!("Bearer {token}"))
            .with_json(doc.to_value()),
    );

    let response = api.handle(common::platform::request(
        "GET",
        "/api/v1/todos?$limit=101",
        "capped",
        &token,
    ));
    assert_eq!(response.status, 400);
    let body = common::platform::body_of(&response);
    assert_eq!(body.get("code").and_then(|v| v.as_f64()), Some(400.0));
}

/// The platform's own API is a platform too.
#[test]
fn the_platform_works_without_an_app() {
    let mut platform = Platform::default();
    platform.ensure_jwt_secret();
    let apps = platform.apps.clone();
    assert!(
        apps.is_empty(),
        "a fresh platform should hold no apps, and it holds {}",
        apps.len()
    );
}

/// A value that is not a string is not a string.
#[test]
fn a_number_is_not_a_string() {
    let value = Value::Int(42);
    assert!(value.as_str().is_none());
    assert_eq!(value.as_f64(), Some(42.0));
}
