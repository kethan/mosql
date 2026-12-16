//! The management API: who may ask, and what an answer looks like.
//!
//! The management surface is about one application, and it is the
//! surface that changes where the application's news goes. Two things
//! are therefore worth saying out loud: a route that changes something
//! says no to a caller who may not, and every refusal has the same
//! shape — so a client reads one contract and not two.
//!
//! The webhooks are the surface these tests are about: they are the
//! one that carries an application's news out, and a route that may be
//! opened to anybody is a route that may be used to make the platform
//! fetch anything it can reach.

#![cfg(feature = "native")]

use std::sync::Arc;

use mosql::{Object, Value};
use nanobase::platform::{create_owner_with, now_secs, Platform, PlatformStore};
use nanobase::{Api, AppDoc, MemoryStore, Request, Response, Service};

/// The header that names the app.
const APP: &str = "x-nanobase-app";

/// A service, with every app's rows in memory.
fn service() -> Arc<Service> {
    let store = Arc::new(MemoryStore::new());
    let mut p = Platform::default();
    p.ensure_jwt_secret();
    create_owner_with(&mut p, "ada@example.com", "correct horse", now_secs(), 1000).unwrap();
    let store2 = Arc::clone(&store);
    uflite::db::block_on(async move {
        store2.save(&p).await.unwrap();
    });
    let db = Arc::new(nanobase::db::memory::MemoryDb::new());
    let db2 = Arc::clone(&db);
    let svc = Service::new("apps", store as Arc<dyn PlatformStore>)
        .unwrap()
        .with_dbs(Arc::new(move |_record: &nanobase::platform::AppRecord| {
            Ok(db2.clone() as Arc<dyn nanobase::db::AppDb>)
        }));
    Arc::new(svc)
}

/// An API with no way to reach a webhook.
///
/// The tests here are about who may ask and what they are told, and a
/// webhook that goes out to the network would be neither.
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

/// A key with the given scopes, limited to one app: its secret.
fn make_key(api: &Api, token: &str, name: &str, scopes: &[&str], app: &str) -> String {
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
    body_of(&response)
        .get("secret")
        .and_then(|v| v.as_str())
        .expect("the secret")
        .to_string()
}

/// The error shape a client is told to expect.
fn assert_error_shape(response: &Response, status: u16, class_name: &str) {
    assert_eq!(response.status, status, "the status");
    let body = body_of(response);
    assert_eq!(
        body.get("code").and_then(|v| v.as_f64()).map(|n| n as i64),
        Some(status as i64),
        "the code is the status"
    );
    assert_eq!(
        body.get("className").and_then(|v| v.as_str()),
        Some(class_name),
        "the class name"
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

// ------------------------------------------------------------- the shape ---

#[test]
fn a_refusal_has_the_shape_a_client_expects() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    let response =
        api.handle(Request::new("GET", "/api/v1/management/webhooks").with_header(APP, &app));
    assert_error_shape(&response, 401, "not-authenticated");
}

#[test]
fn a_method_the_route_does_not_have_is_a_405() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    let response = api.handle(for_app("POST", "/api/v1/management/webhooks", &app, &token));
    assert_error_shape(&response, 405, "method-not-allowed");
}

#[test]
fn the_app_header_is_required() {
    let api = api();
    let token = token(&api);
    let response = api.handle(authed("GET", "/api/v1/management/webhooks", &token));
    assert_error_shape(&response, 400, "bad-request");
    let body = body_of(&response);
    assert!(
        body.get("message")
            .and_then(|v| v.as_str())
            .expect("the reason")
            .contains("x-nanobase-app"),
        "the message says which header is missing: {body:?}"
    );
}

// -------------------------------------------------------- the credentials ---

#[test]
fn the_webhooks_may_not_be_read_without_a_credential() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    let response =
        api.handle(Request::new("GET", "/api/v1/management/webhooks").with_header(APP, &app));
    assert_error_shape(&response, 401, "not-authenticated");
}

#[test]
fn the_webhooks_may_not_be_changed_without_a_credential() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    let body = obj(&[("enabled", Value::Bool(true))]);
    let response = api.handle(
        Request::new("PUT", "/api/v1/management/webhooks")
            .with_header(APP, &app)
            .with_json(body),
    );
    assert_error_shape(&response, 401, "not-authenticated");
}

#[test]
fn an_endpoint_may_not_be_added_without_a_credential() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    let body = obj(&[(
        "endpoint",
        obj(&[
            ("id", Value::str("primary")),
            ("url", Value::str("https://example.com/hook")),
            ("secret", Value::str("s3cret")),
        ]),
    )]);
    let response = api.handle(
        Request::new("POST", "/api/v1/management/webhooks/endpoints")
            .with_header(APP, &app)
            .with_json(body),
    );
    assert_error_shape(&response, 401, "not-authenticated");
}

#[test]
fn the_deliveries_may_not_be_read_without_a_credential() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    let response = api.handle(
        Request::new("GET", "/api/v1/management/webhooks/deliveries").with_header(APP, &app),
    );
    assert_error_shape(&response, 401, "not-authenticated");
}

#[test]
fn a_test_may_not_be_sent_without_a_credential() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    let response =
        api.handle(Request::new("POST", "/api/v1/management/webhooks/test").with_header(APP, &app));
    assert_error_shape(&response, 401, "not-authenticated");
}

#[test]
fn a_key_that_may_only_read_may_not_change_the_webhooks() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    let key = make_key(&api, &token, "the reader", &["rows:read"], &app);
    let body = obj(&[("enabled", Value::Bool(true))]);
    let response =
        api.handle(for_app("PUT", "/api/v1/management/webhooks", &app, &key).with_json(body));
    assert_error_shape(&response, 403, "forbidden");
}

#[test]
fn a_key_that_may_only_read_rows_may_not_read_the_webhooks() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    let key = make_key(&api, &token, "the reader", &["rows:read"], &app);
    let response = api.handle(for_app("GET", "/api/v1/management/webhooks", &app, &key));
    assert_error_shape(&response, 403, "forbidden");
}

#[test]
fn a_key_made_for_another_app_may_not_read_the_webhooks() {
    let api = api();
    let token = token(&api);
    let todos = make_app(&api, &token, "todos");
    let notes = make_app(&api, &token, "notes");
    let key = make_key(&api, &token, "the reader", &["apps:read"], &todos);
    let response = api.handle(for_app("GET", "/api/v1/management/webhooks", &notes, &key));
    assert_error_shape(&response, 403, "forbidden");
}

#[test]
fn a_key_made_for_another_app_may_not_add_an_endpoint() {
    let api = api();
    let token = token(&api);
    let todos = make_app(&api, &token, "todos");
    let notes = make_app(&api, &token, "notes");
    let key = make_key(&api, &token, "the writer", &["apps:write"], &todos);
    let body = obj(&[(
        "endpoint",
        obj(&[
            ("id", Value::str("primary")),
            ("url", Value::str("https://example.com/hook")),
            ("secret", Value::str("s3cret")),
        ]),
    )]);
    let response = api.handle(
        for_app(
            "POST",
            "/api/v1/management/webhooks/endpoints",
            &notes,
            &key,
        )
        .with_json(body),
    );
    assert_error_shape(&response, 403, "forbidden");
}

#[test]
fn a_key_with_the_right_scope_may_read_the_webhooks() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    let key = make_key(&api, &token, "the reader", &["apps:read"], &app);
    let response = api.handle(for_app("GET", "/api/v1/management/webhooks", &app, &key));
    assert_eq!(response.status, 200, "the webhooks were read");
}

#[test]
fn a_key_with_the_right_scope_may_add_an_endpoint() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    let key = make_key(&api, &token, "the writer", &["apps:write"], &app);
    let body = obj(&[(
        "endpoint",
        obj(&[
            ("id", Value::str("primary")),
            ("url", Value::str("https://example.com/hook")),
            ("secret", Value::str("s3cret")),
        ]),
    )]);
    let response = api.handle(
        for_app("POST", "/api/v1/management/webhooks/endpoints", &app, &key).with_json(body),
    );
    assert_eq!(response.status, 200, "the endpoint was added");
}
