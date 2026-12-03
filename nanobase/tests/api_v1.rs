//! The versioned runtime API: `/api/v1/...`.
//!
//! The app is named by a header, the collection by the path, and the two
//! shapes a client depends on — the list envelope and the error envelope —
//! are fixed.

#![cfg(feature = "native")]

use std::sync::Arc;

use mosql::{Object, Value};
use nanobase::platform::{create_owner_with, now_secs, Platform, PlatformStore};
use nanobase::{Api, AppDoc, MemoryStore, Request, Response, Service};

/// The header that names the app.
const APP: &str = "x-nanobase-app";

fn service() -> Arc<Service> {
    let store = Arc::new(MemoryStore::new());
    let mut p = Platform::default();
    p.ensure_jwt_secret();
    create_owner_with(&mut p, "ada@example.com", "correct horse", now_secs(), 1000).unwrap();
    let store2 = Arc::clone(&store);
    uflite::db::block_on(async move {
        store2.save(&p).await.unwrap();
    });
    // Every app's rows are in memory: these tests are about the API's
    // shapes, not about the engine the rows are in.
    let db = Arc::new(nanobase::db::memory::MemoryDb::new());
    let db2 = Arc::clone(&db);
    let svc = Service::new("apps", store as Arc<dyn PlatformStore>)
        .unwrap()
        .with_dbs(Arc::new(move |_record: &nanobase::platform::AppRecord| {
            Ok(db2.clone() as Arc<dyn nanobase::db::AppDb>)
        }));
    Arc::new(svc)
}

fn api() -> Api {
    Api::new(service())
}

fn body_of(response: &Response) -> Value {
    let text = String::from_utf8(response.body.clone()).unwrap();
    mosql::parse_json(&text).unwrap()
}

fn obj(pairs: &[(&str, Value)]) -> Value {
    let mut o = Object::new();
    for (k, v) in pairs {
        o.set(*k, v.clone());
    }
    Value::Object(o)
}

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

fn authed(method: &str, path: &str, token: &str) -> Request {
    Request::new(method, path).with_header("authorization", &format!("Bearer {token}"))
}

/// A request for an app, by the header that names it.
fn for_app(method: &str, path: &str, app: &str, token: &str) -> Request {
    authed(method, path, token).with_header(APP, app)
}

/// An app, and the owner's token.
fn make_app(api: &Api, token: &str, name: &str) -> String {
    let doc = AppDoc::empty(name);
    let response = api.handle(authed("POST", "/api/apps", token).with_json(doc.to_value()));
    assert_eq!(response.status, 201, "the app was made");
    body_of(&response)
        .get("id")
        .and_then(|v| v.as_str())
        .expect("an id")
        .to_string()
}

/// A key with the given scopes, limited to one app: its id and its secret.
fn make_key(api: &Api, token: &str, name: &str, scopes: &[&str], app: &str) -> (String, String) {
    let body = obj(&[
        ("name", Value::str(name)),
        (
            "scopes",
            Value::Array(scopes.iter().map(|s| Value::str(*s)).collect()),
        ),
    ]);
    let response =
        api.handle(authed("POST", &format!("/api/apps/{app}/keys"), token).with_json(body));
    assert_eq!(response.status, 201, "the key was made");
    let body = body_of(&response);
    (
        body.get("key")
            .and_then(|k| k.get("id"))
            .and_then(|v| v.as_str())
            .expect("the id")
            .to_string(),
        body.get("secret")
            .and_then(|v| v.as_str())
            .expect("the secret")
            .to_string(),
    )
}

/// A row, put in through the platform's own route.
fn put(api: &Api, token: &str, app: &str, collection: &str, row: Value) -> String {
    let response = api
        .handle(authed("POST", &format!("/api/apps/{app}/db/{collection}"), token).with_json(row));
    assert_eq!(response.status, 200, "the row went in");
    body_of(&response)
        .get("id")
        .and_then(|v| v.as_str())
        .expect("an id")
        .to_string()
}

/// The error shape a client is told to expect.
fn assert_error_shape(response: &Response, status: u16, class_name: &str) {
    assert_eq!(response.status, status, "the status");
    let body = body_of(response);
    assert_eq!(
        body.get("code").and_then(|v| v.as_f64()).map(|n| n as i64),
        Some(status as i64)
    );
    assert_eq!(
        body.get("className").and_then(|v| v.as_str()),
        Some(class_name)
    );
    assert!(
        body.get("name").and_then(|v| v.as_str()).is_some(),
        "the error has a name"
    );
    assert!(
        body.get("message").and_then(|v| v.as_str()).is_some(),
        "the error has a message"
    );
    assert_eq!(
        body.get("errors").and_then(|v| v.as_object()),
        Some(&Object::new()),
        "the error has an errors object"
    );
}

// ---------------------------------------------------------------- health ---

#[test]
fn health_is_open() {
    let api = api();
    let response = api.handle(Request::new("GET", "/api/v1/health"));
    assert_eq!(response.status, 200);
    let body = body_of(&response);
    assert_eq!(body.get("ok").and_then(|v| v.as_bool()), Some(true));
    assert!(body.get("version").is_some());
    assert!(body.get("timestamp").is_some());
}

// ---------------------------------------------------------- the app header ---

#[test]
fn the_app_header_is_required() {
    let api = api();
    let token = token(&api);
    let response = api.handle(authed("GET", "/api/v1/todos", &token));
    assert_error_shape(&response, 400, "bad-request");
}

#[test]
fn an_app_that_is_not_there_is_a_404() {
    let api = api();
    let token = token(&api);
    let response = api.handle(for_app("GET", "/api/v1/todos", "nope", &token));
    assert_error_shape(&response, 404, "not-found");
}

#[test]
fn an_app_may_be_named_by_its_name_or_its_id() {
    let api = api();
    let token = token(&api);
    let id = make_app(&api, &token, "todos");
    for name in [id.as_str(), "todos"] {
        let response = api.handle(for_app("GET", "/api/v1/todos", name, &token));
        assert_eq!(response.status, 200, "the app {name} was found");
    }
}

#[test]
fn a_key_made_for_another_app_is_refused() {
    let api = api();
    let token = token(&api);
    let one = make_app(&api, &token, "one");
    let two = make_app(&api, &token, "two");
    let (_, secret) = make_key(&api, &token, "k", &["rows:read"], &one);
    let request = Request::new("GET", "/api/v1/todos")
        .with_header("authorization", &format!("Bearer {secret}"))
        .with_header(APP, &two);
    let response = api.handle(request);
    assert_error_shape(&response, 403, "forbidden");
}

#[test]
fn a_reserved_name_is_not_a_collection() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    let response = api.handle(for_app("GET", "/api/v1/auth", &app, &token));
    assert_eq!(response.status, 404, "auth is not a collection");
    // `health` is a route of its own, so it answers as one.
    let response = api.handle(for_app("GET", "/api/v1/health", &app, &token));
    assert_eq!(response.status, 200);
    // And so is `storage`: the app's files. This platform was not given
    // a storage service, so the route says so rather than pretending
    // the app has no files.
    let response = api.handle(for_app("GET", "/api/v1/storage", &app, &token));
    assert_eq!(response.status, 500);
    let body = body_of(&response);
    assert!(
        body.get("message")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .contains("storage"),
        "{body:?}"
    );
}

// ------------------------------------------------------------ the envelope ---

#[test]
fn a_list_is_an_envelope() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    put(
        &api,
        &token,
        &app,
        "todos",
        obj(&[("title", Value::str("one"))]),
    );

    let response = api.handle(for_app("GET", "/api/v1/todos", &app, &token));
    assert_eq!(response.status, 200);
    let body = body_of(&response);
    assert_eq!(
        body.get("total").and_then(|v| v.as_f64()).map(|n| n as i64),
        Some(1)
    );
    assert_eq!(
        body.get("limit").and_then(|v| v.as_f64()).map(|n| n as i64),
        Some(20)
    );
    assert_eq!(
        body.get("skip").and_then(|v| v.as_f64()).map(|n| n as i64),
        Some(0)
    );
    let data = body
        .get("data")
        .and_then(|v| v.as_array())
        .expect("the data");
    assert_eq!(data.len(), 1);
}

#[test]
fn the_limit_is_bounded() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    for bad in ["$limit=0", "$limit=101", "$limit=many"] {
        let response = api.handle(for_app(
            "GET",
            &format!("/api/v1/todos?{bad}"),
            &app,
            &token,
        ));
        assert_error_shape(&response, 400, "bad-request");
    }
}

#[test]
fn a_page_is_a_page() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    for i in 0..5 {
        put(&api, &token, &app, "todos", obj(&[("n", Value::Int(i))]));
    }
    let response = api.handle(for_app(
        "GET",
        "/api/v1/todos?$limit=2&$skip=1",
        &app,
        &token,
    ));
    assert_eq!(response.status, 200);
    let body = body_of(&response);
    assert_eq!(
        body.get("total").and_then(|v| v.as_f64()).map(|n| n as i64),
        Some(5)
    );
    assert_eq!(
        body.get("limit").and_then(|v| v.as_f64()).map(|n| n as i64),
        Some(2)
    );
    assert_eq!(
        body.get("skip").and_then(|v| v.as_f64()).map(|n| n as i64),
        Some(1)
    );
    let data = body
        .get("data")
        .and_then(|v| v.as_array())
        .expect("the data");
    assert_eq!(data.len(), 2);
}

// ------------------------------------------------------------- the filters ---

#[test]
fn a_named_filter_filters() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    put(
        &api,
        &token,
        &app,
        "todos",
        obj(&[("status", Value::str("open"))]),
    );
    put(
        &api,
        &token,
        &app,
        "todos",
        obj(&[("status", Value::str("done"))]),
    );

    let response = api.handle(for_app("GET", "/api/v1/todos?status=open", &app, &token));
    assert_eq!(response.status, 200);
    let body = body_of(&response);
    assert_eq!(
        body.get("total").and_then(|v| v.as_f64()).map(|n| n as i64),
        Some(1)
    );
}

#[test]
fn a_number_in_a_filter_is_a_number() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    put(&api, &token, &app, "todos", obj(&[("age", Value::Int(20))]));
    put(&api, &token, &app, "todos", obj(&[("age", Value::Int(5))]));

    let response = api.handle(for_app("GET", "/api/v1/todos?age[$gte]=18", &app, &token));
    assert_eq!(response.status, 200);
    let body = body_of(&response);
    assert_eq!(
        body.get("total").and_then(|v| v.as_f64()).map(|n| n as i64),
        Some(1)
    );
}

#[test]
fn an_operator_the_api_does_not_offer_is_a_400() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    let response = api.handle(for_app("GET", "/api/v1/todos?age[$regex]=x", &app, &token));
    assert_error_shape(&response, 400, "bad-request");
}

// ---------------------------------------------------------------- the rows ---

#[test]
fn a_row_is_created() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    let response = api.handle(
        for_app("POST", "/api/v1/todos", &app, &token)
            .with_json(obj(&[("title", Value::str("write the thing"))])),
    );
    assert_eq!(response.status, 201, "the row was made");
    let body = body_of(&response);
    assert_eq!(
        body.get("title").and_then(|v| v.as_str()),
        Some("write the thing")
    );
    let id = body.get("id").and_then(|v| v.as_str()).expect("an id");
    let location = response
        .headers
        .iter()
        .find(|(k, _)| k == "location")
        .map(|(_, v)| v.clone())
        .expect("a location");
    assert_eq!(location, format!("/api/v1/todos/{id}"));
}

#[test]
fn a_caller_may_not_set_the_id() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    let response = api.handle(
        for_app("POST", "/api/v1/todos", &app, &token)
            .with_json(obj(&[("id", Value::str("mine"))])),
    );
    assert_error_shape(&response, 400, "bad-request");
}

#[test]
fn one_row_is_read() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    let id = put(
        &api,
        &token,
        &app,
        "todos",
        obj(&[("title", Value::str("one"))]),
    );

    let response = api.handle(for_app("GET", &format!("/api/v1/todos/{id}"), &app, &token));
    assert_eq!(response.status, 200);
    assert_eq!(
        body_of(&response).get("title").and_then(|v| v.as_str()),
        Some("one")
    );
}

#[test]
fn a_row_that_is_not_there_is_a_404() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    let response = api.handle(for_app("GET", "/api/v1/todos/nope", &app, &token));
    assert_error_shape(&response, 404, "not-found");
}

#[test]
fn a_row_is_changed() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    let id = put(
        &api,
        &token,
        &app,
        "todos",
        obj(&[("title", Value::str("one"))]),
    );

    let response = api.handle(
        for_app("PATCH", &format!("/api/v1/todos/{id}"), &app, &token)
            .with_json(obj(&[("title", Value::str("two"))])),
    );
    assert_eq!(response.status, 200);
    assert_eq!(
        body_of(&response).get("title").and_then(|v| v.as_str()),
        Some("two")
    );
}

#[test]
fn a_row_is_replaced() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    let id = put(
        &api,
        &token,
        &app,
        "todos",
        obj(&[
            ("title", Value::str("one")),
            ("done", Value::Bool(false)),
        ]),
    );

    let response = api.handle(
        for_app("PUT", &format!("/api/v1/todos/{id}"), &app, &token)
            .with_json(obj(&[("title", Value::str("two"))])),
    );
    assert_eq!(response.status, 200);
    let body = body_of(&response);
    assert_eq!(body.get("title").and_then(|v| v.as_str()), Some("two"));
    // The field the body did not name is gone: a replacement is the row
    // as the body says it is, and not the row with the body's fields
    // laid over it.
    assert!(body.get("done").is_none(), "{body:?}");
    // And it is the same row: a replacement is not a new one.
    assert_eq!(body.get("id").and_then(|v| v.as_str()), Some(id.as_str()));
}

#[test]
fn a_patch_leaves_the_fields_it_does_not_name() {
    // The difference between the two, in one place: a patch changes
    // what it is given and leaves the rest, and a replacement is the
    // row and not the row with the body's fields laid over it.
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    let id = put(
        &api,
        &token,
        &app,
        "todos",
        obj(&[
            ("title", Value::str("one")),
            ("done", Value::Bool(false)),
        ]),
    );

    let response = api.handle(
        for_app("PATCH", &format!("/api/v1/todos/{id}"), &app, &token)
            .with_json(obj(&[("title", Value::str("two"))])),
    );
    assert_eq!(response.status, 200);
    let body = body_of(&response);
    assert_eq!(body.get("title").and_then(|v| v.as_str()), Some("two"));
    assert_eq!(body.get("done").and_then(|v| v.as_bool()), Some(false));
}

#[test]
fn a_row_that_is_not_there_cannot_be_replaced() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    let response = api.handle(
        for_app("PUT", "/api/v1/todos/nope", &app, &token)
            .with_json(obj(&[("title", Value::str("one"))])),
    );
    assert_error_shape(&response, 404, "not-found");
}

#[test]
fn a_replacement_may_not_set_the_id() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    let id = put(
        &api,
        &token,
        &app,
        "todos",
        obj(&[("title", Value::str("one"))]),
    );
    let response = api.handle(
        for_app("PUT", &format!("/api/v1/todos/{id}"), &app, &token)
            .with_json(obj(&[("id", Value::str("mine"))])),
    );
    assert_error_shape(&response, 400, "bad-request");
}

#[test]
fn a_replacement_is_a_document_and_not_anything_else() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    let id = put(
        &api,
        &token,
        &app,
        "todos",
        obj(&[("title", Value::str("one"))]),
    );
    let response = api.handle(
        for_app("PUT", &format!("/api/v1/todos/{id}"), &app, &token)
            .with_json(Value::Array(vec![Value::str("one")])),
    );
    assert_error_shape(&response, 400, "bad-request");
}

#[test]
fn a_replacement_needs_the_app_header() {
    let api = api();
    let token = token(&api);
    make_app(&api, &token, "todos");
    let response = api.handle(
        authed("PUT", "/api/v1/todos/one", &token)
            .with_json(obj(&[("title", Value::str("one"))])),
    );
    assert_error_shape(&response, 400, "bad-request");
}

#[test]
fn a_key_that_may_only_read_may_not_replace_a_row() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    let id = put(
        &api,
        &token,
        &app,
        "todos",
        obj(&[("title", Value::str("one"))]),
    );
    let (_, secret) = make_key(&api, &token, "reader", &["rows:read"], &app);
    let request = Request::new("PUT", &format!("/api/v1/todos/{id}"))
        .with_header("authorization", &format!("Bearer {secret}"))
        .with_header(APP, &app)
        .with_json(obj(&[("title", Value::str("two"))]));
    let response = api.handle(request);
    assert_error_shape(&response, 403, "forbidden");
}

#[test]
fn a_key_made_for_another_app_may_not_replace_a_row() {
    let api = api();
    let token = token(&api);
    let one = make_app(&api, &token, "one");
    let two = make_app(&api, &token, "two");
    let id = put(
        &api,
        &token,
        &one,
        "todos",
        obj(&[("title", Value::str("one"))]),
    );
    let (_, secret) = make_key(&api, &token, "k", &["rows:write"], &one);
    let request = Request::new("PUT", &format!("/api/v1/todos/{id}"))
        .with_header("authorization", &format!("Bearer {secret}"))
        .with_header(APP, &two)
        .with_json(obj(&[("title", Value::str("two"))]));
    let response = api.handle(request);
    assert_error_shape(&response, 403, "forbidden");
}

#[test]
fn a_row_is_removed() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    let id = put(
        &api,
        &token,
        &app,
        "todos",
        obj(&[("title", Value::str("one"))]),
    );

    let response = api.handle(for_app(
        "DELETE",
        &format!("/api/v1/todos/{id}"),
        &app,
        &token,
    ));
    assert_eq!(response.status, 200);
    assert_eq!(
        body_of(&response).get("title").and_then(|v| v.as_str()),
        Some("one"),
        "the removed row comes back"
    );

    let response = api.handle(for_app("GET", &format!("/api/v1/todos/{id}"), &app, &token));
    assert_eq!(response.status, 404, "the row is gone");
}

#[test]
fn a_method_the_route_does_not_have_is_a_405() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    let response = api.handle(for_app("PUT", "/api/v1/todos", &app, &token));
    assert_error_shape(&response, 405, "method-not-allowed");
}
