//! Publishable keys: a credential a browser may hold.
//!
//! An API key is a secret. It is hashed, shown once, and a program
//! holds it — which is exactly what a browser cannot do: a browser can
//! only send what is in its page, and a hash is not what is in its
//! page.
//!
//! So the platform has a second kind of key: **publishable**.
//!
//! * **It is in the clear.** It is shown again, and as often as anybody
//!   likes, because it is not a secret. It is stored as it is, in the
//!   application's own rows, and the console can put it in front of
//!   anybody at any time.
//! * **It names the application.** The value carries the application's
//!   own id, so the platform knows which application to ask before it
//!   reads anything, and a key made for one application is no use
//!   against another.
//! * **It grants nothing by itself.** It may read the application's
//!   rows, and what it may read is what the application's own rules say
//!   a `public` caller may read. It may not write, may not read the
//!   application's files, and may not reach the platform's own surfaces
//!   at all. A key that is in the clear must not be a key that can do
//!   anything — otherwise putting it in a front end is handing over the
//!   keys to the kingdom.
//!
//! The value is `nbk_pub_<application id>.<random>`. The application is
//! named by its id and not by its name, because a name can be changed
//! and an id cannot.

use mosql::{Object, Value};

use crate::crypto::{b64url_encode, ct_eq, random_bytes};

/// The prefix every publishable key starts with.
///
/// It says what the credential is, and it says "this is not an API
/// key": the two are told apart by the prefix, and a publishable key
/// is never mistaken for a secret one.
pub const KEY_PREFIX: &str = "nbk_pub_";

/// How many random bytes a publishable key has.
///
/// 128 bits is plenty for a value that is public: there is nothing to
/// guess, because everybody may have it. The random part is not what
/// makes the key safe — the rules do that — it is what makes one key
/// different from another.
const KEY_BYTES: usize = 16;

/// The collection an application's publishable keys live in.
///
/// The collection is internal: it is not in the application's list of
/// collections and the row routes refuse it, so the only way in is
/// through the publishable-key routes.
pub const COLLECTION: &str = "_pub_keys";

/// Is this the collection an application's publishable keys live in?
pub fn is_internal(collection: &str) -> bool {
    collection == COLLECTION
}

/// Does this string look like a publishable key?
///
/// A cheap test, used to tell a publishable key from an API key
/// without reading either. The API key's own test would say yes to a
/// publishable key — they share a prefix — so this one is asked
/// first.
pub fn looks_like_a_publishable_key(secret: &str) -> bool {
    secret.starts_with(KEY_PREFIX) && secret.len() > KEY_PREFIX.len() + 8
}

/// The application a publishable key names, if it names one.
///
/// `None` for anything that is not a publishable key, or for one whose
/// application part is missing: a key that names no application is
/// not a key of this application.
pub fn app_of(secret: &str) -> Option<&str> {
    let rest = secret.strip_prefix(KEY_PREFIX)?;
    let (app, random) = rest.split_once('.')?;
    if app.is_empty() || random.is_empty() {
        return None;
    }
    Some(app)
}

/// A publishable key.
#[derive(Debug, Clone, PartialEq)]
pub struct PublishableKey {
    /// The key's own id, `pk_…`.
    pub id: String,
    /// What somebody calls it. A name is what makes a key findable in a
    /// list six months later.
    pub name: String,
    /// The key itself, in the clear.
    ///
    /// It is not a secret, so it is kept as it is and shown as it is.
    /// The hash of a publishable key would be a hash of something
    /// everybody has.
    pub key: String,
    /// The application it names.
    pub app: String,
    /// When it stops working, in Unix seconds.
    pub expires_at: Option<i64>,
    /// When it was made.
    pub created_at: String,
    /// When it was last used, in Unix seconds.
    pub last_used_at: Option<i64>,
    /// Whether it has been revoked.
    pub revoked: bool,
    /// The version of this key's own record.
    ///
    /// It goes up when the record changes in a way a reader might have
    /// cached: the name, the expiry, the revoked flag. It does **not**
    /// go up for `lastUsedAt`, which is approximate by design and is
    /// not a permission.
    pub version: u64,
}

impl PublishableKey {
    /// Make a key for an application.
    pub fn create(name: &str, app: &str, expires_at: Option<i64>, now: i64) -> PublishableKey {
        let material = random_bytes(KEY_BYTES);
        PublishableKey {
            id: format!("pk_{}", b64url_encode(&random_bytes(9))),
            name: name.to_string(),
            key: format!("{KEY_PREFIX}{app}.{}", b64url_encode(&material)),
            app: app.to_string(),
            expires_at,
            created_at: crate::platform::iso8601(now),
            last_used_at: None,
            revoked: false,
            version: 0,
        }
    }

    /// Is this the key?
    ///
    /// The comparison is in constant time, so a caller cannot learn
    /// the value one byte at a time by timing. It is not a secret, so
    /// nothing is at stake — but a constant-time comparison costs
    /// nothing and there is no reason to do the other thing.
    pub fn verify(&self, secret: &str) -> bool {
        ct_eq(self.key.as_bytes(), secret.as_bytes())
    }

    /// Has it stopped working?
    pub fn is_expired(&self, now: i64) -> bool {
        match self.expires_at {
            Some(at) => now >= at,
            None => false,
        }
    }

    /// The key as the world sees it: the value in the clear, because
    /// that is the point of it.
    pub fn to_value(&self) -> Value {
        let mut o = Object::new();
        o.set("id", Value::str(self.id.clone()));
        o.set("name", Value::str(self.name.clone()));
        o.set("key", Value::str(self.key.clone()));
        o.set("app", Value::str(self.app.clone()));
        o.set(
            "expiresAt",
            match self.expires_at {
                Some(at) => Value::str(crate::platform::iso8601(at)),
                None => Value::Null,
            },
        );
        o.set("createdAt", Value::str(self.created_at.clone()));
        o.set(
            "lastUsedAt",
            match self.last_used_at {
                Some(at) => Value::str(crate::platform::iso8601(at)),
                None => Value::Null,
            },
        );
        o.set("revoked", Value::Bool(self.revoked));
        o.set("version", Value::Int(self.version as i64));
        Value::Object(o)
    }

    /// The key as it is stored: with the two moments as plain seconds
    /// so they can be compared without parsing.
    pub fn to_stored_value(&self) -> Value {
        let mut o = match self.to_value() {
            Value::Object(o) => o,
            _ => Object::new(),
        };
        o.set(
            "expiresAt",
            match self.expires_at {
                Some(at) => Value::Int(at),
                None => Value::Null,
            },
        );
        o.set(
            "lastUsedAt",
            match self.last_used_at {
                Some(at) => Value::Int(at),
                None => Value::Null,
            },
        );
        Value::Object(o)
    }

    /// Read a stored key.
    pub fn from_value(v: &Value) -> Option<Self> {
        let o = v.as_object()?;
        Some(PublishableKey {
            id: o.get("id")?.as_str()?.to_string(),
            name: o.get("name")?.as_str()?.to_string(),
            key: o.get("key")?.as_str()?.to_string(),
            app: o.get("app")?.as_str()?.to_string(),
            expires_at: match o.get("expiresAt") {
                Some(Value::Int(at)) => Some(*at),
                _ => None,
            },
            created_at: o
                .get("createdAt")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string(),
            last_used_at: match o.get("lastUsedAt") {
                Some(Value::Int(at)) => Some(*at),
                _ => None,
            },
            revoked: matches!(o.get("revoked"), Some(Value::Bool(true))),
            version: o.get("version").and_then(|v| v.as_f64()).unwrap_or(0.0) as u64,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_names_its_application() {
        let key = PublishableKey::create("the website", "app_123", None, 0);
        assert_eq!(app_of(&key.key), Some("app_123"));
        assert!(looks_like_a_publishable_key(&key.key));
    }

    #[test]
    fn something_that_is_not_a_key_names_nothing() {
        assert_eq!(app_of("nbk_abc123"), None);
        assert_eq!(app_of("nbk_pub_"), None);
        assert_eq!(app_of("nbk_pub_app_123."), None);
        assert!(!looks_like_a_publishable_key("nbk_abc123"));
    }

    #[test]
    fn a_key_verifies_only_itself() {
        let key = PublishableKey::create("the website", "app_123", None, 0);
        assert!(key.verify(&key.key));
        assert!(!key.verify("nbk_pub_app_123.zzzz"));
        assert!(!key.verify(""));
    }

    #[test]
    fn a_key_expires_on_its_own() {
        let key = PublishableKey::create("the website", "app_123", Some(1_700_000_000), 0);
        assert!(!key.is_expired(1_699_999_999));
        assert!(key.is_expired(1_700_000_000));
    }

    #[test]
    fn a_key_survives_the_round_trip() {
        let key =
            PublishableKey::create("the website", "app_123", Some(1_800_000_000), 1_700_000_000);
        let back = PublishableKey::from_value(&key.to_stored_value()).expect("the key");
        assert_eq!(back.id, key.id);
        assert_eq!(back.name, key.name);
        assert_eq!(back.key, key.key);
        assert_eq!(back.app, key.app);
        assert_eq!(back.expires_at, key.expires_at);
        assert_eq!(back.created_at, key.created_at);
    }
}
