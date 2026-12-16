//! Blobs, over R2.
//!
//! R2 is optional. When the deployment binds a bucket, the Worker keeps
//! arbitrary bodies there and serves them at `/api/blob/<key>`. Nothing
//! else in the engine depends on it: the authentication routes work
//! exactly the same with or without a bucket.
//!
//! The bucket is reached through the host, the same way the database is:
//! the engine asks, the host does, the answer comes back.
//!
//! # The body is base64
//!
//! A blob is bytes, and the line between the engine and the host is
//! JSON — which is text. So the body travels as base64, in both
//! directions: a byte that is not a character has to survive the trip
//! unchanged, and a body of arbitrary bytes is exactly what a blob
//! store is for.

use mosql::Value;
use mosql_core::driver::encoding::{base64_decode, base64_encode};

use crate::bus::Bus;

/// Where the blob routes live.
pub const PREFIX: &str = "/api/blob/";

/// The encoding the body travels in.
///
/// The host is told which encoding it is looking at, so that a host
/// that speaks another one can say so rather than guess.
pub const ENCODING: &str = "base64";

/// The blob adapter.
pub struct Blobs {
    bus: Bus,
    /// The name of the store on the host.
    ///
    /// The engine does not know whether the store behind it is an R2
    /// bucket or an S3 one; the host does, and the name is how the host
    /// is told which to use.
    store: String,
}

/// What a blob is: its body, and what kind of thing it is.
#[derive(Debug, Clone)]
pub struct Blob {
    pub body: Vec<u8>,
    pub content_type: Option<String>,
}

impl Blobs {
    /// An adapter that asks the host to reach the store.
    pub fn new(bus: Bus, store: impl Into<String>) -> Blobs {
        Blobs {
            bus,
            store: store.into(),
        }
    }

    /// Read a blob.
    pub async fn get(&self, key: &str) -> Result<Option<Blob>, String> {
        let mut op = mosql::Object::new();
        op.set("kind", Value::str("blobGet"));
        op.set("store", Value::str(&self.store));
        op.set("key", Value::str(key));
        let answer = self.bus.call(Value::Object(op)).await?;
        if let Some(message) = answer.get("error").and_then(|v| v.as_str()) {
            return Err(message.to_string());
        }
        let Some(body) = answer.get("body").and_then(|v| v.as_str()) else {
            return Ok(None);
        };
        let bytes = base64_decode(body)
            .map_err(|error| format!("the blob that came back is not base64: {error}"))?;
        Ok(Some(Blob {
            body: bytes,
            content_type: answer
                .get("contentType")
                .and_then(|v| v.as_str())
                .map(str::to_string),
        }))
    }

    /// Write a blob.
    pub async fn put(
        &self,
        key: &str,
        body: &[u8],
        content_type: Option<&str>,
    ) -> Result<(), String> {
        let mut op = mosql::Object::new();
        op.set("kind", Value::str("blobPut"));
        op.set("store", Value::str(&self.store));
        op.set("key", Value::str(key));
        op.set("body", Value::str(base64_encode(body)));
        op.set("encoding", Value::str(ENCODING));
        if let Some(content_type) = content_type {
            op.set("contentType", Value::str(content_type));
        }
        let answer = self.bus.call(Value::Object(op)).await?;
        if let Some(message) = answer.get("error").and_then(|v| v.as_str()) {
            return Err(message.to_string());
        }
        Ok(())
    }

    /// Remove a blob.
    pub async fn delete(&self, key: &str) -> Result<(), String> {
        let mut op = mosql::Object::new();
        op.set("kind", Value::str("blobDelete"));
        op.set("store", Value::str(&self.store));
        op.set("key", Value::str(key));
        let answer = self.bus.call(Value::Object(op)).await?;
        if let Some(message) = answer.get("error").and_then(|v| v.as_str()) {
            return Err(message.to_string());
        }
        Ok(())
    }

    /// The keys under a prefix.
    pub async fn list(&self, prefix: &str) -> Result<Vec<String>, String> {
        let mut op = mosql::Object::new();
        op.set("kind", Value::str("blobList"));
        op.set("store", Value::str(&self.store));
        op.set("prefix", Value::str(prefix));
        let answer = self.bus.call(Value::Object(op)).await?;
        if let Some(message) = answer.get("error").and_then(|v| v.as_str()) {
            return Err(message.to_string());
        }
        Ok(answer
            .get("keys")
            .and_then(|v| v.as_array())
            .map(|items| {
                items
                    .iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default())
    }
}

/// The key a blob route names, if the path is one.
pub fn key_of(path: &str) -> Option<&str> {
    path.strip_prefix(PREFIX)
        .map(|key| key.trim_end_matches('/'))
        .filter(|key| !key.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::Future;
    use std::pin::Pin;
    use std::task::{Context, Poll};

    /// The body the tests write: bytes that are not characters.
    const BODY: &[u8] = &[0u8, 1, 127, 128, 255, b'a', b'\n', 0];

    /// Poll a future once, by hand.
    fn poll<T, F>(future: Pin<&mut F>) -> Poll<T>
    where
        F: Future<Output = T>,
    {
        let mut context = Context::from_waker(std::task::Waker::noop());
        future.poll(&mut context)
    }

    #[test]
    fn a_body_travels_as_base64() {
        let bus = Bus::new();
        let blobs = Blobs::new(bus.clone(), "BUCKET");
        let mut future = Box::pin(blobs.put("a/binary", BODY, Some("application/octet-stream")));
        assert!(poll(future.as_mut()).is_pending());
        let question = bus.take_asked().expect("a question");
        assert_eq!(
            question.get("kind").and_then(Value::as_str),
            Some("blobPut")
        );
        assert_eq!(
            question.get("encoding").and_then(Value::as_str),
            Some(ENCODING)
        );
        let body = question
            .get("body")
            .and_then(Value::as_str)
            .expect("the body");
        assert!(body.is_ascii(), "the body is text: {body}");
        assert_eq!(base64_decode(body).expect("the body"), BODY.to_vec());
        // And the host's answer ends the wait.
        bus.deliver(Value::Object(mosql::Object::new()))
            .expect("the answer");
        assert!(poll(future.as_mut()).is_ready());
    }

    #[test]
    fn a_body_comes_back_as_bytes() {
        let bus = Bus::new();
        let blobs = Blobs::new(bus.clone(), "BUCKET");
        let mut future = Box::pin(blobs.get("a/binary"));
        assert!(poll(future.as_mut()).is_pending());
        let mut answer = mosql::Object::new();
        answer.set("body", Value::str(base64_encode(BODY)));
        answer.set("contentType", Value::str("application/octet-stream"));
        bus.deliver(Value::Object(answer)).expect("the answer");
        let Poll::Ready(Ok(Some(blob))) = poll(future.as_mut()) else {
            panic!("the blob is read");
        };
        assert_eq!(blob.body, BODY.to_vec());
        assert_eq!(
            blob.content_type.as_deref(),
            Some("application/octet-stream")
        );
    }

    #[test]
    fn a_blob_that_is_not_there_is_not_an_error() {
        let bus = Bus::new();
        let blobs = Blobs::new(bus.clone(), "BUCKET");
        let mut future = Box::pin(blobs.get("a/missing"));
        assert!(poll(future.as_mut()).is_pending());
        let mut answer = mosql::Object::new();
        answer.set("body", Value::Null);
        bus.deliver(Value::Object(answer)).expect("the answer");
        let Poll::Ready(Ok(None)) = poll(future.as_mut()) else {
            panic!("there is no blob");
        };
    }
}
