//! The collection editor.
//!
//! An application declares its collections, and the editor is how they
//! are declared: made, changed and removed, without writing a document
//! by hand. The document's own rules decide whether a change is any
//! good — a name the platform keeps, a column that is a field the
//! platform writes, a type that is not a type — and the change is
//! recorded as a revision, the way a change to the configuration is.

#![cfg(feature = "native")]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use mosql::{Object, Value};
use nanobase::db::memory::MemoryDb;
use nanobase::db::AppDb;
use nanobase::platform::{
    create_owner_with, now_secs, AppRecord, BoxFuture, Platform, PlatformStore,
};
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

/// A database that refuses to remove a row.
///
/// The rows of a collection that is removed are the one step of the
/// removal that happens after the change has been written down, and
/// this is how that step failing is made to happen on purpose.
struct NoRemoveDb {
    inner: Arc<MemoryDb>,
}

impl AppDb for NoRemoveDb {
    fn kind(&self) -> &'static str {
        "memory"
    }

    fn collections(&self) -> uflite::error::Result<Vec<String>> {
        self.inner.collections()
    }

    fn rows(&self, collection: &str) -> uflite::error::Result<Vec<Value>> {
        self.inner.rows(collection)
    }

    fn find(
        &self,
        collection: &str,
        query: &Value,
        limit: Option<u64>,
        offset: Option<u64>,
    ) -> uflite::error::Result<Vec<Value>> {
        self.inner.find(collection, query, limit, offset)
    }

    fn find_one(&self, collection: &str, query: &Value) -> uflite::error::Result<Option<Value>> {
        self.inner.find_one(collection, query)
    }

    fn count(&self, collection: &str, query: &Value) -> uflite::error::Result<u64> {
        self.inner.count(collection, query)
    }

    fn insert(&self, collection: &str, row: Value) -> uflite::error::Result<Value> {
        self.inner.insert(collection, row)
    }

    fn update(
        &self,
        collection: &str,
        query: &Value,
        changes: &Value,
    ) -> uflite::error::Result<Option<Value>> {
        self.inner.update(collection, query, changes)
    }

    fn replace(
        &self,
        collection: &str,
        query: &Value,
        document: &Value,
    ) -> uflite::error::Result<Option<Value>> {
        self.inner.replace(collection, query, document)
    }

    fn remove(&self, _collection: &str, _query: &Value) -> uflite::error::Result<u64> {
        Err(uflite::error::Error::internal(
            "the database refuses to remove rows",
        ))
    }
}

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
    service_with(
        Arc::new(MemoryStore::new()) as Arc<dyn PlatformStore>,
        Arc::new(MemoryDb::new()),
    )
}

/// The service, with a store and a database of the test's own choosing.
fn service_with(store: Arc<dyn PlatformStore>, db: Arc<dyn AppDb>) -> Arc<Service> {
    let mut p = Platform::default();
    p.ensure_jwt_secret();
    create_owner_with(&mut p, "ada@example.com", "correct horse", now_secs(), 1000).unwrap();
    p.create_app(AppDoc::empty("todos"), now_secs())
        .expect("an app");
    let store2 = Arc::clone(&store);
    uflite::db::block_on(async move {
        store2.save(&p).await.unwrap();
    });
    let db2 = Arc::clone(&db);
    let svc =
        Service::new("apps", store)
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

#[test]
fn the_revision_of_a_collection_says_what_the_schema_became() {
    let api = api();
    let token = token(&api);
    api.handle(
        request("POST", "/api/v1/management/collections", &token)
            .with_json(collection_body("notes")),
    );

    // The history, and the revision the change made.
    let response = api.handle(request("GET", "/api/v1/management/config-versions", &token));
    assert_eq!(response.status, 200, "the history came back: {response:?}");
    let body = body_of(&response);
    let revisions = body
        .get("revisions")
        .and_then(|v| v.as_array())
        .expect("the revisions");
    let id = revisions
        .iter()
        .find(|r| r.get("summary").and_then(|v| v.as_str()) == Some("added the collection notes"))
        .and_then(|r| r.get("id"))
        .and_then(|v| v.as_str())
        .expect("the revision of the change")
        .to_string();

    let response = api.handle(request(
        "GET",
        &format!("/api/v1/management/config-versions/{id}"),
        &token,
    ));
    assert_eq!(response.status, 200, "the revision came back: {response:?}");
    let body = body_of(&response);
    let schema = body
        .get("schema")
        .expect("the revision says what the schema became");
    let columns = schema
        .get("notes")
        .and_then(|c| c.get("columns"))
        .expect("the columns of the collection");
    assert!(
        columns.get("title").is_some(),
        "the column is in it: {schema:?}"
    );
}

#[test]
fn the_checksum_of_a_revision_covers_the_schema() {
    let api = api();
    let token = token(&api);
    api.handle(
        request("POST", "/api/v1/management/collections", &token)
            .with_json(collection_body("notes")),
    );

    let response = api.handle(request("GET", "/api/v1/management/config-versions", &token));
    let body = body_of(&response);
    let id = body
        .get("revisions")
        .and_then(|v| v.as_array())
        .and_then(|revisions| revisions.first())
        .and_then(|r| r.get("id"))
        .and_then(|v| v.as_str())
        .expect("a revision")
        .to_string();
    let response = api.handle(request(
        "GET",
        &format!("/api/v1/management/config-versions/{id}"),
        &token,
    ));
    let body = body_of(&response);
    let config = body.get("config").expect("the configuration");
    let expected = nanobase::config::state_checksum_of(config, body.get("schema"));
    assert_eq!(
        body.get("checksum").and_then(|v| v.as_str()),
        Some(expected.as_str()),
        "the checksum is of what the revision holds: {body:?}"
    );
    // And it is not the checksum of the configuration alone: the
    // collections are part of what the revision holds.
    assert_ne!(
        expected,
        nanobase::config::checksum_of(config),
        "the schema is covered too: {body:?}"
    );
}

#[test]
fn a_removal_that_cannot_be_written_leaves_the_rows_alone() {
    let memory = Arc::new(MemoryStore::new());
    let store = Arc::new(RefusingStore {
        inner: Arc::clone(&memory) as Arc<dyn PlatformStore>,
        refuse: Arc::new(AtomicBool::new(false)),
    });
    let db = Arc::new(MemoryDb::new());
    let service = service_with(
        Arc::clone(&store) as Arc<dyn PlatformStore>,
        Arc::clone(&db) as Arc<dyn AppDb>,
    );
    let api = Api::new(Arc::clone(&service));
    let token = token(&api);
    api.handle(
        request("POST", "/api/v1/management/collections", &token)
            .with_json(collection_body("notes")),
    );
    api.handle(
        request("POST", "/api/v1/notes", &token).with_json(obj(&[("title", Value::str("a note"))])),
    );

    // The store says no: the change cannot be written down.
    store.refuse.store(true, Ordering::SeqCst);
    let response = api.handle(
        request("DELETE", "/api/v1/management/collections/notes", &token)
            .with_json(obj(&[("confirm", Value::str("notes"))])),
    );
    assert!(
        response.status >= 400,
        "the removal was refused: {response:?}"
    );

    // The collection is still declared, and its rows are still there:
    // nothing was taken away, because the change was never written.
    assert_eq!(collections(&api, &token), vec!["notes".to_string()]);
    let response = api.handle(request("GET", "/api/v1/notes", &token));
    assert_eq!(
        response.status, 200,
        "the rows are still there: {response:?}"
    );
    let body = body_of(&response);
    assert_eq!(
        body.get("total").and_then(|v| v.as_f64()).map(|n| n as i64),
        Some(1),
        "and there is still one of them: {body:?}"
    );
}

#[test]
fn a_removal_whose_rows_cannot_go_puts_the_collection_back() {
    let db = Arc::new(NoRemoveDb {
        inner: Arc::new(MemoryDb::new()),
    });
    let service = service_with(
        Arc::new(MemoryStore::new()) as Arc<dyn PlatformStore>,
        Arc::clone(&db) as Arc<dyn AppDb>,
    );
    let api = Api::new(Arc::clone(&service));
    let token = token(&api);
    api.handle(
        request("POST", "/api/v1/management/collections", &token)
            .with_json(collection_body("notes")),
    );
    api.handle(
        request("POST", "/api/v1/notes", &token).with_json(obj(&[("title", Value::str("a note"))])),
    );

    // The rows cannot go.
    let response = api.handle(
        request("DELETE", "/api/v1/management/collections/notes", &token)
            .with_json(obj(&[("confirm", Value::str("notes"))])),
    );
    assert!(response.status >= 400, "the removal failed: {response:?}");

    // The collection is declared again, and its rows are still there:
    // a collection that is not declared and full is not a state this
    // platform leaves behind.
    assert_eq!(collections(&api, &token), vec!["notes".to_string()]);
    let response = api.handle(request("GET", "/api/v1/notes", &token));
    assert_eq!(
        response.status, 200,
        "the rows are still there: {response:?}"
    );
    let body = body_of(&response);
    assert_eq!(
        body.get("total").and_then(|v| v.as_f64()).map(|n| n as i64),
        Some(1),
        "and there is still one of them: {body:?}"
    );
}
