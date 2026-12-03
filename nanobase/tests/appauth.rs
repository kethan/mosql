//! An application's own people.
//!
//! An application has its own users, and they are the application's
//! business: the application decides what they may see, and the
//! platform keeps their identities.
//!
//! The token they get is the application's own. It is signed with the
//! application's secret and it names the application that issued it, so
//! another application refuses it and so does the platform — which is
//! the whole point of a separate token type.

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
///
/// Every app has its own database: the people of one application are
/// not the people of another, and a test that cannot see that is not
/// testing it.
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

/// An application with no authentication at all.
fn app_without_auth(name: &str) -> AppDoc {
    AppDoc::empty(name)
}

/// The owner's token: the platform's own credential.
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

/// A request for an application, with or without a credential.
fn request(method: &str, path: &str, app: &str, token: Option<&str>) -> Request {
    let req = Request::new(method, path).with_header(APP, app);
    match token {
        Some(token) => req.with_header("authorization", &format!("Bearer {token}")),
        None => req,
    }
}

/// The id of the application with this name.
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

/// A user of an application, and the token they were given.
fn signup(api: &Api, app: &str, email: &str, password: &str) -> (String, String) {
    let response = api.handle(
        request("POST", "/api/v1/auth/signup", app, None).with_json(obj(&[
            ("email", Value::str(email)),
            ("password", Value::str(password)),
        ])),
    );
    assert_eq!(
        response.status, 200,
        "the sign-up was accepted: {response:?}"
    );
    let body = body_of(&response);
    let token = body
        .get("token")
        .and_then(|v| v.as_str())
        .expect("a token")
        .to_string();
    let id = body
        .get("user")
        .and_then(|u| u.get("id"))
        .and_then(|v| v.as_str())
        .expect("an id")
        .to_string();
    (id, token)
}

#[test]
fn a_sign_up_makes_a_user_and_gives_a_token() {
    let service = service_with(vec![app_with_auth("todos")]);
    let api = Api::new(Arc::clone(&service));
    let app = app_id(&service, "todos");

    let response = api.handle(
        request("POST", "/api/v1/auth/signup", &app, None).with_json(obj(&[
            ("email", Value::str("ada@example.com")),
            ("password", Value::str("correct horse battery")),
        ])),
    );
    assert_eq!(
        response.status, 200,
        "the sign-up was accepted: {response:?}"
    );
    let body = body_of(&response);
    let token = body.get("token").and_then(|v| v.as_str()).expect("a token");
    assert!(!token.is_empty(), "the token is not empty");
    let user = body.get("user").expect("the user");
    assert_eq!(
        user.get("email").and_then(|v| v.as_str()),
        Some("ada@example.com")
    );
    assert_eq!(user.get("role").and_then(|v| v.as_str()), Some("user"));
    // And the hash is not in the answer.
    assert!(user.get("password").is_none(), "the hash is not public");
    assert!(
        !String::from_utf8_lossy(&response.body).contains("correct horse battery"),
        "the password is not in the answer"
    );
}

#[test]
fn a_sign_in_gives_a_token_and_a_wrong_password_does_not() {
    let service = service_with(vec![app_with_auth("todos")]);
    let api = Api::new(Arc::clone(&service));
    let app = app_id(&service, "todos");
    signup(&api, &app, "ada@example.com", "correct horse battery");

    let response = api.handle(
        request("POST", "/api/v1/auth/login", &app, None).with_json(obj(&[
            ("email", Value::str("ada@example.com")),
            ("password", Value::str("correct horse battery")),
        ])),
    );
    assert_eq!(
        response.status, 200,
        "the sign-in was accepted: {response:?}"
    );
    assert!(
        body_of(&response).get("token").is_some(),
        "there is a token"
    );

    // The wrong password is refused — and so is an address that is not
    // there, in the same words. A stranger must not learn which
    // addresses are real.
    let response = api.handle(
        request("POST", "/api/v1/auth/login", &app, None).with_json(obj(&[
            ("email", Value::str("ada@example.com")),
            ("password", Value::str("wrong")),
        ])),
    );
    assert_eq!(response.status, 401, "the wrong password is refused");
    let refused = body_of(&response);
    let response = api.handle(
        request("POST", "/api/v1/auth/login", &app, None).with_json(obj(&[
            ("email", Value::str("nobody@example.com")),
            ("password", Value::str("correct horse battery")),
        ])),
    );
    assert_eq!(response.status, 401, "an unknown address is refused");
    let unknown = body_of(&response);
    assert_eq!(
        refused.get("message").and_then(|v| v.as_str()),
        unknown.get("message").and_then(|v| v.as_str()),
        "the two refusals are the same refusal"
    );
}

#[test]
fn the_same_address_may_only_be_taken_once() {
    let service = service_with(vec![app_with_auth("todos")]);
    let api = Api::new(Arc::clone(&service));
    let app = app_id(&service, "todos");
    signup(&api, &app, "ada@example.com", "correct horse battery");

    let response = api.handle(
        request("POST", "/api/v1/auth/signup", &app, None).with_json(obj(&[
            ("email", Value::str("ADA@example.com")),
            ("password", Value::str("another one entirely")),
        ])),
    );
    assert_eq!(response.status, 409, "the address is taken: {response:?}");
}

#[test]
fn a_token_of_one_application_is_refused_by_another() {
    let service = service_with(vec![app_with_auth("todos"), app_with_auth("notes")]);
    let api = Api::new(Arc::clone(&service));
    let todos = app_id(&service, "todos");
    let notes = app_id(&service, "notes");
    let (_, token) = signup(&api, &todos, "ada@example.com", "correct horse battery");

    // Another application refuses it.
    let response = api.handle(request("GET", "/api/v1/todos", &notes, Some(&token)));
    assert_eq!(response.status, 401, "another app refuses it: {response:?}");

    // And the application that issued it accepts it.
    let response = api.handle(request("GET", "/api/v1/auth/me", &todos, Some(&token)));
    assert_eq!(response.status, 200, "its own app accepts it: {response:?}");
    let body = body_of(&response);
    assert_eq!(
        body.get("user")
            .and_then(|u| u.get("email"))
            .and_then(|v| v.as_str()),
        Some("ada@example.com")
    );
}

#[test]
fn a_token_of_an_application_is_refused_by_the_platform() {
    let service = service_with(vec![app_with_auth("todos")]);
    let api = Api::new(Arc::clone(&service));
    let app = app_id(&service, "todos");
    let (_, token) = signup(&api, &app, "ada@example.com", "correct horse battery");

    // The platform's own surfaces are not the application's to give.
    for path in ["/api/apps", "/api/v1/platform/apps"] {
        let response = api.handle(
            Request::new("GET", path).with_header("authorization", &format!("Bearer {token}")),
        );
        assert!(
            response.status == 401 || response.status == 403,
            "the platform refuses it: {path} answered {response:?}"
        );
    }

    // And the management surface, which is about the application
    // itself, refuses it too.
    let response = api.handle(request(
        "GET",
        "/api/v1/management/config",
        &app,
        Some(&token),
    ));
    assert_eq!(response.status, 401, "the management surface refuses it");
}

#[test]
fn the_users_are_not_readable_through_the_row_api() {
    let service = service_with(vec![app_with_auth("todos")]);
    let api = Api::new(Arc::clone(&service));
    let app = app_id(&service, "todos");
    let owner = owner_token(&api);
    signup(&api, &app, "ada@example.com", "correct horse battery");

    // The collection the users live in is internal: it is not one of the
    // application's collections, and the row routes refuse it — for the
    // owner as much as for anybody else.
    let response = api.handle(request(
        "GET",
        "/api/v1/_nanobase_users",
        &app,
        Some(&owner),
    ));
    assert_eq!(
        response.status, 404,
        "the collection is not there: {response:?}"
    );

    // And for the application's own user, who is not the owner either.
    let (_, user_token) = signup(&api, &app, "grace@example.com", "correct horse battery");
    let response = api.handle(request(
        "GET",
        "/api/v1/_nanobase_users",
        &app,
        Some(&user_token),
    ));
    assert_eq!(
        response.status, 404,
        "the collection is not there: {response:?}"
    );
}

#[test]
fn an_application_without_a_password_does_not_sign_anybody_in() {
    let service = service_with(vec![app_without_auth("notes")]);
    let api = Api::new(Arc::clone(&service));
    let app = app_id(&service, "notes");

    let response = api.handle(
        request("POST", "/api/v1/auth/signup", &app, None).with_json(obj(&[
            ("email", Value::str("ada@example.com")),
            ("password", Value::str("correct horse battery")),
        ])),
    );
    assert_eq!(response.status, 403, "the sign-up is refused: {response:?}");
    let response = api.handle(
        request("POST", "/api/v1/auth/login", &app, None).with_json(obj(&[
            ("email", Value::str("ada@example.com")),
            ("password", Value::str("correct horse battery")),
        ])),
    );
    assert_eq!(response.status, 403, "the sign-in is refused: {response:?}");
}

#[test]
fn the_users_are_judged_by_the_applications_own_rules() {
    let service = service_with(vec![app_with_auth("todos")]);
    let api = Api::new(Arc::clone(&service));
    let app = app_id(&service, "todos");
    let owner = owner_token(&api);
    let (_, token) = signup(&api, &app, "ada@example.com", "correct horse battery");

    // The application's own rules decide what a user may do. The
    // owner is above them; a user is not.
    let rules = r#"[{"id":"users","permissions":["user:*:list","user:*:view"]}]"#;
    let response = api.handle(
        request("PUT", "/api/v1/management/config", &app, Some(&owner)).with_json(obj(&[(
            "acl",
            obj(&[
                ("enabled", Value::Bool(true)),
                ("rules", mosql::parse_json(rules).unwrap()),
            ]),
        )])),
    );
    assert_eq!(response.status, 200, "the rules are in force: {response:?}");

    // The owner may read the rows: the owner wrote the rules.
    let response = api.handle(
        request("POST", "/api/v1/todos", &app, Some(&owner))
            .with_json(obj(&[("title", Value::str("a row"))])),
    );
    assert_eq!(response.status, 201, "the row went in: {response:?}");

    // The application's own user may read them too — the rule says so.
    let response = api.handle(request("GET", "/api/v1/todos", &app, Some(&token)));
    assert_eq!(response.status, 200, "the user may read them: {response:?}");
    let body = body_of(&response);
    assert_eq!(
        body.get("total").and_then(|v| v.as_f64()).map(|n| n as i64),
        Some(1),
        "and there is one: {body:?}"
    );

    // But the user may not write: the rule does not say so, and
    // nothing matching means denied.
    let response = api.handle(
        request("POST", "/api/v1/todos", &app, Some(&token))
            .with_json(obj(&[("title", Value::str("another row"))])),
    );
    assert_eq!(response.status, 403, "the user may not write: {response:?}");
}
