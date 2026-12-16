//! The three API surfaces.
//!
//! The platform's is global, the management one names the application
//! with a header, and the runtime one is the flat collection API. The
//! old routes are the platform surface under their old names, and they
//! still answer the same way.

#![cfg(feature = "native")]

use std::sync::Arc;

use mosql::{Object, Value};
use nanobase::platform::{create_owner_with, now_secs, Platform, PlatformStore};
use nanobase::{Api, AppDoc, MemoryStore, Request, Response, Service};

/// The header that names the app.
const APP: &str = "x-nanobase-app";

fn api() -> Api {
    let store = Arc::new(MemoryStore::new());
    let mut p = Platform::default();
    p.ensure_jwt_secret();
    create_owner_with(&mut p, "ada@example.com", "correct horse", now_secs(), 1000).unwrap();
    let store2 = Arc::clone(&store);
    uflite::db::block_on(async move {
        store2.save(&p).await.unwrap();
    });
    // Every app's rows are in memory: these tests are about the shape
    // of the API, not about the engine the rows are in.
    let db = Arc::new(nanobase::db::memory::MemoryDb::new());
    let db2 = Arc::clone(&db);
    let service = Service::new("apps", store as Arc<dyn PlatformStore>)
        .unwrap()
        .with_dbs(Arc::new(move |_record: &nanobase::platform::AppRecord| {
            Ok(db2.clone() as Arc<dyn nanobase::db::AppDb>)
        }));
    Api::new(Arc::new(service))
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

/// A request with an API key rather than the owner's token.
fn with_key(method: &str, path: &str, app: &str, secret: &str) -> Request {
    Request::new(method, path)
        .with_header("authorization", &format!("Bearer {secret}"))
        .with_header(APP, app)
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

/// An app with a collection in it.
fn make_app_with_schema(api: &Api, token: &str, name: &str, collection: &str) -> String {
    let doc = obj(&[
        ("app", obj(&[("name", Value::str(name))])),
        (
            "schema",
            obj(&[(
                collection,
                obj(&[(
                    "columns",
                    obj(&[("title", obj(&[("type", Value::str("text"))]))]),
                )]),
            )]),
        ),
    ]);
    let response = api.handle(authed("POST", "/api/apps", token).with_json(doc));
    assert_eq!(response.status, 201, "the app was made");
    body_of(&response)
        .get("id")
        .and_then(|v| v.as_str())
        .expect("an id")
        .to_string()
}

// ------------------------------------------------------- the platform ---

#[test]
fn the_platform_surface_is_global() {
    let api = api();
    // No header and no credential: the platform's health is public,
    // because it is not about any one application.
    let response = api.handle(Request::new("GET", "/api/v1/platform/health"));
    assert_eq!(response.status, 200);
    let body = body_of(&response);
    assert_eq!(body.get("status").and_then(|v| v.as_str()), Some("ok"));
}

#[test]
fn the_platform_surface_signs_the_owner_in() {
    let api = api();
    let response = api.handle(
        Request::new("POST", "/api/v1/platform/auth/login").with_json(obj(&[
            ("email", Value::str("ada@example.com")),
            ("password", Value::str("correct horse")),
        ])),
    );
    assert_eq!(response.status, 200, "login failed");
    let token = body_of(&response)
        .get("token")
        .and_then(|v| v.as_str())
        .expect("a token")
        .to_string();

    let response = api.handle(authed("GET", "/api/v1/platform/auth/me", &token));
    assert_eq!(response.status, 200);
    let body = body_of(&response);
    assert_eq!(
        body.get("user")
            .and_then(|u| u.get("email"))
            .and_then(|v| v.as_str()),
        Some("ada@example.com")
    );
    assert_eq!(
        body.get("credential")
            .and_then(|c| c.get("type"))
            .and_then(|v| v.as_str()),
        Some("session")
    );
}

#[test]
fn the_platform_surface_makes_and_lists_the_apps() {
    let api = api();
    let token = token(&api);

    let response = api.handle(
        authed("POST", "/api/v1/platform/apps", &token)
            .with_json(obj(&[("name", Value::str("photos"))])),
    );
    assert_eq!(response.status, 201, "the app was made");
    let id = body_of(&response)
        .get("id")
        .and_then(|v| v.as_str())
        .expect("an id")
        .to_string();

    let response = api.handle(authed("GET", "/api/v1/platform/apps", &token));
    assert_eq!(response.status, 200);
    let items = body_of(&response)
        .get("items")
        .and_then(|v| v.as_array())
        .expect("the apps")
        .clone();
    assert!(
        items
            .iter()
            .any(|app| app.get("id").and_then(|v| v.as_str()) == Some(id.as_str())),
        "the app is in the list"
    );
}

#[test]
fn the_platform_surface_needs_a_credential() {
    let api = api();
    let response = api.handle(Request::new("GET", "/api/v1/platform/apps"));
    assert_eq!(response.status, 401, "the app list is not public");
}

// ------------------------------------------------------ the management ---

#[test]
fn the_management_surface_names_the_app_with_a_header() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");

    // Without the header the platform does not know which app is
    // meant, and says so.
    let response = api.handle(authed("GET", "/api/v1/management/app", &token));
    assert_eq!(response.status, 400, "the app was not named");
    let body = body_of(&response);
    assert_eq!(
        body.get("name").and_then(|v| v.as_str()),
        Some("BadRequest")
    );

    // With it, the app.
    let response = api.handle(for_app("GET", "/api/v1/management/app", &app, &token));
    assert_eq!(response.status, 200);
    assert_eq!(
        body_of(&response).get("id").and_then(|v| v.as_str()),
        Some(app.as_str())
    );
}

#[test]
fn the_management_surface_reads_and_writes_the_configuration() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");

    let response = api.handle(for_app("GET", "/api/v1/management/config", &app, &token));
    assert_eq!(response.status, 200);
    let config = body_of(&response);
    assert_eq!(
        config
            .get("storage")
            .and_then(|s| s.get("type"))
            .and_then(|v| v.as_str()),
        Some("local")
    );

    // The configuration is applied: what the caller names changes, and
    // what they do not name stays.
    let response = api.handle(
        for_app("PUT", "/api/v1/management/config", &app, &token).with_json(obj(&[(
            "storage",
            obj(&[
                ("type", Value::str("local")),
                ("local", obj(&[("basePath", Value::str("./files"))])),
            ]),
        )])),
    );
    assert_eq!(response.status, 200, "the configuration was applied");

    let response = api.handle(for_app("GET", "/api/v1/management/config", &app, &token));
    assert_eq!(response.status, 200);
    let config = body_of(&response);
    assert_eq!(
        config
            .get("storage")
            .and_then(|s| s.get("local"))
            .and_then(|l| l.get("basePath"))
            .and_then(|v| v.as_str()),
        Some("./files")
    );
}

#[test]
fn a_configuration_keeps_what_the_caller_does_not_name() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");

    // A configuration that says nothing about the database.
    let response = api.handle(
        for_app("PUT", "/api/v1/management/config", &app, &token).with_json(obj(&[(
            "storage",
            obj(&[
                ("type", Value::str("local")),
                ("local", obj(&[("basePath", Value::str("./files"))])),
            ]),
        )])),
    );
    assert_eq!(response.status, 200, "the configuration was applied");

    let response = api.handle(for_app("GET", "/api/v1/management/config", &app, &token));
    assert_eq!(response.status, 200);
    let config = body_of(&response);
    assert_eq!(
        config
            .get("storage")
            .and_then(|s| s.get("local"))
            .and_then(|l| l.get("basePath"))
            .and_then(|v| v.as_str()),
        Some("./files"),
        "the storage is the one that was asked for"
    );
    assert_eq!(
        config
            .get("database")
            .and_then(|d| d.get("type"))
            .and_then(|v| v.as_str()),
        Some("sqlite"),
        "the database the caller did not name is still there: {config:?}"
    );
}

#[test]
fn a_secret_the_caller_cannot_see_stays() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");

    // A database with a password in it.
    let response = api.handle(
        for_app("PUT", "/api/v1/management/config", &app, &token).with_json(obj(&[(
            "database",
            obj(&[
                ("type", Value::str("postgres")),
                (
                    "url",
                    Value::str("postgres://ada:hunter2@db.example.com/todos"),
                ),
                ("token", Value::str("s3cret")),
            ]),
        )])),
    );
    assert_eq!(response.status, 200, "the configuration was applied");

    // The platform holds it, even though the world does not see it.
    let response = api.handle(authed(
        "GET",
        &format!("/api/apps/{app}?includeSecrets=true"),
        &token,
    ));
    assert_eq!(response.status, 200);
    let held = body_of(&response);
    let held_database = held
        .get("doc")
        .and_then(|d| d.get("config"))
        .and_then(|c| c.get("database"))
        .expect("the database");
    assert_eq!(
        held_database.get("token").and_then(|v| v.as_str()),
        Some("s3cret"),
        "the token is held after the first apply: {held:?}"
    );

    // The world does not see the secret, nor the password in the URL.
    let response = api.handle(for_app("GET", "/api/v1/management/config", &app, &token));
    assert_eq!(response.status, 200);
    let config = body_of(&response);
    let database = config.get("database").expect("the database");
    assert_eq!(database.get("token"), None, "the token is not shown");
    assert_eq!(
        database.get("url").and_then(|v| v.as_str()),
        Some("postgres://db.example.com/todos"),
        "the password is not shown: {database:?}"
    );

    // A client that reads the configuration and writes it back does not
    // lose the secret it was never shown.
    let response = api.handle(
        for_app("PUT", "/api/v1/management/config", &app, &token).with_json(config.clone()),
    );
    assert_eq!(response.status, 200, "the configuration was applied");

    // The platform still holds it.
    let response = api.handle(authed(
        "GET",
        &format!("/api/apps/{app}?includeSecrets=true"),
        &token,
    ));
    assert_eq!(response.status, 200);
    let body = body_of(&response);
    let database = body
        .get("doc")
        .and_then(|d| d.get("config"))
        .and_then(|c| c.get("database"))
        .expect("the database");
    assert_eq!(
        database.get("token").and_then(|v| v.as_str()),
        Some("s3cret"),
        "the token is still held: {database:?}"
    );
    assert_eq!(
        database.get("url").and_then(|v| v.as_str()),
        Some("postgres://ada:hunter2@db.example.com/todos"),
        "the URL still has its password: {database:?}"
    );
}

#[test]
fn the_management_surface_validates_without_applying() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");

    // A storage type that is not one the platform knows.
    let response = api.handle(
        for_app("POST", "/api/v1/management/config/validate", &app, &token)
            .with_json(obj(&[("storage", obj(&[("type", Value::str("ftp"))]))])),
    );
    assert_eq!(response.status, 422, "the configuration is not valid");
    let body = body_of(&response);
    assert_eq!(
        body.get("name").and_then(|v| v.as_str()),
        Some("Unprocessable")
    );
    assert!(
        body.get("errors")
            .and_then(|e| e.get("config.storage.type"))
            .is_some(),
        "the problem names the field: {body:?}"
    );

    // And nothing was applied.
    let response = api.handle(for_app("GET", "/api/v1/management/config", &app, &token));
    assert_eq!(response.status, 200);
    assert_eq!(
        body_of(&response)
            .get("storage")
            .and_then(|s| s.get("type"))
            .and_then(|v| v.as_str()),
        Some("local")
    );
}

#[test]
fn a_valid_configuration_is_valid() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");

    let response = api.handle(
        for_app("POST", "/api/v1/management/config/validate", &app, &token).with_json(obj(&[(
            "storage",
            obj(&[
                ("type", Value::str("local")),
                ("local", obj(&[("basePath", Value::str("./files"))])),
            ]),
        )])),
    );
    assert_eq!(response.status, 200);
    assert_eq!(
        body_of(&response).get("valid").and_then(|v| v.as_bool()),
        Some(true)
    );
}

#[test]
fn the_management_surface_lists_the_collections() {
    let api = api();
    let token = token(&api);
    let app = make_app_with_schema(&api, &token, "todos", "todos");

    let response = api.handle(for_app(
        "GET",
        "/api/v1/management/collections",
        &app,
        &token,
    ));
    assert_eq!(response.status, 200);
    let names = body_of(&response)
        .get("collections")
        .and_then(|v| v.as_array())
        .expect("the collections")
        .clone();
    assert_eq!(names.len(), 1);
    assert_eq!(names[0].as_str(), Some("todos"));

    let response = api.handle(for_app(
        "GET",
        "/api/v1/management/collections/todos",
        &app,
        &token,
    ));
    assert_eq!(response.status, 200);
    let body = body_of(&response);
    assert_eq!(body.get("name").and_then(|v| v.as_str()), Some("todos"));
    assert!(
        body.get("columns").and_then(|c| c.get("title")).is_some(),
        "the columns are there: {body:?}"
    );

    let response = api.handle(for_app(
        "GET",
        "/api/v1/management/collections/nope",
        &app,
        &token,
    ));
    assert_eq!(response.status, 404, "there is no such collection");
}

#[test]
fn a_key_may_not_manage_another_app() {
    let api = api();
    let token = token(&api);
    let one = make_app(&api, &token, "one");
    let two = make_app(&api, &token, "two");
    let secret = make_key(&api, &token, "k", &["admin"], &one);

    // The key is for one app, and the header names the other.
    let response = api.handle(with_key("GET", "/api/v1/management/app", &two, &secret));
    assert_eq!(response.status, 403, "the key is for another app");

    // Its own app, it may.
    let response = api.handle(with_key("GET", "/api/v1/management/app", &one, &secret));
    assert_eq!(response.status, 200);
}

#[test]
fn the_management_surface_answers_the_health_of_the_app() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");

    let response = api.handle(for_app("GET", "/api/v1/management/health", &app, &token));
    assert_eq!(response.status, 200);
    let body = body_of(&response);
    assert_eq!(body.get("status").and_then(|v| v.as_str()), Some("ok"));
    assert_eq!(body.get("app").and_then(|v| v.as_str()), Some(app.as_str()));
}

// ------------------------------------------------------ the old routes ---

#[test]
fn the_old_routes_still_answer() {
    let api = api();
    let token = token(&api);

    // The platform's own routes, under their old names.
    let response = api.handle(authed("GET", "/api/apps", &token));
    assert_eq!(response.status, 200);
    let response = api.handle(Request::new("GET", "/api/health"));
    assert_eq!(response.status, 200);
    let response = api.handle(Request::new("GET", "/api/v1/health"));
    assert_eq!(response.status, 200);
}

#[test]
fn the_platform_names_are_not_collections() {
    let api = api();
    let token = token(&api);

    let response = api.handle(authed("GET", "/api/v1/platform", &token));
    assert_eq!(response.status, 404, "platform is not a collection");
    let response = api.handle(authed("GET", "/api/v1/management", &token));
    assert_eq!(response.status, 404, "management is not a collection");

    // And a document may not ask for a collection with one of those
    // names: it would be a route the app cannot answer on.
    let doc = mosql::parse_json(
        r#"{"app":{"name":"x"},"schema":{"platform":{"columns":{"title":{"type":"text"}}}}}"#,
    )
    .expect("the document is json");
    let response = api.handle(authed("POST", "/api/apps", &token).with_json(doc));
    assert_eq!(response.status, 422, "the name is the platform's");
}
