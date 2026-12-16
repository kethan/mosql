//! The app's files: `/api/v1/storage`.
//!
//! The routes are about the platform, not about the backend: the same
//! shapes whichever is behind them — the disk, or a bucket with every
//! request to it signed. The tests here use a stub for most of it, and
//! the real services for the two that matter: the disk takes the bytes,
//! and the bucket hands the client a signed URL to put them at.

#![cfg(feature = "native")]

use std::sync::{Arc, Mutex};

use mosql::{Object, Value};
use nanobase::platform::{create_owner_with, now_secs, Platform, PlatformStore};
use nanobase::storage::{AppStorage, Created, Presigned, StorageResolver};
use nanobase::{Api, AppDoc, MemoryStore, Request, Response, Service};
use uflite::error::{Error, Result};
use uflite::storage::{FileBody, ObjectInfo, StoragePage, StorageQuery};
use uflite::Params;

/// The header that names the app.
const APP: &str = "x-nanobase-app";

// ---------------------------------------------------------------------------
// The stub
// ---------------------------------------------------------------------------

/// A storage service that answers what it was told to answer.
struct Stub {
    objects: Mutex<Vec<ObjectInfo>>,
    removed: Mutex<Vec<String>>,
    /// The last key the route asked for.
    asked: Mutex<Option<String>>,
    /// The bytes of every upload.
    bytes: Mutex<Vec<Vec<u8>>>,
}

impl Stub {
    fn new(objects: Vec<ObjectInfo>) -> Self {
        Stub {
            objects: Mutex::new(objects),
            removed: Mutex::new(Vec::new()),
            asked: Mutex::new(None),
            bytes: Mutex::new(Vec::new()),
        }
    }

    fn asked(&self) -> Option<String> {
        self.asked.lock().expect("not poisoned").clone()
    }

    fn removed(&self) -> Vec<String> {
        self.removed.lock().expect("not poisoned").clone()
    }

    /// The bytes of every upload that was made.
    fn uploaded(&self) -> Vec<Vec<u8>> {
        self.bytes.lock().expect("not poisoned").clone()
    }
}

impl AppStorage for Stub {
    fn kind(&self) -> &'static str {
        "s3"
    }

    fn find(&self, query: &StorageQuery) -> Result<StoragePage> {
        let prefix = query
            .prefix
            .as_ref()
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let data: Vec<ObjectInfo> = self
            .objects
            .lock()
            .expect("not poisoned")
            .iter()
            .filter(|info| info.key.starts_with(&prefix))
            .cloned()
            .collect();
        Ok(StoragePage {
            data,
            next_cursor: Some("the-next-page".to_string()),
        })
    }

    fn head(&self, key: &str) -> Result<ObjectInfo> {
        *self.asked.lock().expect("not poisoned") = Some(key.to_string());
        self.objects
            .lock()
            .expect("not poisoned")
            .iter()
            .find(|info| info.key == key)
            .cloned()
            .ok_or_else(|| Error::not_found(format!("No file found for key '{key}'")))
    }

    fn presign_upload(
        &self,
        key: &str,
        content_type: Option<&str>,
        _params: &Params,
    ) -> Result<Presigned> {
        let mut headers = Object::new();
        if let Some(content_type) = content_type {
            headers.set("Content-Type", Value::str(content_type));
        }
        Ok(Presigned {
            key: key.to_string(),
            url: Some(format!(
                "https://s3.example.com/photos/{key}?X-Amz-Signature=abc"
            )),
            method: "PUT",
            headers: Value::Object(headers),
            expires_in: Some(900),
        })
    }

    fn read(&self, key: &str) -> Result<Option<FileBody>> {
        *self.asked.lock().expect("not poisoned") = Some(key.to_string());
        Ok(Some(FileBody {
            meta: info(key, 9),
            body: b"the bytes".to_vec(),
        }))
    }

    fn download_grant(&self, key: &str, _params: &Params) -> Result<Presigned> {
        Ok(Presigned {
            key: key.to_string(),
            url: Some(format!(
                "https://s3.example.com/photos/{key}?X-Amz-Signature=abc"
            )),
            method: "GET",
            headers: Value::object(),
            expires_in: Some(900),
        })
    }

    fn presign_download(&self, key: &str, _params: &Params) -> Result<Presigned> {
        Ok(Presigned {
            key: key.to_string(),
            url: Some(format!(
                "https://s3.example.com/photos/{key}?X-Amz-Signature=abc"
            )),
            method: "GET",
            headers: Value::object(),
            expires_in: Some(900),
        })
    }

    fn create(
        &self,
        key: &str,
        bytes: &[u8],
        content_type: Option<&str>,
        _params: &Params,
    ) -> Result<Created> {
        *self.asked.lock().expect("not poisoned") = Some(key.to_string());
        self.bytes
            .lock()
            .expect("not poisoned")
            .push(bytes.to_vec());
        Ok(Created {
            kind: "s3",
            key: key.to_string(),
            content_type: content_type.map(str::to_string),
            url: Some(format!(
                "https://s3.example.com/photos/{key}?X-Amz-Signature=abc"
            )),
            method: "PUT",
            headers: Value::object(),
            expires_in: Some(900),
            size: None,
        })
    }

    fn remove(&self, key: &str) -> Result<()> {
        self.removed
            .lock()
            .expect("not poisoned")
            .push(key.to_string());
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// The platform
// ---------------------------------------------------------------------------

/// A platform with one app, and the storage service it is given.
fn platform_with(resolver: StorageResolver) -> (Api, String, String) {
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
    let service = Service::new("apps", store as Arc<dyn PlatformStore>)
        .unwrap()
        .with_dbs(Arc::new(move |_record: &nanobase::platform::AppRecord| {
            Ok(db2.clone() as Arc<dyn nanobase::db::AppDb>)
        }))
        .with_storage(resolver);
    let api = Api::new(Arc::new(service));
    let token = token(&api);
    let app = make_app(&api, &token, "photos");
    (api, token, app)
}

/// A platform with one app, and a stub storage service for it.
fn platform(stub: &Arc<Stub>) -> (Api, String, String) {
    let stub2 = Arc::clone(stub);
    platform_with(Arc::new(move |_record: &nanobase::platform::AppRecord| {
        let storage: Arc<dyn AppStorage> = stub2.clone();
        Ok(storage)
    }))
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

/// A request with an API key rather than the owner's token.
fn with_key(method: &str, path: &str, app: &str, secret: &str) -> Request {
    Request::new(method, path)
        .with_header("authorization", &format!("Bearer {secret}"))
        .with_header(APP, app)
}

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

fn info(key: &str, size: i64) -> ObjectInfo {
    ObjectInfo {
        key: key.to_string(),
        size: Some(size),
        content_type: Some("image/jpeg".to_string()),
        etag: Some("\"abc\"".to_string()),
        last_modified: Some("2024-01-02T03:04:05.000Z".to_string()),
        metadata: None,
    }
}

// ---------------------------------------------------------------------------
// The routes
// ---------------------------------------------------------------------------

#[test]
fn the_files_of_an_app_are_listed() {
    let stub = Arc::new(Stub::new(vec![info("holiday/beach.jpg", 1234)]));
    let (api, token, app) = platform(&stub);

    let response = api.handle(for_app("GET", "/api/v1/storage", &app, &token));
    assert_eq!(response.status, 200);

    let body = body_of(&response);
    let data = body
        .get("data")
        .and_then(|v| v.as_array())
        .expect("the files");
    assert_eq!(data.len(), 1);
    assert_eq!(
        data[0].get("key").and_then(|v| v.as_str()),
        Some("holiday/beach.jpg")
    );
    assert_eq!(data[0].get("size").and_then(|v| v.as_f64()), Some(1234.0));
    assert_eq!(
        data[0].get("contentType").and_then(|v| v.as_str()),
        Some("image/jpeg")
    );
    assert_eq!(
        body.get("nextCursor").and_then(|v| v.as_str()),
        Some("the-next-page")
    );
}

#[test]
fn a_prefix_narrows_the_listing() {
    let stub = Arc::new(Stub::new(vec![
        info("holiday/beach.jpg", 1),
        info("work/report.pdf", 2),
    ]));
    let (api, token, app) = platform(&stub);

    let response = api.handle(for_app(
        "GET",
        "/api/v1/storage?prefix=holiday%2F",
        &app,
        &token,
    ));
    assert_eq!(response.status, 200);
    let body = body_of(&response);
    let data = body
        .get("data")
        .and_then(|v| v.as_array())
        .expect("the files");
    assert_eq!(data.len(), 1);
    assert_eq!(
        data[0].get("key").and_then(|v| v.as_str()),
        Some("holiday/beach.jpg")
    );
}

#[test]
fn one_file_is_read() {
    let stub = Arc::new(Stub::new(vec![info("holiday/beach.jpg", 1234)]));
    let (api, token, app) = platform(&stub);

    let response = api.handle(for_app(
        "GET",
        "/api/v1/storage/holiday/beach.jpg",
        &app,
        &token,
    ));
    assert_eq!(response.status, 200);

    let body = body_of(&response);
    assert_eq!(
        body.get("key").and_then(|v| v.as_str()),
        Some("holiday/beach.jpg"),
        "the key is the rest of the path"
    );
    assert_eq!(body.get("size").and_then(|v| v.as_f64()), Some(1234.0));
    assert_eq!(body.get("etag").and_then(|v| v.as_str()), Some("\"abc\""));
}

#[test]
fn a_file_that_is_not_there_is_not_found() {
    let stub = Arc::new(Stub::new(vec![]));
    let (api, token, app) = platform(&stub);

    let response = api.handle(for_app("GET", "/api/v1/storage/missing.jpg", &app, &token));
    assert_eq!(response.status, 404);
}

#[test]
fn the_bytes_are_fetched_with_a_grant() {
    let stub = Arc::new(Stub::new(vec![info("holiday/beach.jpg", 1234)]));
    let (api, token, app) = platform(&stub);

    let response = api.handle(for_app(
        "GET",
        "/api/v1/storage/holiday/beach.jpg?download=1",
        &app,
        &token,
    ));
    assert_eq!(response.status, 200);

    let body = body_of(&response);
    assert_eq!(body.get("method").and_then(|v| v.as_str()), Some("GET"));
    assert_eq!(
        body.get("url").and_then(|v| v.as_str()),
        Some("https://s3.example.com/photos/holiday/beach.jpg?X-Amz-Signature=abc")
    );
    assert_eq!(body.get("expiresIn").and_then(|v| v.as_f64()), Some(900.0));
}

#[test]
fn a_file_is_uploaded() {
    let stub = Arc::new(Stub::new(vec![]));
    let (api, token, app) = platform(&stub);

    let mut request = for_app(
        "POST",
        "/api/v1/storage?key=holiday%2Fbeach.jpg&contentType=image%2Fjpeg",
        &app,
        &token,
    );
    request.body = b"the bytes".to_vec();
    let response = api.handle(request);
    assert_eq!(response.status, 201);

    let body = body_of(&response);
    assert_eq!(
        body.get("key").and_then(|v| v.as_str()),
        Some("holiday/beach.jpg")
    );
    assert_eq!(body.get("method").and_then(|v| v.as_str()), Some("PUT"));
    assert_eq!(
        body.get("contentType").and_then(|v| v.as_str()),
        Some("image/jpeg")
    );
    assert_eq!(
        stub.asked().as_deref(),
        Some("holiday/beach.jpg"),
        "the key is what was asked for"
    );
    assert_eq!(
        stub.uploaded(),
        vec![b"the bytes".to_vec()],
        "the bytes reached the storage service"
    );
}

#[test]
fn a_file_without_a_key_is_refused() {
    let stub = Arc::new(Stub::new(vec![]));
    let (api, token, app) = platform(&stub);

    let response = api.handle(for_app("POST", "/api/v1/storage", &app, &token));
    assert_eq!(response.status, 400);
    let body = body_of(&response);
    assert!(
        body.get("message")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .contains("key is required"),
        "{body:?}"
    );
}

#[test]
fn the_bytes_of_a_file_are_served() {
    let stub = Arc::new(Stub::new(vec![info("holiday/beach.jpg", 9)]));
    let (api, token, app) = platform(&stub);

    let response = api.handle(for_app(
        "GET",
        "/api/v1/storage/holiday/beach.jpg?raw=1",
        &app,
        &token,
    ));
    assert_eq!(response.status, 200);
    assert_eq!(response.body, b"the bytes".to_vec());
    assert_eq!(
        response
            .headers
            .iter()
            .find(|(name, _)| name == "content-type")
            .map(|(_, value)| value.as_str()),
        Some("image/jpeg")
    );
}

#[test]
fn the_grant_says_where_the_bytes_are() {
    let stub = Arc::new(Stub::new(vec![info("holiday/beach.jpg", 9)]));
    let (api, token, app) = platform(&stub);

    let response = api.handle(for_app(
        "GET",
        "/api/v1/storage/holiday/beach.jpg?download=1",
        &app,
        &token,
    ));
    assert_eq!(response.status, 200);
    let body = body_of(&response);
    assert_eq!(body.get("method").and_then(|v| v.as_str()), Some("GET"));
    assert_eq!(
        body.get("url").and_then(|v| v.as_str()),
        Some("https://s3.example.com/photos/holiday/beach.jpg?X-Amz-Signature=abc")
    );
}

#[test]
fn a_file_is_removed() {
    let stub = Arc::new(Stub::new(vec![]));
    let (api, token, app) = platform(&stub);

    let response = api.handle(for_app(
        "DELETE",
        "/api/v1/storage/holiday/beach.jpg",
        &app,
        &token,
    ));
    assert_eq!(response.status, 200);

    let body = body_of(&response);
    assert_eq!(
        body.get("key").and_then(|v| v.as_str()),
        Some("holiday/beach.jpg")
    );
    assert_eq!(body.get("deleted").and_then(|v| v.as_bool()), Some(true));
    assert_eq!(stub.removed(), vec!["holiday/beach.jpg".to_string()]);
}

#[test]
fn the_app_must_be_named() {
    let stub = Arc::new(Stub::new(vec![]));
    let (api, token, _app) = platform(&stub);

    let response = api.handle(authed("GET", "/api/v1/storage", &token));
    assert_eq!(response.status, 400);
}

#[test]
fn a_key_that_may_not_read_the_files_is_refused() {
    let stub = Arc::new(Stub::new(vec![]));
    let (api, token, app) = platform(&stub);
    let secret = make_key(&api, &token, "rows", &["rows:read"], &app);

    let response = api.handle(with_key("GET", "/api/v1/storage", &app, &secret));
    assert_eq!(response.status, 403, "the rows are not the files");
}

#[test]
fn a_key_that_may_not_write_the_files_is_refused() {
    let stub = Arc::new(Stub::new(vec![]));
    let (api, token, app) = platform(&stub);
    let secret = make_key(&api, &token, "readers", &["files:read"], &app);

    let response = api.handle(with_key("POST", "/api/v1/storage?key=a.txt", &app, &secret));
    assert_eq!(response.status, 403);
}

#[test]
fn a_key_that_may_read_the_files_may_read_them() {
    let stub = Arc::new(Stub::new(vec![info("a.jpg", 1)]));
    let (api, token, app) = platform(&stub);
    let secret = make_key(&api, &token, "readers", &["files:read"], &app);

    let response = api.handle(with_key("GET", "/api/v1/storage", &app, &secret));
    assert_eq!(response.status, 200);
}

#[test]
fn the_files_of_another_app_are_not_there() {
    let stub = Arc::new(Stub::new(vec![]));
    let (api, token, app) = platform(&stub);
    let other = make_app(&api, &token, "other");
    let secret = make_key(&api, &token, "mine", &["files:read"], &app);

    let response = api.handle(with_key("GET", "/api/v1/storage", &other, &secret));
    assert_eq!(response.status, 403, "the key is for another app");
}

#[test]
fn the_method_must_be_one_the_route_has() {
    let stub = Arc::new(Stub::new(vec![]));
    let (api, token, app) = platform(&stub);

    let response = api.handle(for_app("PUT", "/api/v1/storage", &app, &token));
    assert_eq!(response.status, 405);
}

/// The name of the files route is the platform's, and a collection may
/// not take it.
///
/// The route is the app's files and not a collection, so the name is
/// spent — and a document that asks for a collection called `storage`
/// asks for a route the app cannot answer on. The document says no.
#[test]
fn a_collection_may_not_be_called_storage() {
    let stub = Arc::new(Stub::new(vec![]));
    let (api, token, app) = platform(&stub);

    // The route is the platform's: it answers with the files.
    let response = api.handle(for_app("GET", "/api/v1/storage", &app, &token));
    assert_eq!(response.status, 200, "the files, and not a collection");

    // And a collection may not take the name.
    let body = mosql::parse_json(
        r#"{"app":{"name":"reserved"},"schema":{"storage":{"columns":{"title":{"type":"text"}}}}}"#,
    )
    .expect("the document is json");
    let response = api.handle(authed("POST", "/api/apps", &token).with_json(body));
    assert_eq!(response.status, 422, "the name is refused");
    let text = String::from_utf8(response.body.clone()).unwrap();
    assert!(text.contains("storage"), "{text}");
}

// ---------------------------------------------------------------------------
// The real services
// ---------------------------------------------------------------------------

/// The disk an app's files live in.
fn disk(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("nanobase-files-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// A transport that answers with the replies it was given.
struct Transport {
    replies: Mutex<Vec<nanobase::httpclient::HttpResponse>>,
    seen: Mutex<Vec<nanobase::httpclient::HttpRequest>>,
}

impl Transport {
    fn new(replies: Vec<nanobase::httpclient::HttpResponse>) -> Self {
        Transport {
            replies: Mutex::new(replies),
            seen: Mutex::new(Vec::new()),
        }
    }

    fn last(&self) -> nanobase::httpclient::HttpRequest {
        self.seen
            .lock()
            .expect("not poisoned")
            .last()
            .cloned()
            .expect("a request was made")
    }
}

impl nanobase::httpclient::HttpClient for Transport {
    fn request(
        &self,
        request: &nanobase::httpclient::HttpRequest,
    ) -> nanobase::httpclient::ApiResult<nanobase::httpclient::HttpResponse> {
        self.seen
            .lock()
            .expect("not poisoned")
            .push(request.clone());
        let mut replies = self.replies.lock().expect("not poisoned");
        if replies.is_empty() {
            return Err(nanobase::ApiError::internal(
                "the transport has no reply left",
            ));
        }
        Ok(replies.remove(0))
    }
}

#[test]
fn the_disk_takes_the_bytes_and_gives_them_back() {
    let dir = disk("local");
    let config = nanobase::config::StorageConfig {
        kind: nanobase::config::StorageKind::Local,
        local: Some(nanobase::config::LocalStorage {
            base_path: dir.to_string_lossy().into_owned(),
            // No public URL is named, so the platform serves the files
            // itself.
            public_url: String::new(),
        }),
        ..Default::default()
    };
    let storage = nanobase::storage::storage_service(&config, nanobase::CurlHttpClient)
        .expect("the service is made");
    let (api, token, app) = platform_with(Arc::new(move |_record| Ok(storage.clone())));

    let mut request = for_app(
        "POST",
        "/api/v1/storage?key=holiday%2Fbeach.txt&contentType=text%2Fplain",
        &app,
        &token,
    );
    request.body = b"the bytes".to_vec();
    let response = api.handle(request);
    assert_eq!(response.status, 201);

    let body = body_of(&response);
    assert_eq!(body.get("type").and_then(|v| v.as_str()), Some("local"));
    assert_eq!(body.get("size").and_then(|v| v.as_f64()), Some(9.0));
    assert_eq!(
        body.get("contentType").and_then(|v| v.as_str()),
        Some("text/plain")
    );
    assert_eq!(
        std::fs::read(dir.join("holiday/beach.txt")).unwrap(),
        b"the bytes".to_vec(),
        "the file is on the disk"
    );

    // And the bytes come back.
    let response = api.handle(for_app(
        "GET",
        "/api/v1/storage/holiday/beach.txt?raw=1",
        &app,
        &token,
    ));
    assert_eq!(response.status, 200);
    assert_eq!(response.body, b"the bytes".to_vec());

    // And the grant says where they are: the platform's own route,
    // because no public URL was named.
    let response = api.handle(for_app(
        "GET",
        "/api/v1/storage/holiday/beach.txt?download=1",
        &app,
        &token,
    ));
    assert_eq!(response.status, 200);
    let body = body_of(&response);
    assert_eq!(
        body.get("url").and_then(|v| v.as_str()),
        Some("http://localhost/api/v1/storage/holiday/beach.txt?raw=1")
    );

    // And the listing says it is there.
    let response = api.handle(for_app("GET", "/api/v1/storage", &app, &token));
    assert_eq!(response.status, 200);
    let body = body_of(&response);
    let data = body
        .get("data")
        .and_then(|v| v.as_array())
        .expect("the files");
    assert_eq!(data.len(), 1);
    assert_eq!(
        data[0].get("key").and_then(|v| v.as_str()),
        Some("holiday/beach.txt")
    );

    // And it is removed.
    let response = api.handle(for_app(
        "DELETE",
        "/api/v1/storage/holiday/beach.txt",
        &app,
        &token,
    ));
    assert_eq!(response.status, 200);
    assert!(!dir.join("holiday/beach.txt").exists());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_bucket_is_uploaded_to_by_the_client() {
    let config = nanobase::config::StorageConfig {
        kind: nanobase::config::StorageKind::S3,
        s3: Some(nanobase::config::S3Storage {
            endpoint: Some("https://s3.example.com".to_string()),
            bucket: Some("photos".to_string()),
            region: Some("us-east-1".to_string()),
            access_key: Some("AKIDEXAMPLE".to_string()),
            secret_key: Some("secret".to_string()),
            force_path_style: true,
        }),
        ..Default::default()
    };
    let transport = Arc::new(Transport::new(vec![]));
    let storage = nanobase::storage::storage_service(&config, transport.clone())
        .expect("the service is made");
    let (api, token, app) = platform_with(Arc::new(move |_record| Ok(storage.clone())));

    let mut request = for_app(
        "POST",
        "/api/v1/storage?key=holiday%2Fbeach.jpg&contentType=image%2Fjpeg",
        &app,
        &token,
    );
    request.body = b"the bytes".to_vec();
    let response = api.handle(request);
    assert_eq!(response.status, 201);

    let body = body_of(&response);
    assert_eq!(body.get("type").and_then(|v| v.as_str()), Some("s3"));
    assert_eq!(body.get("method").and_then(|v| v.as_str()), Some("PUT"));
    let url = body
        .get("url")
        .and_then(|v| v.as_str())
        .expect("a signed URL");
    assert!(
        url.starts_with("https://s3.example.com/photos/holiday/beach.jpg?"),
        "{url}"
    );
    assert!(url.contains("X-Amz-Algorithm=AWS4-HMAC-SHA256"), "{url}");
    assert!(url.contains("X-Amz-Signature="), "{url}");
    assert_eq!(body.get("size").and_then(|v| v.as_f64()), None);
}

#[test]
fn a_named_public_url_is_where_the_files_are() {
    let dir = disk("public");
    let config = nanobase::config::StorageConfig {
        kind: nanobase::config::StorageKind::Local,
        local: Some(nanobase::config::LocalStorage {
            base_path: dir.to_string_lossy().into_owned(),
            // The operator has them served from somewhere else.
            public_url: "https://cdn.example.com/files".to_string(),
        }),
        ..Default::default()
    };
    let storage = nanobase::storage::storage_service(&config, nanobase::CurlHttpClient)
        .expect("the service is made");
    let (api, token, app) = platform_with(Arc::new(move |_record| Ok(storage.clone())));

    let response = api.handle(for_app(
        "GET",
        "/api/v1/storage/holiday/beach.txt?download=1",
        &app,
        &token,
    ));
    assert_eq!(response.status, 200);
    let body = body_of(&response);
    assert_eq!(
        body.get("url").and_then(|v| v.as_str()),
        Some("https://cdn.example.com/files/holiday/beach.txt")
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_bucket_sends_the_client_to_the_bucket() {
    let config = nanobase::config::StorageConfig {
        kind: nanobase::config::StorageKind::S3,
        s3: Some(nanobase::config::S3Storage {
            endpoint: Some("https://s3.example.com".to_string()),
            bucket: Some("photos".to_string()),
            region: Some("us-east-1".to_string()),
            access_key: Some("AKIDEXAMPLE".to_string()),
            secret_key: Some("secret".to_string()),
            force_path_style: true,
        }),
        ..Default::default()
    };
    let transport = Arc::new(Transport::new(vec![]));
    let storage = nanobase::storage::storage_service(&config, transport.clone())
        .expect("the service is made");
    let (api, token, app) = platform_with(Arc::new(move |_record| Ok(storage.clone())));

    let response = api.handle(for_app(
        "GET",
        "/api/v1/storage/holiday/beach.jpg?raw=1",
        &app,
        &token,
    ));
    assert_eq!(response.status, 302, "the client is sent to the bucket");
    let location = response
        .headers
        .iter()
        .find(|(name, _)| name == "location")
        .map(|(_, value)| value.as_str())
        .expect("a location");
    assert!(
        location.starts_with("https://s3.example.com/photos/holiday/beach.jpg?"),
        "{location}"
    );
    assert!(location.contains("X-Amz-Signature="), "{location}");
}

#[test]
fn a_bucket_is_asked_for_its_objects_signed() {
    let config = nanobase::config::StorageConfig {
        kind: nanobase::config::StorageKind::S3,
        s3: Some(nanobase::config::S3Storage {
            endpoint: Some("https://s3.example.com".to_string()),
            bucket: Some("photos".to_string()),
            region: Some("eu-west-1".to_string()),
            access_key: Some("AKIDEXAMPLE".to_string()),
            secret_key: Some("secret".to_string()),
            force_path_style: true,
        }),
        ..Default::default()
    };
    let transport = Arc::new(Transport::new(vec![
        nanobase::httpclient::HttpResponse {
            status: 200,
            body: b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<ListBucketResult>\n  <Name>photos</Name>\n  <KeyCount>1</KeyCount>\n  <IsTruncated>false</IsTruncated>\n  <Contents>\n    <Key>holiday/beach.jpg</Key>\n    <Size>1234</Size>\n  </Contents>\n</ListBucketResult>"
                .to_vec(),
            headers: Vec::new(),
        },
    ]));
    let storage = nanobase::storage::storage_service(&config, transport.clone())
        .expect("the service is made");
    let (api, token, app) = platform_with(Arc::new(move |_record| Ok(storage.clone())));

    let response = api.handle(for_app("GET", "/api/v1/storage", &app, &token));
    assert_eq!(response.status, 200);

    let body = body_of(&response);
    let data = body
        .get("data")
        .and_then(|v| v.as_array())
        .expect("the files");
    assert_eq!(data.len(), 1);
    assert_eq!(
        data[0].get("key").and_then(|v| v.as_str()),
        Some("holiday/beach.jpg")
    );
    assert_eq!(data[0].get("size").and_then(|v| v.as_f64()), Some(1234.0));

    let request = transport.last();
    assert_eq!(request.method, "GET");
    let authorization = request
        .headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("authorization"))
        .map(|(_, value)| value.as_str())
        .expect("the request is signed");
    assert!(
        authorization.contains("Credential=AKIDEXAMPLE/"),
        "{authorization}"
    );
    assert!(
        authorization.contains("/eu-west-1/s3/aws4_request"),
        "{authorization}"
    );
}
