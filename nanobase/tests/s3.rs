//! The S3 client: what it asks the service for, and what it reads back.
//!
//! The transport is a stub that answers with the replies the test wrote
//! down and remembers what it was asked, so the tests are about the
//! client's own decisions — the URL, the method, the headers, the XML it
//! reads — and not about a bucket.
//!
//! The client is asynchronous, and there is no runtime in this crate, so
//! the futures are driven by `uflite`'s own `block_on`: the S3 client does
//! its work in one poll, and a thread that parks until it is woken is
//! enough to wait for it.

// The S3 client is the one that needs the outbound transport.
#![cfg(feature = "curl")]

use std::sync::{Arc, Mutex};

use mosql::Value;
use nanobase::config::{LocalStorage, S3Storage, StorageConfig, StorageKind};
use nanobase::http::ApiError;
use nanobase::httpclient::{host_authority, ApiResult, HttpClient, HttpRequest, HttpResponse};
use nanobase::s3::{
    storage_service, storage_service_with_clock, Clock, S3Client as NativeS3Client,
};
use uflite::db::block_on;
use uflite::storage::{PresignCommand, S3Client, S3Options};

/// A transport that answers with the replies it was given.
struct Stub {
    replies: Mutex<Vec<HttpResponse>>,
    seen: Mutex<Vec<HttpRequest>>,
}

impl Stub {
    fn new(replies: Vec<HttpResponse>) -> Self {
        Stub {
            replies: Mutex::new(replies),
            seen: Mutex::new(Vec::new()),
        }
    }

    /// The last request the client made.
    fn last(&self) -> HttpRequest {
        self.seen
            .lock()
            .expect("the lock is not held")
            .last()
            .cloned()
            .expect("the client made a request")
    }

    /// How many requests the client made.
    fn count(&self) -> usize {
        self.seen.lock().expect("the lock is not held").len()
    }
}

impl HttpClient for Stub {
    fn request(&self, request: &HttpRequest) -> ApiResult<HttpResponse> {
        self.seen
            .lock()
            .expect("the lock is not held")
            .push(request.clone());
        let mut replies = self.replies.lock().expect("the lock is not held");
        if replies.is_empty() {
            return Err(ApiError::internal("the stub has no reply left"));
        }
        Ok(replies.remove(0))
    }
}

/// A clock that does not move.
struct Fixed(i64);

impl Clock for Fixed {
    fn now(&self) -> i64 {
        self.0
    }
}

/// The options of a bucket on a service that is not AWS.
fn options() -> S3Options {
    let mut options = S3Options::new("photos", "us-east-1", "AKIDEXAMPLE", "secret");
    options.endpoint = Some("https://s3.example.com".to_string());
    options.force_path_style = true;
    options
}

/// The header of a request, by name.
fn header<'a>(request: &'a HttpRequest, name: &str) -> Option<&'a str> {
    request
        .headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

#[test]
fn an_object_is_asked_for_by_its_head() {
    let stub = Arc::new(Stub::new(vec![HttpResponse {
        status: 200,
        body: Vec::new(),
        headers: vec![
            ("content-length".to_string(), "1234".to_string()),
            ("content-type".to_string(), "image/jpeg".to_string()),
            ("etag".to_string(), "\"abc123\"".to_string()),
            (
                "last-modified".to_string(),
                "Wed, 21 Oct 2015 07:28:00 GMT".to_string(),
            ),
            ("x-amz-meta-colour".to_string(), "blue".to_string()),
        ],
    }]));
    let client = NativeS3Client::with_clock(options(), stub.clone(), Fixed(1_440_938_160));

    let head =
        block_on(client.head_object("photos", "holiday/beach.jpg")).expect("the object is there");

    assert_eq!(head.size, Some(1234));
    assert_eq!(head.content_type.as_deref(), Some("image/jpeg"));
    assert_eq!(head.etag.as_deref(), Some("\"abc123\""));
    assert_eq!(
        head.last_modified.as_deref(),
        Some("2015-10-21T07:28:00.000Z")
    );
    let metadata = head.metadata.expect("the metadata is there");
    assert_eq!(
        metadata.get("colour").map(|v| v.to_js_string()).as_deref(),
        Some("blue")
    );
}

#[test]
fn the_request_carries_the_signature_and_the_hash() {
    let stub = Arc::new(Stub::new(vec![HttpResponse {
        status: 200,
        body: Vec::new(),
        headers: vec![("content-length".to_string(), "0".to_string())],
    }]));
    let client = NativeS3Client::with_clock(options(), stub.clone(), Fixed(1_440_938_160));

    block_on(client.head_object("photos", "holiday/beach.jpg")).expect("the object is there");

    let request = stub.last();
    assert_eq!(request.method, "HEAD");
    assert_eq!(
        request.url,
        "https://s3.example.com/photos/holiday/beach.jpg"
    );
    assert_eq!(
        header(&request, "x-amz-date"),
        Some("20150830T123600Z"),
        "the date is signed"
    );
    assert_eq!(
        header(&request, "x-amz-content-sha256"),
        Some("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"),
        "the hash of an empty body"
    );
    let authorization = header(&request, "authorization").expect("the request is signed");
    assert!(authorization.starts_with("AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/"));
    assert!(authorization.contains("SignedHeaders=host;x-amz-content-sha256;x-amz-date"));
    assert!(authorization.contains("20150830/us-east-1/s3/aws4_request"));
}

#[test]
fn a_missing_object_is_not_there() {
    let stub = Arc::new(Stub::new(vec![HttpResponse {
        status: 404,
        body: b"<Error><Code>NoSuchKey</Code><Message>no such key</Message></Error>".to_vec(),
        headers: Vec::new(),
    }]));
    let client = NativeS3Client::with_clock(options(), stub.clone(), Fixed(1_440_938_160));

    let error =
        block_on(client.head_object("photos", "missing.jpg")).expect_err("the object is not there");
    assert_eq!(error.status(), 404);
}

#[test]
fn a_refusal_is_refused() {
    let stub = Arc::new(Stub::new(vec![HttpResponse {
        status: 403,
        body: b"<Error><Code>SignatureDoesNotMatch</Code></Error>".to_vec(),
        headers: Vec::new(),
    }]));
    let client = NativeS3Client::with_clock(options(), stub.clone(), Fixed(1_440_938_160));

    let error = block_on(client.head_object("photos", "holiday/beach.jpg"))
        .expect_err("the request is refused");
    assert_eq!(error.status(), 403);
    let message = error
        .to_wire()
        .get("message")
        .map(|value| value.to_js_string())
        .unwrap_or_default();
    assert!(message.contains("SignatureDoesNotMatch"), "{message}");
}

#[test]
fn a_listing_is_read_out_of_the_xml() {
    let body = br#"<?xml version="1.0" encoding="UTF-8"?>
<ListBucketResult>
  <Name>photos</Name>
  <KeyCount>2</KeyCount>
  <IsTruncated>true</IsTruncated>
  <NextContinuationToken>the-next-page</NextContinuationToken>
  <Contents>
    <Key>holiday/beach.jpg</Key>
    <LastModified>2024-01-02T03:04:05.000Z</LastModified>
    <ETag>&quot;abc&quot;</ETag>
    <Size>1234</Size>
  </Contents>
  <Contents>
    <Key>holiday/mountain.jpg</Key>
    <Size>99</Size>
  </Contents>
</ListBucketResult>"#;
    let stub = Arc::new(Stub::new(vec![HttpResponse {
        status: 200,
        body: body.to_vec(),
        headers: Vec::new(),
    }]));
    let client = NativeS3Client::with_clock(options(), stub.clone(), Fixed(1_440_938_160));

    let listing = block_on(client.list_objects("photos", Some("holiday/"), 10, None))
        .expect("the listing is there");

    assert_eq!(listing.contents.len(), 2);
    assert_eq!(listing.contents[0].key, "holiday/beach.jpg");
    assert_eq!(listing.contents[0].size, Some(1234));
    assert_eq!(listing.contents[0].etag.as_deref(), Some("\"abc\""));
    assert_eq!(
        listing.contents[0].last_modified.as_deref(),
        Some("2024-01-02T03:04:05.000Z")
    );
    assert_eq!(listing.contents[1].key, "holiday/mountain.jpg");
    assert_eq!(listing.contents[1].size, Some(99));
    assert!(listing.is_truncated);
    assert_eq!(listing.next_token.as_deref(), Some("the-next-page"));

    let request = stub.last();
    assert_eq!(request.method, "GET");
    assert!(request.url.contains("list-type=2"));
    assert!(request.url.contains("prefix=holiday%2F"));
    assert!(request.url.contains("max-keys=10"));
}

#[test]
fn a_key_is_deleted_by_its_own_url() {
    let stub = Arc::new(Stub::new(vec![HttpResponse {
        status: 204,
        body: Vec::new(),
        headers: Vec::new(),
    }]));
    let client = NativeS3Client::with_clock(options(), stub.clone(), Fixed(1_440_938_160));

    block_on(client.delete_object("photos", "holiday/beach.jpg")).expect("the key is gone");

    let request = stub.last();
    assert_eq!(request.method, "DELETE");
    assert_eq!(
        request.url,
        "https://s3.example.com/photos/holiday/beach.jpg"
    );
}

#[test]
fn deleting_a_key_that_is_not_there_is_not_a_failure() {
    // S3 deletes a key that is not there without complaining, so a 404 is
    // an answer, not a refusal.
    let stub = Arc::new(Stub::new(vec![HttpResponse {
        status: 404,
        body: b"<Error><Code>NoSuchKey</Code></Error>".to_vec(),
        headers: Vec::new(),
    }]));
    let client = NativeS3Client::with_clock(options(), stub.clone(), Fixed(1_440_938_160));

    block_on(client.delete_object("photos", "missing.jpg")).expect("the key is gone");
}

#[test]
fn a_presigned_upload_is_a_url_with_the_signature_in_it() {
    let stub = Arc::new(Stub::new(vec![]));
    let client = NativeS3Client::with_clock(options(), stub.clone(), Fixed(1_440_938_160));

    let url = block_on(client.presign(
        PresignCommand::Put {
            bucket: "photos",
            key: "holiday/beach.jpg",
            content_type: Some("image/jpeg"),
        },
        900,
    ))
    .expect("the url is signed");

    assert!(url.starts_with("https://s3.example.com/photos/holiday/beach.jpg?"));
    assert!(url.contains("X-Amz-Algorithm=AWS4-HMAC-SHA256"));
    assert!(url.contains("X-Amz-Expires=900"));
    assert!(url.contains("X-Amz-SignedHeaders=content-type%3Bhost"));
    assert!(url.contains("X-Amz-Signature="));
    // Nothing was sent: the signature is the whole of it.
    assert_eq!(stub.count(), 0);
}

#[test]
fn a_presigned_download_is_a_get() {
    let stub = Arc::new(Stub::new(vec![]));
    let client = NativeS3Client::with_clock(options(), stub.clone(), Fixed(1_440_938_160));

    let url = block_on(client.presign(
        PresignCommand::Get {
            bucket: "photos",
            key: "holiday/beach.jpg",
        },
        60,
    ))
    .expect("the url is signed");

    assert!(url.contains("X-Amz-SignedHeaders=host"));
    assert!(url.contains("X-Amz-Expires=60"));
    assert!(!url.contains("content-type"));
}

#[test]
fn without_an_endpoint_the_bucket_is_the_host() {
    let mut options = S3Options::new("photos", "eu-west-1", "AKIDEXAMPLE", "secret");
    options.endpoint = None;
    let stub = Arc::new(Stub::new(vec![HttpResponse {
        status: 200,
        body: Vec::new(),
        headers: vec![("content-length".to_string(), "0".to_string())],
    }]));
    let client = NativeS3Client::with_clock(options, stub.clone(), Fixed(1_440_938_160));

    block_on(client.head_object("photos", "holiday/beach.jpg")).expect("the object is there");

    assert_eq!(
        stub.last().url,
        "https://photos.s3.eu-west-1.amazonaws.com/holiday/beach.jpg"
    );
}

#[test]
fn an_endpoint_without_the_path_style_puts_the_bucket_in_the_host() {
    let mut options = S3Options::new("photos", "eu-west-1", "AKIDEXAMPLE", "secret");
    options.endpoint = Some("https://s3.example.com".to_string());
    options.force_path_style = false;
    let stub = Arc::new(Stub::new(vec![HttpResponse {
        status: 200,
        body: Vec::new(),
        headers: vec![("content-length".to_string(), "0".to_string())],
    }]));
    let client = NativeS3Client::with_clock(options, stub.clone(), Fixed(1_440_938_160));

    block_on(client.head_object("photos", "holiday/beach.jpg")).expect("the object is there");

    assert_eq!(
        stub.last().url,
        "https://photos.s3.example.com/holiday/beach.jpg"
    );
}

#[test]
fn a_key_is_escaped_on_the_way_out() {
    let stub = Arc::new(Stub::new(vec![HttpResponse {
        status: 200,
        body: Vec::new(),
        headers: vec![("content-length".to_string(), "0".to_string())],
    }]));
    let client = NativeS3Client::with_clock(options(), stub.clone(), Fixed(1_440_938_160));

    block_on(client.head_object("photos", "holiday/beach 1.jpg")).expect("the object is there");

    assert_eq!(
        stub.last().url,
        "https://s3.example.com/photos/holiday/beach%201.jpg"
    );
}

// ---------------------------------------------------------------------------
// The configuration
// ---------------------------------------------------------------------------

/// The configuration of an app whose files live in a bucket.
fn s3_config() -> StorageConfig {
    StorageConfig {
        kind: StorageKind::S3,
        s3: Some(S3Storage {
            endpoint: Some("https://s3.example.com".to_string()),
            bucket: Some("photos".to_string()),
            region: Some("us-east-1".to_string()),
            access_key: Some("AKIDEXAMPLE".to_string()),
            secret_key: Some("secret".to_string()),
            force_path_style: true,
        }),
        ..Default::default()
    }
}

#[test]
fn the_configuration_makes_a_service_that_signs_its_requests() {
    let stub = Arc::new(Stub::new(vec![HttpResponse {
        status: 200,
        body: Vec::new(),
        headers: vec![("content-length".to_string(), "12".to_string())],
    }]));
    let storage = storage_service_with_clock(&s3_config(), stub.clone(), Fixed(1_440_938_160))
        .expect("the service is made");
    assert_eq!(storage.type_name(), "s3");

    let head =
        block_on(storage.get(&Value::str("holiday/beach.jpg"))).expect("the object is there");
    assert_eq!(
        head.get("key").map(|v| v.to_js_string()).as_deref(),
        Some("holiday/beach.jpg")
    );

    let request = stub.last();
    assert_eq!(request.method, "HEAD");
    assert_eq!(
        request.url,
        "https://s3.example.com/photos/holiday/beach.jpg"
    );
    let authorization = header(&request, "authorization").expect("the request is signed");
    assert!(
        authorization.contains("Credential=AKIDEXAMPLE/20150830/us-east-1/s3/aws4_request"),
        "{authorization}"
    );
    assert!(authorization.contains("SignedHeaders=host;x-amz-content-sha256;x-amz-date"));
}

#[test]
fn a_local_configuration_makes_the_same_service_over_the_disk() {
    let dir = std::env::temp_dir().join(format!("nanobase-storage-{}", std::process::id()));
    let config = StorageConfig {
        local: Some(LocalStorage {
            base_path: dir.to_string_lossy().into_owned(),
            public_url: "http://localhost:3000/files".to_string(),
        }),
        ..Default::default()
    };
    let storage =
        storage_service(&config, Arc::new(Stub::new(vec![]))).expect("the service is made");
    assert_eq!(storage.type_name(), "local");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_region_defaults_when_the_configuration_does_not_name_one() {
    let mut config = s3_config();
    config.s3.as_mut().expect("the bucket is there").region = None;

    // The service is made, and the scope names the default region.
    let stub = Arc::new(Stub::new(vec![HttpResponse {
        status: 200,
        body: Vec::new(),
        headers: Vec::new(),
    }]));
    let storage = storage_service_with_clock(&config, stub.clone(), Fixed(1_440_938_160))
        .expect("the service is made");
    block_on(storage.get(&Value::str("a.jpg"))).expect("the object is there");
    let request = stub.last();
    let authorization = header(&request, "authorization").expect("the request is signed");
    assert!(
        authorization.contains("/us-east-1/s3/aws4_request"),
        "{authorization}"
    );
}

#[test]
fn a_key_that_is_nowhere_says_where_to_look() {
    let mut config = s3_config();
    config.s3.as_mut().expect("the bucket is there").access_key = None;
    let error = match storage_service(&config, Arc::new(Stub::new(vec![]))) {
        Ok(_) => panic!("the key is missing, so there is no service"),
        Err(error) => error,
    };
    let message = error.to_string();
    assert!(message.contains("config.storage.s3.accessKey"), "{message}");
    assert!(message.contains("SECRET_S3_ACCESS_KEY"), "{message}");
}

#[test]
fn the_signed_host_is_the_one_the_transport_writes() {
    // The default port is left out, and a port that is not the default is
    // kept: that is what the `Host` header carries, and the signature is
    // made over it.
    assert_eq!(host_authority("https://a.example.com/x"), "a.example.com");
    assert_eq!(
        host_authority("https://a.example.com:443/x"),
        "a.example.com"
    );
    assert_eq!(
        host_authority("http://a.example.com:9000/x"),
        "a.example.com:9000"
    );

    let mut options = S3Options::new("photos", "us-east-1", "AKIDEXAMPLE", "secret");
    options.endpoint = Some("http://minio.example.com:9000".to_string());
    options.force_path_style = true;
    let stub = Arc::new(Stub::new(vec![HttpResponse {
        status: 200,
        body: Vec::new(),
        headers: vec![("content-length".to_string(), "0".to_string())],
    }]));
    let client = NativeS3Client::with_clock(options, stub.clone(), Fixed(1_440_938_160));

    block_on(client.head_object("photos", "a.jpg")).expect("the object is there");

    let request = stub.last();
    assert_eq!(request.url, "http://minio.example.com:9000/photos/a.jpg");
    let authorization = header(&request, "authorization").expect("the request is signed");
    assert!(
        authorization.contains("SignedHeaders=host;"),
        "{authorization}"
    );
}
