//! The platform helpers: a service, an API over it, and the small
//! conveniences the tests use to talk to it.
//!
//! These need the `native` feature — the serverless edition has no
//! listener and no API — so they live behind it. The parts that do not
//! need it (the generator and the schema validator) are in the parent
//! module, and the tests that use only those run in every edition.

use std::sync::Arc;

use mosql::{Object, Value};
use nanobase::platform::{create_owner_with, now_secs, Platform, PlatformStore};
use nanobase::{Api, AppDoc, MemoryStore, Request, Response, Service};

/// A service whose apps' rows all live in memory: these tests are about
/// the documents and the rules, not about the engine the rows are in.
///
/// Every app gets its own database, as it would in the real platform —
/// two apps that both have a `todos` collection keep their rows to
/// themselves.
pub fn service() -> Arc<Service> {
    let store = Arc::new(MemoryStore::new());
    let mut p = Platform::default();
    p.ensure_jwt_secret();
    // One iteration: the tests sign in on every row of the sweep, and a
    // slow hash would make the sweep slow for no gain. The hash is a
    // fixture, not a secret.
    create_owner_with(&mut p, "ada@example.com", "correct horse", now_secs(), 1).unwrap();
    let store2 = Arc::clone(&store);
    uflite::db::block_on(async move {
        store2.save(&p).await.unwrap();
    });
    let dbs: Arc<
        std::sync::Mutex<std::collections::BTreeMap<String, Arc<nanobase::db::memory::MemoryDb>>>,
    > = Arc::new(std::sync::Mutex::new(std::collections::BTreeMap::new()));
    let dbs2 = Arc::clone(&dbs);
    let svc = Service::new("apps", store as Arc<dyn PlatformStore>)
        .unwrap()
        .with_dbs(Arc::new(move |record: &nanobase::platform::AppRecord| {
            let mut dbs = dbs2.lock().expect("not poisoned");
            let db = dbs
                .entry(record.id.clone())
                .or_insert_with(|| Arc::new(nanobase::db::memory::MemoryDb::new()))
                .clone();
            Ok(db as Arc<dyn nanobase::db::AppDb>)
        }));
    Arc::new(svc)
}

/// An API over [`service`].
pub fn api() -> Api {
    Api::new(service())
}

/// The body of a response, parsed.
pub fn body_of(response: &Response) -> Value {
    let text = String::from_utf8(response.body.clone()).unwrap();
    mosql::parse_json(&text).unwrap()
}

/// An object from pairs.
pub fn obj(pairs: &[(&str, Value)]) -> Value {
    let mut o = Object::new();
    for (k, v) in pairs {
        o.set(*k, v.clone());
    }
    Value::Object(o)
}

/// The platform owner's session token.
pub fn token(api: &Api) -> String {
    let response = api.handle(Request::new("POST", "/api/auth/login").with_json(obj(&[
        ("email", Value::str("ada@example.com")),
        ("password", Value::str("correct horse")),
    ])));
    body_of(&response)
        .get("token")
        .and_then(|v| v.as_str())
        .expect("a token")
        .to_string()
}

/// A request with the app header and the owner's token.
pub fn request(method: &str, path: &str, app: &str, token: &str) -> Request {
    Request::new(method, path)
        .with_header("x-nanobase-app", app)
        .with_header("authorization", &format!("Bearer {token}"))
}

/// Parse a document, panicking on a problem: the documents in these tests
/// are written to be valid.
pub fn doc(text: &str) -> AppDoc {
    AppDoc::parse(text).unwrap_or_else(|e| panic!("the document is not valid: {e}\n{text}"))
}
