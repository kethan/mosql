//! An application's own users.
//!
//! The platform has one owner and the platform's own routes. An
//! application has its own people, and they are the application's
//! business: the application decides what they may see, and the
//! platform only keeps their identities.
//!
//! Three things are here:
//!
//! * **the record** — [`AppUser`], what an application's own database
//!   holds about one of its people;
//! * **the collection** — the one internal collection they live in, and
//!   the rule that keeps it out of the runtime API;
//! * **the token** — the claims an application signs its own sessions
//!   with, which live in [`crate::jwt`] because a token is a token.
//!
//! The identities live in the application's own database, or in the one
//! its configuration names for them. They are not in the platform's
//! store: the platform's store holds the owner, and the owner's owner
//! is not the same thing as an application's user.
//!
//! The collection is internal: it is not in the application's list of
//! collections and the row routes refuse it, so the only way in is
//! through the authentication routes. That is the same rule the API
//! keys follow, and for the same reason — a row that holds a password
//! hash is not a row a client may read.

use mosql::{Object, Value};

use crate::platform::PasswordHash;

/// The collection an application's own users live in.
///
/// The name is internal: it begins with an underscore, so it cannot be
/// mistaken for a collection the application declared, and the runtime
/// routes refuse it.
pub const COLLECTION: &str = "_nanobase_users";

/// Is this the collection an application's own users live in?
///
/// The collection is internal: it is not in the application's list of
/// collections and the row routes refuse it, so the only way in is
/// through the authentication routes.
pub fn is_internal(collection: &str) -> bool {
    collection == COLLECTION
}

/// An application's user.
///
/// The application's own people, in the application's own database. The
/// password is a hash and never anything else: it is the answer to
/// "guess the password", and an answer that travels over HTTP to a
/// browser is an answer that has left the building.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppUser {
    /// The user's id, in the application's own database.
    pub id: String,
    /// The user's email: the name they sign in with.
    pub email: String,
    /// The hash of their password.
    pub password: PasswordHash,
    /// The role the application's rules are written against: `user`.
    pub role: String,
    /// Whether the application has confirmed that the address is theirs.
    pub verified: bool,
    /// ISO-8601, e.g. `2026-11-23T10:00:00Z`.
    pub created_at: String,
    /// ISO-8601, e.g. `2026-11-23T10:00:00Z`.
    pub updated_at: String,
}

impl AppUser {
    /// The user as the world sees it: never the password, and never the
    /// hash.
    pub fn to_public_value(&self) -> Value {
        let mut o = Object::new();
        o.set("id", Value::str(self.id.clone()));
        o.set("email", Value::str(self.email.clone()));
        o.set("role", Value::str(self.role.clone()));
        o.set("verified", Value::Bool(self.verified));
        o.set("createdAt", Value::str(self.created_at.clone()));
        o.set("updatedAt", Value::str(self.updated_at.clone()));
        Value::Object(o)
    }

    /// The user as it is stored: with the password hash.
    ///
    /// This never leaves the application's database. It goes in as a
    /// row, and it comes back out of one.
    pub fn to_row(&self) -> Value {
        let mut o = match self.to_public_value() {
            Value::Object(o) => o,
            _ => Object::new(),
        };
        o.set("password", self.password.to_value());
        Value::Object(o)
    }

    /// The user out of a stored row.
    pub fn from_row(row: &Value) -> Option<AppUser> {
        let o = row.as_object()?;
        Some(AppUser {
            id: o.get("id")?.as_str()?.to_string(),
            email: o.get("email")?.as_str()?.to_string(),
            password: PasswordHash::from_value(o.get("password")?)?,
            role: o
                .get("role")
                .and_then(Value::as_str)
                .unwrap_or("user")
                .to_string(),
            verified: o.get("verified").and_then(Value::as_bool).unwrap_or(false),
            created_at: o
                .get("createdAt")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            updated_at: o
                .get("updatedAt")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        })
    }
}

/// The email as it is stored: trimmed, and in lower case.
///
/// Two people who type the same address with different capitals are one
/// person, and a sign-in that says "no such user" for one of them and
/// "wrong password" for the other tells a stranger which addresses are
/// real.
///
/// The rule is the platform's own, so that an application's user and the
/// platform's owner are read the same way.
pub fn normalize(email: &str) -> String {
    crate::platform::normalize_email(email)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_email_is_stored_as_it_is_typed_without_the_caps() {
        assert_eq!(normalize("  Ada@Example.COM "), "ada@example.com");
    }

    #[test]
    fn a_user_survives_the_round_trip_through_a_row() {
        let user = AppUser {
            id: "usr_1".to_string(),
            email: "ada@example.com".to_string(),
            password: PasswordHash::hash_with("correct horse", 1000),
            role: "user".to_string(),
            verified: true,
            created_at: "2026-11-23T10:00:00Z".to_string(),
            updated_at: "2026-11-23T10:00:00Z".to_string(),
        };
        let row = user.to_row();
        let back = AppUser::from_row(&row).expect("the user is read back");
        assert_eq!(back, user);
        // And the hash never leaves in the public shape.
        let public = user.to_public_value();
        assert!(public.get("password").is_none(), "the hash is not public");
        assert_eq!(
            public.get("email").and_then(Value::as_str),
            Some("ada@example.com")
        );
    }
}
