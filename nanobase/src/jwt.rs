//! Session tokens: JWT with HMAC-SHA256.
//!
//! A token is the session. There is no server-side session row to look up,
//! which is what lets a request be answered without touching a database — the
//! token says who the caller is and the signature proves the platform said so.
//!
//! What goes in the token matters as much as the signature. It carries the
//! caller's identity and the app they are acting on, **never** a database URL,
//! a storage key or a rule set. A JWT is signed but not encrypted: anything in
//! it is readable by whoever holds it, and a token is handed to a browser.
//! Per-app configuration is resolved server-side from the app id instead.
//!
//! ```text
//! eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJ1YWJjIn0.signature
//!   header (base64url)   claims (base64url)   HMAC-SHA256 over both
//! ```

use mosql::{parse_json, Object, Value};
use uflite::error::{Error, Result};

use crate::crypto::{b64url_decode, b64url_encode, ct_eq, hmac_sha256_parts};

/// How the token is signed. Only HS256 exists; the header is written and
/// checked so a token claiming another algorithm is refused rather than
/// silently accepted with a different verification path.
const ALG: &str = "HS256";

/// Who issued the token, and who is expected to be checking it.
pub const ISSUER: &str = "nanobase";

/// A token's contents.
#[derive(Debug, Clone, PartialEq)]
pub struct Claims {
    /// The user's id.
    pub sub: String,
    /// The user's email, so a route can show it without a lookup.
    pub email: String,
    /// `owner` today. Kept as a string so adding a role is not a breaking
    /// change to tokens already issued.
    pub role: String,
    /// Issued at, in seconds since the Unix epoch.
    pub iat: i64,
    /// Expires at, in seconds since the Unix epoch.
    pub exp: i64,
}

impl Claims {
    /// Claims for a user who has just signed in.
    pub fn new(user_id: &str, email: &str, role: &str, now: i64, ttl_secs: i64) -> Self {
        Claims {
            sub: user_id.to_string(),
            email: email.to_string(),
            role: role.to_string(),
            iat: now,
            exp: now + ttl_secs,
        }
    }

    /// Whether the token is still valid at `now`.
    pub fn is_expired(&self, now: i64) -> bool {
        now >= self.exp
    }

    fn to_value(&self) -> Value {
        let mut o = Object::new();
        o.set("sub", Value::str(self.sub.clone()));
        o.set("email", Value::str(self.email.clone()));
        o.set("role", Value::str(self.role.clone()));
        o.set("iss", Value::str(ISSUER));
        o.set("iat", Value::Int(self.iat));
        o.set("exp", Value::Int(self.exp));
        Value::Object(o)
    }

    fn from_value(v: &Value) -> Option<Self> {
        let o = v.as_object()?;
        Some(Claims {
            sub: o.get("sub")?.as_str()?.to_string(),
            email: o.get("email")?.as_str()?.to_string(),
            role: o.get("role")?.as_str()?.to_string(),
            iat: match o.get("iat")? {
                Value::Int(i) => *i,
                _ => return None,
            },
            exp: match o.get("exp")? {
                Value::Int(i) => *i,
                _ => return None,
            },
        })
    }
}

/// The audience of an application's own token.
///
/// The platform's token says who issued it; an application's token says
/// who it is *for*. A token of one kind is never accepted as the other,
/// and the audience is where that is written down.
pub const APP_AUDIENCE: &str = "nanobase-app";

/// What an application's own token says it is.
///
/// The token type is a claim of its own, so a token that carries an
/// audience but no type — or a type but no audience — is refused rather
/// than guessed at.
pub const APP_TOKEN_TYPE: &str = "app-user";

/// The claims of an application's own user's token.
///
/// A different token from the platform's: it is signed with the
/// application's own secret, it names the application in `iss`, and it
/// says what it is in `typ`. A token issued for one application is
/// refused by another, and by the platform.
///
/// The token is the session. There is no server-side session row to look
/// up, which is what lets a request be answered without touching the
/// application's database — the token says who the caller is and the
/// signature proves the application said so.
#[derive(Debug, Clone, PartialEq)]
pub struct AppClaims {
    /// The user's id, in the application's own database.
    pub sub: String,
    /// The user's email, so a route can show it without a lookup.
    pub email: String,
    /// The user's role: `user` today.
    pub role: String,
    /// The application the token is for.
    pub app: String,
    /// Issued at, in seconds since the Unix epoch.
    pub iat: i64,
    /// Expires at, in seconds since the Unix epoch.
    pub exp: i64,
}

impl AppClaims {
    /// Claims for a user who has just signed in to an application.
    pub fn new(
        app: &str,
        user_id: &str,
        email: &str,
        role: &str,
        now: i64,
        ttl_secs: i64,
    ) -> Self {
        AppClaims {
            sub: user_id.to_string(),
            email: email.to_string(),
            role: role.to_string(),
            app: app.to_string(),
            iat: now,
            exp: now + ttl_secs,
        }
    }

    /// Whether the token is still valid at `now`.
    pub fn is_expired(&self, now: i64) -> bool {
        now >= self.exp
    }

    fn to_value(&self) -> Value {
        let mut o = Object::new();
        o.set("sub", Value::str(self.sub.clone()));
        o.set("email", Value::str(self.email.clone()));
        o.set("role", Value::str(self.role.clone()));
        o.set("app", Value::str(self.app.clone()));
        o.set("iss", Value::str(self.app.clone()));
        o.set("aud", Value::str(APP_AUDIENCE));
        o.set("typ", Value::str(APP_TOKEN_TYPE));
        o.set("iat", Value::Int(self.iat));
        o.set("exp", Value::Int(self.exp));
        Value::Object(o)
    }

    fn from_value(v: &Value) -> Option<Self> {
        let o = v.as_object()?;
        Some(AppClaims {
            sub: o.get("sub")?.as_str()?.to_string(),
            email: o.get("email")?.as_str()?.to_string(),
            role: o.get("role")?.as_str()?.to_string(),
            app: o.get("app")?.as_str()?.to_string(),
            iat: match o.get("iat")? {
                Value::Int(i) => *i,
                _ => return None,
            },
            exp: match o.get("exp")? {
                Value::Int(i) => *i,
                _ => return None,
            },
        })
    }
}

/// Sign an application's claims with the application's secret.
pub fn encode_app(claims: &AppClaims, secret: &[u8]) -> String {
    let header = format!(r#"{{"alg":"{ALG}","typ":"JWT"}}"#);
    let signing_input = format!(
        "{}.{}",
        b64url_encode(header.as_bytes()),
        b64url_encode(mosql::to_json(&claims.to_value()).as_bytes())
    );
    let sig = hmac_sha256_parts(secret, &[signing_input.as_bytes()]);
    format!("{signing_input}.{}", b64url_encode(&sig))
}

/// Check an application's token and return its claims.
///
/// Every check the architecture names is made here: the signature, the
/// issuer, the audience, the subject, the issued-at time, the expiry,
/// the application identity and the token type. A token issued for
/// another application is refused, and so is the platform's own token —
/// it has no audience and no type.
///
/// Every failure is the same error to the caller: "not authenticated".
/// Which check failed is not information to give someone presenting a
/// forged token.
pub fn decode_app(
    token: &str,
    secret: &[u8],
    app: &str,
    now: i64,
) -> Result<AppClaims> {
    let unauthenticated = || Error::unauthorized("Not authenticated");

    let mut parts = token.split('.');
    let (Some(header_b64), Some(claims_b64), Some(sig_b64)) =
        (parts.next(), parts.next(), parts.next())
    else {
        return Err(unauthenticated());
    };
    if parts.next().is_some() {
        return Err(unauthenticated());
    }

    let header_json = b64url_decode(header_b64).ok_or_else(unauthenticated)?;
    let header =
        parse_json(&String::from_utf8_lossy(&header_json)).map_err(|_| unauthenticated())?;
    match header.get("alg").and_then(Value::as_str) {
        // Refuse anything but HS256 rather than guessing: the classic JWT
        // mistake is honouring `alg: none` or an attacker-chosen algorithm.
        Some(a) if a == ALG => {}
        _ => return Err(unauthenticated()),
    }

    let signing_input = format!("{header_b64}.{claims_b64}");
    let expected = hmac_sha256_parts(secret, &[signing_input.as_bytes()]);
    let presented = b64url_decode(sig_b64).ok_or_else(unauthenticated)?;
    if !ct_eq(&expected, &presented) {
        return Err(unauthenticated());
    }

    let claims_json = b64url_decode(claims_b64).ok_or_else(unauthenticated)?;
    let claims_value =
        parse_json(&String::from_utf8_lossy(&claims_json)).map_err(|_| unauthenticated())?;
    // The audience and the type are what make this a token of an
    // application's and not of the platform's.
    match claims_value.get("aud").and_then(Value::as_str) {
        Some(APP_AUDIENCE) => {}
        _ => return Err(unauthenticated()),
    }
    match claims_value.get("typ").and_then(Value::as_str) {
        Some(APP_TOKEN_TYPE) => {}
        _ => return Err(unauthenticated()),
    }
    // The issuer is the application, and so is the application the
    // claims name. Both are checked against the application the request
    // is for: a token issued for one application is not a token for
    // another.
    match claims_value.get("iss").and_then(Value::as_str) {
        Some(issuer) if issuer == app => {}
        _ => return Err(unauthenticated()),
    }
    let claims = AppClaims::from_value(&claims_value).ok_or_else(unauthenticated)?;
    if claims.app != app {
        return Err(unauthenticated());
    }
    if claims.is_expired(now) {
        return Err(unauthenticated());
    }
    Ok(claims)
}

/// Sign `claims` with `secret` and return the token.
pub fn encode(claims: &Claims, secret: &[u8]) -> String {
    let header = format!(r#"{{"alg":"{ALG}","typ":"JWT"}}"#);
    let signing_input = format!(
        "{}.{}",
        b64url_encode(header.as_bytes()),
        b64url_encode(mosql::to_json(&claims.to_value()).as_bytes())
    );
    let sig = hmac_sha256_parts(secret, &[signing_input.as_bytes()]);
    format!("{signing_input}.{}", b64url_encode(&sig))
}

/// Check a token's signature, issuer and expiry, and return its claims.
///
/// Every failure is the same error to the caller: "not authenticated". Which
/// check failed is not information to give someone presenting a forged token.
pub fn decode(token: &str, secret: &[u8], now: i64) -> Result<Claims> {
    let unauthenticated = || Error::unauthorized("Not authenticated");

    let mut parts = token.split('.');
    let (Some(header_b64), Some(claims_b64), Some(sig_b64)) =
        (parts.next(), parts.next(), parts.next())
    else {
        return Err(unauthenticated());
    };
    if parts.next().is_some() {
        return Err(unauthenticated());
    }

    let header_json = b64url_decode(header_b64).ok_or_else(unauthenticated)?;
    let header =
        parse_json(&String::from_utf8_lossy(&header_json)).map_err(|_| unauthenticated())?;
    match header.get("alg").and_then(Value::as_str) {
        // Refuse anything but HS256 rather than guessing: the classic JWT
        // mistake is honouring `alg: none` or an attacker-chosen algorithm.
        Some(a) if a == ALG => {}
        _ => return Err(unauthenticated()),
    }

    let signing_input = format!("{header_b64}.{claims_b64}");
    let expected = hmac_sha256_parts(secret, &[signing_input.as_bytes()]);
    let presented = b64url_decode(sig_b64).ok_or_else(unauthenticated)?;
    if !ct_eq(&expected, &presented) {
        return Err(unauthenticated());
    }

    let claims_json = b64url_decode(claims_b64).ok_or_else(unauthenticated)?;
    let claims_value =
        parse_json(&String::from_utf8_lossy(&claims_json)).map_err(|_| unauthenticated())?;
    let claims = Claims::from_value(&claims_value).ok_or_else(unauthenticated)?;
    match claims_value.get("iss").and_then(Value::as_str) {
        Some(ISSUER) => {}
        _ => return Err(unauthenticated()),
    }
    if claims.is_expired(now) {
        return Err(unauthenticated());
    }
    Ok(claims)
}
