//! The engine over a real MySQL, and over a real MariaDB.
//!
//! Both databases are the real thing: a container, started by
//! Testcontainers, reached over the wire by the same driver the binary
//! uses. The tables are made by the engine's own schema, and the
//! statements are the ones the engine writes.
//!
//! The tests need Docker. Where there is none, they say so and stop,
//! rather than failing for a reason that has nothing to do with the
//! code.

use std::sync::Arc;

use better_auth_core::auth::{Auth, AuthConfig};
use better_auth_core::http::Request;
use better_auth_core::routes;
use better_auth_core::store::AuthStore;
use mosql::Value;
use mosql_native::SqlStore;
use mosql_native_mysql::MySql;
use testcontainers::core::{ContainerAsync, Image};
use testcontainers::runners::AsyncRunner;
use testcontainers_modules::mariadb::Mariadb;
use testcontainers_modules::mysql::Mysql;

/// The signing key.
const SECRET: &str = "0123456789abcdef0123456789abcdef0123456789";

/// The password the tests sign in with.
const PASSWORD: &str = "correct horse battery staple";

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

/// The engine, over a database in a container, with the tables made.
///
/// The container is borrowed, not taken: a container that is dropped is
/// stopped, and a stopped container is not a database.
async fn engine<I: Image>(container: &ContainerAsync<I>) -> Option<(Arc<Auth>, Arc<SqlStore>)> {
    let host = container.get_host().await.expect("the container's host");
    let port = container
        .get_host_port_ipv4(3306)
        .await
        .expect("the container's port");
    let url = format!("mysql://root@{host}:{port}/test");
    // The pool is made here and the connections are made when they are
    // asked for, so there is nothing to wait for.
    let database = match MySql::connect(&url, 4) {
        Ok(database) => database,
        Err(error) => {
            eprintln!("the database could not be opened: {error}");
            return None;
        }
    };
    mosql_native::create_schema(&database)
        .await
        .expect("the tables are made");
    let store = Arc::new(SqlStore::new(Arc::new(database)));
    let mut config = AuthConfig::new("https://app.test", SECRET);
    config.password_scrypt_n = 1024;
    Some((Arc::new(Auth::new(store.clone(), config)), store))
}

/// Sign up, sign in, and read the session back.
async fn the_whole_flow(auth: &Arc<Auth>, store: &Arc<SqlStore>) {
    let request =
        Request::new("POST", "/api/auth/sign-up/email").with_json(sign_up_body("ada@example.com"));
    let response = routes::route(auth.clone(), request).await;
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

    // The row is in the database, not just in the answer.
    let count = store.count("user", &[]).await.expect("a count");
    assert_eq!(count, 1, "one user is in the database");

    let request =
        Request::new("POST", "/api/auth/sign-in/email").with_json(sign_in_body("ada@example.com"));
    let response = routes::route(auth.clone(), request).await;
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let token = token_of(&response).expect("a session token");

    let request = Request::new("GET", "/api/auth/get-session")
        .with_header("Authorization", &format!("Bearer {token}"));
    let response = routes::route(auth.clone(), request).await;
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
fn a_person_signs_up_and_signs_in_on_mysql() {
    let runtime = mosql_native::runtime().expect("a runtime");
    // Everything runs inside the runtime, the container included: a
    // container that is dropped outside a runtime panics in its own
    // destructor.
    runtime.block_on(async {
        let container = match Mysql::default().start().await {
            Ok(container) => container,
            Err(error) => {
                eprintln!("MySQL could not be started: {error}");
                return;
            }
        };
        let Some((auth, store)) = engine(&container).await else {
            return;
        };
        the_whole_flow(&auth, &store).await;
    });
}

#[test]
fn a_person_signs_up_and_signs_in_on_mariadb() {
    let runtime = mosql_native::runtime().expect("a runtime");
    runtime.block_on(async {
        let container = match Mariadb::default().start().await {
            Ok(container) => container,
            Err(error) => {
                eprintln!("MariaDB could not be started: {error}");
                return;
            }
        };
        let Some((auth, store)) = engine(&container).await else {
            return;
        };
        the_whole_flow(&auth, &store).await;
    });
}
