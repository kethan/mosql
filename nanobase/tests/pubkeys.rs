//! Publishable keys: a credential a browser may hold.
//!
//! An API key is a secret: it is hashed, shown once, and a program
//! holds it. A browser cannot hold one — it can only send what is in
//! its page, and a hash is not what is in its page. A publishable key
//! is the other kind: it is in the clear, it names the application it
//! is for, and it grants nothing by itself.
//!
//! These tests are about the limits. A publishable key may read the
//! rows of its own application, and what it may read is what that
//! application's own rules say. It may not write, may not reach the
//! platform's own surfaces, may not reach another application, and
//! stops working when it is revoked.

#![cfg(feature = "native")]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use mosql::{Object, Value};
use nanobase::platform::{create_owner_with, now_secs, AppRecord, Platform, PlatformStore};
use nanobase::{Api, AppDb, MemoryStore, Request, Response, Service};

/// The header that names the app.
const APP: &str = "x-nanobase-app";

/// Every app gets a database of its own, in memory.
///
/// The publishable keys live in the app's own database, so a test that
/// wants to see two apps' keys apart needs two databases.
fn service() -> Arc<Service> {
    let store = Arc::new(MemoryStore::new());
    let mut p = Platform::default();
    p.ensure_jwt_secret();
    create_owner_with(&mut p, "ada@example.com", "correct horse", now_secs(), 1000).unwrap();
    let store2 = Arc::clone(&store);
    uflite::db::block_on(async move {
        store2.save(&p).await.unwrap();
    });
    let dbs: Mutex<BTreeMap<String, Arc<dyn AppDb>>> = Mutex::new(BTreeMap::new());
    let svc = Service::new("apps", store as Arc<dyn PlatformStore>)
        .unwrap()
        .with_dbs(Arc::new(move |record: &AppRecord| {
            let mut dbs = dbs.lock().expect("not poisoned");
            let db = dbs
                .entry(record.id.clone())
                .or_insert_with(|| {
                    Arc::new(nanobase::db::memory::MemoryDb::new()) as Arc<dyn AppDb>
                })
                .clone();
            Ok(db)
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

/// A request for the app, with the owner's token.
fn request(method: &str, path: &str, app: &str, token: &str) -> Request {
    Request::new(method, path)
        .with_header(APP, app)
        .with_header("authorization", &format!("Bearer {token}"))
}

/// A request for the app, with a publishable key.
fn with_key(method: &str, path: &str, app: &str, key: &str) -> Request {
    Request::new(method, path)
        .with_header(APP, app)
        .with_header("x-nanobase-key", key)
}

/// Make an app, and return its id.
fn make_app(api: &Api, token: &str, name: &str) -> String {
    let response = api
        .handle(authed("POST", "/api/apps", token).with_json(obj(&[("name", Value::str(name))])));
    assert_eq!(response.status, 201, "the app was made");
    body_of(&response)
        .get("id")
        .and_then(|v| v.as_str())
        .expect("an id")
        .to_string()
}

fn authed(method: &str, path: &str, token: &str) -> Request {
    Request::new(method, path).with_header("authorization", &format!("Bearer {token}"))
}

/// Declare a collection with one text column.
fn make_collection(api: &Api, token: &str, app: &str, name: &str) {
    let response = api.handle(
        request("POST", "/api/v1/management/collections", app, token).with_json(obj(&[
            ("name", Value::str(name)),
            (
                "columns",
                obj(&[("title", obj(&[("type", Value::str("text"))]))]),
            ),
        ])),
    );
    assert_eq!(
        response.status, 200,
        "the collection was made: {response:?}"
    );
}

/// Put a row in a collection.
fn make_row(api: &Api, token: &str, app: &str, collection: &str, title: &str) {
    let response = api.handle(
        request("POST", &format!("/api/v1/{collection}"), app, token)
            .with_json(obj(&[("title", Value::str(title))])),
    );
    assert_eq!(response.status, 201, "the row went in: {response:?}");
}

/// Make a publishable key for an app, and return its value.
fn make_key(api: &Api, token: &str, app: &str, name: &str) -> String {
    let response = api.handle(
        request("POST", "/api/v1/management/publishable-keys", app, token)
            .with_json(obj(&[("name", Value::str(name))])),
    );
    assert_eq!(response.status, 201, "the key was made: {response:?}");
    body_of(&response)
        .get("key")
        .and_then(|v| v.as_str())
        .expect("the key")
        .to_string()
}

/// The rules of an app.
fn set_rules(api: &Api, token: &str, app: &str, rules: Value) {
    let response = api.handle(
        request("PUT", "/api/v1/management/config", app, token).with_json(obj(&[(
            "config",
            obj(&[(
                "acl",
                obj(&[("enabled", Value::Bool(true)), ("rules", rules)]),
            )]),
        )])),
    );
    assert_eq!(response.status, 200, "the rules were set: {response:?}");
}

#[test]
fn a_publishable_key_is_made_and_shown_again() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");

    let key = make_key(&api, &token, &app, "the website");
    assert!(
        key.starts_with("nbk_pub_"),
        "the key says what it is: {key}"
    );

    // And it is shown again: a publishable key is not a secret, so
    // there is no second chance that it would have to be shown once.
    let response = api.handle(request(
        "GET",
        "/api/v1/management/publishable-keys",
        &app,
        &token,
    ));
    assert_eq!(response.status, 200, "the keys came back: {response:?}");
    let body = body_of(&response);
    let items = body
        .get("items")
        .and_then(|v| v.as_array())
        .expect("the keys");
    assert_eq!(items.len(), 1, "there is one: {body:?}");
    assert_eq!(
        items[0].get("key").and_then(|v| v.as_str()),
        Some(key.as_str()),
        "and its value is in the list: {body:?}"
    );
}

#[test]
fn a_publishable_key_names_its_app() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    let key = make_key(&api, &token, &app, "the website");
    assert!(
        key.contains(&app),
        "the key names the application it is for: {key} and {app}"
    );
}

#[test]
fn a_publishable_key_may_read_the_rows_of_its_app() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    make_collection(&api, &token, &app, "notes");
    make_row(&api, &token, &app, "notes", "a note");
    let key = make_key(&api, &token, &app, "the website");

    let response = api.handle(with_key("GET", "/api/v1/notes", &app, &key));
    assert_eq!(response.status, 200, "the rows came back: {response:?}");
    let body = body_of(&response);
    assert_eq!(
        body.get("total").and_then(|v| v.as_f64()).map(|n| n as i64),
        Some(1),
        "and there is one: {body:?}"
    );
}

#[test]
fn a_publishable_key_may_not_write() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    make_collection(&api, &token, &app, "notes");
    let key = make_key(&api, &token, &app, "the website");

    let response = api.handle(
        with_key("POST", "/api/v1/notes", &app, &key)
            .with_json(obj(&[("title", Value::str("a note"))])),
    );
    assert_eq!(response.status, 403, "the write is refused: {response:?}");

    // And the row is not there.
    let response = api.handle(with_key("GET", "/api/v1/notes", &app, &key));
    let body = body_of(&response);
    assert_eq!(
        body.get("total").and_then(|v| v.as_f64()).map(|n| n as i64),
        Some(0),
        "and nothing was written: {body:?}"
    );
}

#[test]
fn a_publishable_key_may_not_reach_the_platform() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    let key = make_key(&api, &token, &app, "the website");

    // The management surface is the owner's: a key that is in the
    // clear is not a credential for it.
    let response = api.handle(with_key(
        "GET",
        "/api/v1/management/collections",
        &app,
        &key,
    ));
    assert_eq!(
        response.status, 403,
        "the management surface is refused: {response:?}"
    );

    // And so is the platform's own.
    let response = api
        .handle(Request::new("GET", "/api/v1/platform/apps").with_header("x-nanobase-key", &key));
    assert_eq!(
        response.status, 403,
        "the platform is refused: {response:?}"
    );
}

#[test]
fn a_publishable_key_of_one_app_is_refused_by_another() {
    let api = api();
    let token = token(&api);
    let first = make_app(&api, &token, "todos");
    let second = make_app(&api, &token, "notes");
    make_collection(&api, &token, &second, "notes");
    make_row(&api, &token, &second, "notes", "a note");
    let key = make_key(&api, &token, &first, "the website");

    let response = api.handle(with_key("GET", "/api/v1/notes", &second, &key));
    assert_eq!(
        response.status, 403,
        "the other app is refused: {response:?}"
    );
}

#[test]
fn a_revoked_publishable_key_is_refused() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    make_collection(&api, &token, &app, "notes");
    let key = make_key(&api, &token, &app, "the website");

    // The list, and the key's own id.
    let response = api.handle(request(
        "GET",
        "/api/v1/management/publishable-keys",
        &app,
        &token,
    ));
    let body = body_of(&response);
    let id = body
        .get("items")
        .and_then(|v| v.as_array())
        .and_then(|items| items.first())
        .and_then(|k| k.get("id"))
        .and_then(|v| v.as_str())
        .expect("the key")
        .to_string();

    let response = api.handle(
        request(
            "PATCH",
            &format!("/api/v1/management/publishable-keys/{id}"),
            &app,
            &token,
        )
        .with_json(obj(&[("revoked", Value::Bool(true))])),
    );
    assert_eq!(response.status, 200, "the key was revoked: {response:?}");

    let response = api.handle(with_key("GET", "/api/v1/notes", &app, &key));
    assert_eq!(
        response.status, 401,
        "the revoked key is refused: {response:?}"
    );
    let body = body_of(&response);
    assert_eq!(
        body.get("code").and_then(|v| v.as_f64()).map(|n| n as i64),
        Some(401),
        "and the answer says why: {body:?}"
    );
    assert!(
        body.get("message")
            .and_then(|v| v.as_str())
            .is_some_and(|m| m.contains("revoked")),
        "and the answer says why: {body:?}"
    );
}

#[test]
fn the_rules_of_the_app_say_what_a_publishable_key_may_read() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    make_collection(&api, &token, &app, "notes");
    make_collection(&api, &token, &app, "secrets");
    make_row(&api, &token, &app, "notes", "a note");
    make_row(&api, &token, &app, "secrets", "a secret");
    let key = make_key(&api, &token, &app, "the website");

    // The rules name the public role, and only one collection.
    set_rules(
        &api,
        &token,
        &app,
        Value::Array(vec![obj(&[
            ("id", Value::str("r1")),
            (
                "permissions",
                Value::Array(vec![Value::str("public:notes:list")]),
            ),
        ])]),
    );

    let response = api.handle(with_key("GET", "/api/v1/notes", &app, &key));
    assert_eq!(response.status, 200, "the rows came back: {response:?}");
    let body = body_of(&response);
    assert_eq!(
        body.get("total").and_then(|v| v.as_f64()).map(|n| n as i64),
        Some(1),
        "and there is one: {body:?}"
    );

    // The other collection is not named by the rules, so the key may
    // not read it.
    let response = api.handle(with_key("GET", "/api/v1/secrets", &app, &key));
    assert_eq!(response.status, 200, "the list came back: {response:?}");
    let body = body_of(&response);
    assert_eq!(
        body.get("total").and_then(|v| v.as_f64()).map(|n| n as i64),
        Some(0),
        "and there is nothing in it: {body:?}"
    );
}

#[test]
fn an_expired_publishable_key_is_refused() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    make_collection(&api, &token, &app, "notes");
    make_row(&api, &token, &app, "notes", "a note");

    // A key that stopped working an hour ago.
    let response = api.handle(
        request("POST", "/api/v1/management/publishable-keys", &app, &token).with_json(obj(&[
            ("name", Value::str("last week")),
            ("expiresAt", Value::Int(now_secs() - 3600)),
        ])),
    );
    assert_eq!(response.status, 201, "the key was made: {response:?}");
    let key = body_of(&response)
        .get("key")
        .and_then(|v| v.as_str())
        .expect("the key")
        .to_string();

    let response = api.handle(with_key("GET", "/api/v1/notes", &app, &key));
    assert_eq!(
        response.status, 401,
        "the expired key is refused: {response:?}"
    );
    let body = body_of(&response);
    assert!(
        body.get("message")
            .and_then(|v| v.as_str())
            .is_some_and(|m| m.contains("expired")),
        "and the answer says why: {body:?}"
    );
}

#[test]
fn a_publishable_key_may_not_read_the_files() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    let key = make_key(&api, &token, &app, "the website");

    let response = api.handle(with_key("GET", "/api/v1/storage", &app, &key));
    assert_eq!(response.status, 403, "the files are refused: {response:?}");
}

#[test]
fn the_version_goes_up_when_the_key_changes() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    make_key(&api, &token, &app, "the website");

    let listed = |api: &Api, token: &str, app: &str| -> Value {
        let response = api.handle(request(
            "GET",
            "/api/v1/management/publishable-keys",
            app,
            token,
        ));
        assert_eq!(response.status, 200, "the keys came back: {response:?}");
        body_of(&response)
            .get("items")
            .and_then(|v| v.as_array())
            .expect("the keys")
            .first()
            .cloned()
            .expect("the key")
    };

    let first = listed(&api, &token, &app);
    assert_eq!(
        first
            .get("version")
            .and_then(|v| v.as_f64())
            .map(|n| n as i64),
        Some(0),
        "a new key is at version zero: {first:?}"
    );

    // The name changes: the version goes up.
    let id = first
        .get("id")
        .and_then(|v| v.as_str())
        .expect("the id")
        .to_string();
    let response = api.handle(
        request(
            "PATCH",
            &format!("/api/v1/management/publishable-keys/{id}"),
            &app,
            &token,
        )
        .with_json(obj(&[("name", Value::str("the front end"))])),
    );
    assert_eq!(response.status, 200, "the key changed: {response:?}");
    let body = body_of(&response);
    assert_eq!(
        body.get("version")
            .and_then(|v| v.as_f64())
            .map(|n| n as i64),
        Some(1),
        "and the version says so: {body:?}"
    );

    // The same name again: nothing changed, and the version stays.
    let response = api.handle(
        request(
            "PATCH",
            &format!("/api/v1/management/publishable-keys/{id}"),
            &app,
            &token,
        )
        .with_json(obj(&[("name", Value::str("the front end"))])),
    );
    assert_eq!(response.status, 200, "the key changed: {response:?}");
    let body = body_of(&response);
    assert_eq!(
        body.get("version")
            .and_then(|v| v.as_f64())
            .map(|n| n as i64),
        Some(1),
        "and the version does not go up for nothing: {body:?}"
    );
}

#[test]
fn the_time_a_key_was_last_used_is_remembered() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    make_collection(&api, &token, &app, "notes");
    make_row(&api, &token, &app, "notes", "a note");
    let key = make_key(&api, &token, &app, "the website");

    // Before it is used, nothing says when it was last used.
    let response = api.handle(request(
        "GET",
        "/api/v1/management/publishable-keys",
        &app,
        &token,
    ));
    let body = body_of(&response);
    let first = body
        .get("items")
        .and_then(|v| v.as_array())
        .and_then(|items| items.first())
        .cloned()
        .expect("the key");
    assert!(
        matches!(first.get("lastUsedAt"), Some(Value::Null)),
        "it has not been used: {first:?}"
    );

    // It is used.
    let response = api.handle(with_key("GET", "/api/v1/notes", &app, &key));
    assert_eq!(response.status, 200, "the rows came back: {response:?}");

    // And now the list says when.
    let response = api.handle(request(
        "GET",
        "/api/v1/management/publishable-keys",
        &app,
        &token,
    ));
    let body = body_of(&response);
    let first = body
        .get("items")
        .and_then(|v| v.as_array())
        .and_then(|items| items.first())
        .cloned()
        .expect("the key");
    assert!(
        matches!(first.get("lastUsedAt"), Some(Value::Str(_))),
        "and it says when: {first:?}"
    );
    // The time a key was used is not a permission: the version does not
    // go up for it.
    assert_eq!(
        first
            .get("version")
            .and_then(|v| v.as_f64())
            .map(|n| n as i64),
        Some(0),
        "and the version does not go up: {first:?}"
    );
}

#[test]
fn the_rules_cannot_open_the_internal_collections() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    make_collection(&api, &token, &app, "notes");
    let key = make_key(&api, &token, &app, "the website");

    // The rules say the public caller may read everything.
    set_rules(
        &api,
        &token,
        &app,
        Value::Array(vec![obj(&[
            ("id", Value::str("r1")),
            ("permissions", Value::Array(vec![Value::str("public:*:*")])),
        ])]),
    );

    // The platform's own collections are not the app's, whatever the
    // rules say: a rule that named them would be a rule that read the
    // keys' hashes and the people's.
    for collection in ["_pub_keys", "_api_keys", "_nanobase_users"] {
        let response = api.handle(with_key(
            "GET",
            &format!("/api/v1/{collection}"),
            &app,
            &key,
        ));
        assert_eq!(
            response.status, 404,
            "the {collection} collection is refused: {response:?}"
        );
    }

    // And the app's own collection is still there, which is the point.
    let response = api.handle(with_key("GET", "/api/v1/notes", &app, &key));
    assert_eq!(response.status, 200, "the rows came back: {response:?}");
}

#[test]
fn the_publishable_keys_are_not_one_of_the_apps_collections() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    make_key(&api, &token, &app, "the website");

    // The collection they live in is the platform's, not the app's.
    let response = api.handle(request(
        "GET",
        "/api/v1/management/collections",
        &app,
        &token,
    ));
    assert_eq!(
        response.status, 200,
        "the collections came back: {response:?}"
    );
    let body = body_of(&response);
    let names: Vec<String> = body
        .get("collections")
        .and_then(|v| v.as_array())
        .expect("the collections")
        .iter()
        .map(|v| v.as_str().unwrap_or_default().to_string())
        .collect();
    assert!(
        !names.iter().any(|name| name.starts_with('_')),
        "the internal collections are not there: {names:?}"
    );

    // And the row routes refuse them.
    let response = api.handle(request("GET", "/api/v1/_pub_keys", &app, &token));
    assert_eq!(
        response.status, 404,
        "the collection is refused: {response:?}"
    );
}
