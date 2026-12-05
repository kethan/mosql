//! The unified outbound adapter.
//!
//! Every service this platform calls is the same thing: an HTTP request
//! to a URL, with a body, and a way of proving who sent it. A webhook
//! receiver, a mail provider, a queue, a push provider, a realtime
//! broker — the difference between them is a URL, a credential, and a
//! signature.
//!
//! So this module is the one place that knows how to make such a
//! request, and a **provider is a configuration** rather than a client:
//!
//! ```json
//! { "url": "https://api.example.com/v1/send",
//!   "auth": { "kind": "bearer", "token": "${SECRET_TOKEN}" },
//!   "signature": { "kind": "standard", "header": "X-Example-Signature" } }
//! ```
//!
//! Adding the next provider of the same shape is a line of
//! configuration and no code at all. That is the whole idea, and it is
//! the same idea the S3 client already follows: one signer, one HTTP
//! seam, and every store that speaks the protocol.
//!
//! The request goes out through the platform's own HTTP seam
//! ([`crate::httpclient`]): `curl` on a server, whatever the host offers
//! in a Worker. There is no TLS stack here and no vendor SDK.
//!
//! # The signatures
//!
//! | kind | header | who uses it |
//! |---|---|---|
//! | [`Signature::Standard`] | `t=<unix>,v1=<hex>` | Stripe, Slack, Svix, and most of the rest |
//! | [`Signature::HmacSha256Hex`] | `sha256=<hex>` | GitHub |
//! | [`Signature::HmacSha256Base64`] | `base64=<b64>` | Shopify |
//! | [`Signature::None`] | — | a receiver that wants no signature |
//!
//! All three are HMAC-SHA256 over the body — the difference is the
//! string that is signed and the way it is written down. The primitive
//! is in the tree already (`crate::crypto::hmac_sha256`).

use mosql::{Object, Value};

use crate::crypto::{b64_encode, hmac_sha256};
use crate::httpclient::{HttpRequest, HttpResponse};

/// The header a signature goes in, when the endpoint does not name one.
pub const DEFAULT_SIGNATURE_HEADER: &str = "X-Nanobase-Signature";

/// How a request proves who sent it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Auth {
    /// No credential at all.
    None,
    /// `Authorization: Bearer <token>`.
    Bearer {
        /// The token.
        token: String,
    },
    /// `Authorization: Basic <base64(user:password)>`.
    Basic {
        /// The user name.
        user: String,
        /// The password.
        password: String,
    },
    /// A header of the caller's own: `Authorization: <value>`, or a
    /// header with any other name.
    Header {
        /// The header's name.
        name: String,
        /// The header's value.
        value: String,
    },
}

impl Auth {
    /// The name this credential is called in a configuration.
    pub fn kind(&self) -> &'static str {
        match self {
            Auth::None => "none",
            Auth::Bearer { .. } => "bearer",
            Auth::Basic { .. } => "basic",
            Auth::Header { .. } => "header",
        }
    }

    /// The credential, as the document carries it.
    ///
    /// The same shape in every case, so a configuration reads the same
    /// whether it names a bearer token or a header of the caller's own.
    pub fn to_value(&self) -> Value {
        let mut o = Object::new();
        o.set("kind", Value::str(self.kind()));
        match self {
            Auth::None => {}
            Auth::Bearer { token } => {
                o.set("token", Value::str(token.clone()));
            }
            Auth::Basic { user, password } => {
                o.set("user", Value::str(user.clone()));
                o.set("password", Value::str(password.clone()));
            }
            Auth::Header { name, value } => {
                o.set("name", Value::str(name.clone()));
                o.set("value", Value::str(value.clone()));
            }
        }
        Value::Object(o)
    }

    /// The header this credential adds, if it adds one.
    pub fn header(&self) -> Option<(String, String)> {
        match self {
            Auth::None => None,
            Auth::Bearer { token } => {
                Some(("authorization".to_string(), format!("Bearer {token}")))
            }
            Auth::Basic { user, password } => {
                let joined = format!("{user}:{password}");
                Some((
                    "authorization".to_string(),
                    format!("Basic {}", b64_encode(joined.as_bytes())),
                ))
            }
            Auth::Header { name, value } => Some((name.to_ascii_lowercase(), value.clone())),
        }
    }
}

/// How a body is signed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signature {
    /// The body is not signed.
    None,
    /// `t=<unix>,v1=<hex hmac(secret, "<unix>.<body>")>` — the style
    /// Stripe and Slack and most of the rest use. The timestamp is in
    /// the signature, so a receiver can refuse an old one.
    Standard,
    /// `sha256=<hex hmac(secret, body)>` — the style GitHub uses.
    HmacSha256Hex,
    /// `base64=<base64 hmac(secret, body)>` — the style Shopify uses.
    HmacSha256Base64,
}

impl Default for Signature {
    /// The standard one: `t=<unix>,v1=<hex>`. It is what most
    /// receivers check, and it is the only one that carries a
    /// timestamp — so it is the safe default.
    fn default() -> Self {
        Signature::Standard
    }
}

impl Signature {
    /// The name this signature is called in a configuration.
    pub fn name(&self) -> &'static str {
        match self {
            Signature::None => "none",
            Signature::Standard => "standard",
            Signature::HmacSha256Hex => "hmac-sha256",
            Signature::HmacSha256Base64 => "base64",
        }
    }

    /// The signature of a body, as it goes in the header.
    ///
    /// `secret` is the shared secret; `now` is the instant the request
    /// was made, in seconds since the epoch. A signature that needs no
    /// timestamp ignores it.
    pub fn header_value(&self, secret: &[u8], body: &[u8], now: i64) -> Option<String> {
        match self {
            Signature::None => None,
            Signature::Standard => {
                let mut signed = now.to_string().into_bytes();
                signed.push(b'.');
                signed.extend_from_slice(body);
                let mac = hmac_sha256(secret, &signed);
                Some(format!("t={now},v1={}", hex(&mac)))
            }
            Signature::HmacSha256Hex => {
                let mac = hmac_sha256(secret, body);
                Some(format!("sha256={}", hex(&mac)))
            }
            Signature::HmacSha256Base64 => {
                let mac = hmac_sha256(secret, body);
                Some(format!("base64={}", b64_encode(&mac)))
            }
        }
    }
}

/// The signature of a body, without a secret: what a receiver computes
/// to check one.
pub fn signature_of(signature: Signature, secret: &[u8], body: &[u8], now: i64) -> Option<String> {
    signature.header_value(secret, body, now)
}

/// An outbound service, described once.
///
/// This is what makes a provider a configuration: the same struct
/// serves a webhook receiver, a queue and a mail provider, and the
/// difference between them is what is in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Adapter {
    /// Where the request goes. The whole URL, base and path together.
    pub url: String,
    /// How the request proves who sent it.
    pub auth: Auth,
    /// How the body is signed.
    pub signature: Signature,
    /// The header the signature goes in.
    pub signature_header: String,
    /// Headers of the caller's own: a tenant id, a trace, a version.
    pub headers: Vec<(String, String)>,
}

impl Default for Adapter {
    fn default() -> Self {
        Adapter {
            url: String::new(),
            auth: Auth::None,
            signature: Signature::None,
            signature_header: DEFAULT_SIGNATURE_HEADER.to_string(),
            headers: Vec::new(),
        }
    }
}

impl Adapter {
    /// An adapter for a URL, with nothing else said.
    pub fn new(url: impl Into<String>) -> Self {
        Adapter {
            url: url.into(),
            ..Adapter::default()
        }
    }

    /// The request that sends this body, signed with this secret.
    ///
    /// `now` is the instant the request was made: a signature that
    /// carries a timestamp needs one, and a test wants a known one.
    pub fn request(&self, method: &str, body: &[u8], secret: &[u8], now: i64) -> HttpRequest {
        let mut headers: Vec<(String, String)> = vec![
            ("content-type".to_string(), "application/json".to_string()),
            (
                "user-agent".to_string(),
                format!("nanobase/{}", crate::VERSION),
            ),
        ];
        if let Some((name, value)) = self.auth.header() {
            headers.push((name, value));
        }
        for (name, value) in &self.headers {
            headers.push((name.to_ascii_lowercase(), value.clone()));
        }
        if let Some(value) = self.signature.header_value(secret, body, now) {
            headers.push((self.signature_header.to_ascii_lowercase(), value));
        }
        HttpRequest {
            method: method.to_ascii_uppercase(),
            url: self.url.clone(),
            headers,
            body: body.to_vec(),
        }
    }
}

/// The answer to a request, as the caller wants it.
pub type AdapterResult = Result<HttpResponse, String>;

/// Hex, in lower case.
fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_standard_signature_carries_its_timestamp() {
        let value = Signature::Standard
            .header_value(b"secret", b"{}", 1_700_000_000)
            .expect("a signature");
        assert!(value.starts_with("t=1700000000,v1="), "{value}");
        assert_eq!(value.matches(',').count(), 1);
    }

    #[test]
    fn the_three_signatures_differ_only_in_their_shape() {
        let hex = Signature::HmacSha256Hex
            .header_value(b"secret", b"{}", 0)
            .expect("a signature");
        assert!(hex.starts_with("sha256="), "{hex}");
        assert_eq!(hex.len(), "sha256=".len() + 64);

        let b64 = Signature::HmacSha256Base64
            .header_value(b"secret", b"{}", 0)
            .expect("a signature");
        assert!(b64.starts_with("base64="), "{b64}");

        assert!(Signature::None.header_value(b"secret", b"{}", 0).is_none());
    }

    #[test]
    fn a_different_secret_gives_a_different_signature() {
        let one = Signature::Standard.header_value(b"one", b"{}", 0);
        let other = Signature::Standard.header_value(b"other", b"{}", 0);
        assert_ne!(one, other);
    }

    #[test]
    fn the_body_is_what_is_signed() {
        let one = Signature::HmacSha256Hex.header_value(b"secret", b"{}", 0);
        let other = Signature::HmacSha256Hex.header_value(b"secret", b"{\"a\":1}", 0);
        assert_ne!(one, other);
    }

    #[test]
    fn a_bearer_credential_is_a_header() {
        let adapter = Adapter {
            url: "https://example.com/hook".to_string(),
            auth: Auth::Bearer {
                token: "abc".to_string(),
            },
            ..Adapter::default()
        };
        let request = adapter.request("POST", b"{}", b"secret", 0);
        let auth = request
            .headers
            .iter()
            .find(|(name, _)| name == "authorization")
            .expect("the credential");
        assert_eq!(auth.1, "Bearer abc");
    }

    #[test]
    fn the_signature_goes_in_the_header_the_endpoint_named() {
        let adapter = Adapter {
            url: "https://example.com/hook".to_string(),
            signature: Signature::Standard,
            signature_header: "X-Example-Signature".to_string(),
            ..Adapter::default()
        };
        let request = adapter.request("POST", b"{}", b"secret", 7);
        let header = request
            .headers
            .iter()
            .find(|(name, _)| name == "x-example-signature")
            .expect("the signature");
        assert!(header.1.starts_with("t=7,v1="), "{}", header.1);
    }

    #[test]
    fn the_caller_s_own_headers_are_kept() {
        let adapter = Adapter {
            url: "https://example.com/hook".to_string(),
            headers: vec![("X-Tenant".to_string(), "acme".to_string())],
            ..Adapter::default()
        };
        let request = adapter.request("POST", b"{}", b"", 0);
        assert!(request
            .headers
            .iter()
            .any(|(name, value)| name == "x-tenant" && value == "acme"));
    }
}
