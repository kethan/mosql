//! The configuration's history: the plan, the apply, the rollback.
//!
//! An apply is one change to the platform: the application and the
//! revision that records it are written together, so the two never
//! disagree about what is in force. A rollback does not erase the
//! history — it is a revision of its own — and a write that fails
//! leaves the application exactly as it was.

#![cfg(feature = "native")]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use mosql::{Object, Value};
use nanobase::platform::{create_owner_with, now_secs, BoxFuture, Platform, PlatformStore};
use nanobase::{Api, AppDoc, MemoryStore, Request, Response, Service};

/// The header that names the app.
const APP: &str = "x-nanobase-app";

/// A store that can be told to refuse to write.
///
/// The platform writes its catalog out after every change. A store that
/// says no is how a failed write is made to happen on purpose.
struct RefusingStore {
    inner: Arc<dyn PlatformStore>,
    refuse: Arc<AtomicBool>,
}

impl PlatformStore for RefusingStore {
    fn load(&self) -> BoxFuture<'_, uflite::error::Result<Platform>> {
        self.inner.load()
    }

    fn save(&self, platform: &Platform) -> BoxFuture<'_, uflite::error::Result<()>> {
        // The future owns a copy of the platform, so it borrows only
        // `self` — which is what `'_` in the signature promises.
        let platform = platform.clone();
        let refuse = Arc::clone(&self.refuse);
        let inner = Arc::clone(&self.inner);
        Box::pin(async move {
            if refuse.load(Ordering::SeqCst) {
                return Err(uflite::error::Error::internal("the store refuses to write"));
            }
            inner.save(&platform).await
        })
    }
}

/// The platform, its owner, and a handle on the store.
fn platform() -> (Arc<RefusingStore>, Api) {
    let memory = Arc::new(MemoryStore::new());
    let store = Arc::new(RefusingStore {
        inner: Arc::clone(&memory) as Arc<dyn PlatformStore>,
        refuse: Arc::new(AtomicBool::new(false)),
    });
    let mut p = Platform::default();
    p.ensure_jwt_secret();
    create_owner_with(&mut p, "ada@example.com", "correct horse", now_secs(), 1000).unwrap();
    let store2 = Arc::clone(&memory);
    uflite::db::block_on(async move {
        store2.save(&p).await.unwrap();
    });
    // Every app's rows are in memory: these tests are about the
    // configuration, not about the engine the rows are in.
    let db = Arc::new(nanobase::db::memory::MemoryDb::new());
    let db2 = Arc::clone(&db);
    let service = Service::new("apps", Arc::clone(&store) as Arc<dyn PlatformStore>)
        .unwrap()
        .with_dbs(Arc::new(move |_record: &nanobase::platform::AppRecord| {
            Ok(db2.clone() as Arc<dyn nanobase::db::AppDb>)
        }));
    (store, Api::new(Arc::new(service)))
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

/// The configuration of an app, as the world sees it.
fn config_of(api: &Api, app: &str, token: &str) -> Value {
    let response = api.handle(for_app("GET", "/api/v1/management/config", app, token));
    assert_eq!(response.status, 200);
    body_of(&response)
}

/// The revisions of an app, newest first.
fn revisions_of(api: &Api, app: &str, token: &str) -> Vec<Value> {
    let response = api.handle(for_app(
        "GET",
        "/api/v1/management/config-versions",
        app,
        token,
    ));
    assert_eq!(response.status, 200);
    body_of(&response)
        .get("revisions")
        .and_then(|v| v.as_array())
        .expect("the revisions")
        .clone()
}

/// A configuration with a database in it.
fn database_config(kind: &str, url: &str) -> Value {
    obj(&[(
        "database",
        obj(&[("type", Value::str(kind)), ("url", Value::str(url))]),
    )])
}

// ----------------------------------------------------------------- apply ---

#[test]
fn an_apply_is_recorded() {
    let (_store, api) = platform();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");

    let response = api.handle(
        for_app("PUT", "/api/v1/management/config", &app, &token).with_json(database_config(
            "postgres",
            "postgres://db.example.com/todos",
        )),
    );
    assert_eq!(response.status, 200, "the configuration was applied");
    let body = body_of(&response);
    let revision = body.get("revision").expect("the revision");
    assert_eq!(
        revision.get("status").and_then(|v| v.as_str()),
        Some("applied"),
        "the revision says what happened: {revision:?}"
    );
    assert!(
        revision.get("id").and_then(|v| v.as_str()).is_some(),
        "the revision has an id"
    );
    assert!(
        revision
            .get("author")
            .and_then(|v| v.as_str())
            .is_some_and(|author| author.starts_with("owner:")),
        "the revision says who applied it: {revision:?}"
    );

    // And it is in the history.
    let revisions = revisions_of(&api, &app, &token);
    assert_eq!(revisions.len(), 1, "one revision: {revisions:?}");
    assert_eq!(
        revisions[0].get("id").and_then(|v| v.as_str()),
        revision.get("id").and_then(|v| v.as_str()),
        "the history holds the revision the apply answered with"
    );
}

#[test]
fn the_configuration_is_in_force_after_the_apply() {
    let (_store, api) = platform();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");

    let response = api.handle(
        for_app("PUT", "/api/v1/management/config", &app, &token).with_json(database_config(
            "postgres",
            "postgres://db.example.com/todos",
        )),
    );
    assert_eq!(response.status, 200, "the configuration was applied");

    let config = config_of(&api, &app, &token);
    assert_eq!(
        config
            .get("database")
            .and_then(|d| d.get("type"))
            .and_then(|v| v.as_str()),
        Some("postgres"),
        "the configuration is in force: {config:?}"
    );
}

// ------------------------------------------------------------------ plan ---

#[test]
fn the_plan_says_what_would_change() {
    let (_store, api) = platform();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");

    let response = api.handle(
        for_app("POST", "/api/v1/management/config/plan", &app, &token).with_json(database_config(
            "postgres",
            "postgres://db.example.com/todos",
        )),
    );
    assert_eq!(response.status, 200, "the plan was made");
    let body = body_of(&response);
    assert_eq!(body.get("valid").and_then(|v| v.as_bool()), Some(true));

    let changes = body
        .get("changes")
        .and_then(|v| v.as_array())
        .expect("the changes")
        .clone();
    assert!(!changes.is_empty(), "the plan says what changes: {body:?}");
    let paths: Vec<&str> = changes
        .iter()
        .filter_map(|change| change.get("path").and_then(|v| v.as_str()))
        .collect();
    assert!(
        paths.contains(&"config.database.type"),
        "the plan names the field: {paths:?}"
    );
    let services = body
        .get("services")
        .and_then(|v| v.as_array())
        .expect("the services")
        .clone();
    assert_eq!(services.len(), 1);
    assert_eq!(services[0].as_str(), Some("database"));

    // And nothing was applied: a plan is a question, not a change.
    let config = config_of(&api, &app, &token);
    assert_eq!(
        config
            .get("database")
            .and_then(|d| d.get("type"))
            .and_then(|v| v.as_str()),
        Some("sqlite"),
        "the plan changed nothing: {config:?}"
    );
    assert!(
        revisions_of(&api, &app, &token).is_empty(),
        "and it recorded nothing"
    );
}

#[test]
fn a_plan_of_an_invalid_configuration_is_a_refusal() {
    let (_store, api) = platform();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");

    let response = api.handle(
        for_app("POST", "/api/v1/management/config/plan", &app, &token)
            .with_json(obj(&[("storage", obj(&[("type", Value::str("ftp"))]))])),
    );
    assert_eq!(response.status, 422, "the configuration is not valid");
    let body = body_of(&response);
    assert_eq!(body.get("valid").and_then(|v| v.as_bool()), Some(false));
    assert!(
        body.get("errors")
            .and_then(|e| e.get("config.storage.type"))
            .is_some(),
        "the refusal names the field: {body:?}"
    );
}

#[test]
fn a_plan_never_shows_a_secret() {
    let (_store, api) = platform();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");

    let response = api.handle(
        for_app("POST", "/api/v1/management/config/plan", &app, &token).with_json(obj(&[(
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
    assert_eq!(response.status, 200);
    let raw = String::from_utf8(response.body.clone()).unwrap();
    assert!(!raw.contains("s3cret"), "the token is not in the plan");
    assert!(!raw.contains("hunter2"), "the password is not in the plan");
}

// --------------------------------------------------------------- rollback ---

#[test]
fn a_rollback_restores_an_earlier_configuration() {
    let (_store, api) = platform();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");

    // The first configuration.
    let response = api.handle(
        for_app("PUT", "/api/v1/management/config", &app, &token).with_json(database_config(
            "postgres",
            "postgres://db.example.com/todos",
        )),
    );
    assert_eq!(response.status, 200);
    let first = body_of(&response);
    let first_revision = first
        .get("revision")
        .and_then(|r| r.get("id"))
        .and_then(|v| v.as_str())
        .expect("the first revision")
        .to_string();

    // And then another one.
    let response = api.handle(
        for_app("PUT", "/api/v1/management/config", &app, &token)
            .with_json(database_config("mysql", "mysql://db.example.com/todos")),
    );
    assert_eq!(response.status, 200);
    let config = config_of(&api, &app, &token);
    assert_eq!(
        config
            .get("database")
            .and_then(|d| d.get("type"))
            .and_then(|v| v.as_str()),
        Some("mysql"),
        "the second configuration is in force"
    );

    // And back to the first.
    let response = api.handle(
        for_app("POST", "/api/v1/management/config/rollback", &app, &token)
            .with_json(obj(&[("revision", Value::str(first_revision.clone()))])),
    );
    assert_eq!(response.status, 200, "the rollback was applied");
    let body = body_of(&response);
    assert_eq!(
        body.get("revision")
            .and_then(|r| r.get("status"))
            .and_then(|v| v.as_str()),
        Some("rolled back"),
        "the rollback is a revision of its own: {body:?}"
    );

    let config = config_of(&api, &app, &token);
    assert_eq!(
        config
            .get("database")
            .and_then(|d| d.get("type"))
            .and_then(|v| v.as_str()),
        Some("postgres"),
        "the first configuration is in force again: {config:?}"
    );

    // The history is not erased: it has the two applies and the rollback.
    let revisions = revisions_of(&api, &app, &token);
    assert_eq!(revisions.len(), 3, "three revisions: {revisions:?}");
    assert_eq!(
        revisions[0].get("status").and_then(|v| v.as_str()),
        Some("rolled back"),
        "the newest is the rollback"
    );
    assert!(
        revisions
            .iter()
            .any(|r| r.get("id").and_then(|v| v.as_str()) == Some(first_revision.as_str())),
        "the revision it rolled back to is still there"
    );
}

#[test]
fn a_rollback_keeps_the_secrets() {
    let (_store, api) = platform();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");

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
    assert_eq!(response.status, 200);
    let revision = body_of(&response);
    let id = revision
        .get("revision")
        .and_then(|r| r.get("id"))
        .and_then(|v| v.as_str())
        .expect("the revision")
        .to_string();

    // Something else, and then back again. The database is not touched
    // in between, so the application still holds its credentials.
    let response = api.handle(
        for_app("PUT", "/api/v1/management/config", &app, &token).with_json(obj(&[(
            "storage",
            obj(&[
                ("type", Value::str("local")),
                ("local", obj(&[("basePath", Value::str("./files"))])),
            ]),
        )])),
    );
    assert_eq!(response.status, 200);

    let response = api.handle(
        for_app("POST", "/api/v1/management/config/rollback", &app, &token)
            .with_json(obj(&[("revision", Value::str(id))])),
    );
    assert_eq!(response.status, 200, "the rollback was applied");
    let body = body_of(&response);
    assert_eq!(
        body.get("missingSecrets")
            .and_then(|v| v.as_array())
            .map(|list| list.len()),
        Some(0),
        "nothing was lost: {body:?}"
    );

    // The platform still holds the secret: a rollback does not take the
    // credentials away.
    let response = api.handle(authed(
        "GET",
        &format!("/api/apps/{app}?includeSecrets=true"),
        &token,
    ));
    assert_eq!(response.status, 200);
    let raw = String::from_utf8(response.body.clone()).unwrap();
    assert!(raw.contains("s3cret"), "the token is still held");
    assert!(raw.contains("hunter2"), "and the password in the URL");
}

#[test]
fn a_rollback_says_what_it_cannot_restore() {
    let (_store, api) = platform();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");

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
    assert_eq!(response.status, 200);
    let revision = body_of(&response);
    let id = revision
        .get("revision")
        .and_then(|r| r.get("id"))
        .and_then(|v| v.as_str())
        .expect("the revision")
        .to_string();

    // The database is replaced, so the password in its URL is gone: the
    // history keeps the path and not the value, and cannot bring it
    // back.
    let response = api.handle(
        for_app("PUT", "/api/v1/management/config", &app, &token)
            .with_json(database_config("mysql", "mysql://db.example.com/todos")),
    );
    assert_eq!(response.status, 200);

    let response = api.handle(
        for_app("POST", "/api/v1/management/config/rollback", &app, &token)
            .with_json(obj(&[("revision", Value::str(id))])),
    );
    assert_eq!(response.status, 200, "the rollback was applied");
    let body = body_of(&response);
    let missing = body
        .get("missingSecrets")
        .and_then(|v| v.as_array())
        .expect("the missing secrets")
        .clone();
    let names: Vec<&str> = missing.iter().filter_map(|v| v.as_str()).collect();
    assert!(
        names.contains(&"config.database.url"),
        "the answer says what the caller has to give again: {names:?}"
    );

    // And the secret the application still held is still held.
    let response = api.handle(authed(
        "GET",
        &format!("/api/apps/{app}?includeSecrets=true"),
        &token,
    ));
    assert_eq!(response.status, 200);
    let raw = String::from_utf8(response.body.clone()).unwrap();
    assert!(raw.contains("s3cret"), "the token is still held");
}

#[test]
fn the_history_is_in_order_and_it_does_not_grow_without_end() {
    let (_store, api) = platform();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");

    // The first change, and then the second.
    let response = api.handle(
        for_app("PUT", "/api/v1/management/config", &app, &token).with_json(database_config(
            "postgres",
            "postgres://db.example.com/todos",
        )),
    );
    assert_eq!(response.status, 200);
    let first = body_of(&response);
    let first_id = first
        .get("revision")
        .and_then(|r| r.get("id"))
        .and_then(|v| v.as_str())
        .expect("the first revision")
        .to_string();

    let response = api.handle(
        for_app("PUT", "/api/v1/management/config", &app, &token)
            .with_json(database_config("mysql", "mysql://db.example.com/todos")),
    );
    assert_eq!(response.status, 200);
    let second = body_of(&response);
    let second_id = second
        .get("revision")
        .and_then(|r| r.get("id"))
        .and_then(|v| v.as_str())
        .expect("the second revision")
        .to_string();

    // The newest is first.
    let revisions = revisions_of(&api, &app, &token);
    assert_eq!(revisions.len(), 2, "there are two: {revisions:?}");
    assert_eq!(
        revisions[0].get("id").and_then(|v| v.as_str()),
        Some(second_id.as_str()),
        "the newest is first"
    );
    assert_eq!(
        revisions[1].get("id").and_then(|v| v.as_str()),
        Some(first_id.as_str()),
        "and the oldest is last"
    );

    // The history is a tail, not an archive: it keeps the last twenty.
    for _ in 0..25 {
        let response = api.handle(
            for_app("PUT", "/api/v1/management/config", &app, &token)
                .with_json(database_config("mysql", "mysql://db.example.com/todos")),
        );
        assert_eq!(response.status, 200);
    }
    let revisions = revisions_of(&api, &app, &token);
    assert_eq!(
        revisions.len(),
        nanobase::platform::REVISION_LIMIT,
        "the history is kept to its limit, and no more"
    );
    assert!(
        revisions
            .iter()
            .all(|r| r.get("id").and_then(|v| v.as_str()) != Some(first_id.as_str())),
        "the oldest are the ones that went"
    );
}

#[test]
fn a_rollback_to_a_revision_that_is_not_there_is_refused() {
    let (_store, api) = platform();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");

    let response = api.handle(
        for_app("POST", "/api/v1/management/config/rollback", &app, &token)
            .with_json(obj(&[("revision", Value::str("rev_nothing"))])),
    );
    assert_eq!(response.status, 404, "there is no such revision");
}

// ------------------------------------------------------------- isolation ---

#[test]
fn a_revision_of_another_app_is_not_there() {
    let (_store, api) = platform();
    let token = token(&api);
    let one = make_app(&api, &token, "one");
    let two = make_app(&api, &token, "two");

    let response = api.handle(
        for_app("PUT", "/api/v1/management/config", &one, &token)
            .with_json(database_config("postgres", "postgres://db.example.com/one")),
    );
    assert_eq!(response.status, 200);
    let revision = body_of(&response);
    let id = revision
        .get("revision")
        .and_then(|r| r.get("id"))
        .and_then(|v| v.as_str())
        .expect("the revision")
        .to_string();

    // The other app's history is its own.
    assert!(
        revisions_of(&api, &two, &token).is_empty(),
        "the other app has no history"
    );

    // And the revision is not the other app's to read.
    let response = api.handle(for_app(
        "GET",
        &format!("/api/v1/management/config-versions/{id}"),
        &two,
        &token,
    ));
    assert_eq!(response.status, 404, "the revision is not the other app's");
}

// ------------------------------------------------------------ atomicity ---

#[test]
fn a_failed_write_leaves_the_application_alone() {
    let (store, api) = platform();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");

    let before = config_of(&api, &app, &token);

    // The store says no.
    store.refuse.store(true, Ordering::SeqCst);
    let response = api.handle(
        for_app("PUT", "/api/v1/management/config", &app, &token).with_json(database_config(
            "postgres",
            "postgres://db.example.com/todos",
        )),
    );
    assert!(
        response.status >= 500,
        "the apply failed: {}",
        response.status
    );
    store.refuse.store(false, Ordering::SeqCst);

    // The application is as it was.
    let after = config_of(&api, &app, &token);
    assert_eq!(
        after
            .get("database")
            .and_then(|d| d.get("type"))
            .and_then(|v| v.as_str()),
        before
            .get("database")
            .and_then(|d| d.get("type"))
            .and_then(|v| v.as_str()),
        "the configuration did not change: {after:?}"
    );

    // And the failed change was not recorded.
    assert!(
        revisions_of(&api, &app, &token).is_empty(),
        "a failed apply leaves no revision behind"
    );
}
