//! The engine, and the two routes it serves.
//!
//! The Worker serves the authentication API — every route in
//! `better_auth_core::routes` — and, when a bucket is bound, a small blob
//! API beside it. Both are ordinary HTTP: the host hands over a request,
//! the engine answers.
//!
//! The configuration comes from the host too, because a Worker has no
//! environment of its own: the base URL, the signing key and the allowed
//! origins are whatever the deployment says they are.

use std::sync::Arc;

use better_auth_core::auth::{Auth, AuthConfig};
use better_auth_core::http::{Request, Response};
use better_auth_core::routes;
use better_auth_core::store::AuthStore;
use mosql::Value;
use nanobase::httpclient::AsyncHttpClient;

use crate::blob::{key_of, Blobs, PREFIX as BLOB_PREFIX};
use crate::bus::Bus;
use crate::cache::{Backend, CachedStore};
use crate::config::{Blobs as BlobStore, Cache, Config, Database};
use crate::db::DbStore;
use crate::fetch::FetchClient;
use crate::redis::Redis;
use crate::webhooks::Webhooks;

/// The engine, and what it was built with.
pub struct Engine {
    /// The authentication engine.
    pub auth: Arc<Auth>,
    /// The blob adapter, when the deployment bound a bucket.
    pub blobs: Option<Blobs>,
    /// The webhooks the deployment named.
    pub webhooks: Webhooks,
    /// The key the sessions are signed with, and the one the host says
    /// itself with when it asks for a delivery.
    pub secret: Vec<u8>,
}

/// Build the engine from the host's configuration.
///
/// The configuration is a JSON object; see [`Config::parse`]. The three
/// capabilities it names are the three adapters the engine will use:
///
/// * the **database**, which is D1 or a serverless provider the engine
///   speaks to itself;
/// * the **cache**, which is KV, Redis, or nothing at all;
/// * the **bucket**, which is R2 or S3, or nothing at all.
///
/// A capability that is not there is simply not used: the authentication
/// routes work exactly the same with or without a cache, and the blob
/// routes answer 404 when there is no bucket.
pub fn build(config: &Value, bus: Bus) -> Result<Engine, String> {
    let config = Config::parse(config)?;
    let mut auth_config = AuthConfig::new(&config.base_url, config.secret.clone());
    auth_config.allowed_origins = config.allowed_origins.clone();
    auth_config.require_email_verification = config.require_email_verification;
    auth_config.allow_anonymous = config.allow_anonymous;
    if let Some(ttl) = config.access_ttl_secs {
        auth_config.access_ttl_secs = ttl;
    }
    if let Some(ttl) = config.refresh_ttl_secs {
        auth_config.refresh_ttl_secs = ttl;
    }

    // The database. D1 is the host's; a serverless provider is the
    // engine's own protocol, carried by the host's `fetch`.
    let database: Arc<dyn AuthStore> = match &config.database {
        Database::D1 { binding } => Arc::new(DbStore::d1(bus.clone(), binding)),
        Database::Serverless { url } => {
            if url.is_empty() {
                return Err("the database is a serverless one, but it has no url".to_string());
            }
            Arc::new(DbStore::serverless(bus.clone(), url)?)
        }
    };

    // The cache, if there is one.
    let store: Arc<dyn AuthStore> = match &config.cache {
        Cache::None => database,
        Cache::Kv { binding } => CachedStore::new(
            database,
            Backend::Kv {
                binding: binding.clone(),
            },
            bus.clone(),
        ),
        Cache::Redis { url } => {
            if url.is_empty() {
                return Err("the cache is redis, but it has no url".to_string());
            }
            let redis = Arc::new(Redis::new(bus.clone(), url)?);
            CachedStore::new(database, Backend::Redis(redis), bus.clone())
        }
    };

    let auth = Auth::new(store, auth_config).with_http(FetchClient::new(bus.clone()));

    // The bucket, if there is one.
    let blobs = match &config.blobs {
        BlobStore::None => None,
        BlobStore::R2 { binding } => Some(Blobs::new(bus.clone(), binding)),
        BlobStore::S3 { store } => Some(Blobs::new(bus.clone(), store)),
    };

    // The way out to the world: the host's `fetch`. The webhooks are
    // carried out through it, and so it is theirs.
    let client = FetchClient::new(bus.clone());
    Ok(Engine {
        auth: Arc::new(auth),
        blobs,
        webhooks: Webhooks::new(
            &config.webhooks,
            Arc::clone(&client) as Arc<dyn AsyncHttpClient>,
        ),
        secret: config.secret.clone(),
    })
}

/// The path the host asks for a delivery at.
///
/// The host decides *when* the news is carried — a queue, a trigger, a
/// scheduled task — and the Worker does the carrying: the payload is
/// signed here and sent through the host's `fetch`.
pub const WEBHOOK_PATH: &str = "/_nanobase/webhooks/deliver";

/// The path the deliveries are read at.
///
/// The same bounded log the server keeps: what was sent, and what the
/// receiver said.
pub const WEBHOOK_DELIVERIES_PATH: &str = "/_nanobase/webhooks/deliveries";

/// Answer one request.
pub async fn handle(engine: &Engine, request: Request) -> Response {
    if request.path == WEBHOOK_PATH {
        return webhook(engine, request).await;
    }
    if request.path == WEBHOOK_DELIVERIES_PATH {
        return webhook_deliveries(engine, request).await;
    }
    if request.path.starts_with(BLOB_PREFIX) {
        return match &engine.blobs {
            Some(blobs) => blob(blobs, &request).await,
            None => Response::json(
                404,
                &error_value("NOT_FOUND", "this deployment has no blob store"),
            ),
        };
    }
    routes::route(engine.auth.clone(), request).await
}

/// The delivery route.
///
/// The host is the only one who may ask for a delivery, and it says who
/// it is with the deployment's own key: a route that makes requests to
/// other servers is not one to leave open.
async fn webhook(engine: &Engine, request: Request) -> Response {
    if engine.webhooks.is_empty() {
        return Response::json(
            404,
            &error_value("NOT_FOUND", "this deployment has no webhooks"),
        );
    }
    if request.method != "POST" {
        return Response::json(
            405,
            &error_value("METHOD_NOT_ALLOWED", "a delivery is a POST"),
        );
    }
    let given = request.header("authorization").unwrap_or("");
    let wanted = format!("Bearer {}", String::from_utf8_lossy(&engine.secret));
    if given != wanted {
        return Response::json(
            401,
            &error_value("UNAUTHORIZED", "the token is not the deployment's"),
        );
    }
    let body = match request.json() {
        Ok(body) => body,
        Err(e) => {
            return Response::json(400, &error_value("INVALID_BODY", &e.message));
        }
    };
    // The event: either the name of one, or the method the change was
    // made by. The method is the platform's own word for a change to a
    // row — `db.insert:notes` — and the Worker knows it as the
    // platform knows it, so the same change is the same event here as
    // it is on a server.
    let event = match body.get("event").and_then(|v| v.as_str()) {
        Some(event) if !event.is_empty() => event.to_string(),
        _ => match body.get("method").and_then(|v| v.as_str()) {
            Some(method) => match nanobase::webhooks::event_name(method) {
                Some(event) => event.to_string(),
                None => {
                    return Response::json(
                        400,
                        &error_value(
                            "INVALID_BODY",
                            "the method is not one a change to a row is made by",
                        ),
                    );
                }
            },
            None => {
                return Response::json(400, &error_value("INVALID_BODY", "the body has no event"));
            }
        },
    };
    let app = body.get("app").and_then(|v| v.as_str()).unwrap_or("app");
    // The data: the row as it stands, or the data the change carried.
    let data = body
        .get("data")
        .or_else(|| body.get("record"))
        .cloned()
        .unwrap_or(Value::Null);
    let now = body
        .get("at")
        .and_then(|v| v.as_f64())
        .map(|n| n as i64)
        .unwrap_or(0);
    let deliveries = engine.webhooks.deliver(&event, app, &data, now).await;
    let mut out = mosql::Object::new();
    out.set(
        "items",
        Value::Array(
            deliveries
                .iter()
                .map(|delivery| delivery.to_value())
                .collect(),
        ),
    );
    out.set("total", Value::Int(deliveries.len() as i64));
    Response::json(200, &Value::Object(out))
}

/// The deliveries: what was sent, and what the receiver said.
///
/// The same bounded log the server keeps, and the same key: the host is
/// the only one who may read it.
async fn webhook_deliveries(engine: &Engine, request: Request) -> Response {
    if engine.webhooks.is_empty() {
        return Response::json(
            404,
            &error_value("NOT_FOUND", "this deployment has no webhooks"),
        );
    }
    if request.method != "GET" {
        return Response::json(
            405,
            &error_value("METHOD_NOT_ALLOWED", "the deliveries are read with a GET"),
        );
    }
    let given = request.header("authorization").unwrap_or("");
    let wanted = format!("Bearer {}", String::from_utf8_lossy(&engine.secret));
    if given != wanted {
        return Response::json(
            401,
            &error_value("UNAUTHORIZED", "the token is not the deployment's"),
        );
    }
    let items = engine.webhooks.log().list();
    let mut out = mosql::Object::new();
    out.set(
        "items",
        Value::Array(items.iter().map(|delivery| delivery.to_value()).collect()),
    );
    out.set("total", Value::Int(items.len() as i64));
    Response::json(200, &Value::Object(out))
}

/// The blob routes.
async fn blob(blobs: &Blobs, request: &Request) -> Response {
    let Some(key) = key_of(&request.path) else {
        return Response::json(404, &error_value("NOT_FOUND", "no blob was named"));
    };
    match request.method.as_str() {
        "GET" => match blobs.get(key).await {
            Ok(Some(blob)) => {
                let mut response = Response {
                    status: 200,
                    headers: Vec::new(),
                    body: blob.body,
                };
                response.headers.push((
                    "content-type".into(),
                    blob.content_type
                        .unwrap_or_else(|| "application/octet-stream".into()),
                ));
                response
            }
            Ok(None) => Response::json(404, &error_value("NOT_FOUND", "no such blob")),
            Err(message) => Response::json(502, &error_value("BLOB_FAILED", &message)),
        },
        "PUT" | "POST" => {
            let content_type = request.header("content-type").map(str::to_string);
            match blobs.put(key, &request.body, content_type.as_deref()).await {
                Ok(()) => {
                    let mut value = mosql::Object::new();
                    value.set("key", Value::str(key));
                    value.set("size", Value::Int(request.body.len() as i64));
                    Response::json(201, &Value::Object(value))
                }
                Err(message) => Response::json(502, &error_value("BLOB_FAILED", &message)),
            }
        }
        "DELETE" => match blobs.delete(key).await {
            Ok(()) => {
                let mut value = mosql::Object::new();
                value.set("key", Value::str(key));
                value.set("deleted", Value::Bool(true));
                Response::json(200, &Value::Object(value))
            }
            Err(message) => Response::json(502, &error_value("BLOB_FAILED", &message)),
        },
        _ => Response::json(
            405,
            &error_value("METHOD_NOT_ALLOWED", "blobs take GET, PUT and DELETE"),
        ),
    }
}

/// The failure shape every route uses.
fn error_value(code: &str, message: &str) -> Value {
    let mut value = mosql::Object::new();
    value.set("code", Value::str(code));
    value.set("message", Value::str(message));
    Value::Object(value)
}

/// Read a request from the host's JSON.
pub fn parse_request(value: &Value) -> Result<Request, String> {
    let method = value
        .get("method")
        .and_then(|v| v.as_str())
        .unwrap_or("GET")
        .to_ascii_uppercase();
    let path = value
        .get("path")
        .and_then(|v| v.as_str())
        .ok_or("the request has no path")?;
    let path = better_auth_core::http::percent_decode(path);
    let mut query = Vec::new();
    if let Some(items) = value.get("query").and_then(|v| v.as_array()) {
        for item in items {
            if let Some(pair) = item.as_array() {
                if let (Some(name), Some(val)) = (pair.first(), pair.get(1)) {
                    query.push((
                        name.as_str().unwrap_or_default().to_string(),
                        val.as_str().unwrap_or_default().to_string(),
                    ));
                }
            }
        }
    }
    let mut headers = Vec::new();
    if let Some(items) = value.get("headers").and_then(|v| v.as_array()) {
        for item in items {
            if let Some(pair) = item.as_array() {
                if let (Some(name), Some(val)) = (pair.first(), pair.get(1)) {
                    headers.push((
                        name.as_str().unwrap_or_default().to_ascii_lowercase(),
                        val.as_str().unwrap_or_default().to_string(),
                    ));
                }
            }
        }
    }
    let body = value
        .get("body")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .as_bytes()
        .to_vec();
    let remote = value
        .get("remote")
        .and_then(|v| v.as_str())
        .and_then(|text| text.parse().ok())
        .unwrap_or_else(|| "0.0.0.0:0".parse().expect("a socket address"));
    Ok(Request {
        method,
        path,
        query,
        headers,
        body,
        remote,
    })
}

/// Write a response as the host's JSON.
pub fn encode_response(response: &Response) -> Value {
    let mut value = mosql::Object::new();
    value.set("status", Value::Int(response.status as i64));
    let headers = response
        .headers
        .iter()
        .map(|(name, val)| Value::Array(vec![Value::str(name), Value::str(val)]))
        .collect();
    value.set("headers", Value::Array(headers));
    value.set(
        "body",
        Value::str(String::from_utf8_lossy(&response.body).into_owned()),
    );
    Value::Object(value)
}
