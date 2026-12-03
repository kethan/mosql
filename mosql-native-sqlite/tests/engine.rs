//! The engine over a real database.
//!
//! The unit tests inside the driver check the values on their way in and
//! out. This file checks the whole thing: the tables are made, a person
//! signs up, signs in, and the session that comes back is the one the
//! database says it is.
//!
//! The database here is a SQLite file, because a file needs no server.
//! The PostgreSQL and MySQL suites do the same against a container.

use std::sync::Arc;

use better_auth_core::auth::{Auth, AuthConfig};
use better_auth_core::http::Request;
use better_auth_core::routes;
use better_auth_core::store::AuthStore;
use mosql::Value;
use mosql_core::driver::SqlValue;
use mosql_native::{Database, SqlStore};
use mosql_native_sqlite::Sqlite;

/// The signing key. Long enough to be accepted, and the same every time.
const SECRET: &str = "0123456789abcdef0123456789abcdef0123456789";

/// The password the tests sign in with.
const PASSWORD: &str = "correct horse battery staple";

/// A directory of its own for one test.
fn directory(name: &str) -> std::path::PathBuf {
    let directory =
        std::env::temp_dir().join(format!("mosql-native-sqlite-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).expect("a directory");
    directory
}

/// The engine, over a database of its own, with the tables made.
fn engine(runtime: &tokio::runtime::Runtime, name: &str) -> Arc<Auth> {
    let file = directory(name)
        .join("auth.db")
        .to_string_lossy()
        .into_owned();
    let database = Arc::new(Sqlite::open(&file).expect("a database"));
    runtime
        .block_on(mosql_native::create_schema(database.as_ref()))
        .expect("a schema");
    let store = Arc::new(SqlStore::new(database));
    let mut config = AuthConfig::new("https://app.test", SECRET);
    // The scrypt cost is the one thing a test should not pay for.
    config.password_scrypt_n = 1024;
    Arc::new(Auth::new(store, config))
}

/// The body of a sign-up.
fn sign_up_body(email: &str) -> Value {
    let mut body = mosql::Object::new();
    body.set("name", Value::str("Ada"));
    body.set("email", Value::str(email));
    body.set("password", Value::str(PASSWORD));
    Value::Object(body)
}

/// The body of a sign-in.
fn sign_in_body(email: &str) -> Value {
    let mut body = mosql::Object::new();
    body.set("email", Value::str(email));
    body.set("password", Value::str(PASSWORD));
    Value::Object(body)
}

/// The body of a response, as JSON.
fn body_of(response: &better_auth_core::http::Response) -> Value {
    mosql::parse_json(&String::from_utf8_lossy(&response.body)).unwrap_or(Value::Null)
}

/// The `set-auth-token` header of a response.
fn token_of(response: &better_auth_core::http::Response) -> Option<String> {
    response
        .headers
        .iter()
        .find(|(name, _)| name == "set-auth-token")
        .map(|(_, value)| value.to_string())
}

#[test]
fn a_person_signs_up_and_signs_in() {
    let runtime = mosql_native::runtime().expect("a runtime");
    let auth = engine(&runtime, "signup");

    // ---- the sign-up ---------------------------------------------------
    let request =
        Request::new("POST", "/api/auth/sign-up/email").with_json(sign_up_body("ada@example.com"));
    let response = runtime
        .block_on(routes::route(auth.clone(), request))
        .expect("a response");
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let json = body_of(&response);
    let user = json.get("user").cloned().unwrap_or(Value::Null);
    assert_eq!(
        user.get("email").and_then(Value::as_str),
        Some("ada@example.com"),
        "{user:?}"
    );
    assert!(user.get("id").is_some(), "the user has an id: {user:?}");

    // ---- and the sign-in ------------------------------------------------
    let request =
        Request::new("POST", "/api/auth/sign-in/email").with_json(sign_in_body("ada@example.com"));
    let response = runtime
        .block_on(routes::route(auth.clone(), request))
        .expect("a response");
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let token = token_of(&response).expect("a session token");

    // ---- and the session is the one the database holds -----------------
    let request = Request::new("GET", "/api/auth/get-session")
        .with_header("Authorization", &format!("Bearer {token}"));
    let response = runtime
        .block_on(routes::route(auth.clone(), request))
        .expect("a response");
    assert_eq!(response.status, 200);
    let json = body_of(&response);
    let user = json.get("user").cloned().unwrap_or(Value::Null);
    assert_eq!(
        user.get("email").and_then(Value::as_str),
        Some("ada@example.com"),
        "{user:?}"
    );
}

#[test]
fn a_wrong_password_is_refused() {
    let runtime = mosql_native::runtime().expect("a runtime");
    let auth = engine(&runtime, "wrong-password");

    let request =
        Request::new("POST", "/api/auth/sign-up/email").with_json(sign_up_body("ada@example.com"));
    let response = runtime
        .block_on(routes::route(auth.clone(), request))
        .expect("a response");
    assert_eq!(response.status, 200);

    let mut body = mosql::Object::new();
    body.set("email", Value::str("ada@example.com"));
    body.set("password", Value::str("not the password"));
    let request = Request::new("POST", "/api/auth/sign-in/email").with_json(Value::Object(body));
    let response = runtime
        .block_on(routes::route(auth.clone(), request))
        .expect("a response");
    assert_eq!(response.status, 401);
}

#[test]
fn the_records_are_in_the_database() {
    let runtime = mosql_native::runtime().expect("a runtime");
    let file = directory("records")
        .join("auth.db")
        .to_string_lossy()
        .into_owned();
    let database = Arc::new(Sqlite::open(&file).expect("a database"));
    runtime
        .block_on(mosql_native::create_schema(database.as_ref()))
        .expect("a schema");
    let store = Arc::new(SqlStore::new(database.clone()));
    let mut config = AuthConfig::new("https://app.test", SECRET);
    config.password_scrypt_n = 1024;
    let auth = Arc::new(Auth::new(store.clone(), config));

    let request =
        Request::new("POST", "/api/auth/sign-up/email").with_json(sign_up_body("ada@example.com"));
    let response = runtime
        .block_on(routes::route(auth.clone(), request))
        .expect("a response");
    assert_eq!(response.status, 200);

    // The store is the same one the engine wrote through.
    let count = runtime.block_on(store.count("user", &[])).expect("a count");
    assert_eq!(count, 1, "one user is in the database");

    // And the database can be read by somebody else entirely.
    let again = runtime
        .block_on(database.execute("SELECT COUNT(*) FROM \"user\"", &[]))
        .expect("a count");
    assert_eq!(again.rows.len(), 1);
    assert_eq!(again.rows[0][0], SqlValue::Int(1));
}

#[test]
fn many_sign_ups_are_served_at_once() {
    // The pool is the point: every one of these takes a connection of
    // its own, and none of them waits for the others.
    let runtime = mosql_native::runtime().expect("a runtime");
    let file = directory("concurrent")
        .join("auth.db")
        .to_string_lossy()
        .into_owned();
    let database = Arc::new(Sqlite::open(&file).expect("a database"));
    runtime
        .block_on(mosql_native::create_schema(database.as_ref()))
        .expect("a schema");
    let store = Arc::new(SqlStore::new(database));

    let mut handles = Vec::new();
    for index in 0..8 {
        let store = store.clone();
        handles.push(runtime.spawn(async move {
            let mut record = mosql::Object::new();
            record.set("email", mosql::Value::str(format!("a{index}@example.com")));
            record.set("name", mosql::Value::str(format!("A{index}")));
            store.create("user", record).await
        }));
    }
    for handle in handles {
        let created = runtime
            .block_on(handle)
            .expect("the task")
            .expect("a create");
        assert!(created.get("id").is_some());
    }
    let count = runtime.block_on(store.count("user", &[])).expect("a count");
    assert_eq!(count, 8);
}
