//! The platform's storage: an app's files, wherever they live.
//!
//! An app's document says where its files are — a directory on this
//! machine, or a bucket on an S3-compatible service — and `config.rs`
//! checks that the configuration is usable. A checked configuration is
//! not yet a service: something has to answer the calls. This is that
//! something.
//!
//! The storage service itself lives in `uflite`, which carries both
//! backends and the rules they share: the key checks, the page limit, the
//! expiry bounds, the shape of each result. What this module adds is the
//! part the platform owns:
//!
//! * a **trait**, so the service can hold a storage service without
//!   knowing which one it is — the same seam the database goes through;
//! * the **factory**, which turns an app's configuration into a live
//!   service — the disk for a local configuration, the bucket for an S3
//!   one, with every request to it signed;
//! * the **shapes**, which are the same whichever backend is behind
//!   them, so a client does not have to know which one it is talking to.
//!
//! The requests go out over the platform's own HTTP seam, so there is no
//! SDK and no TLS stack: the client is `curl` on a server, and whatever
//! the host offers in a Worker.

use std::sync::Arc;

use mosql::{Object, Value};
use uflite::error::Result;
use uflite::storage::{FileBody, ObjectInfo, S3Client, Storage, StoragePage, StorageQuery};
use uflite::Params;

use crate::config::StorageConfig;
use crate::httpclient::HttpClient;
use crate::platform::AppRecord;

/// The storage surface the platform uses, as a trait object.
///
/// The service holds one of these, so an app's storage is reached the
/// same way whatever it is: the disk and the bucket answer the same
/// calls, and the platform does not branch on which one it has.
pub trait AppStorage: Send + Sync {
    /// `local` or `s3` — which backend is behind this.
    fn kind(&self) -> &'static str;

    /// The objects, and the cursor for the page after this one.
    fn find(&self, query: &StorageQuery) -> Result<StoragePage>;

    /// One object's metadata: its size, its type, when it changed.
    fn head(&self, key: &str) -> Result<ObjectInfo>;

    /// A grant to put the bytes of an object.
    ///
    /// For a bucket this is a signed URL the client uploads to; for the
    /// disk it is the URL the plain PUT route answers.
    fn presign_upload(
        &self,
        key: &str,
        content_type: Option<&str>,
        params: &Params,
    ) -> Result<Presigned>;

    /// The bytes of an object.
    ///
    /// `None` when the backend does not hand the bytes over: a bucket
    /// is fetched from its signed URL, by the client.
    fn read(&self, key: &str) -> Result<Option<FileBody>>;

    /// A grant to fetch the bytes of an object.
    ///
    /// For a bucket this is the signed URL of the bucket. For the disk
    /// it is the platform's own route — unless the operator named a
    /// place for the files, and something else serves them there.
    fn download_grant(&self, key: &str, params: &Params) -> Result<Presigned>;

    /// A grant to fetch the bytes of an object.
    fn presign_download(&self, key: &str, params: &Params) -> Result<Presigned>;

    /// The bytes, written — or a grant to write them.
    ///
    /// The disk takes the bytes now and says what it wrote. A bucket
    /// does not: the client uploads to it directly, with a signature
    /// the platform made. The answer says which of the two happened, so
    /// a client knows whether to send the bytes or to fetch a URL.
    fn create(
        &self,
        key: &str,
        bytes: &[u8],
        content_type: Option<&str>,
        params: &Params,
    ) -> Result<Created>;

    /// The object, removed.
    fn remove(&self, key: &str) -> Result<()>;
}

/// Where the platform serves an app's files.
///
/// The grant the platform hands out for a file on the disk points here,
/// so the URL a client is given is one the platform answers.
pub const FILES_PATH: &str = "/api/v1/storage";

/// A key, as it goes in a path.
///
/// Every segment is percent-encoded, so a key may hold a space, a `%`
/// or anything else the path would not otherwise carry. The slashes
/// between the segments are left alone: they are the key's own.
fn encode_key(key: &str) -> String {
    key.split('/')
        .map(crate::http::percent_encode)
        .collect::<Vec<String>>()
        .join("/")
}

/// How an app's files are reached.
///
/// The platform hands the service one of these, the way it hands it the
/// database resolver: the service does not know where an app's files
/// live, and the host does.
pub type StorageResolver = Arc<dyn Fn(&AppRecord) -> Result<Arc<dyn AppStorage>> + Send + Sync>;

/// What an upload did, or what it wants the client to do.
#[derive(Debug, Clone, PartialEq)]
pub struct Created {
    /// Which backend is behind it: `local` or `s3`.
    pub kind: &'static str,
    pub key: String,
    /// The type of the object; `None` when the client did not say.
    pub content_type: Option<String>,
    /// Where the bytes go, or come from.
    pub url: Option<String>,
    /// What the client is to do with that URL: `PUT` the bytes there,
    /// for a bucket, or `GET` it, for the disk, which has already
    /// taken them.
    pub method: &'static str,
    /// The headers the client must send with it.
    pub headers: Value,
    /// How many seconds the grant is good for; `None` for the disk,
    /// where the URL does not expire.
    pub expires_in: Option<i64>,
    /// How many bytes were written; `None` for a bucket, where they
    /// have not been sent yet.
    pub size: Option<u64>,
}

impl Created {
    /// The answer, as the API sends it.
    ///
    /// One shape for the two backends: `method` says what the client is
    /// to do with `url`, and `size` is `null` for a bucket, because the
    /// bytes have not been sent yet.
    pub fn to_value(&self) -> Value {
        let mut o = Object::new();
        o.set("key", Value::str(&self.key));
        o.set("type", Value::str(self.kind));
        o.set(
            "size",
            self.size
                .map(|size| Value::Int(size as i64))
                .unwrap_or(Value::Null),
        );
        o.set(
            "contentType",
            self.content_type
                .clone()
                .map(Value::Str)
                .unwrap_or(Value::Null),
        );
        o.set("method", Value::str(self.method));
        o.set(
            "url",
            self.url.clone().map(Value::Str).unwrap_or(Value::Null),
        );
        o.set("headers", self.headers.clone());
        o.set(
            "expiresIn",
            self.expires_in.map(Value::Int).unwrap_or(Value::Null),
        );
        Value::Object(o)
    }
}

/// A grant to upload or download an object's bytes.
#[derive(Debug, Clone, PartialEq)]
pub struct Presigned {
    pub key: String,
    /// Where the bytes go, or come from.
    pub url: Option<String>,
    /// The method the client uses with that URL.
    pub method: &'static str,
    /// The headers the client must send with it.
    pub headers: Value,
    /// How many seconds the grant is good for; `None` for the disk,
    /// where the URL does not expire.
    pub expires_in: Option<i64>,
}

// ---------------------------------------------------------------------------
// The bridge to `uflite`
// ---------------------------------------------------------------------------

impl<C: S3Client> AppStorage for Storage<C> {
    fn kind(&self) -> &'static str {
        self.type_name()
    }

    fn find(&self, query: &StorageQuery) -> Result<StoragePage> {
        block_on(Storage::find(self, query))
    }

    fn head(&self, key: &str) -> Result<ObjectInfo> {
        let value = block_on(Storage::get(self, &Value::str(key)))?;
        // The service answers with the object as a document; the
        // platform wants the object itself, so it is read back out. A
        // field the backend does not have is `null`, and stays `None`.
        Ok(ObjectInfo {
            key: key.to_string(),
            size: value.get("size").and_then(|v| v.as_f64()).map(|n| n as i64),
            content_type: value
                .get("contentType")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            etag: value
                .get("etag")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            last_modified: value
                .get("lastModified")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            metadata: value.get("metadata").cloned(),
        })
    }

    fn presign_upload(
        &self,
        key: &str,
        content_type: Option<&str>,
        params: &Params,
    ) -> Result<Presigned> {
        let mut input = Object::new();
        input.set("key", Value::str(key));
        if let Some(content_type) = content_type {
            input.set("contentType", Value::str(content_type));
        }
        let grant = block_on(Storage::presign_upload(self, &Value::Object(input), params))?;
        Ok(Presigned {
            key: grant.key,
            url: grant.url,
            method: grant.method,
            headers: grant.headers,
            expires_in: grant.expires_in,
        })
    }

    fn read(&self, key: &str) -> Result<Option<FileBody>> {
        match self {
            // The disk has the bytes; a bucket does not — the client
            // fetches those from the signed URL itself.
            Storage::Local(s) => Ok(Some(block_on(s.download(key))?)),
            Storage::S3(_) => Ok(None),
        }
    }

    fn download_grant(&self, key: &str, params: &Params) -> Result<Presigned> {
        match self {
            Storage::Local(s) => {
                // The operator may have named a place for the files — a
                // CDN, a static server — and something else serves them
                // there. With no such place, the platform serves them
                // itself, and the grant says where.
                let url = match s.public_url() {
                    Some(base) => format!("{base}/{}", encode_key(key)),
                    None => match &params.base_url {
                        Some(base) => format!(
                            "{base}{FILES_PATH}/{}?raw=1",
                            encode_key(key)
                        ),
                        None => None,
                    },
                };
                Ok(Presigned {
                    key: key.to_string(),
                    url,
                    method: "GET",
                    headers: Value::object(),
                    expires_in: None,
                })
            }
            Storage::S3(_) => {
                let mut input = Object::new();
                input.set("key", Value::str(key));
                let grant = block_on(Storage::presign_download(
                    self,
                    &Value::Object(input),
                    params,
                ))?;
                Ok(Presigned {
                    key: grant.key,
                    url: grant.url,
                    method: grant.method,
                    headers: grant.headers,
                    expires_in: grant.expires_in,
                })
            }
        }
    }

    fn presign_download(&self, key: &str, params: &Params) -> Result<Presigned> {
        let mut input = Object::new();
        input.set("key", Value::str(key));
        let grant = block_on(Storage::presign_download(
            self,
            &Value::Object(input),
            params,
        ))?;
        Ok(Presigned {
            key: grant.key,
            url: grant.url,
            method: grant.method,
            headers: grant.headers,
            expires_in: grant.expires_in,
        })
    }

    fn create(
        &self,
        key: &str,
        bytes: &[u8],
        content_type: Option<&str>,
        params: &Params,
    ) -> Result<Created> {
        if self.type_name() != "local" {
            // A bucket is written to by the client, with a signature the
            // platform made: the bytes never pass through here.
            let grant = AppStorage::presign_upload(self, key, content_type, params)?;
            return Ok(Created {
                kind: self.type_name(),
                key: grant.key,
                content_type: content_type.map(str::to_string),
                url: grant.url,
                method: "PUT",
                headers: grant.headers,
                expires_in: grant.expires_in,
                size: None,
            });
        }
        let mut input = Object::new();
        input.set("key", Value::str(key));
        // The bytes go in as a byte array, so a file that is not text
        // survives the trip.
        input.set(
            "body",
            Value::Array(bytes.iter().map(|b| Value::Int(*b as i64)).collect()),
        );
        if let Some(content_type) = content_type {
            input.set("contentType", Value::str(content_type));
        }
        let uploaded = block_on(Storage::create(self, &Value::Object(input), params))?;
        let size = uploaded.get("size").and_then(|v| v.as_f64()).unwrap_or(0.0) as u64;
        let written_type = uploaded
            .get("contentType")
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .or_else(|| content_type.map(str::to_string))
            .unwrap_or_else(|| "application/octet-stream".to_string());
        Ok(Created {
            kind: self.type_name(),
            key: uploaded
                .get("key")
                .and_then(|v| v.as_str())
                .unwrap_or(key)
                .to_string(),
            content_type: Some(written_type),
            url: uploaded
                .get("url")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            method: "GET",
            headers: Value::object(),
            expires_in: None,
            size: Some(size),
        })
    }

    fn remove(&self, key: &str) -> Result<()> {
        block_on(Storage::remove(self, &Value::str(key)))?;
        Ok(())
    }
}

/// Runs a future to completion on this thread.
///
/// The storage service is asynchronous, and this platform has no runtime:
/// a request is answered on the thread that took it, and the storage
/// client's work is done in one poll.
fn block_on<F: std::future::Future>(future: F) -> F::Output {
    uflite::db::block_on(future)
}

// ---------------------------------------------------------------------------
// The factory
// ---------------------------------------------------------------------------

/// The storage service an app's configuration asks for.
///
/// A local configuration gets the disk behind it; an S3 configuration
/// gets the bucket, and every request to it carries a SigV4 signature.
///
/// The keys are usually not in the document: they come from the
/// environment (`SECRET_S3_ACCESS_KEY`, `SECRET_S3_SECRET_KEY`), which
/// the document's overlay has already put in place by the time this is
/// called.
pub fn storage_service<C: HttpClient + 'static>(
    config: &StorageConfig,
    http: C,
) -> Result<Arc<dyn AppStorage>> {
    Ok(Arc::new(crate::s3::storage_service(config, http)?))
}

/// The same service, with a clock of the caller's choosing.
///
/// The signature carries the instant it was made, so a test that wants a
/// known signature needs a known time.
pub fn storage_service_with_clock<C: HttpClient + 'static, K: crate::s3::Clock + 'static>(
    config: &StorageConfig,
    http: C,
    clock: K,
) -> Result<Arc<dyn AppStorage>> {
    Ok(Arc::new(crate::s3::storage_service_with_clock(
        config, http, clock,
    )?))
}

// ---------------------------------------------------------------------------
// The shapes
// ---------------------------------------------------------------------------

/// One object, as the platform's API answers it.
///
/// The same whatever is behind it: the disk and the bucket both say
/// `{ key, size, contentType, etag, lastModified }`, and a field that
/// does not apply is `null` rather than missing. A client that reads
/// the keys does not have to know which backend it is talking to.
pub fn object_value(info: &ObjectInfo) -> Value {
    let mut o = Object::new();
    o.set("key", Value::str(&info.key));
    o.set("size", info.size.map(Value::Int).unwrap_or(Value::Null));
    o.set(
        "contentType",
        info.content_type
            .clone()
            .map(Value::Str)
            .unwrap_or(Value::Null),
    );
    o.set(
        "etag",
        info.etag.clone().map(Value::Str).unwrap_or(Value::Null),
    );
    o.set(
        "lastModified",
        info.last_modified
            .clone()
            .map(Value::Str)
            .unwrap_or(Value::Null),
    );
    Value::Object(o)
}

/// A page of objects, as the platform's API answers it.
///
/// The page is a cursor, not an offset: S3 hands out a continuation
/// token and not a count, so the answer says what the next page's
/// cursor is and not how many objects there are in all.
pub fn page_value(page: &StoragePage) -> Value {
    let mut o = Object::new();
    o.set(
        "data",
        Value::Array(page.data.iter().map(object_value).collect()),
    );
    o.set(
        "nextCursor",
        page.next_cursor
            .clone()
            .map(Value::Str)
            .unwrap_or(Value::Null),
    );
    Value::Object(o)
}

/// A grant, as the platform's API answers it.
pub fn presigned_value(grant: &Presigned) -> Value {
    let mut o = Object::new();
    o.set("key", Value::str(&grant.key));
    o.set(
        "url",
        grant.url.clone().map(Value::Str).unwrap_or(Value::Null),
    );
    o.set("method", Value::str(grant.method));
    o.set("headers", grant.headers.clone());
    o.set(
        "expiresIn",
        grant.expires_in.map(Value::Int).unwrap_or(Value::Null),
    );
    Value::Object(o)
}
