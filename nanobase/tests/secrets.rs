//! The secret references: a document may point at a secret instead of
//! carrying it.
//!
//! A reference is `${SECRET_NAME}` — the name of a variable in an
//! approved source, and nothing else. It is a pointer, not a value: it
//! is not redacted, it does not break the promise in
//! `meta.includesSecrets`, and an export keeps it as a reference rather
//! than as an empty credential that looks operational.

mod common;

use nanobase::config::Secrets;
use nanobase::AppDoc;

// The API half of the story needs the native edition: the serverless
// edition has no API to talk to.
#[cfg(feature = "native")]
use common::platform::{body_of, obj, request, service, token};
#[cfg(feature = "native")]
use mosql::Value;
#[cfg(feature = "native")]
use nanobase::Api;

/// A source with one secret in it.
fn source() -> Secrets {
    Secrets::from_pairs([("SECRET_DATA_DB_URL", "postgres://user:pw@host/db")])
}

/// The problems in a document, each with the path it is about.
fn problems(doc: &str, secrets: &Secrets) -> Vec<(String, String)> {
    match AppDoc::load(doc, secrets) {
        Err(e) => e
            .issues
            .iter()
            .map(|i| (i.path.clone(), i.message.clone()))
            .collect(),
        Ok(_) => Vec::new(),
    }
}

#[test]
fn a_reference_is_resolved_from_the_source() {
    let doc = r#"{
  "app": { "name": "rows" },
  "config": { "database": { "type": "postgres", "url": "${SECRET_DATA_DB_URL}" } }
}"#;
    let parsed = AppDoc::load(doc, &source()).expect("the reference resolves");
    assert_eq!(
        parsed.config.database.url.as_deref(),
        Some("postgres://user:pw@host/db"),
        "the value is the one the source holds"
    );
    // And the document now carries a secret, so it says so.
    assert!(
        parsed.meta.includes_secrets,
        "the resolved document admits to the secret it now holds"
    );
}

#[test]
fn a_reference_that_is_not_set_is_refused() {
    let doc = r#"{
  "app": { "name": "rows" },
  "config": { "database": { "type": "postgres", "url": "${SECRET_NOT_SET}" } }
}"#;
    let found = problems(doc, &source());
    let (path, message) = found
        .iter()
        .find(|(p, _)| p == "config.database.url")
        .unwrap_or_else(|| panic!("the reference is not reported: {found:?}"));
    assert_eq!(path, "config.database.url");
    assert!(
        message.contains("SECRET_NOT_SET"),
        "the refusal names the secret that is not set: {message}"
    );
}

#[test]
fn a_reference_is_not_a_secret_the_document_carries() {
    // The promise in `meta.includesSecrets` is about the file, and the
    // file points at a secret rather than carrying one: it is not
    // lying.
    let doc = r#"{
  "meta": { "includesSecrets": false },
  "app": { "name": "rows" },
  "config": { "database": { "type": "postgres", "url": "${SECRET_DATA_DB_URL}" } }
}"#;
    // The file as it was written: a pointer, and not a value.
    let value = mosql::parse_json(doc).expect("JSON");
    let file = AppDoc::read_value(&value).expect("the file reads");
    assert!(
        !file
            .secret_paths()
            .contains(&"config.database.url".to_string()),
        "the file carries no secret: {:?}",
        file.secret_paths()
    );
    // And the file is accepted: it did not lie about what it carries.
    let parsed = AppDoc::load(doc, &source()).expect("the file is not a liar");
    // The document the platform holds has the value in it now, so it
    // says so.
    assert!(
        parsed.meta.includes_secrets,
        "the resolved document admits to the secret it now holds"
    );
}

#[test]
fn a_reference_survives_the_redaction() {
    // An export keeps the pointer: a document somebody can use, rather
    // than an empty credential that looks operational.
    let doc = r#"{
  "app": { "name": "rows" },
  "config": { "database": { "type": "postgres", "url": "${SECRET_DATA_DB_URL}" } }
}"#;
    // The document as it was written — the reference, not the value.
    let value = mosql::parse_json(doc).expect("JSON");
    let unresolved = AppDoc::from_value(&value);
    assert!(
        unresolved.is_err(),
        "a reference that cannot be resolved is refused: {:?}",
        unresolved.err().map(|e| e.to_string())
    );

    // And the redaction of a document that holds the reference keeps it.
    let parsed = AppDoc::read_value(&value).expect("the shape");
    let redacted = parsed.to_json_redacted();
    assert!(
        redacted.contains("${SECRET_DATA_DB_URL}"),
        "the reference survives the redaction: {redacted}"
    );
}

#[test]
fn something_that_is_not_a_secret_is_not_a_reference() {
    // A pointer to nothing is a configuration that cannot work, and it
    // is told so rather than stored.
    let doc = r#"{
  "app": { "name": "rows" },
  "config": { "database": { "type": "postgres", "url": "${MY_PASSWORD}" } }
}"#;
    let found = problems(doc, &source());
    let (_, message) = found
        .iter()
        .find(|(p, _)| p == "config.database.url")
        .unwrap_or_else(|| panic!("the pointer is not reported: {found:?}"));
    assert!(
        message.contains("SECRET_NAME"),
        "the refusal says what a reference looks like: {message}"
    );
}

#[test]
fn a_reference_is_resolved_only_where_it_is_one() {
    // A row may hold a `${...}` of its own, and that is the row's
    // business: only the configuration is walked.
    let doc = r#"{
  "app": { "name": "rows" },
  "schema": { "notes": { "columns": { "body": { "type": "text" } } } },
  "data": { "notes": [ { "body": "${SECRET_DATA_DB_URL}" } ] }
}"#;
    AppDoc::load(doc, &source()).expect("the row is the row's business");
}

// ---------------------------------------------------------------- the api ---

#[cfg(feature = "native")]
#[test]
fn the_api_resolves_a_reference_from_its_source() {
    // The platform's own source: the environment, or whatever the
    // operator gave it. A document that points at a secret is resolved
    // against it, and the value is what is stored.
    let api = Api::new(service()).with_secrets(source());
    let token = token(&api);
    let response = api.handle(
        request("POST", "/api/apps", "", &token).with_json(obj(&[("name", Value::str("rows"))])),
    );
    assert_eq!(response.status, 201, "the app is made");

    let response = api.handle(
        request("PUT", "/api/v1/management/config", "rows", &token).with_json(obj(&[(
            "database",
            obj(&[
                ("type", Value::str("postgres")),
                ("url", Value::str("${SECRET_DATA_DB_URL}")),
            ]),
        )])),
    );
    assert_eq!(
        response.status,
        200,
        "the configuration is applied: {}",
        mosql::to_json(&body_of(&response))
    );

    // The configuration in force is the resolved one: the pointer is
    // gone, and what is left of it is the database it names — the
    // password in the URL is a secret, and the world does not see it.
    let response = api.handle(request("GET", "/api/v1/management/config", "rows", &token));
    assert_eq!(response.status, 200);
    let config = body_of(&response);
    assert_eq!(
        config
            .get("database")
            .and_then(|d| d.get("url"))
            .and_then(|u| u.as_str()),
        Some("postgres://host/db"),
        "the value is in force: {config:?}"
    );

    // And the platform holds the value: the owner may ask for it.
    let response = api.handle(request(
        "GET",
        "/api/apps/rows?includeSecrets=true",
        "",
        &token,
    ));
    assert_eq!(response.status, 200);
    let app = body_of(&response);
    assert_eq!(
        app.get("doc")
            .and_then(|d| d.get("config"))
            .and_then(|c| c.get("database"))
            .and_then(|d| d.get("url"))
            .and_then(|u| u.as_str()),
        Some("postgres://user:pw@host/db"),
        "the platform holds the value: {app:?}"
    );
}

#[cfg(feature = "native")]
#[test]
fn the_api_refuses_a_reference_it_cannot_resolve() {
    let api = Api::new(service()).with_secrets(source());
    let token = token(&api);
    let response = api.handle(
        request("POST", "/api/apps", "", &token).with_json(obj(&[("name", Value::str("rows"))])),
    );
    assert_eq!(response.status, 201, "the app is made");

    let response = api.handle(
        request("PUT", "/api/v1/management/config", "rows", &token).with_json(obj(&[(
            "database",
            obj(&[
                ("type", Value::str("postgres")),
                ("url", Value::str("${SECRET_NOT_SET}")),
            ]),
        )])),
    );
    assert_eq!(
        response.status,
        422,
        "the configuration is refused: {}",
        mosql::to_json(&body_of(&response))
    );
}
