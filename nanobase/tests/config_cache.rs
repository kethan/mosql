//! The configuration cache: what is kept, what is thrown away, and
//! what a miss reads.
//!
//! The platform store is the authority. The cache is a copy of what it
//! last said, keyed by the application and the revision it was read
//! at: an entry from an earlier revision is never served, an apply
//! replaces what was kept, and a miss reads the platform again — for
//! the right application.

#![cfg(feature = "native")]

mod common;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use common::platform::{body_of, obj, request, service, token};
use mosql::Value;
use nanobase::platform::{BoxFuture, Platform, PlatformStore};
use nanobase::{Api, AppDoc, Request};

/// A request with the owner's token.
fn authed(method: &str, path: &str, token: &str) -> Request {
    Request::new(method, path).with_header("authorization", &format!("Bearer {token}"))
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

/// The configuration an application is in, as the world sees it.
fn config_of(api: &Api, app: &str, token: &str) -> Value {
    let response = api.handle(request("GET", "/api/v1/management/config", app, token));
    assert_eq!(response.status, 200, "the configuration was read");
    body_of(&response)
}

/// A configuration with a database in it.
fn database_config(kind: &str, url: &str) -> Value {
    obj(&[(
        "database",
        obj(&[("type", Value::str(kind)), ("url", Value::str(url))]),
    )])
}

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

/// The service, the API over it, and the store that can be told to
/// refuse to write.
fn refusing() -> (Arc<AtomicBool>, Arc<nanobase::Service>, Api) {
    use nanobase::platform::{create_owner_with, now_secs};
    use nanobase::{MemoryStore, Service};

    let memory = Arc::new(MemoryStore::new());
    let refuse = Arc::new(AtomicBool::new(false));
    let store = Arc::new(RefusingStore {
        inner: Arc::clone(&memory) as Arc<dyn PlatformStore>,
        refuse: Arc::clone(&refuse),
    });
    let mut p = Platform::default();
    p.ensure_jwt_secret();
    create_owner_with(&mut p, "ada@example.com", "correct horse", now_secs(), 1).unwrap();
    let store2 = Arc::clone(&memory);
    uflite::db::block_on(async move {
        store2.save(&p).await.unwrap();
    });
    let db = Arc::new(nanobase::db::memory::MemoryDb::new());
    let db2 = Arc::clone(&db);
    let service = Arc::new(
        Service::new("apps", Arc::clone(&store) as Arc<dyn PlatformStore>)
            .unwrap()
            .with_dbs(Arc::new(move |_record: &nanobase::platform::AppRecord| {
                Ok(db2.clone() as Arc<dyn nanobase::db::AppDb>)
            })),
    );
    (refuse, Arc::clone(&service), Api::new(Arc::clone(&service)))
}

// ----------------------------------------------------------------- the cache ---

#[test]
fn a_read_is_cached_and_a_miss_reads_the_platform_again() {
    let service = service();
    let api = Api::new(Arc::clone(&service));
    let token = token(&api);
    let app = make_app(&api, &token, "rows");

    // Nothing is cached before anything is read.
    assert_eq!(service.cached_config_count(), 0, "the cache starts empty");

    let first = config_of(&api, &app, &token);
    assert_eq!(service.cached_config_count(), 1, "the read is cached");

    // The second read is the same, and the cache is not grown by it.
    let second = config_of(&api, &app, &token);
    assert_eq!(first, second, "the configuration does not change under us");
    assert_eq!(service.cached_config_count(), 1, "the cache is not grown");

    // A miss reads the platform again, and gets the same answer.
    service.clear_config_cache();
    assert_eq!(service.cached_config_count(), 0, "the cache is empty");
    let third = config_of(&api, &app, &token);
    assert_eq!(first, third, "the platform still says the same thing");
    assert_eq!(service.cached_config_count(), 1, "the read is cached again");
}

#[test]
fn the_cache_keeps_one_applications_configuration_out_of_anothers() {
    let service = service();
    let api = Api::new(Arc::clone(&service));
    let token = token(&api);
    let one = make_app(&api, &token, "one");
    let two = make_app(&api, &token, "two");

    let first = config_of(&api, &one, &token);
    let second = config_of(&api, &two, &token);
    assert_eq!(
        service.cached_config_count(),
        2,
        "each app has its own entry"
    );

    // A miss for one app does not answer for the other.
    service.clear_config_cache();
    let one_again = config_of(&api, &one, &token);
    assert_eq!(first, one_again, "the right app's configuration is read");
    let two_again = config_of(&api, &two, &token);
    assert_eq!(second, two_again, "the other app's configuration is read");
}

#[test]
fn an_apply_replaces_the_stale_entry() {
    let service = service();
    let api = Api::new(Arc::clone(&service));
    let token = token(&api);
    let app = make_app(&api, &token, "rows");

    // The configuration as it is before the apply.
    let before = config_of(&api, &app, &token);
    assert_eq!(service.cached_config_count(), 1, "the read is cached");

    // The apply: a new database, and a revision to go with it.
    let response = api.handle(
        request("PUT", "/api/v1/management/config", &app, &token)
            .with_json(database_config("postgres", "postgres://host/db")),
    );
    assert_eq!(
        response.status,
        200,
        "the configuration was applied: {}",
        mosql::to_json(&body_of(&response))
    );

    // The configuration in force is the new one, and the old entry is
    // gone: the cache holds one entry per application.
    let after = config_of(&api, &app, &token);
    assert_ne!(before, after, "the configuration changed");
    assert_eq!(service.cached_config_count(), 1, "the stale entry is gone");

    let database = after.get("database").expect("a database");
    assert_eq!(
        database.get("type").and_then(|v| v.as_str()),
        Some("postgres"),
        "the new configuration is in force: {after:?}"
    );
}

#[test]
fn an_apply_that_fails_leaves_the_cached_configuration_alone() {
    let (refuse, service, api) = refusing();
    let token = token(&api);
    let app = make_app(&api, &token, "rows");

    let before = config_of(&api, &app, &token);

    // The store refuses the write.
    refuse.store(true, Ordering::SeqCst);
    let response = api.handle(
        request("PUT", "/api/v1/management/config", &app, &token)
            .with_json(database_config("postgres", "postgres://host/db")),
    );
    assert!(
        response.status >= 400,
        "the apply was refused: {}",
        mosql::to_json(&body_of(&response))
    );

    // The configuration in force is the one that was there before: the
    // failed write changed nothing, and the cache does not serve a
    // configuration that was never applied.
    let after = config_of(&api, &app, &token);
    assert_eq!(before, after, "the configuration did not change");
    assert!(
        service.cached_config_count() <= 1,
        "one entry at most for the application"
    );
}

#[test]
fn a_revision_older_than_the_one_in_force_is_not_served() {
    // The cache is keyed by the revision: an entry from an earlier
    // revision describes a configuration that is no longer in force.
    use nanobase::cache::ConfigCache;

    let cache = ConfigCache::new();
    let entry = nanobase::CachedConfig {
        revision: "rev-1".to_string(),
        checksum: "abc".to_string(),
        config: Value::str("one"),
    };
    cache.put("app", entry);

    assert!(
        cache.get("app", "rev-1").is_some(),
        "the entry is served at the revision it was read at"
    );
    assert!(
        cache.get("app", "rev-2").is_none(),
        "the entry is not served at another revision"
    );
    assert!(
        cache.get("other", "rev-1").is_none(),
        "the entry is not served for another application"
    );

    // Putting the newer revision throws the older one away.
    let newer = nanobase::CachedConfig {
        revision: "rev-2".to_string(),
        checksum: "def".to_string(),
        config: Value::str("two"),
    };
    cache.put("app", newer);
    assert_eq!(cache.len(), 1, "one entry per application");
    assert!(cache.get("app", "rev-1").is_none(), "the old entry is gone");
    assert!(
        cache.get("app", "rev-2").is_some(),
        "the new entry is there"
    );
}
