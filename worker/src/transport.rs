//! The database transport, over the host's `fetch`.
//!
//! A serverless database is reached over HTTP, and in a Worker the only
//! way to make an HTTP request is the host's `fetch`. So the engine asks
//! the host to make the request, and reads the answer back.
//!
//! This is the same seam as everything else in the Worker: the engine
//! asks, the host does, the answer comes back. What is different here is
//! that the *protocol* is the engine's — the request body is libSQL's
//! pipeline, or Neon's `/sql`, or Vitess' `Execute` — and the host only
//! carries it.

use mosql::Value;
use mosql_core::driver::{DbError, HttpTransport};

use crate::bus::Bus;

/// A transport that hands the request to the host.
pub struct BusTransport {
    bus: Bus,
}

impl BusTransport {
    /// A transport that asks the host to make its requests.
    pub fn new(bus: Bus) -> BusTransport {
        BusTransport { bus }
    }

    /// Make the request, and read the whole answer.
    async fn post(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        body: String,
    ) -> Result<(u16, String, Vec<(String, String)>), DbError> {
        let mut op = mosql::Object::new();
        op.set("kind", Value::str("fetch"));
        op.set("method", Value::str("POST"));
        op.set("url", Value::str(url));
        let headers = headers
            .iter()
            .map(|(name, value)| Value::Array(vec![Value::str(*name), Value::str(*value)]))
            .collect();
        op.set("headers", Value::Array(headers));
        op.set("body", Value::str(body));
        let answer = self
            .bus
            .call(Value::Object(op))
            .await
            .map_err(DbError::new)?;
        if let Some(message) = answer.get("error").and_then(|v| v.as_str()) {
            return Err(DbError::new(message.to_string()));
        }
        let status = answer
            .get("status")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0)
            .max(0.0) as u16;
        let body = answer
            .get("body")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let headers = answer
            .get("headers")
            .and_then(|v| v.as_array())
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| {
                        let pair = item.as_array()?;
                        let name = pair.first()?.as_str()?.to_string();
                        let value = pair.get(1)?.as_str()?.to_string();
                        Some((name, value))
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok((status, body, headers))
    }
}

impl HttpTransport for BusTransport {
    async fn post_json(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        body: String,
    ) -> Result<(u16, String), DbError> {
        let (status, body, _) = self.post(url, headers, body).await?;
        Ok((status, body))
    }

    async fn post_json_with_headers(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        body: String,
    ) -> Result<(u16, String, Vec<(String, String)>), DbError> {
        self.post(url, headers, body).await
    }
}
