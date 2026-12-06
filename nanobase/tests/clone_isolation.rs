//! A clone is another application, and another application is not the
//! source.
//!
//! A clone carries the source's shape: its schema, its rules, its
//! configuration. What it must not carry is the source's credentials —
//! the secret it signs its tokens with, the keys a program holds, the
//! keys a browser holds, the accounts the people sign in with. A clone
//! is very often the application that is deployed where anybody can
//! reach it, and it should not be holding the source's accounts.
//!
//! These tests are about the limits, and about the two cases that are
//! easy to get wrong: a clone that copies the rows, and two
//! applications that share one database.

#![cfg(feature = "native")]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use mosql::{Object, Value};
use nanobase::platform::{create_owner_with, now_secs, AppRecord, Platform, PlatformStore};
use nanobase::{Api, AppDb, AppDoc, MemoryStore, Request, Response, Service};

/// The header that names the app.
const APP: &str = "x-nanobase-app";

/// An application that takes an email and a password.
fn app_with_auth(name: &str) -> AppDoc {
    let mut doc = AppDoc::empty(name);
    doc.config.auth.features.email_password = true;
    doc
}

/// The service, with the apps it is given.
///
/// Every app has a database of its own, unless it shares one with
/// another: the map says which app's database an app's rows live in.
/// Two apps that share a database are two applications whose rows live
/// in the same place — which is what a clone that shares the source's
/// database is.
fn service_with(docs: Vec<AppDoc>, shared: BTreeMap<String, String>) -> Arc<Service> {
    let store = Arc::new(MemoryStore::new());
    let mut p = Platform::default();
    p.ensure_jwt_secret();
    create_owner_with(&mut p, "ada@example.com", "correct horse", now_secs(), 1000).unwrap();
    for doc in docs {
        p.create_app(doc, now_secs()).expect("an app");
    }
    let store2 = Arc::clone(&store);
    uflite::db::block_on(async move {
        store2.save(&p).await.unwrap();
    });
    let dbs: Mutex<BTreeMap<String, Arc<dyn AppDb>>> = Mutex::new(BTreeMap::new());
    let names: Mutex<BTreeMap<String, String>> = Mutex::new(shared);
    let svc = Service::new("apps", store as Arc<dyn PlatformStore>)
        .unwrap()
        .with_dbs(Arc::new(move |record: &AppRecord| {
            let owner = {
                let names = names.lock().expect("not poisoned");
                names
                    .get(&record.doc.app.name)
                    .cloned()
                    .unwrap_or_else(|| record.doc.app.name.clone())
            };
            let mut dbs = dbs.lock().expect("not poisoned");
            let db = dbs
                .entry(owner)
                .or_insert_with(|| {
                    Arc::new(nanobase::db::memory::MemoryDb::new()) as Arc<dyn AppDb>
                })
                .clone();
            Ok(db)
        }));
    Arc::new(svc)
}

fn api() -> Api {
    Api::new(service_with(vec![app_with_auth("todos")], BTreeMap::new()))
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

fn request(method: &str, path: &str, app: &str, token: &str) -> Request {
    Request::new(method, path)
        .with_header(APP, app)
        .with_header("authorization", &format!("Bearer {token}"))
}

/// The id of the app with this name.
fn app_id(api: &Api, token: &str, name: &str) -> String {
    let response = api.handle(
        Request::new("GET", "/api/apps").with_header("authorization", &format!("Bearer {token}")),
    );
    assert_eq!(response.status, 200, "the apps came back: {response:?}");
    let body = body_of(&response);
    let items = body
        .get("items")
        .and_then(|v| v.as_array())
        .expect("the apps");
    items
        .iter()
        .find(|app| {
            app.get("doc")
                .and_then(|d| d.get("app"))
                .and_then(|a| a.get("name"))
                .and_then(|v| v.as_str())
                == Some(name)
        })
        .and_then(|app| app.get("id").and_then(|v| v.as_str()))
        .expect("an id")
        .to_string()
}

/// Clone an app, and return the clone's id.
fn clone_app(api: &Api, token: &str, app: &str, name: &str, data: &str) -> String {
    let response = api.handle(
        request("POST", &format!("/api/apps/{app}/clone"), app, token).with_json(obj(&[
            ("name", Value::str(name)),
            ("data", Value::str(data)),
        ])),
    );
    assert_eq!(response.status, 201, "the clone was made: {response:?}");
    body_of(&response)
        .get("id")
        .and_then(|v| v.as_str())
        .expect("an id")
        .to_string()
}

/// Make a publishable key for an app, and return its value.
fn make_pubkey(api: &Api, token: &str, app: &str, name: &str) -> String {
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

/// The publishable keys an app has.
fn pubkeys(api: &Api, token: &str, app: &str) -> Vec<Value> {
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
        .clone()
}

/// Make an API key for an app.
fn make_api_key(api: &Api, token: &str, app: &str, name: &str) -> String {
    let response = api.handle(
        request("POST", &format!("/api/apps/{app}/keys"), app, token).with_json(obj(&[
            ("name", Value::str(name)),
            (
                "scopes",
                Value::Array(vec![Value::str("rows:read"), Value::str("rows:write")]),
            ),
        ])),
    );
    assert_eq!(response.status, 201, "the key was made: {response:?}");
    body_of(&response)
        .get("key")
        .and_then(|k| k.get("id"))
        .and_then(|v| v.as_str())
        .expect("an id")
        .to_string()
}

/// The API keys an app has.
fn api_keys(api: &Api, token: &str, app: &str) -> Vec<Value> {
    let response = api.handle(request("GET", &format!("/api/apps/{app}/keys"), app, token));
    assert_eq!(response.status, 200, "the keys came back: {response:?}");
    body_of(&response)
        .get("items")
        .and_then(|v| v.as_array())
        .expect("the keys")
        .clone()
}

// ------------------------------------------------------------------ keys ---

#[test]
fn a_clone_does_not_carry_the_source_publishable_keys() {
    let api = api();
    let token = token(&api);
    let app = app_id(&api, &token, "todos");
    let key = make_pubkey(&api, &token, &app, "the website");
    assert_eq!(pubkeys(&api, &token, &app).len(), 1);

    let clone = clone_app(&api, &token, &app, "todos-staging", "copy");
    assert_eq!(
        pubkeys(&api, &token, &clone).len(),
        0,
        "a key made for one app is not a key for another"
    );
    // The source still has its own.
    let items = pubkeys(&api, &token, &app);
    assert_eq!(items.len(), 1);
    assert_eq!(
        items[0].get("key").and_then(|v| v.as_str()),
        Some(key.as_str()),
        "the source's key is untouched"
    );
}

#[test]
fn a_clone_does_not_carry_the_source_api_keys() {
    let api = api();
    let token = token(&api);
    let app = app_id(&api, &token, "todos");
    make_api_key(&api, &token, &app, "the deploy");
    assert_eq!(api_keys(&api, &token, &app).len(), 1);

    let clone = clone_app(&api, &token, &app, "todos-staging", "copy");
    assert_eq!(
        api_keys(&api, &token, &clone).len(),
        0,
        "a key made for one app is not a key for another"
    );
    assert_eq!(
        api_keys(&api, &token, &app).len(),
        1,
        "the source still has it"
    );
}

// --------------------------------------------------------------- sharing ---

/// A service where the clone shares the source's database.
fn sharing_api() -> Api {
    let mut shared = BTreeMap::new();
    shared.insert("todos-staging".to_string(), "todos".to_string());
    Api::new(service_with(vec![app_with_auth("todos")], shared))
}

#[test]
fn two_apps_that_share_a_database_do_not_see_each_others_keys() {
    // A clone that shares the source's database is two applications
    // whose rows live in the same place. The collection that holds the
    // keys holds both apps' keys, and each app is shown only its own.
    let api = sharing_api();
    let token = token(&api);
    let app = app_id(&api, &token, "todos");
    let clone = clone_app(&api, &token, &app, "todos-staging", "share");

    let source_key = make_pubkey(&api, &token, &app, "the website");
    let clone_key = make_pubkey(&api, &token, &clone, "the staging site");

    let source_keys = pubkeys(&api, &token, &app);
    assert_eq!(source_keys.len(), 1, "the source sees its own key only");
    assert_eq!(
        source_keys[0].get("key").and_then(|v| v.as_str()),
        Some(source_key.as_str())
    );

    let clone_keys = pubkeys(&api, &token, &clone);
    assert_eq!(clone_keys.len(), 1, "the clone sees its own key only");
    assert_eq!(
        clone_keys[0].get("key").and_then(|v| v.as_str()),
        Some(clone_key.as_str())
    );
}

#[test]
fn an_app_cannot_remove_a_key_that_belongs_to_another_app() {
    // The rows live in one place, but a key is not a row: it belongs
    // to an app, and the app that owns it is the only one that may
    // change or remove it.
    let api = sharing_api();
    let token = token(&api);
    let app = app_id(&api, &token, "todos");
    let clone = clone_app(&api, &token, &app, "todos-staging", "share");
    let key = make_pubkey(&api, &token, &app, "the website");
    let id = pubkeys(&api, &token, &app)[0]
        .get("id")
        .and_then(|v| v.as_str())
        .expect("an id")
        .to_string();

    let response = api.handle(request(
        "DELETE",
        &format!("/api/v1/management/publishable-keys/{id}"),
        &clone,
        &token,
    ));
    assert_eq!(
        response.status, 404,
        "the clone may not touch the source's key: {response:?}"
    );
    let items = pubkeys(&api, &token, &app);
    assert_eq!(items.len(), 1, "and the key is still there");
    assert_eq!(
        items[0].get("key").and_then(|v| v.as_str()),
        Some(key.as_str())
    );
}

// ---------------------------------------------------------------- people ---

#[test]
fn a_clone_does_not_carry_the_source_users() {
    // The people are the source's: their password hashes are the
    // source's passwords, and a hash that travels to another
    // application is a hash that can be cracked and used against the
    // source.
    let api = api();
    let token = token(&api);
    let app = app_id(&api, &token, "todos");
    let response = api.handle(
        Request::new("POST", "/api/v1/auth/signup")
            .with_header(APP, app.as_str())
            .with_json(obj(&[
                ("email", Value::str("ada@example.com")),
                ("password", Value::str("correct horse")),
            ])),
    );
    assert_eq!(response.status, 200, "the signup worked: {response:?}");

    let clone = clone_app(&api, &token, &app, "todos-staging", "copy");
    let response = api.handle(
        Request::new("POST", "/api/v1/auth/signup")
            .with_header(APP, clone.as_str())
            .with_json(obj(&[
                ("email", Value::str("ada@example.com")),
                ("password", Value::str("correct horse")),
            ])),
    );
    assert_eq!(
        response.status, 200,
        "the clone has nobody, so the address is free there: {response:?}"
    );
}

// --------------------------------------------------------------- secrets ---

#[test]
fn a_source_session_token_does_not_work_on_a_clone() {
    // The clone signs its own tokens, and a token says which app it
    // is for. So the source's session is not the clone's session.
    let api = api();
    let token = token(&api);
    let app = app_id(&api, &token, "todos");
    let clone = clone_app(&api, &token, &app, "todos-staging", "omit");

    let response = api.handle(request("GET", "/api/v1/auth/me", &clone, &token));
    assert_eq!(
        response.status, 403,
        "the source's token is not the clone's: {response:?}"
    );
}

#[test]
fn a_clones_own_token_does_not_work_on_the_source() {
    let api = api();
    let token = token(&api);
    let app = app_id(&api, &token, "todos");
    let clone = clone_app(&api, &token, &app, "todos-staging", "omit");

    let response = api.handle(
        Request::new("POST", "/api/v1/auth/signup")
            .with_header(APP, clone.as_str())
            .with_json(obj(&[
                ("email", Value::str("bob@example.com")),
                ("password", Value::str("correct horse")),
            ])),
    );
    assert_eq!(response.status, 200, "the signup worked: {response:?}");
    let clone_token = body_of(&response)
        .get("token")
        .and_then(|v| v.as_str())
        .expect("a token")
        .to_string();

    let response = api.handle(request("GET", "/api/v1/auth/me", &app, &clone_token));
    assert_eq!(
        response.status, 401,
        "the clone's token is not the source's: {response:?}"
    );
    let response = api.handle(request("GET", "/api/v1/auth/me", &clone, &clone_token));
    assert_eq!(
        response.status, 200,
        "and it is the clone's own: {response:?}"
    );
}
