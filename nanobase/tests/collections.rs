//! The collection editor.
//!
//! An application declares its collections, and the editor is how they
//! are declared: made, changed and removed, without writing a document
//! by hand. The document's own rules decide whether a change is any
//! good — a name the platform keeps, a column that is a field the
//! platform writes, a type that is not a type — and the change is
//! recorded as a revision, the way a change to the configuration is.

#![cfg(feature = "native")]

use std::sync::Arc;

use mosql::{Object, Value};
use nanobase::db::memory::MemoryDb;
use nanobase::db::AppDb;
use nanobase::platform::{create_owner_with, now_secs, AppRecord, Platform, PlatformStore};
use nanobase::{Api, AppDoc, MemoryStore, Request, Response, Service};

/// The header that names the app.
const APP: &str = "x-nanobase-app";

fn obj(pairs: &[(&str, Value)]) -> Value {
    let mut o = Object::new();
    for (k, v) in pairs {
        o.set(*k, v.clone());
    }
    Value::Object(o)
}

fn body_of(response: &Response) -> Value {
    let text = String::from_utf8(response.body.clone()).unwrap();
    mosql::parse_json(&text).unwrap()
}

/// The service, with one app whose rows are in memory.
fn service() -> Arc<Service> {
    let store = Arc::new(MemoryStore::new());
    let mut p = Platform::default();
    p.ensure_jwt_secret();
    create_owner_with(&mut p, "ada@example.com", "correct horse", now_secs(), 1000).unwrap();
    p.create_app(AppDoc::empty("todos"), now_secs())
        .expect("an app");
    let store2 = Arc::clone(&store);
    uflite::db::block_on(async move {
        store2.save(&p).await.unwrap();
    });
    let db = Arc::new(MemoryDb::new());
    let db2 = Arc::clone(&db);
    let svc = Service::new("apps", store as Arc<dyn PlatformStore>)
        .unwrap()
        .with_dbs(Arc::new(move |_record: &AppRecord| {
            Ok(db2.clone() as Arc<dyn AppDb>)
        }));
    Arc::new(svc)
}

fn api() -> Api {
    Api::new(service())
}

/// The owner's token.
fn token(api: &Api) -> String {
    let response = api.handle(Request::new("POST", "/api/auth/login").with_json(obj(&[
        ("email", Value::str("ada@example.com")),
        ("password", Value::str("correct horse")),
    ])));
    assert_eq!(response.status, 200, "login failed");
    body_of(&response)
        .get("token")
        .and_then(|v| v.as_str())
        .expect("a token")
        .to_string()
}

/// A request for the app, with the owner's token.
fn request(method: &str, path: &str, token: &str) -> Request {
    Request::new(method, path)
        .with_header(APP, "todos")
        .with_header("authorization", &format!("Bearer {token}"))
}

/// The app's id.
fn app_id(service: &Service) -> String {
    service
        .list()
        .expect("the apps")
        .first()
        .and_then(|app| app.get("id").and_then(|v| v.as_str()))
        .expect("an app")
        .to_string()
}

/// The collections the application declares.
fn collections(api: &Api, token: &str) -> Vec<String> {
    let response = api.handle(request("GET", "/api/v1/management/collections", token));
    assert_eq!(response.status, 200, "the collections came back");
    body_of(&response)
        .get("collections")
        .and_then(|v| v.as_array())
        .expect("the collections")
        .iter()
        .map(|v| v.as_str().unwrap_or_default().to_string())
        .collect()
}

/// A collection with one text column.
fn collection_body(name: &str) -> Value {
    obj(&[
        ("name", Value::str(name)),
        (
            "columns",
            obj(&[("title", obj(&[("type", Value::str("text"))]))]),
        ),
    ])
}

#[test]
fn a_collection_is_made_and_declared() {
    let service = service();
    let api = Api::new(Arc::clone(&service));
    let token = token(&api);

    let response = api.handle(
        request("POST", "/api/v1/management/collections", &token)
            .with_json(collection_body("notes")),
    );
    assert_eq!(
        response.status, 200,
        "the collection was made: {response:?}"
    );
    assert_eq!(collections(&api, &token), vec!["notes".to_string()]);

    // And the document says so.
    let app = app_id(&service);
    let record = service.find(&app).expect("the app").expect("the app");
    let schema = record
        .get("doc")
        .and_then(|d| d.get("schema"))
        .expect("the schema");
    let columns = schema
        .get("notes")
        .and_then(|c| c.get("columns"))
        .expect("the columns");
    assert!(
        columns.get("title").is_some(),
        "the column is declared: {schema:?}"
    );
}

#[test]
fn a_row_in_a_new_collection_may_be_written_and_read() {
    let service = service();
    let api = Api::new(Arc::clone(&service));
    let token = token(&api);
    api.handle(
        request("POST", "/api/v1/management/collections", &token)
            .with_json(collection_body("notes")),
    );

    let response = api.handle(
        request("POST", "/api/v1/notes", &token).with_json(obj(&[("title", Value::str("a note"))])),
    );
    assert_eq!(response.status, 201, "the row went in: {response:?}");

    let response = api.handle(request("GET", "/api/v1/notes", &token));
    assert_eq!(response.status, 200, "the rows came back: {response:?}");
    let body = body_of(&response);
    assert_eq!(
        body.get("total").and_then(|v| v.as_f64()).map(|n| n as i64),
        Some(1),
        "and there is one: {body:?}"
    );
}

#[test]
fn a_collection_the_platform_keeps_is_refused() {
    let api = api();
    let token = token(&api);

    let response = api.handle(
        request("POST", "/api/v1/management/collections", &token)
            .with_json(collection_body("auth")),
    );
    assert_eq!(response.status, 422, "the name is refused: {response:?}");
    let body = body_of(&response);
    assert!(
        body.get("errors")
            .and_then(|e| e.get("schema.auth"))
            .is_some(),
        "and the refusal names the field: {body:?}"
    );
}

#[test]
fn a_collection_with_a_column_that_is_not_a_type_is_refused() {
    let api = api();
    let token = token(&api);

    let response = api.handle(
        request("POST", "/api/v1/management/collections", &token).with_json(obj(&[
            ("name", Value::str("notes")),
            (
                "columns",
                obj(&[("title", obj(&[("type", Value::str("wobbly"))]))]),
            ),
        ])),
    );
    assert_eq!(response.status, 422, "the type is refused: {response:?}");
    assert_eq!(collections(&api, &token), Vec::<String>::new());
}

#[test]
fn a_collection_with_a_field_the_platform_writes_is_refused() {
    let api = api();
    let token = token(&api);

    let response = api.handle(
        request("POST", "/api/v1/management/collections", &token).with_json(obj(&[
            ("name", Value::str("notes")),
            (
                "columns",
                obj(&[("createdAt", obj(&[("type", Value::str("text"))]))]),
            ),
        ])),
    );
    assert_eq!(response.status, 422, "the field is refused: {response:?}");
}

#[test]
fn the_columns_of_a_collection_are_replaced() {
    let api = api();
    let token = token(&api);
    api.handle(
        request("POST", "/api/v1/management/collections", &token)
            .with_json(collection_body("notes")),
    );

    let response = api.handle(
        request("PUT", "/api/v1/management/collections/notes", &token).with_json(obj(&[(
            "columns",
            obj(&[
                ("title", obj(&[("type", Value::str("text"))])),
                ("done", obj(&[("type", Value::str("boolean"))])),
            ]),
        )])),
    );
    assert_eq!(response.status, 200, "the columns changed: {response:?}");

    let response = api.handle(request(
        "GET",
        "/api/v1/management/collections/notes",
        &token,
    ));
    assert_eq!(response.status, 200);
    let body = body_of(&response);
    let columns = body.get("columns").expect("the columns");
    assert!(columns.get("title").is_some(), "the old column is there");
    assert!(
        columns.get("done").is_some(),
        "and the new one: {columns:?}"
    );
}

#[test]
fn some_of_the_columns_of_a_collection_are_changed() {
    let api = api();
    let token = token(&api);
    api.handle(
        request("POST", "/api/v1/management/collections", &token)
            .with_json(collection_body("notes")),
    );

    let response = api.handle(
        request("PATCH", "/api/v1/management/collections/notes", &token).with_json(obj(&[(
            "columns",
            obj(&[("done", obj(&[("type", Value::str("boolean"))]))]),
        )])),
    );
    assert_eq!(response.status, 200, "the column was added: {response:?}");

    let response = api.handle(request(
        "GET",
        "/api/v1/management/collections/notes",
        &token,
    ));
    assert_eq!(response.status, 200);
    let body = body_of(&response);
    let columns = body.get("columns").expect("the columns");
    assert!(
        columns.get("title").is_some(),
        "the old column is still there"
    );
    assert!(
        columns.get("done").is_some(),
        "and the new one: {columns:?}"
    );
}

#[test]
fn a_collection_is_removed_with_its_rows() {
    let api = api();
    let token = token(&api);
    api.handle(
        request("POST", "/api/v1/management/collections", &token)
            .with_json(collection_body("notes")),
    );
    api.handle(
        request("POST", "/api/v1/notes", &token).with_json(obj(&[("title", Value::str("a note"))])),
    );

    // The removal says what it is removing.
    let response = api.handle(
        request("DELETE", "/api/v1/management/collections/notes", &token)
            .with_json(obj(&[("confirm", Value::str("something else"))])),
    );
    assert_eq!(
        response.status, 400,
        "the confirmation is refused: {response:?}"
    );
    assert_eq!(collections(&api, &token), vec!["notes".to_string()]);

    let response = api.handle(
        request("DELETE", "/api/v1/management/collections/notes", &token)
            .with_json(obj(&[("confirm", Value::str("notes"))])),
    );
    assert_eq!(response.status, 200, "the collection is gone: {response:?}");
    let body = body_of(&response);
    assert_eq!(
        body.get("rows").and_then(|v| v.as_f64()).map(|n| n as i64),
        Some(1),
        "and the answer says how many rows went: {body:?}"
    );
    assert_eq!(collections(&api, &token), Vec::<String>::new());
}

#[test]
fn the_change_is_recorded_as_a_revision() {
    let api = api();
    let token = token(&api);
    api.handle(
        request("POST", "/api/v1/management/collections", &token)
            .with_json(collection_body("notes")),
    );

    let response = api.handle(request("GET", "/api/v1/management/config-versions", &token));
    assert_eq!(response.status, 200, "the history came back: {response:?}");
    let body = body_of(&response);
    let revisions = body
        .get("revisions")
        .and_then(|v| v.as_array())
        .expect("the revisions");
    assert!(
        revisions.iter().any(
            |r| r.get("summary").and_then(|v| v.as_str()) == Some("added the collection notes")
        ),
        "the revision says what changed: {body:?}"
    );
}
