//! The server: the engine's HTTP face, over a socket.
//!
//! The routes are the engine's own — every route in
//! `better_auth_core::routes` — with a small blob API beside them when a
//! directory of blobs was named. The socket handling is the platform
//! crate's, which is the same server the platform binary uses.

use std::sync::Arc;

use better_auth_core::auth::Auth;
use better_auth_core::http::{Request, Response};
use better_auth_core::routes;
use mosql::Value;

use crate::blob::Blobs;

/// Where the blob API lives.
pub const BLOB_PREFIX: &str = "/api/blob/";

/// The engine, and what it was built with.
pub struct Engine {
    /// The authentication engine.
    pub auth: Arc<Auth>,
    /// The blob store, when the deployment named one.
    pub blobs: Option<Blobs>,
}

impl Engine {
    /// Answer one request.
    pub async fn handle(&self, request: Request) -> Response {
        if request.path.starts_with(BLOB_PREFIX) {
            return match &self.blobs {
                Some(blobs) => blob(blobs, &request).await,
                None => Response::json(
                    404,
                    &error_value("NOT_FOUND", "this server has no blob store"),
                ),
            };
        }
        routes::route(self.auth.clone(), request).await
    }

    /// The keys in the blob store, if there is one.
    pub fn list_blobs(&self, prefix: &str) -> Option<Vec<String>> {
        self.blobs
            .as_ref()
            .and_then(|blobs| blobs.list(prefix).ok())
    }
}

/// The blob routes.
async fn blob(blobs: &Blobs, request: &Request) -> Response {
    // The store itself, with no key: the list of what is in it.
    if request.path.trim_end_matches('/') == BLOB_PREFIX.trim_end_matches('/') {
        return match blobs.list("") {
            Ok(keys) => {
                let mut value = mosql::Object::new();
                value.set(
                    "keys",
                    Value::Array(keys.into_iter().map(Value::str).collect()),
                );
                Response::json(200, &Value::Object(value))
            }
            Err(error) => Response::json(500, &error_value("BLOB_FAILED", &error.message)),
        };
    }
    let Some(key) = key_of(&request.path) else {
        return Response::json(404, &error_value("NOT_FOUND", "no blob was named"));
    };
    match request.method.as_str() {
        "GET" => match blobs.get(key) {
            Ok(Some(body)) => {
                let mut response = Response {
                    status: 200,
                    headers: Vec::new(),
                    body,
                };
                response
                    .headers
                    .push(("content-type".into(), "application/octet-stream".into()));
                response
            }
            Ok(None) => Response::json(404, &error_value("NOT_FOUND", "no such blob")),
            Err(error) => Response::json(500, &error_value("BLOB_FAILED", &error.message)),
        },
        "PUT" | "POST" => match blobs.put(key, &request.body) {
            Ok(()) => {
                let mut value = mosql::Object::new();
                value.set("key", Value::str(key));
                value.set("size", Value::Int(request.body.len() as i64));
                Response::json(201, &Value::Object(value))
            }
            Err(error) => Response::json(500, &error_value("BLOB_FAILED", &error.message)),
        },
        "DELETE" => match blobs.delete(key) {
            Ok(()) => {
                let mut value = mosql::Object::new();
                value.set("key", Value::str(key));
                value.set("deleted", Value::Bool(true));
                Response::json(200, &Value::Object(value))
            }
            Err(error) => Response::json(500, &error_value("BLOB_FAILED", &error.message)),
        },
        _ => Response::json(
            405,
            &error_value("METHOD_NOT_ALLOWED", "blobs take GET, PUT and DELETE"),
        ),
    }
}

/// The key a path names, if it names one.
pub fn key_of(path: &str) -> Option<&str> {
    path.strip_prefix(BLOB_PREFIX)
        .map(|key| key.trim_end_matches('/'))
        .filter(|key| !key.is_empty())
}

/// The failure shape every route uses.
fn error_value(code: &str, message: &str) -> Value {
    let mut value = mosql::Object::new();
    value.set("code", Value::str(code));
    value.set("message", Value::str(message));
    Value::Object(value)
}
