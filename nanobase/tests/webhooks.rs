//! The outbound webhooks, end to end.
//!
//! An application says where the news goes, and the platform carries it
//! there: the payload is signed, the request is made, and what happened
//! is remembered. These tests drive the whole path — a row changes, a
//! request comes out — without touching the network: the client is a
//! recorder that remembers what it was asked.

#![cfg(feature = "native")]

use std::sync::{Arc, Mutex};

use mosql::{Object, Value};
use nanobase::httpclient::{ApiResult, HttpClient, HttpRequest, HttpResponse};
use nanobase::platform::{create_owner_with, now_secs, Platform, PlatformStore};
use nanobase::webhooks::Dispatcher;
use nanobase::{Api, AppDoc, MemoryStore, Request, Response, Service};

/// The header that names the app.
const APP: &str = "x-nanobase-app";

/// A client that remembers what it was asked, and answers with a status.
struct Recorder {
    requests: Mutex<Vec<HttpRequest>>,
    status: u16,
}

impl Recorder {
    fn new(status: u16) -> Arc<Recorder> {
        Arc::new(Recorder {
            requests: Mutex::new(Vec::new()),
            status,
        })
    }
}

impl HttpClient for Recorder {
    fn request(&self, request: &HttpRequest) -> ApiResult<HttpResponse> {
        self.requests
            .lock()
            .expect("not poisoned")
            .push(request.clone());
        Ok(HttpResponse::new(self.status, Vec::new()))
    }
}

/// A service, with every app's rows in memory.
fn service() -> Arc<Service> {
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
    let svc = Service::new("apps", store as Arc<dyn PlatformStore>)
        .unwrap()
        .with_dbs(Arc::new(move |_record: &nanobase::platform::AppRecord| {
            Ok(db2.clone() as Arc<dyn nanobase::db::AppDb>)
        }));
    Arc::new(svc)
}

/// An API that carries the news out, through a recorder.
fn api(recorder: Arc<Recorder>) -> Api {
    let service = service();
    let reader = Arc::clone(&service);
    let dispatcher = Dispatcher::new(
        recorder,
        Arc::new(move |app: &str| reader.webhooks_for(app).ok()),
    );
    Api::new(service).with_webhooks(Arc::new(dispatcher))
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

/// Give an application an endpoint.
fn set_endpoint(api: &Api, token: &str, app: &str, url: &str, secret: &str) -> Response {
    let body = obj(&[
        ("enabled", Value::Bool(true)),
        (
            "endpoints",
            Value::Array(vec![obj(&[
                ("id", Value::str("primary")),
                ("url", Value::str(url)),
                ("secret", Value::str(secret)),
                ("signature", Value::str("standard")),
            ])]),
        ),
    ]);
    api.handle(for_app("PUT", "/api/v1/management/webhooks", app, token).with_json(body))
}

/// The types of the deliveries that were made.
fn types(recorder: &Recorder) -> Vec<String> {
    recorder
        .requests
        .lock()
        .expect("not poisoned")
        .iter()
        .map(|request| {
            let body = String::from_utf8(request.body.clone()).expect("utf-8");
            let value = mosql::parse_json(&body).expect("json");
            value
                .get("type")
                .and_then(|v| v.as_str())
                .expect("a type")
                .to_string()
        })
        .collect()
}

/// A row, changed in part, through the versioned route.
fn patch_row(
    api: &Api,
    token: &str,
    app: &str,
    collection: &str,
    id: &str,
    changes: Value,
) -> Response {
    api.handle(
        for_app("PATCH", &format!("/api/v1/{collection}/{id}"), app, token).with_json(changes),
    )
}

/// A row, replaced, through the versioned route.
fn replace_row(
    api: &Api,
    token: &str,
    app: &str,
    collection: &str,
    id: &str,
    document: Value,
) -> Response {
    api.handle(
        for_app("PUT", &format!("/api/v1/{collection}/{id}"), app, token).with_json(document),
    )
}

/// A row, put in through the platform's own route.
fn put(api: &Api, token: &str, app: &str, collection: &str, row: Value) -> String {
    let response = api
        .handle(authed("POST", &format!("/api/apps/{app}/db/{collection}"), token).with_json(row));
    assert_eq!(response.status, 200, "the row went in");
    body_of(&response)
        .get("id")
        .and_then(|v| v.as_str())
        .expect("an id")
        .to_string()
}

#[test]
fn a_change_is_carried_to_the_endpoint() {
    let recorder = Recorder::new(200);
    let api = api(Arc::clone(&recorder));
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    let response = set_endpoint(&api, &token, &app, "https://example.com/hook", "s3cret");
    assert_eq!(response.status, 200, "the endpoint was saved");

    put(
        &api,
        &token,
        &app,
        "notes",
        obj(&[("title", Value::str("write the tests"))]),
    );

    let requests = recorder.requests.lock().expect("not poisoned");
    assert_eq!(requests.len(), 1, "the change was carried out");
    let request = &requests[0];
    assert_eq!(request.method, "POST");
    assert_eq!(request.url, "https://example.com/hook");
    let body = String::from_utf8(request.body.clone()).expect("utf-8");
    assert!(body.contains("\"type\":\"record.created\""), "{body}");
    assert!(body.contains("\"app\":\"todos\""), "{body}");
    assert!(body.contains("write the tests"), "{body}");
}

#[test]
fn the_payload_is_signed_with_the_endpoints_secret() {
    let recorder = Recorder::new(200);
    let api = api(Arc::clone(&recorder));
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    set_endpoint(&api, &token, &app, "https://example.com/hook", "s3cret");

    put(
        &api,
        &token,
        &app,
        "notes",
        obj(&[("title", Value::str("hello"))]),
    );

    let requests = recorder.requests.lock().expect("not poisoned");
    let request = &requests[0];
    let signature = request
        .headers
        .iter()
        .find(|(name, _)| name == "x-nanobase-signature")
        .expect("the signature");
    assert!(signature.1.starts_with("t="), "{}", signature.1);
    assert!(signature.1.contains(",v1="), "{}", signature.1);
}

#[test]
fn an_application_without_webhooks_is_left_alone() {
    let recorder = Recorder::new(200);
    let api = api(Arc::clone(&recorder));
    let token = token(&api);
    let app = make_app(&api, &token, "todos");

    put(
        &api,
        &token,
        &app,
        "notes",
        obj(&[("title", Value::str("hello"))]),
    );

    assert!(recorder.requests.lock().expect("not poisoned").is_empty());
}

#[test]
fn a_receiver_that_says_no_is_a_failed_delivery() {
    let recorder = Recorder::new(500);
    let api = api(Arc::clone(&recorder));
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    set_endpoint(&api, &token, &app, "https://example.com/hook", "s3cret");

    put(
        &api,
        &token,
        &app,
        "notes",
        obj(&[("title", Value::str("hello"))]),
    );

    let response = api.handle(for_app(
        "GET",
        "/api/v1/management/webhooks/deliveries",
        &app,
        &token,
    ));
    assert_eq!(response.status, 200);
    let body = body_of(&response);
    assert_eq!(body.get("total").and_then(|v| v.as_f64()), Some(1.0));
    let first = body
        .get("items")
        .and_then(|v| v.as_array())
        .expect("the deliveries")
        .first()
        .expect("one delivery")
        .clone();
    assert_eq!(first.get("ok").and_then(|v| v.as_bool()), Some(false));
    assert_eq!(first.get("status").and_then(|v| v.as_f64()), Some(500.0));
    assert!(first
        .get("error")
        .and_then(|v| v.as_str())
        .expect("the reason")
        .contains("500"));
}

#[test]
fn the_endpoints_are_shown_without_their_secret() {
    let recorder = Recorder::new(200);
    let api = api(Arc::clone(&recorder));
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    set_endpoint(&api, &token, &app, "https://example.com/hook", "s3cret");

    let response = api.handle(for_app("GET", "/api/v1/management/webhooks", &app, &token));
    assert_eq!(response.status, 200);
    let body = body_of(&response);
    assert_eq!(body.get("enabled").and_then(|v| v.as_bool()), Some(true));
    let endpoint = body
        .get("endpoints")
        .and_then(|v| v.as_array())
        .expect("the endpoints")
        .first()
        .expect("one endpoint")
        .clone();
    assert_eq!(
        endpoint.get("url").and_then(|v| v.as_str()),
        Some("https://example.com/hook")
    );
    assert_eq!(
        endpoint.get("hasSecret").and_then(|v| v.as_bool()),
        Some(true)
    );
    assert!(!mosql::to_json(&body_of(&response)).contains("s3cret"));
}

#[test]
fn the_events_an_application_may_carry_are_named() {
    let recorder = Recorder::new(200);
    let api = api(Arc::clone(&recorder));
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    let response = api.handle(for_app("GET", "/api/v1/management/webhooks", &app, &token));
    let body = body_of(&response);
    let events: Vec<String> = body
        .get("availableEvents")
        .and_then(|v| v.as_array())
        .expect("the events")
        .iter()
        .map(|v| v.as_str().unwrap_or("").to_string())
        .collect();
    assert_eq!(
        events,
        vec![
            "record.created",
            "record.updated",
            "record.patched",
            "record.deleted"
        ]
    );
}

#[test]
fn a_test_asks_the_endpoint_whether_it_answers() {
    let recorder = Recorder::new(200);
    let api = api(Arc::clone(&recorder));
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    set_endpoint(&api, &token, &app, "https://example.com/hook", "s3cret");

    let response = api.handle(for_app(
        "POST",
        "/api/v1/management/webhooks/test",
        &app,
        &token,
    ));
    assert_eq!(response.status, 200);
    let body = body_of(&response);
    assert_eq!(body.get("total").and_then(|v| v.as_f64()), Some(1.0));
    let requests = recorder.requests.lock().expect("not poisoned");
    assert_eq!(requests.len(), 1);
    let sent = String::from_utf8(requests[0].body.clone()).expect("utf-8");
    assert!(sent.contains("\"type\":\"webhook.test\""), "{sent}");
}

#[test]
fn a_url_the_platform_may_not_reach_is_refused() {
    let recorder = Recorder::new(200);
    let api = api(Arc::clone(&recorder));
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    set_endpoint(&api, &token, &app, "https://127.0.0.1/hook", "s3cret");

    put(
        &api,
        &token,
        &app,
        "notes",
        obj(&[("title", Value::str("hello"))]),
    );

    assert!(recorder.requests.lock().expect("not poisoned").is_empty());
    let response = api.handle(for_app(
        "GET",
        "/api/v1/management/webhooks/deliveries",
        &app,
        &token,
    ));
    let body = body_of(&response);
    let first = body
        .get("items")
        .and_then(|v| v.as_array())
        .expect("the deliveries")
        .first()
        .expect("one delivery")
        .clone();
    assert_eq!(first.get("ok").and_then(|v| v.as_bool()), Some(false));
    assert!(first
        .get("error")
        .and_then(|v| v.as_str())
        .expect("the reason")
        .contains("127.0.0.1"));
}

#[test]
fn an_endpoint_that_wants_one_event_only_hears_that_one() {
    let recorder = Recorder::new(200);
    let api = api(Arc::clone(&recorder));
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    let body = obj(&[
        ("enabled", Value::Bool(true)),
        (
            "endpoints",
            Value::Array(vec![obj(&[
                ("id", Value::str("primary")),
                ("url", Value::str("https://example.com/hook")),
                ("secret", Value::str("s3cret")),
                ("events", Value::Array(vec![Value::str("record.deleted")])),
            ])]),
        ),
    ]);
    let response =
        api.handle(for_app("PUT", "/api/v1/management/webhooks", &app, &token).with_json(body));
    assert_eq!(response.status, 200);

    put(
        &api,
        &token,
        &app,
        "notes",
        obj(&[("title", Value::str("hello"))]),
    );
    assert!(recorder.requests.lock().expect("not poisoned").is_empty());
}

#[test]
fn a_webhook_that_is_not_enabled_carries_nothing() {
    let recorder = Recorder::new(200);
    let api = api(Arc::clone(&recorder));
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    let body = obj(&[
        ("enabled", Value::Bool(false)),
        (
            "endpoints",
            Value::Array(vec![obj(&[
                ("id", Value::str("primary")),
                ("url", Value::str("https://example.com/hook")),
                ("secret", Value::str("s3cret")),
            ])]),
        ),
    ]);
    api.handle(for_app("PUT", "/api/v1/management/webhooks", &app, &token).with_json(body));

    put(
        &api,
        &token,
        &app,
        "notes",
        obj(&[("title", Value::str("hello"))]),
    );
    assert!(recorder.requests.lock().expect("not poisoned").is_empty());
}

#[test]
fn a_url_that_is_not_https_is_refused_by_the_configuration() {
    let recorder = Recorder::new(200);
    let api = api(Arc::clone(&recorder));
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    let response = set_endpoint(&api, &token, &app, "http://example.com/hook", "s3cret");
    assert_eq!(response.status, 422, "the endpoint was refused");
    assert!(body_of(&response)
        .get("message")
        .and_then(|v| v.as_str())
        .expect("the reason")
        .contains("https"));
}

#[test]
fn an_endpoint_without_a_secret_cannot_be_saved() {
    let recorder = Recorder::new(200);
    let api = api(Arc::clone(&recorder));
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    let body = obj(&[
        ("enabled", Value::Bool(true)),
        (
            "endpoints",
            Value::Array(vec![obj(&[
                ("id", Value::str("primary")),
                ("url", Value::str("https://example.com/hook")),
            ])]),
        ),
    ]);
    let response =
        api.handle(for_app("PUT", "/api/v1/management/webhooks", &app, &token).with_json(body));
    assert_eq!(response.status, 422, "the endpoint was refused");
}

#[test]
fn a_row_that_is_patched_is_carried_as_a_patch() {
    let recorder = Recorder::new(200);
    let api = api(Arc::clone(&recorder));
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    set_endpoint(&api, &token, &app, "https://example.com/hook", "s3cret");

    let id = put(
        &api,
        &token,
        &app,
        "notes",
        obj(&[("title", Value::str("write the tests"))]),
    );
    let response = patch_row(
        &api,
        &token,
        &app,
        "notes",
        &id,
        obj(&[("done", Value::Bool(true))]),
    );
    assert_eq!(response.status, 200, "the row was changed");

    let carried = types(&recorder);
    assert_eq!(
        carried,
        vec!["record.created", "record.patched"],
        "a patch is carried as a patch"
    );
}

#[test]
fn a_row_that_is_replaced_is_carried_as_an_update() {
    let recorder = Recorder::new(200);
    let api = api(Arc::clone(&recorder));
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    set_endpoint(&api, &token, &app, "https://example.com/hook", "s3cret");

    let id = put(
        &api,
        &token,
        &app,
        "notes",
        obj(&[("title", Value::str("write the tests"))]),
    );
    let response = replace_row(
        &api,
        &token,
        &app,
        "notes",
        &id,
        obj(&[("title", Value::str("write them again"))]),
    );
    assert_eq!(response.status, 200, "the row was replaced");

    let carried = types(&recorder);
    assert_eq!(
        carried,
        vec!["record.created", "record.updated"],
        "a replacement is carried as an update"
    );
}

#[test]
fn the_rows_that_match_a_filter_are_patched_too() {
    let recorder = Recorder::new(200);
    let api = api(Arc::clone(&recorder));
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    set_endpoint(&api, &token, &app, "https://example.com/hook", "s3cret");

    let id = put(
        &api,
        &token,
        &app,
        "notes",
        obj(&[("title", Value::str("write the tests"))]),
    );
    let body = obj(&[
        ("filter", obj(&[("id", Value::str(id))])),
        ("changes", obj(&[("done", Value::Bool(true))])),
    ]);
    let response =
        api.handle(authed("PATCH", &format!("/api/apps/{app}/db/notes"), &token).with_json(body));
    assert_eq!(response.status, 200, "the row was changed");

    let carried = types(&recorder);
    assert_eq!(
        carried,
        vec!["record.created", "record.patched"],
        "a patch is carried as a patch"
    );
}

#[test]
fn an_applications_own_document_is_not_a_row() {
    let recorder = Recorder::new(200);
    let api = api(Arc::clone(&recorder));
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    set_endpoint(&api, &token, &app, "https://example.com/hook", "s3cret");

    // The application's document is changed in part, the way a row is.
    // It is not a row, and it does not go out to the application's
    // receivers.
    let body = obj(&[("app", obj(&[("description", Value::str("a list"))]))]);
    let response = api.handle(authed("PATCH", &format!("/api/apps/{app}"), &token).with_json(body));
    assert_eq!(response.status, 200, "the document was changed");

    assert!(
        recorder.requests.lock().expect("not poisoned").is_empty(),
        "the document was carried out"
    );
}

#[test]
fn an_endpoint_that_is_added_leaves_the_others_where_they_are() {
    let recorder = Recorder::new(200);
    let api = api(Arc::clone(&recorder));
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    set_endpoint(&api, &token, &app, "https://example.com/hook", "s3cret");

    let body = obj(&[(
        "endpoint",
        obj(&[
            ("id", Value::str("secondary")),
            ("url", Value::str("https://example.com/other")),
            ("secret", Value::str("other-secret")),
        ]),
    )]);
    let response = api.handle(
        for_app(
            "POST",
            "/api/v1/management/webhooks/endpoints",
            &app,
            &token,
        )
        .with_json(body),
    );
    assert_eq!(response.status, 200, "the endpoint was added");

    let response = api.handle(for_app("GET", "/api/v1/management/webhooks", &app, &token));
    let endpoints = body_of(&response)
        .get("endpoints")
        .and_then(|v| v.as_array())
        .expect("the endpoints")
        .clone();
    assert_eq!(endpoints.len(), 2, "both endpoints are there");
    assert_eq!(
        endpoints[0].get("id").and_then(|v| v.as_str()),
        Some("primary"),
        "the endpoint that was there is still first"
    );
    assert_eq!(
        endpoints[1].get("id").and_then(|v| v.as_str()),
        Some("secondary"),
        "the new one is beside it"
    );

    // The secret of the endpoint that was there is still the platform's
    // own: adding an endpoint does not take it away.
    let held = api
        .service()
        .webhooks_for(&app)
        .expect("the webhooks")
        .config;
    assert_eq!(
        held.endpoints[0].secret, "s3cret",
        "the secret is still there"
    );
    assert_eq!(held.endpoints[1].secret, "other-secret");
}

#[test]
fn an_endpoint_that_is_added_is_the_one_it_names() {
    let recorder = Recorder::new(200);
    let api = api(Arc::clone(&recorder));
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    set_endpoint(&api, &token, &app, "https://example.com/hook", "s3cret");

    // The same name is the same endpoint: it is changed, and there is
    // still one of it.
    let body = obj(&[(
        "endpoint",
        obj(&[
            ("id", Value::str("primary")),
            ("url", Value::str("https://example.com/moved")),
            ("secret", Value::str("other-secret")),
        ]),
    )]);
    let response = api.handle(
        for_app(
            "POST",
            "/api/v1/management/webhooks/endpoints",
            &app,
            &token,
        )
        .with_json(body),
    );
    assert_eq!(response.status, 200, "the endpoint was changed");

    let endpoints = api
        .service()
        .webhooks_for(&app)
        .expect("the webhooks")
        .config
        .endpoints;
    assert_eq!(endpoints.len(), 1, "there is still one of it");
    assert_eq!(endpoints[0].url, "https://example.com/moved");
}

#[test]
fn an_endpoint_added_to_an_application_that_has_none_may_turn_them_on() {
    let recorder = Recorder::new(200);
    let api = api(Arc::clone(&recorder));
    let token = token(&api);
    let app = make_app(&api, &token, "todos");

    let body = obj(&[
        (
            "endpoint",
            obj(&[
                ("id", Value::str("primary")),
                ("url", Value::str("https://example.com/hook")),
                ("secret", Value::str("s3cret")),
            ]),
        ),
        ("enabled", Value::Bool(true)),
    ]);
    let response = api.handle(
        for_app(
            "POST",
            "/api/v1/management/webhooks/endpoints",
            &app,
            &token,
        )
        .with_json(body),
    );
    assert_eq!(response.status, 200, "the endpoint was added");

    let held = api
        .service()
        .webhooks_for(&app)
        .expect("the webhooks")
        .config;
    assert!(held.enabled, "the webhooks are on");
    assert_eq!(held.endpoints.len(), 1);

    // And the news goes there.
    put(
        &api,
        &token,
        &app,
        "notes",
        obj(&[("title", Value::str("hello"))]),
    );
    assert_eq!(types(&recorder), vec!["record.created"]);
}

#[test]
fn an_endpoint_added_to_an_application_that_turned_them_off_stays_off() {
    let recorder = Recorder::new(200);
    let api = api(Arc::clone(&recorder));
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    let body = obj(&[
        ("enabled", Value::Bool(false)),
        (
            "endpoints",
            Value::Array(vec![obj(&[
                ("id", Value::str("primary")),
                ("url", Value::str("https://example.com/hook")),
                ("secret", Value::str("s3cret")),
            ])]),
        ),
    ]);
    api.handle(for_app("PUT", "/api/v1/management/webhooks", &app, &token).with_json(body));

    let body = obj(&[(
        "endpoint",
        obj(&[
            ("id", Value::str("secondary")),
            ("url", Value::str("https://example.com/other")),
            ("secret", Value::str("other-secret")),
        ]),
    )]);
    let response = api.handle(
        for_app(
            "POST",
            "/api/v1/management/webhooks/endpoints",
            &app,
            &token,
        )
        .with_json(body),
    );
    assert_eq!(response.status, 200, "the endpoint was added");

    let held = api
        .service()
        .webhooks_for(&app)
        .expect("the webhooks")
        .config;
    assert!(!held.enabled, "the webhooks are still off");
    assert_eq!(held.endpoints.len(), 2);

    put(
        &api,
        &token,
        &app,
        "notes",
        obj(&[("title", Value::str("hello"))]),
    );
    assert!(
        recorder.requests.lock().expect("not poisoned").is_empty(),
        "nothing was carried out"
    );
}
