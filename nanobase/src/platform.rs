//! The platform's own data: who may sign in, and which apps exist.
//!
//! This is the one database that is not an app's — it holds the owner's
//! account and the list of apps, each of which points at a database of its own.
//! It is a single JSON file today, because `nanobase` is built where no SQLite
//! driver can be fetched and because a few kilobytes of platform data does not
//! need one. [`PlatformStore`] is the seam: the file is an implementation, and
//! a SQLite or Postgres backend can replace it without touching a caller.
//!
//! Two things this file has to get right, because they are the whole of V1's
//! security:
//!
//! * **The password is never stored.** What is kept is a salted PBKDF2 hash
//!   with a per-password random salt, so a leaked platform file does not leak
//!   passwords, and two users with the same password do not hash alike.
//! * **Signing in takes the same time whether the email exists or not.** An
//!   unknown email still runs a hash, or the response time would reveal which
//!   addresses are real.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;

use mosql::{to_json, Object, Value};
use uflite::error::{Error, Result};

use crate::clone::{ClonePlan, CloneRequest};
use crate::config::AppDoc;
use crate::crypto::{
    argon2id_with, b64url_decode, b64url_encode, ct_eq, pbkdf2_sha256, random_bytes, random_id,
    ARGON2_M_COST, ARGON2_P_COST, ARGON2_SALT_LEN, ARGON2_T_COST,
};
use crate::jwt::Claims;

/// PBKDF2 rounds. OWASP's 2023 recommendation for PBKDF2-HMAC-SHA256 is
/// 600,000; this is the one place where slow is the feature.
///
/// It is also no longer what new passwords are hashed with: Argon2id is,
/// and it is twenty times faster for the same resistance. The constant
/// stays because a hash made before the change still has to verify.
pub const PBKDF2_ITERATIONS: u32 = 600_000;

/// Shortest password accepted. Longer is better; this only rules out the
/// obviously broken.
pub const MIN_PASSWORD_LEN: usize = 8;

/// The only role V1 has: the one account that can do everything.
pub const ROLE_OWNER: &str = "owner";

/// Default session lifetime. A day is long enough to be useful and short
/// enough that a stolen token expires on its own.
pub const SESSION_TTL_SECS: i64 = 24 * 60 * 60;

/// A future the store returns. Boxed so the trait can be used as `dyn
/// PlatformStore`, which the HTTP layer needs to hold several backends.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

// ---------------------------------------------------------------- password ---

/// The algorithm a password hash was made with, and what it cost.
///
/// The two are one thing rather than two because the cost is meaningless
/// without the algorithm: rounds are PBKDF2's unit, and kibibytes of
/// memory are Argon2id's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasswordCost {
    /// PBKDF2-HMAC-SHA256 (RFC 8018) with this many rounds.
    Pbkdf2(u32),
    /// Argon2id (RFC 9106) with this much memory in kibibytes, this many
    /// passes over it, and this many lanes.
    Argon2id {
        memory_kib: u32,
        passes: u32,
        lanes: u32,
    },
}

impl Default for PasswordCost {
    fn default() -> Self {
        PasswordCost::Argon2id {
            memory_kib: ARGON2_M_COST,
            passes: ARGON2_T_COST,
            lanes: ARGON2_P_COST,
        }
    }
}

/// A plain number of rounds means PBKDF2, which is what every caller
/// meant before Argon2id existed.
impl From<u32> for PasswordCost {
    fn from(iterations: u32) -> Self {
        PasswordCost::Pbkdf2(iterations)
    }
}

/// The cost new passwords are hashed at: Argon2id with 19 MiB of memory,
/// two passes and one lane.
///
/// OWASP's second recommended parameter set. It costs 20 ms where the
/// 600,000-round PBKDF2 cost 417 ms, and it is memory-hard, so an
/// attacker cannot trade a graphics card for a faster guess.
pub const ARGON2_COST: PasswordCost = PasswordCost::Argon2id {
    memory_kib: ARGON2_M_COST,
    passes: ARGON2_T_COST,
    lanes: ARGON2_P_COST,
};

/// A salted hash of a password. Serialises to a small JSON object so
/// the parameters travel with the hash and can be raised later without
/// invalidating stored passwords.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PasswordHash {
    /// The algorithm and what it cost.
    pub cost: PasswordCost,
    pub salt: Vec<u8>,
    pub hash: Vec<u8>,
}

impl PasswordHash {
    /// Hash at the production cost, which is Argon2id.
    pub fn hash(password: &str) -> Self {
        Self::hash_with(password, ARGON2_COST)
    }

    /// Hash with an explicit cost.
    ///
    /// A bare number of rounds is PBKDF2, which is what this took before
    /// Argon2id: `hash_with(password, 1000)` still means a thousand PBKDF2
    /// rounds.
    pub fn hash_with(password: &str, cost: impl Into<PasswordCost>) -> Self {
        let cost = cost.into();
        let salt = random_bytes(ARGON2_SALT_LEN);
        let hash = match cost {
            PasswordCost::Pbkdf2(iterations) => {
                pbkdf2_sha256(password.as_bytes(), &salt, iterations, 32)
            }
            PasswordCost::Argon2id {
                memory_kib,
                passes,
                lanes,
            } => argon2id_with(password.as_bytes(), &salt, memory_kib, passes, lanes),
        };
        PasswordHash { cost, salt, hash }
    }

    /// Whether `password` is the one this hash came from.
    pub fn verify(&self, password: &str) -> bool {
        let candidate = match self.cost {
            PasswordCost::Pbkdf2(iterations) => {
                pbkdf2_sha256(password.as_bytes(), &self.salt, iterations, 32)
            }
            PasswordCost::Argon2id {
                memory_kib,
                passes,
                lanes,
            } => argon2id_with(password.as_bytes(), &self.salt, memory_kib, passes, lanes),
        };
        ct_eq(&candidate, &self.hash)
    }

    /// The hash as it is stored: the parameters travel with it, so that
    /// the cost can be raised later without invalidating the passwords
    /// already issued.
    pub fn to_value(&self) -> Value {
        let mut o = Object::new();
        match self.cost {
            PasswordCost::Pbkdf2(iterations) => {
                // The legacy shape, unchanged: a platform file written
                // before Argon2id has to load without being rewritten.
                o.set("iterations", Value::Int(i64::from(iterations)));
            }
            PasswordCost::Argon2id {
                memory_kib,
                passes,
                lanes,
            } => {
                o.set("alg", Value::str("argon2id"));
                o.set("m", Value::Int(i64::from(memory_kib)));
                o.set("t", Value::Int(i64::from(passes)));
                o.set("p", Value::Int(i64::from(lanes)));
            }
        }
        o.set("salt", Value::str(b64url_encode(&self.salt)));
        o.set("hash", Value::str(b64url_encode(&self.hash)));
        Value::Object(o)
    }

    /// The hash out of a stored object.
    pub fn from_value(v: &Value) -> Option<Self> {
        let o = v.as_object()?;
        let cost = match o.get("alg").and_then(Value::as_str) {
            Some("argon2id") => PasswordCost::Argon2id {
                memory_kib: count(o, "m")?,
                passes: count(o, "t")?,
                lanes: count(o, "p")?,
            },
            // No algorithm named: the file was written before Argon2id, and
            // the count is PBKDF2 rounds.
            _ => PasswordCost::Pbkdf2(count(o, "iterations")?),
        };
        Some(PasswordHash {
            cost,
            salt: b64url_decode(o.get("salt")?.as_str()?)?,
            hash: b64url_decode(o.get("hash")?.as_str()?)?,
        })
    }
}

/// A count out of a stored object.
fn count(o: &Object, key: &str) -> Option<u32> {
    match o.get(key)? {
        Value::Int(i) => u32::try_from(*i).ok(),
        _ => None,
    }
}

// ------------------------------------------------------------------ user ---

/// An account on the platform. V1 has exactly one, the owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    pub id: String,
    pub email: String,
    pub password: PasswordHash,
    /// ISO-8601, e.g. `2026-11-23T10:00:00Z`.
    pub created_at: String,
}

impl User {
    /// The user as the world sees it: never the password, and never the
    /// hash.
    ///
    /// The hash is a secret. It is not "a hash" — it is the answer to
    /// "guess the password", and an answer that travels over HTTP to a
    /// browser is an answer that has left the building. The platform
    /// keeps it; the platform's users are told their own name.
    pub fn to_value(&self) -> Value {
        let mut o = Object::new();
        o.set("id", Value::str(self.id.clone()));
        o.set("email", Value::str(self.email.clone()));
        o.set("createdAt", Value::str(self.created_at.clone()));
        Value::Object(o)
    }

    /// The user as it is stored: with the password hash.
    ///
    /// This never leaves the platform. It goes into the platform's own
    /// file, and it comes back out of it.
    pub fn to_stored_value(&self) -> Value {
        let mut o = match self.to_value() {
            Value::Object(o) => o,
            _ => Object::new(),
        };
        o.set("password", self.password.to_value());
        Value::Object(o)
    }

    fn from_value(v: &Value) -> Option<Self> {
        let o = v.as_object()?;
        Some(User {
            id: o.get("id")?.as_str()?.to_string(),
            email: o.get("email")?.as_str()?.to_string(),
            password: PasswordHash::from_value(o.get("password")?)?,
            created_at: o.get("createdAt")?.as_str()?.to_string(),
        })
    }
}

/// An app the platform knows about. The document is stored whole, so the
/// platform file is self-sufficient and an app's config is not reassembled
/// from somewhere else on startup.
#[derive(Debug, Clone, PartialEq)]
pub struct AppRecord {
    pub id: String,
    pub created_at: String,
    pub doc: AppDoc,
}

impl AppRecord {
    fn to_value(&self) -> Value {
        let mut o = Object::new();
        o.set("id", Value::str(self.id.clone()));
        o.set("createdAt", Value::str(self.created_at.clone()));
        o.set("doc", self.doc.to_value());
        Value::Object(o)
    }

    fn from_value(v: &Value) -> Option<Self> {
        let o = v.as_object()?;
        Some(AppRecord {
            id: o.get("id")?.as_str()?.to_string(),
            created_at: o.get("createdAt")?.as_str()?.to_string(),
            doc: AppDoc::from_value(o.get("doc")?).ok()?,
        })
    }
}

// --------------------------------------------------------------- platform ---

/// Everything the platform persists.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Platform {
    /// The key session tokens are signed with. Generated on first setup and
    /// then stored, so tokens survive a restart. Anyone who can read the
    /// platform file can mint tokens — which is another way of saying the
    /// platform file is the platform's database and must be protected like one.
    pub jwt_secret: String,
    pub users: Vec<User>,
    pub apps: Vec<AppRecord>,
    /// Where each app's API keys are.
    ///
    /// A directory, not a copy. The preview is public — the console
    /// shows it, and it is the first few characters of a key — and the
    /// id says which row in the app's own database holds the key. The
    /// hash, the scopes and the expiry are in the app's database and
    /// nowhere else, so a platform whose file is read cannot be used to
    /// work out anybody's key.
    pub key_index: Vec<KeyDirectory>,
    /// The keys an older platform kept, waiting to be moved.
    ///
    /// The platform used to keep every key in one list of its own, and
    /// a key could be made for the whole platform rather than for one
    /// app. A key now belongs to an app and lives in that app's
    /// database, so a platform file from before that change is read
    /// into this list first. The keys here are moved into their app by
    /// [`crate::service::Service::migrate_keys`]; a key that named no
    /// app waits until somebody says which app it is for, rather than
    /// being dropped.
    pub legacy_keys: Vec<crate::apikey::LegacyKey>,
    /// The configurations that have been applied, and rolled back.
    ///
    /// The history of every application: what was applied, when, by whom,
    /// and what changed. A rollback adds a revision rather than erasing
    /// one, so the history is never rewritten — it only grows, and it is
    /// trimmed at the end.
    pub revisions: Vec<ConfigRevision>,
    /// The change plans that have been made and not yet applied.
    ///
    /// A plan is a proposal: what an apply would change, written down
    /// so that it can be looked at, argued about, and applied later. It
    /// is kept beside the history, and it is trimmed the same way.
    pub plans: Vec<ConfigPlan>,
}

/// How many revisions of one application are kept.
///
/// The history is there to be looked at, not to be a second copy of the
/// platform. Twenty is enough to see what happened and to go back to
/// something that worked; the rest is noise, and the noise is what makes
/// a platform file big.
pub const REVISION_LIMIT: usize = 20;

/// How many change plans of one application are kept.
///
/// A plan is a proposal, and a proposal that was not applied is only
/// interesting for as long as it could still be applied. Twenty is the
/// same limit as the history, and for the same reason: the platform
/// file is not an archive.
pub const PLAN_LIMIT: usize = 20;

/// One applied configuration, as the platform remembers it.
///
/// A revision says what was applied, when, by whom, and what changed. It
/// holds the configuration **as the world sees it**: the secrets are not
/// in it, and never were. The secrets stay in the application's own
/// document, and a rollback keeps the ones the caller does not change —
/// which is what makes a rollback safe to run.
#[derive(Debug, Clone, PartialEq)]
pub struct ConfigRevision {
    /// The revision's own id.
    pub id: String,
    /// The application it belongs to.
    pub app: String,
    /// When it was made.
    pub created_at: String,
    /// Who made it: the owner's id, a key's id, or `unknown`.
    pub author: String,
    /// The manifest's configuration version.
    pub version: i64,
    /// A checksum of the configuration it holds.
    pub checksum: String,
    /// What changed, in words.
    pub summary: String,
    /// How it ended: `applied`, `rolled back` or `failed`.
    pub status: String,
    /// The configuration as the world sees it — no secrets in it.
    pub config: Value,
    /// The schema as the world sees it — the collections the application
    /// declared, with no secret in it.
    ///
    /// A revision says what the application looked like when it was
    /// made, and the collections are part of that: a revision that
    /// changed them and does not say what they became is a revision
    /// that cannot be read. A revision of an older platform, made
    /// before the schema was written down, holds nothing here.
    pub schema: Option<Value>,
    /// The paths that held a secret at that revision.
    ///
    /// The paths, not the values: a history that says "there was a
    /// token here" is a history, and a history that says what the token
    /// was is a copy of the application's document. A rollback uses this
    /// to say what the application no longer holds and the caller has to
    /// give again.
    pub secrets: Vec<String>,
}

/// What an apply wants recorded.
#[derive(Debug, Clone)]
pub struct RevisionDraft {
    /// Who is applying it.
    pub author: String,
    /// What changed, in words.
    pub summary: String,
    /// How it ended: `applied` or `rolled back`.
    pub status: String,
    /// The configuration as the world sees it — no secrets in it.
    pub config: Value,
    /// The schema as the world sees it, when the change touched it.
    ///
    /// `None` when the change was to the configuration alone: the
    /// revision then says nothing about the collections, and the
    /// checksum covers the configuration on its own.
    pub schema: Option<Value>,
    /// The paths that hold a secret in it.
    pub secrets: Vec<String>,
    /// The manifest's configuration version.
    pub version: i64,
    /// A checksum of the configuration.
    pub checksum: String,
}

impl ConfigRevision {
    /// The revision as the platform writes it down.
    pub fn to_value(&self) -> Value {
        let mut o = Object::new();
        o.set("id", Value::str(self.id.clone()));
        o.set("app", Value::str(self.app.clone()));
        o.set("createdAt", Value::str(self.created_at.clone()));
        o.set("author", Value::str(self.author.clone()));
        o.set("version", Value::Int(self.version));
        o.set("checksum", Value::str(self.checksum.clone()));
        o.set("summary", Value::str(self.summary.clone()));
        o.set("status", Value::str(self.status.clone()));
        o.set("config", self.config.clone());
        if let Some(schema) = &self.schema {
            o.set("schema", schema.clone());
        }
        o.set(
            "secrets",
            Value::Array(self.secrets.iter().map(Value::str).collect()),
        );
        Value::Object(o)
    }

    /// A revision that has been written down and read back.
    pub fn from_value(v: &Value) -> Option<Self> {
        let o = v.as_object()?;
        Some(ConfigRevision {
            id: o.get("id")?.as_str()?.to_string(),
            app: o.get("app")?.as_str()?.to_string(),
            created_at: o.get("createdAt")?.as_str()?.to_string(),
            author: o.get("author")?.as_str()?.to_string(),
            version: o.get("version").and_then(Value::as_f64).unwrap_or(1.0) as i64,
            checksum: o.get("checksum")?.as_str()?.to_string(),
            summary: o.get("summary")?.as_str()?.to_string(),
            status: o.get("status")?.as_str()?.to_string(),
            config: o.get("config")?.clone(),
            schema: o
                .get("schema")
                .filter(|schema| schema.as_object().is_some())
                .cloned(),
            secrets: o
                .get("secrets")
                .and_then(Value::as_array)
                .map(|list| {
                    list.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default(),
        })
    }
}

/// What a connectivity check found.
///
/// A check is a fact about a service at a moment: the database
/// answered, or it did not, or the platform could not ask. The syntax
/// of a configuration and the reachability of its services are two
/// different questions, and the two are kept apart: a document that
/// does not pass is refused, and a service that did not answer is
/// reported.
#[derive(Debug, Clone, PartialEq)]
pub struct ConfigCheck {
    /// The service that was checked: `database`.
    pub service: String,
    /// Whether it answered. `None` when the platform could not ask:
    /// a build without a way to open a database cannot say whether one
    /// is there, and does not pretend to.
    pub ok: Option<bool>,
    /// What it said, in a line.
    pub detail: String,
}

impl ConfigCheck {
    /// The check as the platform writes it down.
    pub fn to_value(&self) -> Value {
        let mut o = Object::new();
        o.set("service", Value::str(self.service.clone()));
        o.set(
            "ok",
            match self.ok {
                Some(ok) => Value::Bool(ok),
                None => Value::Null,
            },
        );
        o.set("detail", Value::str(self.detail.clone()));
        Value::Object(o)
    }

    /// A check that was written down and read back.
    pub fn from_value(v: &Value) -> Option<Self> {
        let o = v.as_object()?;
        Some(ConfigCheck {
            service: o.get("service")?.as_str()?.to_string(),
            ok: o.get("ok").and_then(|value| value.as_bool()),
            detail: o
                .get("detail")
                .and_then(|value| value.as_str())
                .unwrap_or_default()
                .to_string(),
        })
    }
}

/// One change plan, as the platform remembers it.
///
/// A plan says what an apply would change, and it is kept so that the
/// change can be looked at, argued about, and applied later. It holds
/// the configuration **as the world sees it**: a secret is never in it,
/// and a reference to a secret stays the reference it is — a pointer
/// names a secret, it is not one.
///
/// The plan also holds the checksum of the configuration it was made
/// against. That is how a plan knows it has gone stale: the
/// configuration in force has moved on, and the plan is about a
/// configuration that is no longer there.
#[derive(Debug, Clone, PartialEq)]
pub struct ConfigPlan {
    /// The plan's own id.
    pub id: String,
    /// The application it belongs to.
    pub app: String,
    /// When it was made.
    pub created_at: String,
    /// Who made it: the owner's id, a key's id, or `unknown`.
    pub author: String,
    /// How it stands: `pending` or `applied`.
    pub status: String,
    /// What it would change, in words.
    pub summary: String,
    /// The services it would touch.
    pub services: Vec<String>,
    /// The paths it would change, and what they would change from and to.
    pub changes: Value,
    /// A checksum of the configuration that was in force when it was made.
    pub base_checksum: String,
    /// A checksum of the configuration it proposes.
    pub target_checksum: String,
    /// The configuration it proposes, as the world sees it.
    pub config: Value,
    /// The paths that hold a secret in it.
    pub secrets: Vec<String>,
    /// What was checked when it was made, and what answered.
    pub checks: Vec<ConfigCheck>,
    /// The revision the apply made, once it has been applied.
    pub revision: Option<String>,
}

/// What a plan wants recorded.
#[derive(Debug, Clone)]
pub struct ConfigPlanDraft {
    /// Who made it.
    pub author: String,
    /// What it would change, in words.
    pub summary: String,
    /// The services it would touch.
    pub services: Vec<String>,
    /// The paths it would change, and what they would change from and to.
    pub changes: Value,
    /// A checksum of the configuration that was in force when it was made.
    pub base_checksum: String,
    /// A checksum of the configuration it proposes.
    pub target_checksum: String,
    /// The configuration it proposes, as the world sees it.
    pub config: Value,
    /// The paths that hold a secret in it.
    pub secrets: Vec<String>,
    /// What was checked when it was made, and what answered.
    pub checks: Vec<ConfigCheck>,
}

impl ConfigPlan {
    /// The plan as the platform writes it down.
    pub fn to_value(&self) -> Value {
        let mut o = Object::new();
        o.set("id", Value::str(self.id.clone()));
        o.set("app", Value::str(self.app.clone()));
        o.set("createdAt", Value::str(self.created_at.clone()));
        o.set("author", Value::str(self.author.clone()));
        o.set("status", Value::str(self.status.clone()));
        o.set("summary", Value::str(self.summary.clone()));
        o.set(
            "services",
            Value::Array(self.services.iter().map(Value::str).collect()),
        );
        o.set("changes", self.changes.clone());
        o.set("baseChecksum", Value::str(self.base_checksum.clone()));
        o.set("targetChecksum", Value::str(self.target_checksum.clone()));
        o.set("config", self.config.clone());
        o.set(
            "secrets",
            Value::Array(self.secrets.iter().map(Value::str).collect()),
        );
        o.set(
            "checks",
            Value::Array(self.checks.iter().map(ConfigCheck::to_value).collect()),
        );
        o.set(
            "revision",
            match &self.revision {
                Some(id) => Value::str(id.clone()),
                None => Value::Null,
            },
        );
        Value::Object(o)
    }

    /// A plan that has been written down and read back.
    pub fn from_value(v: &Value) -> Option<Self> {
        let o = v.as_object()?;
        Some(ConfigPlan {
            id: o.get("id")?.as_str()?.to_string(),
            app: o.get("app")?.as_str()?.to_string(),
            created_at: o.get("createdAt")?.as_str()?.to_string(),
            author: o.get("author")?.as_str()?.to_string(),
            status: o.get("status")?.as_str()?.to_string(),
            summary: o.get("summary")?.as_str()?.to_string(),
            services: o
                .get("services")
                .and_then(Value::as_array)
                .map(|list| {
                    list.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default(),
            changes: o.get("changes").cloned().unwrap_or(Value::Null),
            base_checksum: o.get("baseChecksum")?.as_str()?.to_string(),
            target_checksum: o.get("targetChecksum")?.as_str()?.to_string(),
            config: o.get("config")?.clone(),
            secrets: o
                .get("secrets")
                .and_then(Value::as_array)
                .map(|list| {
                    list.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default(),
            checks: o
                .get("checks")
                .and_then(Value::as_array)
                .map(|list| list.iter().filter_map(ConfigCheck::from_value).collect())
                .unwrap_or_default(),
            revision: o
                .get("revision")
                .and_then(Value::as_str)
                .map(str::to_string),
        })
    }
}

/// A new revision id: `rev_` and 24 hex characters.
fn new_revision_id() -> String {
    let bytes = random_bytes(12);
    let mut s = String::with_capacity(28);
    s.push_str("rev_");
    for b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

/// A new plan id: `plan_` and 24 hex characters.
fn new_plan_id() -> String {
    let bytes = random_bytes(12);
    let mut s = String::with_capacity(29);
    s.push_str("plan_");
    for b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

/// One app's API keys, as the platform knows them.
///
/// The directory is a list of previews and the ids of the rows they
/// point at. It exists so a presented key can be traced to the app
/// that owns it without opening every app's database; it is not a copy
/// of the key and cannot be used as one.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct KeyDirectory {
    /// The app the keys belong to.
    pub app: String,
    /// The keys: the preview, and the id of the row in the app's own
    /// database.
    pub keys: Vec<(String, String)>,
    /// Bumped whenever the app's *set* of keys changes: one is made,
    /// or one is removed.
    ///
    /// A cached decision about a key — "this secret is this key" — is
    /// only good while the version it was made under still stands, so a
    /// key that is gone is refused at once rather than when the cache
    /// happens to expire.
    ///
    /// A key that is *changed* rather than removed — renamed, its
    /// scopes cut, revoked — carries a version of its own, in its own
    /// row in the app's database. The two are kept apart on purpose:
    /// this one is about which keys exist, and that one is about what a
    /// key may do. A change to a key is one write in one place, so it
    /// cannot leave the two disagreeing.
    pub version: u64,
}

impl KeyDirectory {
    /// A directory for an app.
    pub fn new(app: impl Into<String>) -> KeyDirectory {
        KeyDirectory {
            app: app.into(),
            keys: Vec::new(),
            version: 0,
        }
    }

    /// The key as the world sees it: never the hash.
    pub fn to_value(&self) -> Value {
        let mut o = Object::new();
        o.set("app", Value::str(self.app.clone()));
        o.set(
            "keys",
            Value::Array(
                self.keys
                    .iter()
                    .map(|(preview, id)| {
                        let mut k = Object::new();
                        k.set("preview", Value::str(preview.clone()));
                        k.set("id", Value::str(id.clone()));
                        Value::Object(k)
                    })
                    .collect(),
            ),
        );
        o.set("version", Value::Int(self.version as i64));
        Value::Object(o)
    }

    /// Read a directory.
    pub fn from_value(v: &Value) -> Option<KeyDirectory> {
        let o = v.as_object()?;
        let mut keys = Vec::new();
        if let Some(Value::Array(list)) = o.get("keys") {
            for item in list {
                let entry = item.as_object()?;
                let preview = entry.get("preview")?.as_str()?.to_string();
                let id = entry.get("id")?.as_str()?.to_string();
                keys.push((preview, id));
            }
        }
        Some(KeyDirectory {
            app: o.get("app")?.as_str()?.to_string(),
            keys,
            version: o.get("version").and_then(|v| v.as_f64()).unwrap_or(0.0) as u64,
        })
    }
}

impl Platform {
    pub fn to_value(&self) -> Value {
        let mut o = Object::new();
        o.set("version", Value::Int(1));
        o.set("jwtSecret", Value::str(self.jwt_secret.clone()));
        o.set(
            "users",
            Value::Array(self.users.iter().map(User::to_stored_value).collect()),
        );
        o.set(
            "apps",
            Value::Array(self.apps.iter().map(AppRecord::to_value).collect()),
        );
        o.set(
            "revisions",
            Value::Array(
                self.revisions
                    .iter()
                    .map(ConfigRevision::to_value)
                    .collect(),
            ),
        );
        o.set(
            "plans",
            Value::Array(self.plans.iter().map(ConfigPlan::to_value).collect()),
        );
        o.set(
            "keyIndex",
            Value::Array(self.key_index.iter().map(KeyDirectory::to_value).collect()),
        );
        // The old keys are written back while any are left, so a
        // platform that has not been migrated yet does not lose them
        // the first time it is saved.
        if !self.legacy_keys.is_empty() {
            o.set(
                "apiKeys",
                Value::Array(self.legacy_keys.iter().map(|k| k.to_value()).collect()),
            );
        }
        Value::Object(o)
    }

    pub fn from_value(v: &Value) -> Result<Self> {
        let o = v
            .as_object()
            .ok_or_else(|| Error::internal("platform file is not a JSON object"))?;
        let jwt_secret = o
            .get("jwtSecret")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let mut users = Vec::new();
        if let Some(Value::Array(list)) = o.get("users") {
            for item in list {
                users.push(User::from_value(item).ok_or_else(|| {
                    Error::internal("platform file has a user that cannot be read")
                })?);
            }
        }
        let mut apps = Vec::new();
        if let Some(Value::Array(list)) = o.get("apps") {
            for item in list {
                apps.push(AppRecord::from_value(item).ok_or_else(|| {
                    Error::internal("platform file has an app that cannot be read")
                })?);
            }
        }
        let mut key_index = Vec::new();
        if let Some(Value::Array(list)) = o.get("keyIndex") {
            for item in list {
                key_index.push(KeyDirectory::from_value(item).ok_or_else(|| {
                    Error::internal("platform file has a key directory that cannot be read")
                })?);
            }
        }
        // The keys of an older platform, which are moved into their
        // apps rather than lost.
        let mut legacy_keys = Vec::new();
        if let Some(Value::Array(list)) = o.get("apiKeys") {
            for item in list {
                legacy_keys.push(crate::apikey::LegacyKey::from_value(item).ok_or_else(|| {
                    Error::internal("platform file has an API key that cannot be read")
                })?);
            }
        }
        // The revisions of the configurations that have been applied. A
        // platform written before this had none, and that is not an
        // error: it has no history yet.
        let mut revisions = Vec::new();
        if let Some(Value::Array(list)) = o.get("revisions") {
            for item in list {
                revisions.push(ConfigRevision::from_value(item).ok_or_else(|| {
                    Error::internal("platform file has a revision that cannot be read")
                })?);
            }
        }
        // The change plans that have been made. A platform written
        // before this had none, and that is not an error: it has no
        // plan yet.
        let mut plans = Vec::new();
        if let Some(Value::Array(list)) = o.get("plans") {
            for item in list {
                plans.push(ConfigPlan::from_value(item).ok_or_else(|| {
                    Error::internal("platform file has a change plan that cannot be read")
                })?);
            }
        }
        Ok(Platform {
            jwt_secret,
            users,
            apps,
            key_index,
            legacy_keys,
            revisions,
            plans,
        })
    }

    pub fn to_json(&self) -> String {
        to_json(&self.to_value())
    }

    /// The owner, if one has been created. V1 has at most one user, so this is
    /// simply the first.
    pub fn owner(&self) -> Option<&User> {
        self.users.first()
    }

    /// One of the platform's people, by id.
    ///
    /// The people are the people who may manage the platform: each one
    /// signs in with their own email and password, and each one may
    /// change their own.
    pub fn user_by_id(&self, id: &str) -> Option<&User> {
        self.users.iter().find(|user| user.id == id)
    }

    /// One of the platform's people, by email.
    pub fn user_by_email(&self, email: &str) -> Option<&User> {
        let normalized = normalize_email(email);
        self.users.iter().find(|user| user.email == normalized)
    }

    /// Make sure a signing key exists, generating one if it does not.
    ///
    /// Returns whether a new key was created, so a caller can tell a first run
    /// from a reload.
    pub fn ensure_jwt_secret(&mut self) -> bool {
        if !self.jwt_secret.is_empty() {
            return false;
        }
        self.jwt_secret = b64url_encode(&random_bytes(32));
        true
    }

    /// The bytes session tokens are signed with.
    pub fn jwt_key(&self) -> &[u8] {
        self.jwt_secret.as_bytes()
    }

    /// Whether first-run setup still has to happen.
    pub fn needs_setup(&self) -> bool {
        self.users.is_empty()
    }

    /// An app by id.
    pub fn app(&self, id: &str) -> Option<&AppRecord> {
        self.apps.iter().find(|a| a.id == id)
    }
}

// ------------------------------------------------------------------ store ---

/// Where the platform keeps its state.
pub trait PlatformStore: Send + Sync {
    fn load(&self) -> BoxFuture<'_, Result<Platform>>;
    fn save(&self, platform: &Platform) -> BoxFuture<'_, Result<()>>;
}

/// A single JSON file: the format the first release used.
///
/// Kept only so an existing platform can be imported into SQLite by
/// [`SqliteStore::migrate_from_json`](crate::store::SqliteStore::migrate_from_json).
/// It is not the default store: platform state belongs in a database.
#[cfg(feature = "native")]
pub struct FileStore {
    path: PathBuf,
}

#[cfg(feature = "native")]
impl FileStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        FileStore { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The directory the platform file sits in — the root that per-app data
    /// directories hang off.
    pub fn root(&self) -> PathBuf {
        self.path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."))
    }

    /// The synchronous form of [`PlatformStore::load`].
    ///
    /// The JSON store exists only to import a platform written by an earlier
    /// version, and that import happens during startup where there is no
    /// executor to block on.
    pub fn load_now(&self) -> Result<Platform> {
        let text = match std::fs::read_to_string(&self.path) {
            Ok(t) => t,
            // A missing file is a platform that has not been set up yet,
            // not an error.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Platform::default()),
            Err(e) => {
                return Err(Error::internal(format!(
                    "cannot read {}: {e}",
                    self.path.display()
                )))
            }
        };
        let v = mosql::parse_json(&text).map_err(|e| {
            Error::internal(format!("{} is not valid JSON: {e}", self.path.display()))
        })?;
        Platform::from_value(&v)
    }
}

#[cfg(feature = "native")]
impl PlatformStore for FileStore {
    fn load(&self) -> BoxFuture<'_, Result<Platform>> {
        Box::pin(async move { self.load_now() })
    }

    fn save(&self, platform: &Platform) -> BoxFuture<'_, Result<()>> {
        // The platform is small, so the future owns a copy: it then borrows
        // only `self`, which is what `'_` in the signature promises.
        let platform = platform.clone();
        Box::pin(async move {
            let body = platform.to_json();
            if let Some(dir) = self.path.parent() {
                std::fs::create_dir_all(dir).map_err(|e| {
                    Error::internal(format!("cannot create {}: {e}", dir.display()))
                })?;
            }
            // Write beside the target and rename, so a crash mid-write leaves
            // the previous file intact rather than a truncated one.
            let tmp = self.path.with_extension("json.tmp");
            std::fs::write(&tmp, body)
                .map_err(|e| Error::internal(format!("cannot write {}: {e}", tmp.display())))?;
            std::fs::rename(&tmp, &self.path).map_err(|e| {
                Error::internal(format!("cannot replace {}: {e}", self.path.display()))
            })?;
            Ok(())
        })
    }
}

/// An in-memory store, for tests and for a platform that keeps state
/// elsewhere.
#[derive(Debug, Default)]
pub struct MemoryStore {
    state: std::sync::Mutex<Platform>,
}

impl MemoryStore {
    pub fn new() -> Self {
        Self::default()
    }
}

impl PlatformStore for MemoryStore {
    fn load(&self) -> BoxFuture<'_, Result<Platform>> {
        Box::pin(async move {
            self.state
                .lock()
                .map(|g| g.clone())
                .map_err(|_| Error::internal("platform store lock poisoned"))
        })
    }

    fn save(&self, platform: &Platform) -> BoxFuture<'_, Result<()>> {
        let platform = platform.clone();
        Box::pin(async move {
            self.state
                .lock()
                .map(|mut g| *g = platform)
                .map_err(|_| Error::internal("platform store lock poisoned"))
        })
    }
}

// ------------------------------------------------------------- onboarding ---

/// The email is lowercased before it is stored, so `Ada@x.com` and
/// `ada@x.com` are one account rather than two.
pub fn normalize_email(email: &str) -> String {
    email.trim().to_ascii_lowercase()
}

/// A minimal email check: something, an `@`, a dot in the domain. It is not
/// RFC 5322, and it is not trying to be — it exists to catch a typo, not to
/// decide whether mail can be delivered.
pub fn check_email(email: &str) -> Result<String> {
    let normalized = normalize_email(email);
    let valid = !normalized.is_empty()
        && normalized.len() <= 254
        && normalized
            .chars()
            .all(|c| c.is_ascii() && !c.is_ascii_control() && !c.is_whitespace())
        && match normalized.split_once('@') {
            Some((local, domain)) => {
                !local.is_empty()
                    && !domain.is_empty()
                    && !domain.starts_with('.')
                    && !domain.ends_with('.')
                    && domain.contains('.')
            }
            None => false,
        };
    if valid {
        Ok(normalized)
    } else {
        Err(Error::unprocessable(format!(
            "{email:?} is not a valid email address"
        )))
    }
}

/// Password rules. Deliberately short and explicit, so the reason is in the
/// message rather than in a validator someone has to read.
pub fn check_password(password: &str) -> Result<()> {
    if password.chars().count() < MIN_PASSWORD_LEN {
        return Err(Error::unprocessable(format!(
            "password must be at least {MIN_PASSWORD_LEN} characters"
        )));
    }
    if password.len() > 1024 {
        return Err(Error::unprocessable("password is too long"));
    }
    Ok(())
}

/// Create the owner account at the production cost, which is Argon2id.
pub fn create_owner(
    platform: &mut Platform,
    email: &str,
    password: &str,
    now: i64,
) -> Result<User> {
    create_owner_with(platform, email, password, now, ARGON2_COST)
}

/// Add another person who may manage the platform.
///
/// The platform is not one person's account: it is theirs. A second
/// person signs in with their own email and password, and their own
/// session token says who they are.
///
/// The address must be one nobody has: two people with one address
/// would be two people with one password.
pub fn add_user_with(
    platform: &mut Platform,
    email: &str,
    password: &str,
    now: i64,
    cost: impl Into<PasswordCost>,
) -> Result<User> {
    let email = check_email(email)?;
    check_password(password)?;
    if platform.user_by_email(&email).is_some() {
        return Err(Error::conflict("that address already has an account"));
    }
    let user = User {
        id: random_id(),
        email,
        password: PasswordHash::hash_with(password, cost),
        created_at: iso8601(now),
    };
    platform.users.push(user.clone());
    Ok(user)
}

/// Change a person's email.
///
/// The address must be one nobody has, and it must be an address: a
/// person who cannot be reached cannot be asked for anything.
pub fn set_user_email(platform: &mut Platform, id: &str, email: &str) -> Result<User> {
    let email = check_email(email)?;
    if let Some(other) = platform.user_by_email(&email) {
        if other.id != id {
            return Err(Error::conflict("that address already has an account"));
        }
    }
    let Some(index) = platform.users.iter().position(|user| user.id == id) else {
        return Err(Error::not_found("no such person"));
    };
    platform.users[index].email = email;
    Ok(platform.users[index].clone())
}

/// Change a person's password.
///
/// The old password is not asked for here: the caller has already
/// checked it — the person asking is signed in, and a session token is
/// the proof.
pub fn set_user_password(platform: &mut Platform, id: &str, password: &str) -> Result<User> {
    check_password(password)?;
    let Some(index) = platform.users.iter().position(|user| user.id == id) else {
        return Err(Error::not_found("no such person"));
    };
    platform.users[index].password = PasswordHash::hash(password);
    Ok(platform.users[index].clone())
}

/// [`create_owner`](create_owner) at an explicit cost.
///
/// A bare number of rounds is PBKDF2, which is what this took before
/// Argon2id: `create_owner_with(..., 1000)` still means a thousand PBKDF2
/// rounds. Only tests should pass anything but [`ARGON2_COST`]: a lower
/// cost makes a stored password cheaper to guess.
pub fn create_owner_with(
    platform: &mut Platform,
    email: &str,
    password: &str,
    now: i64,
    cost: impl Into<PasswordCost>,
) -> Result<User> {
    if !platform.needs_setup() {
        return Err(Error::conflict(
            "this platform already has an owner; sign in instead",
        ));
    }
    let email = check_email(email)?;
    check_password(password)?;
    let user = User {
        id: random_id(),
        email,
        password: PasswordHash::hash_with(password, cost),
        created_at: iso8601(now),
    };
    platform.users.push(user.clone());
    Ok(user)
}

/// Check an email and password.
///
/// The hash is computed even when the email is unknown, so the time taken does
/// not say whether the account exists.
pub fn verify_login<'a>(platform: &'a Platform, email: &str, password: &str) -> Result<&'a User> {
    let normalized = normalize_email(email);
    match platform.users.iter().find(|u| u.email == normalized) {
        Some(user) if user.password.verify(password) => Ok(user),
        Some(_) => Err(Error::unauthorized("email or password is incorrect")),
        None => {
            // Burn the same work a real check would. Skipping it would make an
            // unknown email answer measurably faster, which is enough to tell
            // which addresses have accounts. With no accounts at all there is
            // nothing to distinguish, so nothing needs burning.
            let cost = platform
                .users
                .first()
                .map(|u| u.password.cost)
                .unwrap_or(PasswordCost::Pbkdf2(1));
            black_box(PasswordHash::hash_with(password, cost));
            Err(Error::unauthorized("email or password is incorrect"))
        }
    }
}

/// A session token for `user`.
pub fn issue_token(user: &User, secret: &[u8], now: i64, ttl_secs: i64) -> String {
    let claims = Claims::new(&user.id, &user.email, ROLE_OWNER, now, ttl_secs);
    crate::jwt::encode(&claims, secret)
}

// ------------------------------------------------------------------- time ---

/// Keep a value alive so the compiler cannot delete the work that produced it.
fn black_box<T>(value: T) -> T {
    std::hint::black_box(value)
}

/// A source of wall-clock time, in seconds since the Unix epoch.
///
/// The default is the operating system's clock. A host that has none of its
/// own — a Worker, where the only time is the one the platform hands over —
/// installs its own with [`set_clock`] before anything asks for the time.
pub type Clock = fn() -> i64;

static CLOCK: std::sync::OnceLock<Clock> = std::sync::OnceLock::new();

/// Install the clock the platform reads the time from.
///
/// The first call wins: a host that has already installed a clock cannot be
/// talked out of it, so two halves of a program cannot disagree about what
/// time it is.
pub fn set_clock(clock: Clock) {
    let _ = CLOCK.set(clock);
}

/// Whether a clock has been installed.
pub fn has_clock() -> bool {
    CLOCK.get().is_some()
}

/// Seconds since the Unix epoch.
pub fn now_secs() -> i64 {
    if let Some(clock) = CLOCK.get() {
        return clock();
    }
    // The operating system's clock is the default everywhere there is
    // one. The `native` feature is about the listener and the local
    // file, not about whether the program has an operating system: the
    // serverless build has one, and the Worker does not.
    #[cfg(not(target_arch = "wasm32"))]
    {
        system_now_secs()
    }
    // Without an operating system there is no clock to read, and a program
    // that has not installed one has a bug rather than a slow request.
    #[cfg(target_arch = "wasm32")]
    {
        panic!("no clock installed: call nanobase::platform::set_clock first")
    }
}

/// The operating system's clock.
#[cfg(not(target_arch = "wasm32"))]
fn system_now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// `1970-01-01T00:00:00Z` for an epoch-second count.
///
/// Howard Hinnant's civil-from-days algorithm: correct for every date in the
/// proleptic Gregorian calendar, without a table of month lengths.
pub fn iso8601(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (hour, minute, second) = (rem / 3600, (rem % 3600) / 60, rem % 60);

    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);

    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

// ------------------------------------------------------------------- apps ---

/// A new app id: `app_` and 24 hex characters.
fn new_app_id() -> String {
    let bytes = random_bytes(12);
    let mut s = String::with_capacity(28);
    s.push_str("app_");
    for b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

impl Platform {
    /// The index of an app, by id first and then by name.
    ///
    /// Ids are authoritative: a name can change, and a name is something a
    /// person types, so it is only a fallback.
    fn find_app_index(&self, key: &str) -> Option<usize> {
        if let Some(index) = self.apps.iter().position(|a| a.id == key) {
            return Some(index);
        }
        let wanted = key.trim().to_ascii_lowercase();
        self.apps
            .iter()
            .position(|a| a.doc.app.name.trim().to_ascii_lowercase() == wanted)
    }

    /// An app by id, or by name when no id matches.
    pub fn find_app(&self, key: &str) -> Option<&AppRecord> {
        self.find_app_index(key).map(|i| &self.apps[i])
    }

    /// An app by name, case-insensitively, so `Todos` and `todos` are one app.
    pub fn app_by_name(&self, name: &str) -> Option<&AppRecord> {
        let wanted = name.trim().to_ascii_lowercase();
        self.apps
            .iter()
            .find(|a| a.doc.app.name.trim().to_ascii_lowercase() == wanted)
    }

    /// Create an app from a document.
    ///
    /// The document is checked again here even though a caller usually reads it
    /// through [`AppDoc::load`](crate::config::AppDoc::load): a document built
    /// in code, or handed over by a future API route, has to pass the same gate
    /// as one read from a file.
    pub fn create_app(&mut self, doc: AppDoc, now: i64) -> Result<&AppRecord> {
        let record = self.prepare_app(doc, now, new_app_id())?;
        self.apps.push(record);
        Ok(self.apps.last().expect("just pushed an app"))
    }

    /// The record an app will have.
    ///
    /// The document is checked, the name is checked, and an app that
    /// has auth and no secret of its own is given one — so that two
    /// apps made from the same document do not share a key.
    ///
    /// The id is given here rather than made here, because a clone's
    /// rows are copied into its database before the clone is announced:
    /// the copy needs the id the clone will have.
    fn prepare_app(&self, mut doc: AppDoc, now: i64, id: String) -> Result<AppRecord> {
        doc.validate()?;
        if let Some(problem) = crate::config::check_app_name(&doc.app.name) {
            return Err(Error::unprocessable(format!("app name {problem}")));
        }
        doc.ensure_secret();
        let name = doc.app.name.trim().to_string();
        if let Some(existing) = self.app_by_name(&name) {
            return Err(Error::conflict(format!(
                "an app named {:?} already exists ({})",
                existing.doc.app.name, existing.id
            )));
        }
        Ok(AppRecord {
            id,
            created_at: iso8601(now),
            doc,
        })
    }

    /// Put an app that was prepared into the platform.
    ///
    /// The last step of making an app: the name is checked again here,
    /// because the platform is the only place that knows which names
    /// are taken, and a clone spends time between its plan and its
    /// announcement.
    pub fn announce_app(&mut self, record: AppRecord) -> Result<&AppRecord> {
        let name = record.doc.app.name.trim().to_string();
        if let Some(existing) = self.app_by_name(&name) {
            return Err(Error::conflict(format!(
                "an app named {:?} already exists ({})",
                existing.doc.app.name, existing.id
            )));
        }
        self.apps.push(record);
        Ok(self.apps.last().expect("just pushed an app"))
    }

    /// Rename an app. The id does not change, so anything referring to the app
    /// — a token, a config, a URL path — keeps working.
    pub fn rename_app(&mut self, key: &str, new_name: &str) -> Result<&AppRecord> {
        let index = self
            .find_app_index(key)
            .ok_or_else(|| Error::not_found(format!("no app for {key:?}")))?;
        if let Some(problem) = crate::config::check_app_name(new_name) {
            return Err(Error::unprocessable(format!("app name {problem}")));
        }
        let new_name = new_name.trim().to_string();
        if let Some(other) = self.app_by_name(&new_name) {
            if other.id != self.apps[index].id {
                return Err(Error::conflict(format!(
                    "an app named {new_name:?} already exists ({})",
                    other.id
                )));
            }
        }
        self.apps[index].doc.app.name = new_name;
        Ok(&self.apps[index])
    }

    /// Copy an app to a new one.
    ///
    /// The configuration and the schema always come along. The rows come
    /// only when the request asks for them, and where they go is worked
    /// out first — see [`crate::clone`] for the rules.
    ///
    /// The rows themselves are not copied here: this is the catalog, and
    /// the catalog does not know where the rows live. The service copies
    /// them once the app exists.
    pub fn clone_app(
        &mut self,
        key: &str,
        request: &CloneRequest,
        now: i64,
    ) -> Result<(AppRecord, ClonePlan)> {
        let (record, plan) = self.plan_clone(key, request, now)?;
        let created = self.announce_app(record)?.clone();
        Ok((created, plan))
    }

    /// The clone, ready to be made: its document, its id, and the plan.
    ///
    /// Nothing is written. The id is reserved here so that the rows
    /// can be copied into the clone's own database before the clone is
    /// announced — a clone that cannot be finished leaves nothing
    /// behind, and a crash in the middle leaves an app that was never
    /// there rather than one whose rows are missing.
    pub fn plan_clone(
        &self,
        key: &str,
        request: &CloneRequest,
        now: i64,
    ) -> Result<(AppRecord, ClonePlan)> {
        let source = self
            .find_app(key)
            .ok_or_else(|| Error::not_found(format!("no app for {key:?}")))?
            .clone();
        let plan = crate::clone::plan(&source, request)?;
        let record = self.prepare_app(plan.doc.clone(), now, new_app_id())?;
        Ok((record, plan))
    }

    /// Delete an app.
    ///
    /// `confirm` must be the app's id. Deleting an app deletes its data, and
    /// an id is not something a person types by accident — a name is, which is
    /// exactly why a name is not accepted here.
    pub fn remove_app(&mut self, key: &str, confirm: &str) -> Result<AppRecord> {
        let index = self
            .find_app_index(key)
            .ok_or_else(|| Error::not_found(format!("no app for {key:?}")))?;
        let id = self.apps[index].id.clone();
        if confirm != id {
            return Err(Error::bad_request(format!(
                "refusing to delete {id}: pass --confirm {id}"
            )));
        }
        Ok(self.apps.remove(index))
    }

    /// Forget an app, without asking for a confirmation.
    ///
    /// The way back out of a creation that went wrong: the app was made
    /// and then its rows could not be written, and an app that exists
    /// without its rows is worse than no app. The confirmation of
    /// [`Platform::remove_app`] is for a person who means to delete
    /// something; this is the platform tidying up after itself.
    pub fn forget_app(&mut self, id: &str) -> Option<AppRecord> {
        let index = self.apps.iter().position(|a| a.id == id)?;
        Some(self.apps.remove(index))
    }

    /// Replace an app's document, keeping its id and creation time.
    ///
    /// The import-over-an-existing-app path: a user with an edited export
    /// wants the app to become that, not to gain a second app.
    pub fn replace_app(&mut self, key: &str, doc: AppDoc) -> Result<&AppRecord> {
        let index = self
            .find_app_index(key)
            .ok_or_else(|| Error::not_found(format!("no app for {key:?}")))?;
        doc.validate()?;
        let name = doc.app.name.trim().to_string();
        if let Some(other) = self.app_by_name(&name) {
            if other.id != self.apps[index].id {
                return Err(Error::conflict(format!(
                    "an app named {name:?} already exists ({})",
                    other.id
                )));
            }
        }
        // An application that has auth and no secret of its own is given
        // one here, wherever the change came from: an application that
        // takes an email and a password and cannot sign anybody in is
        // broken, and the way it was broken must not depend on which
        // route the change arrived by.
        let mut doc = doc;
        doc.ensure_secret();
        self.apps[index].doc = doc;
        Ok(&self.apps[index])
    }

    /// Record a revision of an application's configuration.
    ///
    /// The revision is stamped with the time and given an id of its own.
    /// It holds the configuration as the world sees it: the secrets are
    /// not in it, and the application's own document keeps them.
    pub fn record_revision(&mut self, app: &str, draft: RevisionDraft, now: i64) -> ConfigRevision {
        let revision = ConfigRevision {
            id: new_revision_id(),
            app: app.to_string(),
            created_at: iso8601(now),
            author: draft.author,
            version: draft.version,
            checksum: draft.checksum,
            summary: draft.summary,
            status: draft.status,
            config: draft.config,
            schema: draft.schema,
            secrets: draft.secrets,
        };
        self.revisions.push(revision.clone());
        self.trim_revisions(app);
        revision
    }

    /// Keep the history of one application to its limit.
    ///
    /// The oldest go first: the newest are the ones anybody is looking
    /// at, and the history is a tail, not an archive.
    fn trim_revisions(&mut self, app: &str) {
        let count = self.revisions.iter().filter(|r| r.app == app).count();
        if count <= REVISION_LIMIT {
            return;
        }
        let mut drop = count - REVISION_LIMIT;
        self.revisions.retain(|revision| {
            if drop > 0 && revision.app == app {
                drop -= 1;
                return false;
            }
            true
        });
    }

    /// The revision in force for an application, if it has one.
    ///
    /// The newest of the application's revisions: the configuration
    /// that is in force is the one that was applied last.
    pub fn current_revision(&self, app: &str) -> Option<&ConfigRevision> {
        self.revisions.iter().rev().find(|r| r.app == app)
    }

    /// The revisions of one application, newest first.
    pub fn revisions_of(&self, app: &str) -> Vec<&ConfigRevision> {
        let mut found: Vec<&ConfigRevision> =
            self.revisions.iter().filter(|r| r.app == app).collect();
        found.reverse();
        found
    }

    /// Put an application's record back, as it was.
    ///
    /// An apply is one change to the platform: the application and the
    /// revision that records it. When the store cannot take the change,
    /// the application goes back to what it was — so a failed write
    /// leaves no half-applied configuration behind.
    pub fn restore_app(&mut self, key: &str, record: AppRecord) -> Result<()> {
        let index = self
            .find_app_index(key)
            .ok_or_else(|| Error::not_found(format!("no app for {key:?}")))?;
        self.apps[index] = record;
        Ok(())
    }

    /// One revision of one application.
    ///
    /// The application's own id is part of the question: a revision
    /// belongs to the app it was made for, and to no other.
    pub fn find_revision(&self, app: &str, id: &str) -> Option<&ConfigRevision> {
        self.revisions.iter().find(|r| r.app == app && r.id == id)
    }

    // ------------------------------------------------------------- plans ---

    /// Write a change plan down.
    ///
    /// The plan is stamped with the time and given an id of its own.
    /// It holds the configuration as the world sees it: a secret is
    /// not in it, and a reference stays the reference it is.
    pub fn record_plan(&mut self, app: &str, draft: ConfigPlanDraft, now: i64) -> ConfigPlan {
        let plan = ConfigPlan {
            id: new_plan_id(),
            app: app.to_string(),
            created_at: iso8601(now),
            author: draft.author,
            status: "pending".to_string(),
            summary: draft.summary,
            services: draft.services,
            changes: draft.changes,
            base_checksum: draft.base_checksum,
            target_checksum: draft.target_checksum,
            config: draft.config,
            secrets: draft.secrets,
            checks: draft.checks,
            revision: None,
        };
        self.plans.push(plan.clone());
        self.trim_plans(app);
        plan
    }

    /// Keep the plans of one application to its limit.
    ///
    /// The oldest go first, as they do in the history: the newest are
    /// the ones anybody is looking at.
    fn trim_plans(&mut self, app: &str) {
        let count = self.plans.iter().filter(|p| p.app == app).count();
        if count <= PLAN_LIMIT {
            return;
        }
        let mut drop = count - PLAN_LIMIT;
        self.plans.retain(|plan| {
            if drop > 0 && plan.app == app {
                drop -= 1;
                return false;
            }
            true
        });
    }

    /// The plans of one application, newest first.
    pub fn plans_of(&self, app: &str) -> Vec<&ConfigPlan> {
        let mut found: Vec<&ConfigPlan> = self.plans.iter().filter(|p| p.app == app).collect();
        found.reverse();
        found
    }

    /// One plan of one application.
    ///
    /// The application's own id is part of the question: a plan
    /// belongs to the app it was made for, and to no other.
    pub fn find_plan(&self, app: &str, id: &str) -> Option<&ConfigPlan> {
        self.plans.iter().find(|p| p.app == app && p.id == id)
    }

    /// Say that a plan has been applied, and by which revision.
    ///
    /// The plan and the revision are written down together, so the
    /// plan and the history never disagree about what happened.
    pub fn mark_plan_applied(&mut self, app: &str, id: &str, revision: &str) -> bool {
        let Some(plan) = self.plans.iter_mut().find(|p| p.app == app && p.id == id) else {
            return false;
        };
        plan.status = "applied".to_string();
        plan.revision = Some(revision.to_string());
        true
    }

    /// Take a plan back to being pending.
    ///
    /// A write that failed leaves the plan as it was: it was not
    /// applied, and saying so would be a lie.
    pub fn reset_plan(&mut self, app: &str, id: &str) {
        if let Some(plan) = self.plans.iter_mut().find(|p| p.app == app && p.id == id) {
            plan.status = "pending".to_string();
            plan.revision = None;
        }
    }

    // ------------------------------------------------------------- keys ---

    /// The directory for an app's keys.
    pub fn key_directory(&self, app: &str) -> Option<&KeyDirectory> {
        self.key_index.iter().find(|d| d.app == app)
    }

    /// The apps a presented key might belong to, and the rows that hold
    /// them.
    ///
    /// The preview is the first few characters of the key, which the
    /// console shows anyway; it says which app to ask, and the row's id
    /// says which row to read. Nothing here can be used as a key.
    ///
    /// There is usually one answer. Two keys may share a preview — it
    /// is a few characters, not the whole key — so every answer is
    /// returned, and the secret itself decides between them.
    pub fn find_keys(&self, preview: &str) -> Vec<(String, String)> {
        let mut found = Vec::new();
        for directory in &self.key_index {
            for (known, id) in &directory.keys {
                if known == preview {
                    found.push((directory.app.clone(), id.clone()));
                }
            }
        }
        found
    }

    /// Remember that an app has a key.
    ///
    /// The version goes up, so anything cached about the app's keys is
    /// known to be stale.
    pub fn register_key(&mut self, app: &str, preview: &str, id: &str) {
        let index = match self.key_index.iter().position(|d| d.app == app) {
            Some(index) => index,
            None => {
                self.key_index.push(KeyDirectory::new(app));
                self.key_index.len() - 1
            }
        };
        let directory = &mut self.key_index[index];
        directory.keys.retain(|(_, known)| known != id);
        directory.keys.push((preview.to_string(), id.to_string()));
        directory.version += 1;
    }

    /// Forget a key.
    pub fn unregister_key(&mut self, app: &str, id: &str) {
        let Some(index) = self.key_index.iter().position(|d| d.app == app) else {
            return;
        };
        let directory = &mut self.key_index[index];
        directory.keys.retain(|(_, known)| known != id);
        directory.version += 1;
    }

    /// Forget every key of an app.
    ///
    /// What happens when an app is removed: the rows are in the app's
    /// own database and go with it, and the directory stops pointing at
    /// them.
    pub fn forget_app_keys(&mut self, app: &str) {
        self.key_index.retain(|d| d.app != app);
    }

    /// The version of an app's key directory.
    ///
    /// Zero when the app has no directory: there are no keys, so there
    /// is nothing cached that could be stale.
    pub fn key_version(&self, app: &str) -> u64 {
        self.key_directory(app).map(|d| d.version).unwrap_or(0)
    }

    /// App names, sorted case-insensitively, for listing.
    pub fn app_names(&self) -> Vec<&str> {
        let mut names: Vec<&str> = self.apps.iter().map(|a| a.doc.app.name.as_str()).collect();
        names.sort_unstable_by_key(|n| n.to_ascii_lowercase());
        names
    }
}

impl AppRecord {
    /// Where this app's own data lives, under the platform's root.
    ///
    /// Each app gets a directory of its own, which is what "each app gets its
    /// own database" means for the engines that are files rather than servers.
    pub fn data_dir(&self, root: &Path) -> PathBuf {
        root.join("apps").join(&self.id)
    }

    /// The SQLite file for this app, when its database is `sqlite` with no
    /// explicit path.
    pub fn sqlite_path(&self, root: &Path) -> PathBuf {
        self.data_dir(root).join("app.db")
    }
}
