//! The engine over a real PostgreSQL.
//!
//! The database here is the real thing: a PostgreSQL in a container,
//! started by Testcontainers, reached over the wire by the same driver
//! the binary uses. Nothing about the engine is stubbed: the tables are
//! made by the engine's own schema, and the statements are the ones the
//! engine writes.
//!
//! The test needs Docker. Where there is none, it says so and stops,
//! rather than failing for a reason that has nothing to do with the
//! code.

use std::sync::Arc;

use better_auth_core::auth::{Auth, AuthConfig};
use better_auth_core::http::Request;
use better_auth_core::routes;
use better_auth_core::store::AuthStore;
use mosql::Value;
use mosql_native::SqlStore;
use mosql_native_postgres::Postgres;
use testcontainers::core::{ContainerAsync, Image};
use testcontainers::runners::AsyncRunner;
use testcontainers_modules::postgres::Postgres as PostgresImage;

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

/// The engine, over a PostgreSQL in a container.
///
/// The container is borrowed, not taken: a container that is dropped is
/// stopped, and a stopped container is not a database.
async fn engine<I: Image>(container: &ContainerAsync<I>) -> Option<(Arc<Auth>, Arc<SqlStore>)> {
    let host = container.get_host().await.expect("the container's host");
    let port = container
        .get_host_port_ipv4(5432)
        .await
        .expect("the container's port");
    let url = format!("postgres://postgres:postgres@{host}:{port}/postgres");
    let database = match Postgres::connect(&url, 4).await {
        Ok(database) => database,
        Err(error) => {
            eprintln!("PostgreSQL could not be reached: {error}");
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

#[test]
fn a_person_signs_up_and_signs_in() {
    let runtime = mosql_native::runtime().expect("a runtime");
    // Everything runs inside the runtime, the container included: a
    // container that is dropped outside a runtime panics in its own
    // destructor.
    runtime.block_on(async {
        let container = match PostgresImage::default().start().await {
            Ok(container) => container,
            Err(error) => {
                eprintln!("PostgreSQL could not be started: {error}");
                return;
            }
        };
        let Some((auth, store)) = engine(&container).await else {
            return;
        };

        // ---- the sign-up -----------------------------------------------
        let request = Request::new("POST", "/api/auth/sign-up/email")
            .with_json(sign_up_body("ada@example.com"));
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

        // ---- the row is in PostgreSQL ---------------------------------
        let count = store.count("user", &[]).await.expect("a count");
        assert_eq!(count, 1, "one user is in the database");

        // ---- and the sign-in -------------------------------------------
        let request = Request::new("POST", "/api/auth/sign-in/email")
            .with_json(sign_in_body("ada@example.com"));
        let response = routes::route(auth.clone(), request).await;
        assert_eq!(
            response.status,
            200,
            "{}",
            String::from_utf8_lossy(&response.body)
        );
        let token = token_of(&response).expect("a session token");

        // ---- and the session is the one the database holds -------------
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
    });
}

#[test]
fn the_statements_are_postgresqls() {
    let runtime = mosql_native::runtime().expect("a runtime");
    runtime.block_on(async {
        let container = match PostgresImage::default().start().await {
            Ok(container) => container,
            Err(error) => {
                eprintln!("PostgreSQL could not be started: {error}");
                return;
            }
        };
        let Some((_auth, store)) = engine(&container).await else {
            return;
        };
        // The engine quotes identifiers with double quotes and numbers its
        // parameters with `$1`, and PostgreSQL is the dialect that says
        // so.
        let found = store
            .find_one(
                "user",
                &[better_auth_core::store::WhereClause::eq(
                    "email",
                    Value::str("nobody@example.com"),
                )],
            )
            .await
            .expect("a find");
        assert!(found.is_none(), "there is no such user");
    });
}
