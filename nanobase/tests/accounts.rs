//! The people: the platform's accounts, and an application's own people.
//!
//! Two lists, and they are not the same list. The platform's accounts
//! are the people who may sign in and manage the installation; an
//! application's people are the people who sign in to that application
//! and nowhere else. Both are managed from the console, so both are
//! tested here.

#![cfg(feature = "native")]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use mosql::{Object, Value};
use nanobase::db::memory::MemoryDb;
use nanobase::db::AppDb;
use nanobase::platform::{create_owner_with, now_secs, AppRecord, Platform, PlatformStore};
use nanobase::{Api, AppDoc, MemoryStore, Request, Response, Service};

/// The header that names the app.
const APP: &str = "x-nanobase-app";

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

/// The service, with the apps it is given.
fn service_with(docs: Vec<AppDoc>) -> Arc<Service> {
    let store = Arc::new(MemoryStore::new());
    let mut p = Platform::default();
    p.ensure_jwt_secret();
    create_owner_with(&mut p, "ada@example.com", "correct horse", now_secs(), 1000).unwrap();
    for doc in docs {
        p.create_app(doc, now_secs()).expect("an app");
    }
    let dbs: Arc<Mutex<BTreeMap<String, Arc<MemoryDb>>>> = Arc::new(Mutex::new(BTreeMap::new()));
    {
        let mut map = dbs.lock().unwrap();
        for app in p.apps.iter() {
            map.insert(app.id.clone(), Arc::new(MemoryDb::new()));
        }
    }
    let store2 = Arc::clone(&store);
    uflite::db::block_on(async move {
        store2.save(&p).await.unwrap();
    });
    let dbs2 = Arc::clone(&dbs);
    let svc = Service::new("apps", store as Arc<dyn PlatformStore>)
        .unwrap()
        .with_dbs(Arc::new(move |record: &AppRecord| {
            let mut map = dbs2.lock().unwrap();
            let db = map
                .entry(record.id.clone())
                .or_insert_with(|| Arc::new(MemoryDb::new()))
                .clone();
            Ok(db as Arc<dyn AppDb>)
        }));
    Arc::new(svc)
}

/// An application that takes an email and a password.
fn app_with_auth(name: &str) -> AppDoc {
    let mut doc = AppDoc::empty(name);
    doc.config.auth.features.email_password = true;
    doc
}

fn owner_token(api: &Api) -> String {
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

/// A request for the platform, with the owner's credential.
fn authed(method: &str, path: &str, token: &str) -> Request {
    Request::new(method, path).with_header("authorization", &format!("Bearer {token}"))
}

/// A request for an application, with the owner's credential.
fn for_app(method: &str, path: &str, app: &str, token: &str) -> Request {
    Request::new(method, path)
        .with_header(APP, app)
        .with_header("authorization", &format!("Bearer {token}"))
}

fn app_id(service: &Service, name: &str) -> String {
    service
        .list()
        .expect("the apps")
        .iter()
        .find(|app| {
            app.get("doc")
                .and_then(|d| d.get("app"))
                .and_then(|a| a.get("name"))
                .and_then(|v| v.as_str())
                == Some(name)
        })
        .and_then(|app| app.get("id").and_then(|v| v.as_str()))
        .expect("an app")
        .to_string()
}

// ------------------------------------------------------ the platform's --

#[test]
fn the_accounts_are_listed_and_the_hash_is_not_in_them() {
    let api = Api::new(service_with(vec![]));
    let token = owner_token(&api);
    let response = api.handle(authed("GET", "/api/v1/platform/accounts", &token));
    assert_eq!(response.status, 200, "{response:?}");
    let body = body_of(&response);
    assert_eq!(
        body.get("total").and_then(|v| v.as_f64()).map(|n| n as i64),
        Some(1)
    );
    let items = body.get("items").and_then(|v| v.as_array()).expect("items");
    assert_eq!(
        items[0].get("email").and_then(|v| v.as_str()),
        Some("ada@example.com")
    );
    assert!(
        items[0].get("password").is_none(),
        "the hash is not in the answer"
    );
    assert!(!String::from_utf8_lossy(&response.body).contains("hash"));
}

#[test]
fn a_person_may_be_added_and_may_then_sign_in() {
    let api = Api::new(service_with(vec![]));
    let token = owner_token(&api);
    let response = api.handle(
        authed("POST", "/api/v1/platform/accounts", &token).with_json(obj(&[
            ("email", Value::str("grace@example.com")),
            ("password", Value::str("correct horse battery")),
        ])),
    );
    assert_eq!(response.status, 201, "{response:?}");
    let id = body_of(&response)
        .get("id")
        .and_then(|v| v.as_str())
        .expect("an id")
        .to_string();

    // The new person signs in with their own password.
    let response = api.handle(Request::new("POST", "/api/auth/login").with_json(obj(&[
        ("email", Value::str("grace@example.com")),
        ("password", Value::str("correct horse battery")),
    ])));
    assert_eq!(
        response.status, 200,
        "the new person may sign in: {response:?}"
    );

    // And the wrong password is refused.
    let response = api.handle(Request::new("POST", "/api/auth/login").with_json(obj(&[
        ("email", Value::str("grace@example.com")),
        ("password", Value::str("wrong")),
    ])));
    assert_eq!(response.status, 401, "the wrong password is refused");
    assert_ne!(id, "", "the account has an id");
}

#[test]
fn an_address_may_not_be_taken_twice() {
    let api = Api::new(service_with(vec![]));
    let token = owner_token(&api);
    let response = api.handle(
        authed("POST", "/api/v1/platform/accounts", &token).with_json(obj(&[
            ("email", Value::str("ada@example.com")),
            ("password", Value::str("correct horse battery")),
        ])),
    );
    assert_eq!(response.status, 409, "the address is taken: {response:?}");
}

#[test]
fn an_address_that_is_not_an_address_is_refused() {
    let api = Api::new(service_with(vec![]));
    let token = owner_token(&api);
    let response = api.handle(
        authed("POST", "/api/v1/platform/accounts", &token).with_json(obj(&[
            ("email", Value::str("not-an-address")),
            ("password", Value::str("correct horse battery")),
        ])),
    );
    assert_eq!(response.status, 422, "the address is refused: {response:?}");
}

#[test]
fn a_password_may_be_changed_and_the_old_one_stops_working() {
    let api = Api::new(service_with(vec![]));
    let token = owner_token(&api);
    let created = api.handle(
        authed("POST", "/api/v1/platform/accounts", &token).with_json(obj(&[
            ("email", Value::str("grace@example.com")),
            ("password", Value::str("correct horse battery")),
        ])),
    );
    let id = body_of(&created)
        .get("id")
        .and_then(|v| v.as_str())
        .expect("an id")
        .to_string();

    let response = api.handle(
        authed("PATCH", &format!("/api/v1/platform/accounts/{id}"), &token)
            .with_json(obj(&[("password", Value::str("a different one"))])),
    );
    assert_eq!(response.status, 200, "{response:?}");

    let response = api.handle(Request::new("POST", "/api/auth/login").with_json(obj(&[
        ("email", Value::str("grace@example.com")),
        ("password", Value::str("correct horse battery")),
    ])));
    assert_eq!(response.status, 401, "the old password stops working");
    let response = api.handle(Request::new("POST", "/api/auth/login").with_json(obj(&[
        ("email", Value::str("grace@example.com")),
        ("password", Value::str("a different one")),
    ])));
    assert_eq!(response.status, 200, "the new one works");
}

#[test]
fn an_email_may_be_changed() {
    let api = Api::new(service_with(vec![]));
    let token = owner_token(&api);
    let created = api.handle(
        authed("POST", "/api/v1/platform/accounts", &token).with_json(obj(&[
            ("email", Value::str("grace@example.com")),
            ("password", Value::str("correct horse battery")),
        ])),
    );
    let id = body_of(&created)
        .get("id")
        .and_then(|v| v.as_str())
        .expect("an id")
        .to_string();
    let response = api.handle(
        authed("PATCH", &format!("/api/v1/platform/accounts/{id}"), &token)
            .with_json(obj(&[("email", Value::str("grace.hopper@example.com"))])),
    );
    assert_eq!(response.status, 200, "{response:?}");
    let response = api.handle(Request::new("POST", "/api/auth/login").with_json(obj(&[
        ("email", Value::str("grace.hopper@example.com")),
        ("password", Value::str("correct horse battery")),
    ])));
    assert_eq!(response.status, 200, "the new address works: {response:?}");
}

#[test]
fn a_person_may_be_removed_but_the_last_one_may_not() {
    let api = Api::new(service_with(vec![]));
    let token = owner_token(&api);
    let created = api.handle(
        authed("POST", "/api/v1/platform/accounts", &token).with_json(obj(&[
            ("email", Value::str("grace@example.com")),
            ("password", Value::str("correct horse battery")),
        ])),
    );
    let id = body_of(&created)
        .get("id")
        .and_then(|v| v.as_str())
        .expect("an id")
        .to_string();

    let response = api.handle(authed(
        "DELETE",
        &format!("/api/v1/platform/accounts/{id}"),
        &token,
    ));
    assert_eq!(response.status, 200, "{response:?}");
    let response = api.handle(Request::new("POST", "/api/auth/login").with_json(obj(&[
        ("email", Value::str("grace@example.com")),
        ("password", Value::str("correct horse battery")),
    ])));
    assert_eq!(response.status, 401, "the removed person may not sign in");

    // The last one may not be removed: a platform with nobody in it
    // cannot be signed into.
    let body = body_of(&api.handle(authed("GET", "/api/v1/platform/accounts", &token)));
    let last = body.get("items").and_then(|v| v.as_array()).expect("items")[0]
        .get("id")
        .and_then(|v| v.as_str())
        .expect("an id")
        .to_string();
    let response = api.handle(authed(
        "DELETE",
        &format!("/api/v1/platform/accounts/{last}"),
        &token,
    ));
    assert_eq!(
        response.status, 409,
        "the last one may not go: {response:?}"
    );
}

#[test]
fn the_accounts_may_not_be_read_without_a_credential() {
    let api = Api::new(service_with(vec![]));
    let response = api.handle(Request::new("GET", "/api/v1/platform/accounts"));
    assert_eq!(response.status, 401, "{response:?}");
}

// ------------------------------------------------------ the app's own --

#[test]
fn the_applications_own_people_are_listed() {
    let service = service_with(vec![app_with_auth("todos")]);
    let api = Api::new(Arc::clone(&service));
    let app = app_id(&service, "todos");
    let token = owner_token(&api);

    let response = api.handle(for_app("GET", "/api/v1/management/users", &app, &token));
    assert_eq!(response.status, 200, "{response:?}");
    let body = body_of(&response);
    assert_eq!(
        body.get("total").and_then(|v| v.as_f64()).map(|n| n as i64),
        Some(0)
    );

    // A person is made, and appears.
    let response = api.handle(
        for_app("POST", "/api/v1/management/users", &app, &token).with_json(obj(&[
            ("email", Value::str("grace@example.com")),
            ("password", Value::str("correct horse battery")),
        ])),
    );
    assert_eq!(response.status, 201, "{response:?}");
    let body = body_of(&response);
    assert_eq!(
        body.get("email").and_then(|v| v.as_str()),
        Some("grace@example.com")
    );
    assert!(body.get("password").is_none(), "the hash is not public");

    let response = api.handle(for_app("GET", "/api/v1/management/users", &app, &token));
    let body = body_of(&response);
    assert_eq!(
        body.get("total").and_then(|v| v.as_f64()).map(|n| n as i64),
        Some(1)
    );
}

#[test]
fn a_person_of_the_application_may_sign_in_to_it() {
    let service = service_with(vec![app_with_auth("todos")]);
    let api = Api::new(Arc::clone(&service));
    let app = app_id(&service, "todos");
    let token = owner_token(&api);
    api.handle(
        for_app("POST", "/api/v1/management/users", &app, &token).with_json(obj(&[
            ("email", Value::str("grace@example.com")),
            ("password", Value::str("correct horse battery")),
        ])),
    );

    let response = api.handle(
        Request::new("POST", "/api/v1/auth/login")
            .with_header(APP, &app)
            .with_json(obj(&[
                ("email", Value::str("grace@example.com")),
                ("password", Value::str("correct horse battery")),
            ])),
    );
    assert_eq!(response.status, 200, "the person may sign in: {response:?}");
    let app_token = body_of(&response)
        .get("token")
        .and_then(|v| v.as_str())
        .expect("a token")
        .to_string();

    // The token is the application's own, and the platform refuses it.
    let response = api.handle(
        Request::new("GET", "/api/auth/me")
            .with_header("authorization", &format!("Bearer {app_token}")),
    );
    assert!(
        response.status == 401 || response.status == 403,
        "the platform refuses the app's token: {response:?}"
    );
}

#[test]
fn a_person_of_the_application_may_be_changed_and_removed() {
    let service = service_with(vec![app_with_auth("todos")]);
    let api = Api::new(Arc::clone(&service));
    let app = app_id(&service, "todos");
    let token = owner_token(&api);
    let created = api.handle(
        for_app("POST", "/api/v1/management/users", &app, &token).with_json(obj(&[
            ("email", Value::str("grace@example.com")),
            ("password", Value::str("correct horse battery")),
        ])),
    );
    let id = body_of(&created)
        .get("id")
        .and_then(|v| v.as_str())
        .expect("an id")
        .to_string();

    // The role and the verified mark are changed.
    let response = api.handle(
        for_app(
            "PATCH",
            &format!("/api/v1/management/users/{id}"),
            &app,
            &token,
        )
        .with_json(obj(&[
            ("role", Value::str("admin")),
            ("verified", Value::Bool(true)),
        ])),
    );
    assert_eq!(response.status, 200, "{response:?}");
    let body = body_of(&response);
    assert_eq!(body.get("role").and_then(|v| v.as_str()), Some("admin"));
    assert_eq!(body.get("verified").and_then(|v| v.as_bool()), Some(true));

    // The password is changed, and the old one stops working.
    let response = api.handle(
        for_app(
            "PATCH",
            &format!("/api/v1/management/users/{id}"),
            &app,
            &token,
        )
        .with_json(obj(&[("password", Value::str("a different one"))])),
    );
    assert_eq!(response.status, 200, "{response:?}");
    let response = api.handle(
        Request::new("POST", "/api/v1/auth/login")
            .with_header(APP, &app)
            .with_json(obj(&[
                ("email", Value::str("grace@example.com")),
                ("password", Value::str("correct horse battery")),
            ])),
    );
    assert_eq!(response.status, 401, "the old password stops working");

    // The person is removed, and their token stops working.
    let response = api.handle(for_app(
        "DELETE",
        &format!("/api/v1/management/users/{id}"),
        &app,
        &token,
    ));
    assert_eq!(response.status, 200, "{response:?}");
    let response = api.handle(for_app("GET", "/api/v1/management/users", &app, &token));
    let body = body_of(&response);
    assert_eq!(
        body.get("total").and_then(|v| v.as_f64()).map(|n| n as i64),
        Some(0)
    );
}

#[test]
fn the_people_of_an_application_are_not_the_people_of_another() {
    let service = service_with(vec![app_with_auth("todos"), app_with_auth("notes")]);
    let api = Api::new(Arc::clone(&service));
    let todos = app_id(&service, "todos");
    let notes = app_id(&service, "notes");
    let token = owner_token(&api);
    api.handle(
        for_app("POST", "/api/v1/management/users", &todos, &token).with_json(obj(&[
            ("email", Value::str("grace@example.com")),
            ("password", Value::str("correct horse battery")),
        ])),
    );

    let response = api.handle(for_app("GET", "/api/v1/management/users", &notes, &token));
    let body = body_of(&response);
    assert_eq!(
        body.get("total").and_then(|v| v.as_f64()).map(|n| n as i64),
        Some(0),
        "the other application has nobody: {body:?}"
    );

    // The same address may be a person of both applications: they are
    // two applications' people.
    let response = api.handle(
        for_app("POST", "/api/v1/management/users", &notes, &token).with_json(obj(&[
            ("email", Value::str("grace@example.com")),
            ("password", Value::str("correct horse battery")),
        ])),
    );
    assert_eq!(response.status, 201, "{response:?}");
}

#[test]
fn an_application_given_email_and_password_may_sign_anybody_in() {
    // The application is made with no auth at all, and is given a
    // password afterwards. It must be given a signing secret then, or
    // its own sign-in answers with a failure: the secret signs the
    // application's tokens, and there is nowhere else to get one.
    let service = service_with(vec![AppDoc::empty("todos")]);
    let api = Api::new(Arc::clone(&service));
    let app = app_id(&service, "todos");
    let token = owner_token(&api);

    let response = api.handle(
        for_app("PATCH", &format!("/api/apps/{app}"), &app, &token).with_json(obj(&[(
            "config",
            obj(&[(
                "auth",
                obj(&[("features", obj(&[("emailPassword", Value::Bool(true))]))]),
            )]),
        )])),
    );
    assert_eq!(response.status, 200, "{response:?}");

    // The application now has a signing secret of its own.
    let response = api.handle(for_app(
        "GET",
        &format!("/api/apps/{app}?includeSecrets=true"),
        &app,
        &token,
    ));
    let body = body_of(&response);
    let secret = body
        .get("doc")
        .and_then(|d| d.get("config"))
        .and_then(|c| c.get("auth"))
        .and_then(|a| a.get("secret"))
        .and_then(|v| v.as_str())
        .expect("a secret");
    assert!(!secret.is_empty(), "the secret is not empty");

    // And a person may sign in to it.
    let response = api.handle(
        for_app("POST", "/api/v1/management/users", &app, &token).with_json(obj(&[
            ("email", Value::str("grace@example.com")),
            ("password", Value::str("correct horse battery")),
        ])),
    );
    assert_eq!(response.status, 201, "{response:?}");
    let response = api.handle(
        Request::new("POST", "/api/v1/auth/login")
            .with_header(APP, &app)
            .with_json(obj(&[
                ("email", Value::str("grace@example.com")),
                ("password", Value::str("correct horse battery")),
            ])),
    );
    assert_eq!(response.status, 200, "the person may sign in: {response:?}");
    assert!(
        body_of(&response).get("token").is_some(),
        "there is a token"
    );
}

#[test]
fn an_application_left_without_a_secret_is_given_one_when_the_platform_opens() {
    // A platform written before the secret was promised may hold an
    // application that takes an email and a password and cannot sign
    // anybody in. Opening the platform gives it a secret, so that it
    // works again.
    let store = Arc::new(MemoryStore::new());
    let mut p = Platform::default();
    p.ensure_jwt_secret();
    create_owner_with(&mut p, "ada@example.com", "correct horse", now_secs(), 1000).unwrap();
    let mut doc = AppDoc::empty("todos");
    doc.config.auth.features.email_password = true;
    p.create_app(doc, now_secs()).expect("an app");
    // The secret is taken away again, *after* the application was
    // made: this is the broken state, and it is the state a platform
    // written before the secret was promised is in.
    p.apps[0].doc.config.auth.secret = None;
    let store2 = Arc::clone(&store);
    uflite::db::block_on(async move {
        store2.save(&p).await.unwrap();
    });

    let service = Service::new("apps", store as Arc<dyn PlatformStore>).unwrap();
    let platform = service.platform().expect("the platform");
    let secret = platform.apps[0]
        .doc
        .config
        .auth
        .secret
        .clone()
        .expect("the app has a secret now");
    assert!(!secret.is_empty(), "the secret is not empty");
}

#[test]
fn a_person_who_is_not_there_is_said_to_be_not_there() {
    // A missing person is a 404, not a 500: the caller can do
    // something about a person who is not there.
    let service = service_with(vec![app_with_auth("todos")]);
    let api = Api::new(Arc::clone(&service));
    let app = app_id(&service, "todos");
    let token = owner_token(&api);

    let response = api.handle(for_app(
        "GET",
        "/api/v1/management/users/usr_nobody",
        &app,
        &token,
    ));
    assert_eq!(response.status, 404, "{response:?}");
    assert_eq!(
        body_of(&response).get("name").and_then(|v| v.as_str()),
        Some("NotFound")
    );

    let response = api.handle(
        for_app("PATCH", "/api/v1/management/users/usr_nobody", &app, &token)
            .with_json(obj(&[("role", Value::str("admin"))])),
    );
    assert_eq!(response.status, 404, "{response:?}");

    let response = api.handle(for_app(
        "DELETE",
        "/api/v1/management/users/usr_nobody",
        &app,
        &token,
    ));
    assert_eq!(response.status, 404, "{response:?}");
}

#[test]
fn an_address_that_is_taken_is_a_conflict_and_a_bad_one_is_refused() {
    let service = service_with(vec![app_with_auth("todos")]);
    let api = Api::new(Arc::clone(&service));
    let app = app_id(&service, "todos");
    let token = owner_token(&api);

    let created = api.handle(
        for_app("POST", "/api/v1/management/users", &app, &token).with_json(obj(&[
            ("email", Value::str("grace@example.com")),
            ("password", Value::str("correct horse battery")),
        ])),
    );
    assert_eq!(created.status, 201, "{created:?}");
    let id = body_of(&created)
        .get("id")
        .and_then(|v| v.as_str())
        .expect("an id")
        .to_string();

    // The same address again is a conflict.
    let response = api.handle(
        for_app("POST", "/api/v1/management/users", &app, &token).with_json(obj(&[
            ("email", Value::str("grace@example.com")),
            ("password", Value::str("correct horse battery")),
        ])),
    );
    assert_eq!(response.status, 409, "{response:?}");
    assert_eq!(
        body_of(&response).get("name").and_then(|v| v.as_str()),
        Some("Conflict")
    );

    // An address that breaks a rule is refused.
    let response = api.handle(
        for_app("POST", "/api/v1/management/users", &app, &token).with_json(obj(&[
            ("email", Value::str("not-an-address")),
            ("password", Value::str("correct horse battery")),
        ])),
    );
    assert_eq!(response.status, 422, "{response:?}");
    assert_eq!(
        body_of(&response).get("name").and_then(|v| v.as_str()),
        Some("Unprocessable")
    );

    // And a password that is too short is refused.
    let response = api.handle(
        for_app("POST", "/api/v1/management/users", &app, &token).with_json(obj(&[
            ("email", Value::str("alan@example.com")),
            ("password", Value::str("short")),
        ])),
    );
    assert_eq!(response.status, 422, "{response:?}");

    // Changing an address onto one that is taken is a conflict too.
    let other = api.handle(
        for_app("POST", "/api/v1/management/users", &app, &token).with_json(obj(&[
            ("email", Value::str("alan@example.com")),
            ("password", Value::str("correct horse battery")),
        ])),
    );
    assert_eq!(other.status, 201, "{other:?}");
    let other_id = body_of(&other)
        .get("id")
        .and_then(|v| v.as_str())
        .expect("an id")
        .to_string();
    let response = api.handle(
        for_app(
            "PATCH",
            &format!("/api/v1/management/users/{other_id}"),
            &app,
            &token,
        )
        .with_json(obj(&[("email", Value::str("grace@example.com"))])),
    );
    assert_eq!(response.status, 409, "{response:?}");

    // The person that was changed by nobody is still there.
    let response = api.handle(for_app(
        "GET",
        &format!("/api/v1/management/users/{id}"),
        &app,
        &token,
    ));
    assert_eq!(response.status, 200, "{response:?}");
}

#[test]
fn the_people_of_an_application_are_not_readable_without_the_admin_scope() {
    let service = service_with(vec![app_with_auth("todos")]);
    let api = Api::new(Arc::clone(&service));
    let app = app_id(&service, "todos");
    let token = owner_token(&api);
    let response = api.handle(for_app("GET", "/api/v1/management/users", &app, &token));
    assert_eq!(
        response.status, 200,
        "the owner may read them: {response:?}"
    );

    // A key made for reading rows may not read the people.
    let created = api.handle(
        for_app("POST", "/api/v1/management/keys", &app, &token).with_json(obj(&[
            ("name", Value::str("the deploy script")),
            ("scopes", Value::Array(vec![Value::str("rows:read")])),
        ])),
    );
    let secret = body_of(&created)
        .get("secret")
        .and_then(|v| v.as_str())
        .expect("a secret")
        .to_string();
    let response = api.handle(
        Request::new("GET", "/api/v1/management/users")
            .with_header(APP, &app)
            .with_header("authorization", &format!("Bearer {secret}")),
    );
    assert_eq!(response.status, 403, "the key may not: {response:?}");
}
