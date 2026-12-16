//! An app's configuration, schema and seed data — the unit the CLI exports,
//! imports and stores in the platform database.
//!
//! The shape is the file a user hands to `nanobase import`:
//!
//! ```json
//! {
//!   "meta":   { "nanobaseVersion": "1.0.0", "includesData": true },
//!   "app":    { "name": "Config Case", "type": "remote" },
//!   "config": { "auth": {…}, "database": {…}, "storage": {…},
//!               "email": null, "acl": {…} },
//!   "schema": { "todos": { "columns": { "id": { "type": "integer" } } } },
//!   "data":   { "todos": [ { "title": "Launch" } ] }
//! }
//! ```
//!
//! Parsing and validation are separate steps on purpose: [`AppDoc::from_value`]
//! reads the shape and collects *every* problem it can find, so a user with a
//! broken file is told about all of it at once instead of one error per run.
//! A document that parses is not necessarily valid — [`AppDoc::validate`] is
//! the gate, and it is what import calls.
//!
//! Secrets (the auth secret, OAuth client secrets, storage keys) are part of
//! the shape because a user has to be able to write them down. They are not
//! part of a *shareable* export: [`AppDoc::to_json_redacted`] blanks them.

use std::collections::BTreeMap;
use std::fmt;

use mosql::{to_json, Object, Value};

/// The `meta.nanobaseVersion` this build writes.
pub const NANOBASE_VERSION: &str = "1.0.0";

/// The shape of an app document this build understands.
///
/// A document that says a higher number was written by a newer
/// platform, and is refused whole: half-loading a document is worse
/// than not loading it.
pub const CONFIG_VERSION: i64 = 1;

/// The fields of the `config.email` block that hold a secret.
///
/// The block is read now — it names the provider it talks to — and
/// these two fields are the ones that carry a credential: the API key
/// of the HTTP providers and the password of SMTP. They are redacted,
/// named, and held to the `meta.includesSecrets` promise like any other.
pub const EMAIL_SECRET_FIELDS: [&str; 2] = ["apiKey", "password"];

/// The identity providers the authentication engine knows.
///
/// The list is the one the engine ships its presets for. A document
/// that names a provider the engine does not have is a provider that is
/// enabled and never signs anybody in — a typo that looks like a
/// configuration — so the name is refused rather than stored.
///
/// The engine and this list must agree: `better-auth-core` checks its
/// own presets against this constant, so a provider added there
/// without being added here fails the build rather than the user.
pub const AUTH_PROVIDERS: [&str; 36] = [
    "apple",
    "atlassian",
    "cloudflare",
    "cognito",
    "discord",
    "dropbox",
    "facebook",
    "figma",
    "github",
    "gitlab",
    "google",
    "huggingface",
    "kakao",
    "kick",
    "line",
    "linear",
    "linkedin",
    "microsoft",
    "naver",
    "notion",
    "paybin",
    "paypal",
    "polar",
    "railway",
    "reddit",
    "roblox",
    "salesforce",
    "slack",
    "spotify",
    "tiktok",
    "twitch",
    "twitter",
    "vercel",
    "vk",
    "wechat",
    "zoom",
];

/// The mail providers the platform knows how to name.
///
/// Each has its own fields, and a field that belongs to another
/// provider is refused: the point of naming a provider is that the
/// configuration is that provider's, not a bag of keys the platform
/// hopes to make sense of.
pub const EMAIL_PROVIDERS: [&str; 7] = [
    "smtp", "resend", "postmark", "sendgrid", "mailgun", "ses", "brevo",
];

/// The fields each mail provider has of its own.
///
/// The keys every provider has — `enabled`, `provider`, `from`,
/// `replyTo` — are not here: they are the provider's own in the sense
/// that they mean the same thing to all of them.
pub fn email_provider_fields(provider: &str) -> &'static [&'static str] {
    match provider {
        "smtp" => &["host", "port", "user", "password", "secure"],
        "resend" | "postmark" | "sendgrid" | "brevo" => &["apiKey"],
        "mailgun" => &["apiKey", "domain"],
        "ses" => &["apiKey", "region"],
        _ => &[],
    }
}

/// The fields a mail provider cannot do without.
///
/// The API key is not among them: it usually comes from the
/// environment (`SECRET_EMAIL_API_KEY`), and a document that leaves it
/// out is a document that is complete once the environment has spoken.
pub fn email_provider_required(provider: &str) -> &'static [&'static str] {
    match provider {
        "smtp" => &["host"],
        "mailgun" => &["domain"],
        "ses" => &["region"],
        _ => &[],
    }
}

/// A checksum of a value.
///
/// The manifest's own checksum: a revision can be compared with
/// another without reading either of them, and a configuration can be
/// told from the one it was. The digest is over the value's own JSON,
/// so two configurations with the same shape and the same values have
/// the same checksum, and two that differ anywhere do not.
pub fn checksum_of(value: &Value) -> String {
    let text = mosql::to_json(value);
    let digest = crate::crypto::sha256(text.as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A checksum of what a revision holds.
///
/// A revision holds the configuration as the world sees it and the
/// schema beside it, and the checksum covers both: two revisions that
/// hold the same thing have the same checksum, and two that do not do
/// not. A revision that changed the collections therefore does not
/// carry the checksum of a change to the configuration alone, which is
/// what makes the checksum worth comparing.
pub fn state_checksum_of(config: &Value, schema: Option<&Value>) -> String {
    let mut state = Object::new();
    state.set("config", config.clone());
    state.set(
        "schema",
        match schema {
            Some(schema) => schema.clone(),
            None => Value::Null,
        },
    );
    checksum_of(&Value::Object(state))
}

/// One thing wrong with a document, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    /// Dot-separated path into the document, e.g. `config.storage.local.basePath`.
    pub path: String,
    /// What is wrong, in one sentence.
    pub message: String,
}

impl fmt::Display for Issue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.path, self.message)
    }
}

impl Issue {
    pub fn new(path: impl Into<String>, message: impl Into<String>) -> Self {
        Issue {
            path: path.into(),
            message: message.into(),
        }
    }
}

/// A document that could not be accepted. Carries at least one [`Issue`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError {
    pub issues: Vec<Issue>,
}

impl ConfigError {
    pub fn new(issues: Vec<Issue>) -> Self {
        ConfigError { issues }
    }

    /// One issue, for callers that bail on the first problem.
    pub fn one(path: impl Into<String>, message: impl Into<String>) -> Self {
        ConfigError {
            issues: vec![Issue::new(path, message)],
        }
    }

    /// `config` problems are the caller's mistake: 422, not 500.
    pub fn status(&self) -> u16 {
        422
    }

    /// The platform's error envelope, with `errors` keyed by field path so a
    /// form can highlight each one.
    ///
    /// ```json
    /// { "name": "Unprocessable", "message": "2 problems",
    ///   "code": 422, "className": "unprocessable",
    ///   "errors": { "config.storage.type": "unknown storage type \"disk\"" } }
    /// ```
    pub fn to_wire(&self) -> Value {
        let mut errors = Object::new();
        for issue in &self.issues {
            // Later issues on the same path lose; the first is the one to fix.
            if errors.get(&issue.path).is_none() {
                errors.set(issue.path.clone(), Value::str(issue.message.clone()));
            }
        }
        let mut o = Object::new();
        o.set("name", Value::str("Unprocessable"));
        o.set(
            "message",
            Value::str(format!(
                "{} problem{}",
                self.issues.len(),
                plural(self.issues.len())
            )),
        );
        o.set("code", Value::Int(i64::from(self.status())));
        o.set("className", Value::str("unprocessable"));
        o.set("errors", Value::Object(errors));
        Value::Object(o)
    }
}

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, issue) in self.issues.iter().enumerate() {
            if i > 0 {
                f.write_str("; ")?;
            }
            write!(f, "{}: {}", issue.path, issue.message)?;
        }
        Ok(())
    }
}

impl std::error::Error for ConfigError {}

/// A document problem is the caller's mistake, so it becomes the 422 the
/// platform answers with. Every field path travels in the message, which is
/// what makes the error actionable; [`ConfigError::to_wire`] is the form that
/// also carries them as a map.
impl From<ConfigError> for uflite::error::Error {
    fn from(e: ConfigError) -> Self {
        uflite::error::Error::unprocessable(e.to_string())
    }
}

/// `meta` — what wrote the file, and what it contains.
#[derive(Debug, Clone, PartialEq)]
pub struct Meta {
    pub nanobase_version: String,
    /// The shape of the document itself. `1` is the shape this build knows.
    pub config_version: Option<i64>,
    /// Whether the `data` block is present (and so will overwrite rows).
    pub includes_data: bool,
    /// Whether secrets are present in cleartext. Always `false` in a redacted
    /// export; a reader should refuse to trust a file that claims `false` and
    /// then carries a secret anyway.
    pub includes_secrets: bool,
}

impl Default for Meta {
    fn default() -> Self {
        Meta {
            nanobase_version: NANOBASE_VERSION.to_string(),
            config_version: None,
            includes_data: false,
            // A document that does not mention the flag is treated as
            // carrying no secrets — which is what a document written
            // by a model should be.
            includes_secrets: false,
        }
    }
}

/// `app` — the human-facing identity.
#[derive(Debug, Clone, PartialEq)]
pub struct AppMeta {
    pub name: String,
    /// `local` or `remote`. `remote` means the app's database is a hosted
    /// service rather than a file on this machine.
    pub app_type: AppType,
    /// What the app is for, in words. Shown to whoever reads the app.
    pub description: Option<String>,
}

/// Where an app's data lives, from the user's point of view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppType {
    Local,
    Remote,
}

impl AppType {
    pub fn as_str(self) -> &'static str {
        match self {
            AppType::Local => "local",
            AppType::Remote => "remote",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "local" => Some(AppType::Local),
            "remote" => Some(AppType::Remote),
            _ => None,
        }
    }
}

/// `config.database` — which engine holds this app's own tables, and how to
/// reach it. `auth.database` reuses the same shape.
#[derive(Debug, Clone, PartialEq)]
pub struct DatabaseConfig {
    pub kind: DbKind,
    /// The `type` string as written, so export is not lossy.
    pub raw_type: String,
    pub url: Option<String>,
    pub token: Option<String>,
    /// Which cloud the rows are in, when the user says so.
    ///
    /// This is the answer to a question a URL cannot always answer. A
    /// `postgres://` URL names a protocol, not a cloud: Neon, Vercel
    /// Postgres and Supabase all speak it, and their endpoints and their
    /// sessions differ. A `mysql://` URL is the same story — TiDB Cloud
    /// and PlanetScale both speak MySQL over HTTP, and they are not
    /// interchangeable. So the user may name the cloud, and the name is
    /// what the platform uses.
    ///
    /// With no name here, the cloud is worked out from the URL, as it
    /// always was.
    pub provider: Option<DbProvider>,
}

impl Default for DatabaseConfig {
    fn default() -> Self {
        DatabaseConfig {
            kind: DbKind::Sqlite,
            raw_type: "sqlite".to_string(),
            url: None,
            token: None,
            provider: None,
        }
    }
}

impl DatabaseConfig {
    /// Read a database configuration out of a document value.
    ///
    /// The same shape `config.database` has in an app document, read the
    /// same way — but a failure is an error rather than an issue, because
    /// a connection test is asking "is this right?" and the answer has to
    /// say what is wrong with it.
    pub fn from_value(v: &Value) -> Result<DatabaseConfig, String> {
        let mut issues = Vec::new();
        let config = read_database(Some(v), "database", &mut issues, true);
        if let Some(issue) = issues.first() {
            return Err(issue.message.clone());
        }
        Ok(config)
    }

    /// The configuration, as a document value.
    pub fn to_value(&self) -> Value {
        database_to_value(self)
    }

    /// An engine that needs no connection details at all.
    pub fn is_embedded(&self) -> bool {
        matches!(self.kind, DbKind::Memory | DbKind::Sqlite)
    }

    /// Whether the app's rows have somewhere to live.
    ///
    /// An app with no database yet is a template: it can be imported,
    /// shared and cloned, and it becomes an app with rows when it is
    /// pointed at a database.
    pub fn is_configured(&self) -> bool {
        !matches!(self.kind, DbKind::None)
    }

    /// A serverless engine: reached over HTTP, with no socket held open
    /// and no interactive transaction.
    ///
    /// The URL is what says so. A `postgres://` or `mysql://` URL names a
    /// provider — Neon, TiDB, PlanetScale — and those are serverless. A
    /// `tcp://` URL names a socket, and a socket is not serverless.
    pub fn is_serverless(&self) -> bool {
        match self.kind {
            DbKind::None | DbKind::Memory | DbKind::Sqlite => false,
            _ => match self.url.as_deref().map(str::trim) {
                Some(url) => !url.starts_with("tcp://"),
                None => false,
            },
        }
    }

    /// The engine a URL names, if it names one.
    ///
    /// A provider URL says what it is: `libsql://` is libSQL, `d1://` is
    /// D1, `postgres://` is PostgreSQL, `mysql://` is MySQL. A URL that
    /// names no engine — an `http://` service, a `tcp://` socket — says
    /// nothing, and `None` is the answer.
    pub fn kind_from_url(url: &str) -> Option<DbKind> {
        let scheme = url.split_once("://")?.0.trim().to_ascii_lowercase();
        Some(match scheme.as_str() {
            "libsql" | "turso" => DbKind::Libsql,
            "d1" | "cloudflare" => DbKind::D1,
            "postgres" | "postgresql" => DbKind::Postgres,
            "mysql" | "tidb" | "pscale" | "planetscale" => DbKind::Mysql,
            _ => return None,
        })
    }

    /// The cloud the rows are in, when it is known.
    ///
    /// With no provider named, the cloud is worked out from the URL —
    /// but only when the database is opened, because a URL may be
    /// changed without the document being re-read.
    pub fn provider_name(&self) -> Option<&'static str> {
        self.provider.map(|p| p.as_str())
    }

    /// A reachable engine: one that needs a URL.
    pub fn needs_url(&self) -> bool {
        !matches!(self.kind, DbKind::None | DbKind::Memory | DbKind::Sqlite)
    }
}

/// The engines an app can be pointed at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DbKind {
    /// No database yet.
    ///
    /// The app exists — its schema, its rules, its auth — and its rows
    /// have nowhere to live yet. A clone of an app in a serverless
    /// database is in this state until somebody says which database it
    /// should have, because a platform cannot make a Turso database for
    /// itself and copying the URL would point it at the original.
    None,
    /// In-process, gone on restart. Demos and tests.
    Memory,
    /// A local file. The default.
    Sqlite,
    /// libSQL/Turso: SQLite over HTTP, batched statements.
    Libsql,
    /// PostgreSQL, Neon, Supabase.
    Postgres,
    /// MySQL, PlanetScale.
    Mysql,
    /// Cloudflare D1.
    D1,
}

impl DbKind {
    /// Every spelling accepted in `config.*.database.type`.
    ///
    /// Aliases matter because users write the *provider* they think of
    /// (`"neon"`, `"turso"`, `"planetscale"`), not the protocol.
    pub fn parse(s: &str) -> Option<(DbKind, &'static str)> {
        let kind = match s.to_ascii_lowercase().as_str() {
            "none" => DbKind::None,
            "memory" => DbKind::Memory,
            "sqlite" | "sqlite3" | "local" => DbKind::Sqlite,
            "libsql" | "turso" => DbKind::Libsql,
            "postgres" | "postgresql" | "pg" | "neon" | "supabase" => DbKind::Postgres,
            "mysql" | "planetscale" => DbKind::Mysql,
            "d1" | "cloudflare" => DbKind::D1,
            _ => return None,
        };
        let canonical = match kind {
            DbKind::None => "none",
            DbKind::Memory => "memory",
            DbKind::Sqlite => "sqlite",
            DbKind::Libsql => "libsql",
            DbKind::Postgres => "postgres",
            DbKind::Mysql => "mysql",
            DbKind::D1 => "d1",
        };
        Some((kind, canonical))
    }

    pub fn as_str(self) -> &'static str {
        match self {
            DbKind::None => "none",
            DbKind::Memory => "memory",
            DbKind::Sqlite => "sqlite",
            DbKind::Libsql => "libsql",
            DbKind::Postgres => "postgres",
            DbKind::Mysql => "mysql",
            DbKind::D1 => "d1",
        }
    }

    /// Whether this engine has somewhere to point.
    ///
    /// An in-process database has nowhere to point, and a database that
    /// does not exist yet has nowhere to point *either* — the URL is
    /// what makes it exist. A local file has one, and it is the path
    /// beside the app.
    pub fn takes_url(self) -> bool {
        !matches!(self, DbKind::None | DbKind::Memory)
    }

    /// Whether this engine has a credential.
    ///
    /// A local file and an in-process database do not: there is nobody
    /// to authenticate to. The engines that speak over a network do.
    pub fn takes_token(self) -> bool {
        matches!(
            self,
            DbKind::Libsql | DbKind::D1 | DbKind::Postgres | DbKind::Mysql
        )
    }

    /// Every accepted spelling, for error messages.
    pub fn all_names() -> &'static [&'static str] {
        &[
            "none",
            "memory",
            "sqlite",
            "libsql",
            "turso",
            "postgres",
            "neon",
            "mysql",
            "planetscale",
            "d1",
        ]
    }
}

/// Which cloud an app's rows are in.
///
/// The `type` says the protocol; this says the cloud. They are not the
/// same thing, and the difference matters: the protocol says how to
/// speak to the database, and the cloud says where the request goes and
/// what it must look like when it arrives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DbProvider {
    /// Turso, over libSQL.
    Turso,
    /// Cloudflare D1.
    D1,
    /// Neon, or Vercel Postgres.
    Neon,
    /// TiDB Cloud Serverless.
    Tidb,
    /// PlanetScale, over Vitess.
    PlanetScale,
}

impl DbProvider {
    /// The name as it is written in a document.
    pub fn as_str(self) -> &'static str {
        match self {
            DbProvider::Turso => "turso",
            DbProvider::D1 => "d1",
            DbProvider::Neon => "neon",
            DbProvider::Tidb => "tidb",
            DbProvider::PlanetScale => "planetscale",
        }
    }

    /// Read a provider's name.
    ///
    /// The names people use are accepted, not only the canonical ones:
    /// `libsql` is Turso, `cloudflare` is D1, `pscale` is PlanetScale, and
    /// `postgres` is the protocol Neon speaks.
    pub fn parse(name: &str) -> Option<DbProvider> {
        match name.trim().to_ascii_lowercase().as_str() {
            "turso" | "libsql" => Some(DbProvider::Turso),
            "d1" | "cloudflare" => Some(DbProvider::D1),
            "neon" | "vercel" | "postgres" | "postgresql" | "supabase" => Some(DbProvider::Neon),
            "tidb" | "tidbcloud" => Some(DbProvider::Tidb),
            "planetscale" | "pscale" | "vitess" => Some(DbProvider::PlanetScale),
            _ => None,
        }
    }

    /// Every name a provider answers to, for a message that lists them.
    pub fn all_names() -> &'static [&'static str] {
        &["turso", "d1", "neon", "tidb", "planetscale"]
    }

    /// The protocol this cloud speaks.
    ///
    /// This is what the `type` of a document has to agree with: a Turso
    /// database is libSQL, a Neon database is PostgreSQL, and a TiDB or
    /// PlanetScale database is MySQL.
    pub fn kind(self) -> DbKind {
        match self {
            DbProvider::Turso => DbKind::Libsql,
            DbProvider::D1 => DbKind::D1,
            DbProvider::Neon => DbKind::Postgres,
            DbProvider::Tidb | DbProvider::PlanetScale => DbKind::Mysql,
        }
    }

    /// The same cloud, as the driver knows it.
    pub fn core(self) -> mosql_core::driver::Provider {
        match self {
            DbProvider::Turso => mosql_core::driver::Provider::Turso,
            DbProvider::D1 => mosql_core::driver::Provider::D1,
            DbProvider::Neon => mosql_core::driver::Provider::Neon,
            DbProvider::Tidb => mosql_core::driver::Provider::Tidb,
            DbProvider::PlanetScale => mosql_core::driver::Provider::PlanetScale,
        }
    }

    /// The cloud the driver names, as this platform names it.
    pub fn from_core(provider: mosql_core::driver::Provider) -> DbProvider {
        match provider {
            mosql_core::driver::Provider::Turso => DbProvider::Turso,
            mosql_core::driver::Provider::D1 => DbProvider::D1,
            mosql_core::driver::Provider::Neon => DbProvider::Neon,
            mosql_core::driver::Provider::Tidb => DbProvider::Tidb,
            mosql_core::driver::Provider::PlanetScale => DbProvider::PlanetScale,
        }
    }
}

/// `config.storage` — where user uploads go.
#[derive(Debug, Clone, PartialEq)]
pub struct StorageConfig {
    pub kind: StorageKind,
    pub local: Option<LocalStorage>,
    pub s3: Option<S3Storage>,
}

impl Default for StorageConfig {
    fn default() -> Self {
        StorageConfig {
            kind: StorageKind::Local,
            local: Some(LocalStorage::default()),
            s3: None,
        }
    }
}

/// Local disk, or an S3-compatible service (R2, MinIO, B2, …).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageKind {
    Local,
    S3,
}

impl StorageKind {
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "local" | "disk" | "file" => Some(StorageKind::Local),
            "s3" | "r2" | "minio" => Some(StorageKind::S3),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            StorageKind::Local => "local",
            StorageKind::S3 => "s3",
        }
    }
}

/// A directory on this machine.
#[derive(Debug, Clone, PartialEq)]
pub struct LocalStorage {
    pub base_path: String,
    pub public_url: String,
}

impl Default for LocalStorage {
    fn default() -> Self {
        LocalStorage {
            base_path: "./data/files".to_string(),
            // No public URL is named, so the platform serves the files
            // itself. A URL here says that something else does.
            public_url: String::new(),
        }
    }
}

/// An S3-compatible bucket. Keys are optional here because they usually come
/// from `SECRET_S3_ACCESS_KEY` / `SECRET_S3_SECRET_KEY` instead of a file.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct S3Storage {
    pub endpoint: Option<String>,
    pub bucket: Option<String>,
    pub region: Option<String>,
    pub access_key: Option<String>,
    pub secret_key: Option<String>,
    pub force_path_style: bool,
}

/// `config.auth` — how users prove who they are.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AuthConfig {
    /// A separate database for identities, when the app's own tables should
    /// not hold them.
    pub database: Option<DatabaseConfig>,
    pub secret: Option<String>,
    pub providers: BTreeMap<String, Provider>,
    pub features: Features,
    pub redis: RedisConfig,
}

impl AuthConfig {
    /// Is anything actually turned on? An app with no auth is legitimate —
    /// a public read-only API, for instance — and must not be forced to
    /// configure a secret.
    pub fn is_enabled(&self) -> bool {
        self.features.email_password || self.providers.values().any(|p| p.enabled)
    }

    /// Enabled provider names, sorted.
    pub fn enabled_providers(&self) -> Vec<&str> {
        self.providers
            .iter()
            .filter(|(_, p)| p.enabled)
            .map(|(name, _)| name.as_str())
            .collect()
    }
}

/// One external identity provider: `google`, `github`, `facebook`, …
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Provider {
    pub enabled: bool,
    pub client_id: Option<String>,
    pub client_secret: Option<String>,
}

/// Feature flags under `config.auth.features`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Features {
    pub email_password: bool,
}

/// `config.auth.redis` — a shared session cache, for more than one process.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RedisConfig {
    pub enabled: bool,
    pub url: Option<String>,
}

/// `config.acl` — permission rules. Kept as raw JSON: the evaluator owns the
/// rule shape, and the platform must be able to store rules it does not
/// understand yet rather than refuse the file.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AclConfig {
    pub enabled: bool,
    pub rules: Vec<Value>,
}

/// `config.cors` — what a browser may do with this app's API.
///
/// The platform has one CORS policy of its own, and an app may have
/// another: an app that is served from one place and read from another
/// needs to say so, and an app that is read only by its own page needs
/// to say that too. An app with CORS switched off inherits the
/// platform's policy; an app with it switched on and no origins listed
/// allows nothing.
#[derive(Debug, Clone, PartialEq)]
pub struct CorsConfig {
    pub enabled: bool,
    /// The origins allowed. `*` allows any origin.
    pub origins: Vec<String>,
    /// Whether a credentialed request is allowed.
    pub allow_credentials: bool,
    /// How long a browser may cache the preflight answer, in seconds.
    pub max_age: u64,
}

impl Default for CorsConfig {
    fn default() -> CorsConfig {
        CorsConfig {
            enabled: false,
            origins: Vec::new(),
            allow_credentials: false,
            // Ten minutes: long enough that a browser does not ask again
            // on every navigation, short enough that changing the list of
            // origins takes effect without a restart.
            max_age: 600,
        }
    }
}

impl CorsConfig {
    /// The origins, as one comma-separated string.
    pub fn origins_joined(&self) -> String {
        self.origins.join(",")
    }
}

/// `schema` — declared collections and their columns.
pub type Schema = BTreeMap<String, CollectionDef>;

/// One collection's columns, in declaration order.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CollectionDef {
    pub columns: BTreeMap<String, ColumnDef>,
}

impl CollectionDef {
    /// The primary key column, if the file declares one.
    pub fn primary(&self) -> Option<(&str, &ColumnDef)> {
        self.columns
            .iter()
            .find(|(_, c)| c.primary)
            .map(|(n, c)| (n.as_str(), c))
    }
}

/// One column.
#[derive(Debug, Clone, PartialEq)]
pub struct ColumnDef {
    pub kind: ColumnType,
    /// The `type` string as written, so export is not lossy.
    pub raw_type: String,
    pub primary: bool,
    pub auto_increment: bool,
    pub not_null: bool,
    pub unique: bool,
    pub default: Option<Value>,
}

impl ColumnDef {
    pub fn new(kind: ColumnType) -> Self {
        ColumnDef {
            raw_type: kind.as_str().to_string(),
            kind,
            primary: false,
            auto_increment: false,
            not_null: false,
            unique: false,
            default: None,
        }
    }
}

/// The column types an app can declare.
///
/// These are storage types, not API types: the API's six field types
/// (`string`, `number`, `integer`, `boolean`, `datetime`, `json`) map onto
/// them, and this is the superset a file is allowed to say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnType {
    Integer,
    Real,
    Text,
    Boolean,
    Datetime,
    Json,
}

impl ColumnType {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s.to_ascii_lowercase().as_str() {
            "integer" | "int" | "bigint" => ColumnType::Integer,
            "real" | "number" | "float" | "double" | "numeric" | "decimal" => ColumnType::Real,
            "text" | "string" | "varchar" | "char" => ColumnType::Text,
            "boolean" | "bool" => ColumnType::Boolean,
            "datetime" | "timestamp" | "date" => ColumnType::Datetime,
            "json" | "jsonb" => ColumnType::Json,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            ColumnType::Integer => "integer",
            ColumnType::Real => "real",
            ColumnType::Text => "text",
            ColumnType::Boolean => "boolean",
            ColumnType::Datetime => "datetime",
            ColumnType::Json => "json",
        }
    }

    /// Does `value` fit in a column of this type?
    ///
    /// Deliberately strict: `1` is not text, `"1"` is not an integer, and a
    /// boolean is not the string `"true"`. Seed data that only works because
    /// the engine coerces it is a bug that surfaces later, in a query.
    pub fn accepts(self, value: &Value) -> bool {
        match self {
            ColumnType::Integer => match value {
                Value::Int(_) => true,
                Value::Float(f) => f.fract() == 0.0,
                _ => false,
            },
            ColumnType::Real => matches!(value, Value::Int(_) | Value::Float(_)),
            ColumnType::Text => matches!(value, Value::Str(_) | Value::Date(_)),
            ColumnType::Boolean => matches!(value, Value::Bool(_)),
            ColumnType::Datetime => match value {
                Value::Date(_) => true,
                Value::Str(s) => looks_like_datetime(s),
                _ => false,
            },
            ColumnType::Json => !matches!(value, Value::Null),
        }
    }
}

/// A light check for an ISO-8601 date or date-time: `YYYY-MM-DD`, optionally
/// with a `T`-separated time.
fn looks_like_datetime(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() < 10 {
        return false;
    }
    let digits = |r: std::ops::Range<usize>| b[r].iter().all(|c| c.is_ascii_digit());
    digits(0..4) && b[4] == b'-' && digits(5..7) && b[7] == b'-' && digits(8..10)
}

/// `data` — rows to create on import, keyed by collection.
pub type Data = BTreeMap<String, Vec<Value>>;

/// The whole document.
#[derive(Debug, Clone, PartialEq)]
pub struct AppDoc {
    pub meta: Meta,
    pub app: AppMeta,
    pub config: AppConfig,
    pub schema: Schema,
    pub data: Data,
}

/// `config` — everything but schema and data.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AppConfig {
    pub auth: AuthConfig,
    pub database: DatabaseConfig,
    pub storage: StorageConfig,
    pub email: Option<Value>,
    pub acl: AclConfig,
    pub cors: CorsConfig,
    pub webhooks: WebhookConfig,
}

/// The outbound webhooks an application has.
///
/// The block says where the news goes: a list of endpoints, each with a
/// URL, a secret, and the events it wants. The events the application
/// delivers at all are named here too, so an application that wants
/// nothing does not have to say so in every endpoint.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WebhookConfig {
    /// Whether any webhook is delivered at all.
    pub enabled: bool,
    /// The events this application delivers. Empty means all of them.
    pub events: Vec<String>,
    /// Where the news goes.
    pub endpoints: Vec<WebhookEndpointConfig>,
}

/// One endpoint: where the news goes, and how it is signed.
///
/// Everything here is a configuration rather than a client, which is the
/// point: the next receiver of the same shape is one more of these, and
/// no code at all.
#[derive(Debug, Clone, PartialEq)]
pub struct WebhookEndpointConfig {
    /// The endpoint's name, so a delivery can be traced back to it.
    pub id: String,
    /// Where the request goes.
    pub url: String,
    /// The shared secret the body is signed with. It may be a secret
    /// reference, and then it is resolved before the delivery.
    pub secret: String,
    /// The events this endpoint wants. Empty means all of them.
    pub events: Vec<String>,
    /// How the body is signed.
    pub signature: crate::adapter::Signature,
    /// The header the signature goes in.
    pub signature_header: String,
    /// How the request proves who sent it.
    pub auth: crate::adapter::Auth,
    /// Headers of the caller's own.
    pub headers: Vec<(String, String)>,
}

impl AppConfig {
    /// The configuration as the world sees it: with the secrets taken
    /// out.
    ///
    /// The configuration on its own, so that a caller who needs only
    /// this part of a document does not have to copy the whole of it —
    /// the schema and the rows are none of the caller's business, and
    /// copying them is the expensive part.
    pub fn redacted_value(&self) -> Value {
        let mut copy = self.clone();
        copy.redact();
        copy.redact_urls();
        config_to_value(&copy)
    }

    /// Take the secrets out of the configuration.
    ///
    /// A reference is a pointer to a secret, not the secret: an export
    /// that keeps the pointer is still a document somebody can use, and
    /// one that keeps an empty credential is not.
    pub fn redact(&mut self) {
        if !self.auth.secret.as_deref().is_some_and(is_reference) {
            self.auth.secret = None;
        }
        for p in self.auth.providers.values_mut() {
            if !p.client_secret.as_deref().is_some_and(is_reference) {
                p.client_secret = None;
            }
        }
        if let Some(db) = &mut self.auth.database {
            if !db.token.as_deref().is_some_and(is_reference) {
                db.token = None;
            }
        }
        // The app's own database: the token is the password of the
        // connection, and it is the one secret most likely to be in the
        // document, because it is the one an operator typed.
        if !self.database.token.as_deref().is_some_and(is_reference) {
            self.database.token = None;
        }
        if let Some(s3) = &mut self.storage.s3 {
            if !s3.access_key.as_deref().is_some_and(is_reference) {
                s3.access_key = None;
            }
            if !s3.secret_key.as_deref().is_some_and(is_reference) {
                s3.secret_key = None;
            }
        }
        // The webhook endpoints: a secret written down rather than
        // pointed at is a secret, and it leaves with the redaction.
        for endpoint in &mut self.webhooks.endpoints {
            if !endpoint.secret.is_empty() && !is_reference(&endpoint.secret) {
                endpoint.secret.clear();
            }
            redact_credential(&mut endpoint.auth);
        }
        // The mail block names its provider, and two of the fields a
        // provider has are named as secrets.
        if let Some(Value::Object(email)) = &mut self.email {
            for field in EMAIL_SECRET_FIELDS {
                if email
                    .get(field)
                    .and_then(Value::as_str)
                    .is_some_and(|v| !v.is_empty() && !is_reference(v))
                {
                    email.remove(field);
                }
            }
        }
    }

    /// Take the credentials out of every URL the configuration holds.
    pub fn redact_urls(&mut self) {
        for url in [
            self.database.url.as_mut(),
            self.auth.database.as_mut().and_then(|db| db.url.as_mut()),
        ]
        .into_iter()
        .flatten()
        {
            *url = without_credentials(url);
        }
    }
}

impl AppDoc {
    /// A valid, empty app: SQLite, local storage, no auth, no rules, no
    /// tables. What `nanobase app new` writes.
    pub fn empty(name: impl Into<String>) -> Self {
        AppDoc {
            meta: Meta::default(),
            app: AppMeta {
                name: name.into(),
                app_type: AppType::Local,
                description: None,
            },
            config: AppConfig {
                database: DatabaseConfig::default(),
                storage: StorageConfig::default(),
                ..AppConfig::default()
            },
            schema: Schema::new(),
            data: Data::new(),
        }
    }

    /// Read a document and check it, reporting every problem from either
    /// stage. Nothing panics on odd input: a string where an object was
    /// expected, an unknown engine name, a row that does not fit its column.
    ///
    /// This is the one call a caller wants. A document that parses but is not
    /// valid is not useful, and reporting the two kinds of problem separately
    /// makes a user fix them one run at a time.
    pub fn from_value(v: &Value) -> Result<Self, ConfigError> {
        Self::from_value_with_secrets(v, &Secrets::default())
    }

    /// The same, with the references resolved from a source.
    ///
    /// A document may point at a secret instead of carrying it, and
    /// this is where the pointer is followed: the source is the only
    /// place a value may come from, and a reference the source does not
    /// hold is refused with its path rather than stored and failed at
    /// the first request.
    ///
    /// The promise in `meta.includesSecrets` is held to the *file*, and
    /// the file is read before the references are resolved: a document
    /// that points at a secret does not carry one, and a document that
    /// says it carries none is not lying.
    pub fn from_value_with_secrets(v: &Value, secrets: &Secrets) -> Result<Self, ConfigError> {
        let mut issues = Vec::new();
        // The file, for the promise. The reader's own problems are
        // reported below, from the resolved document.
        let mut ignored = Vec::new();
        let file_doc = Self::read(v, &mut ignored);
        let mut promise = Vec::new();
        file_doc.check_secret_promise(&mut promise);
        issues.extend(promise);
        // The references, and what they resolve to.
        let (resolved, reference_issues) = resolve_references(v, secrets);
        issues.extend(reference_issues);
        let mut doc = Self::read(&resolved, &mut issues);
        // A reference that resolved is a secret the platform put in, so
        // the document says so: the promise is about the document that
        // is held, and this one holds a secret now.
        if !doc.secret_paths().is_empty() {
            doc.meta.includes_secrets = true;
        }
        let doc = doc.overlay(secrets);
        doc.check(&mut issues);
        if issues.is_empty() {
            Ok(doc)
        } else {
            Err(ConfigError::new(issues))
        }
    }

    /// Parse a JSON string, then check it. A file that is not JSON at all is
    /// one issue.
    pub fn parse(input: &str) -> Result<Self, ConfigError> {
        let v = mosql::parse_json(input)
            .map_err(|e| ConfigError::one("$", format!("not valid JSON: {e}")))?;
        Self::from_value(&v)
    }

    /// Read the shape only, without checking it.
    ///
    /// For a document whose secrets will come from the environment: read,
    /// [`overlay`](AppDoc::overlay), then [`validate`](AppDoc::validate).
    /// [`load`](AppDoc::load) does those three steps in order.
    pub fn read_str(input: &str) -> Result<Self, ConfigError> {
        let v = mosql::parse_json(input)
            .map_err(|e| ConfigError::one("$", format!("not valid JSON: {e}")))?;
        Self::read_value(&v)
    }

    /// [`read_str`](AppDoc::read_str) for an already-parsed [`Value`].
    pub fn read_value(v: &Value) -> Result<Self, ConfigError> {
        let mut issues = Vec::new();
        let doc = Self::read(v, &mut issues);
        if issues.is_empty() {
            Ok(doc)
        } else {
            Err(ConfigError::new(issues))
        }
    }

    /// Read a document, fill in what the environment supplies, then check it.
    ///
    /// This is what the platform does with an imported file: a document that
    /// leaves its database URL to `SECRET_DATA_DB_URL` is complete, and must
    /// not be refused for omitting it.
    pub fn load(input: &str, secrets: &Secrets) -> Result<Self, ConfigError> {
        let v = mosql::parse_json(input)
            .map_err(|e| ConfigError::one("$", format!("not valid JSON: {e}")))?;
        Self::from_value_with_secrets(&v, secrets)
    }

    /// Check a document that was built in code rather than read from a file.
    ///
    /// [`parse`](AppDoc::parse) already does this, so this is only needed for
    /// an [`AppDoc`] assembled field by field.
    pub fn validate(&self) -> Result<(), ConfigError> {
        let mut issues = Vec::new();
        self.check_secret_promise(&mut issues);
        self.check(&mut issues);
        // The references: a document that points at a secret that is
        // not set cannot work, and it is told so here rather than at
        // the first request that needs it.
        let (_, reference_issues) = resolve_references(&self.to_value(), &Secrets::default());
        issues.extend(reference_issues);
        if issues.is_empty() {
            Ok(())
        } else {
            Err(ConfigError::new(issues))
        }
    }

    /// The document as JSON, secrets included. Round-trips through
    /// [`parse`](AppDoc::parse).
    pub fn to_json(&self) -> String {
        to_json(&self.to_value())
    }

    /// Give the app a signing secret, if it has auth and no secret of its
    /// own.
    ///
    /// The document may leave `config.auth.secret` out — the platform
    /// generates one rather than refusing the file. This is where that
    /// happens, at the moment the app is made, so that two apps made from
    /// the same document do not share a key.
    pub fn ensure_secret(&mut self) -> bool {
        if !self.config.auth.is_enabled() || self.config.auth.secret.is_some() {
            return false;
        }
        let bytes = crate::crypto::random_bytes(32);
        let secret = bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
        self.config.auth.secret = Some(secret);
        // The document now carries a secret, and it says so: the flag
        // is a promise about the file, and the platform keeps its own
        // promises.
        self.meta.includes_secrets = true;
        true
    }

    /// The document as JSON with secrets replaced by `null` and
    /// `meta.includesSecrets` set to `false`. This is what a user shares, and
    /// what the CLI writes unless it is asked not to.
    pub fn to_json_redacted(&self) -> String {
        let mut copy = self.clone();
        copy.redact();
        copy.redact_urls();
        copy.to_json()
    }

    /// Blank every secret in place.
    ///
    /// Every secret the document holds: the auth secret, the providers'
    /// client secrets, the auth database's token, the app's own
    /// database token, the storage keys, and the mail credentials. A
    /// document that has been redacted is safe to write down, to paste
    /// into a ticket, and to hand to somebody else.
    ///
    /// What is left is the shape: which database the app talks to, which
    /// providers it uses, which bucket it writes to — and the URL, which
    /// may itself carry a password. A URL with credentials in it is a
    /// secret too, and [`Config::redact_urls`] takes that one away.
    pub fn redact(&mut self) {
        self.meta.includes_secrets = false;
        self.config.redact();
    }

    /// Take the credentials out of every URL the document holds.
    ///
    /// A URL with a user name and a password in it is a secret, and
    /// redacting the token beside it is not enough: `postgres://me:hunter2@host/db`
    /// says the password twice. What is left is `postgres://host/db` —
    /// enough to say which database it is, not enough to open it.
    pub fn redact_urls(&mut self) {
        self.config.redact_urls();
    }

    /// The document as the world sees it: with the secrets taken out.
    ///
    /// The same redaction the shareable export uses. An answer that
    /// carries an app's document must not carry its database password:
    /// anybody who may read the app list may read every app's
    /// credentials, and a program with `apps:read` is not the owner.
    pub fn redacted_value(&self) -> Value {
        let mut copy = self.clone();
        copy.redact();
        copy.redact_urls();
        copy.to_value()
    }

    /// The paths of the fields that hold a secret.
    ///
    /// The document is handed out without its secrets, and this says
    /// which fields they were in — so a person editing the document can
    /// be told "there is a token here" without being told the token.
    pub fn secret_paths(&self) -> Vec<String> {
        let mut paths = Vec::new();
        // A reference names a secret without carrying it, so it is not
        // one: the list says where a *value* is, and a document that
        // only points at one carries nothing.
        if self
            .config
            .database
            .token
            .as_deref()
            .is_some_and(|v| !is_reference(v))
        {
            paths.push("config.database.token".to_string());
        }
        if has_credentials(self.config.database.url.as_deref()) {
            paths.push("config.database.url".to_string());
        }
        if let Some(db) = &self.config.auth.database {
            if db.token.as_deref().is_some_and(|v| !is_reference(v)) {
                paths.push("config.auth.database.token".to_string());
            }
            if has_credentials(db.url.as_deref()) {
                paths.push("config.auth.database.url".to_string());
            }
        }
        if self
            .config
            .auth
            .secret
            .as_deref()
            .is_some_and(|v| !is_reference(v))
        {
            paths.push("config.auth.secret".to_string());
        }
        for (at, endpoint) in self.config.webhooks.endpoints.iter().enumerate() {
            if !endpoint.secret.is_empty() && !is_reference(&endpoint.secret) {
                paths.push(format!("config.webhooks.endpoints.{at}.secret"));
            }
            for (field, value) in credential_secrets(&endpoint.auth) {
                if !value.is_empty() && !is_reference(&value) {
                    paths.push(format!("config.webhooks.endpoints.{at}.auth.{field}"));
                }
            }
        }
        for (name, provider) in &self.config.auth.providers {
            if provider
                .client_secret
                .as_deref()
                .is_some_and(|v| !is_reference(v))
            {
                paths.push(format!("config.auth.providers.{name}.clientSecret"));
            }
        }
        if let Some(s3) = &self.config.storage.s3 {
            if s3.access_key.as_deref().is_some_and(|v| !is_reference(v)) {
                paths.push("config.storage.s3.accessKey".to_string());
            }
            if s3.secret_key.as_deref().is_some_and(|v| !is_reference(v)) {
                paths.push("config.storage.s3.secretKey".to_string());
            }
        }
        // The mail block names its provider, and two of the fields a
        // provider has are named as secrets: a secret is a secret
        // whichever block it is written in.
        if let Some(Value::Object(email)) = &self.config.email {
            for field in EMAIL_SECRET_FIELDS {
                if email
                    .get(field)
                    .and_then(Value::as_str)
                    .is_some_and(|v| !v.is_empty() && !is_reference(v))
                {
                    paths.push(format!("config.email.{field}"));
                }
            }
        }
        paths
    }

    /// The names of every collection that holds data but is not declared in
    /// `schema`. Legal — the app creates the table on first write — but worth
    /// reporting, because a typo in `schema` silently produces a new table.
    pub fn undeclared_data_collections(&self) -> Vec<&str> {
        self.data
            .keys()
            .filter(|k| !self.schema.contains_key(*k))
            .map(String::as_str)
            .collect()
    }
}

// ---------------------------------------------------------------- reading ---

/// Does this URL carry credentials?
fn has_credentials(url: Option<&str>) -> bool {
    let Some(url) = url else {
        return false;
    };
    let Some((_, rest)) = url.split_once("://") else {
        return false;
    };
    let authority = match rest.find(['/', '?']) {
        Some(index) => &rest[..index],
        None => rest,
    };
    authority.contains('@')
}

/// A URL with its user name and password taken out.
///
/// The host, the port, the path and the query stay: the URL still says
/// which database it is. What goes is the part that opens it.
fn without_credentials(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.to_string();
    };
    let (authority, after) = match rest.find(['/', '?']) {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, ""),
    };
    match authority.rsplit_once('@') {
        Some((_, hostport)) => format!("{scheme}://{hostport}{after}"),
        None => url.to_string(),
    }
}

fn opt_str<'a>(o: &'a Object, key: &str) -> Option<&'a str> {
    o.get(key).and_then(Value::as_str)
}

fn opt_bool(o: &Object, key: &str, default: bool) -> bool {
    o.get(key).and_then(Value::as_bool).unwrap_or(default)
}

fn req_str<'a>(o: &'a Object, key: &str, path: &str, issues: &mut Vec<Issue>) -> Option<&'a str> {
    match o.get(key) {
        Some(Value::Str(s)) => Some(s.as_str()),
        Some(_) => {
            issues.push(Issue::new(path, "must be a string"));
            None
        }
        None => {
            issues.push(Issue::new(path, "is required"));
            None
        }
    }
}

/// The rule an app's display name follows, shared by the config validator and
/// by the platform's rename and create paths so the two cannot disagree.
///
/// Returns the problem when there is one. Letters, digits, spaces, `-` and `_`
/// are allowed: this is a name a person types, not a database identifier.
pub fn check_app_name(name: &str) -> Option<&'static str> {
    if name.is_empty() {
        return Some("is required");
    }
    if name.chars().count() > 63 {
        return Some("must be 63 characters or fewer");
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_'))
    {
        return Some("may only contain letters, digits, spaces, - and _");
    }
    None
}

/// `[A-Za-z][A-Za-z0-9_]{0,62}` — a name that is safe as a table or column
/// on every engine once quoted, which `mosql` does.
///
/// Both cases are allowed because apps write camelCase columns (`userId`) and
/// snake_case ones (`user_id`); the engine does not care once the identifier
/// is quoted, and refusing one style would break real documents.
/// The names that belong to the platform.
///
/// A collection may not be called one of these: the app's own sign-in
/// lives under `/api/v1/auth`, its files under `/api/v1/storage`, the
/// health check under `/api/v1/health`, and the platform's own two
/// surfaces under `/api/v1/platform` and `/api/v1/management`. A
/// collection with one of those names is a route that cannot be
/// reached.
pub const RESERVED_COLLECTIONS: [&str; 5] = ["auth", "storage", "health", "platform", "management"];

/// The fields the platform writes on every row.
///
/// A column may not be called one of these: the platform gives every
/// row an `id` and writes `createdAt` and `updatedAt` on it, and a
/// column with one of those names is a promise the platform cannot
/// keep.
///
/// `id` is the one exception: a column called `id` that is the
/// collection's primary key *is* the platform's id, and saying so is
/// how a document asks for a numbered key.
pub const RESERVED_FIELDS: [&str; 3] = ["id", "createdAt", "updatedAt"];

fn is_name(s: &str) -> bool {
    let b = s.as_bytes();
    if b.is_empty() || b.len() > 63 {
        return false;
    }
    if !b[0].is_ascii_alphabetic() {
        return false;
    }
    b[1..]
        .iter()
        .all(|c| c.is_ascii_alphanumeric() || *c == b'_')
}

impl AppDoc {
    fn read(v: &Value, issues: &mut Vec<Issue>) -> Self {
        let root = match v.as_object() {
            Some(o) => Some(o),
            None => {
                issues.push(Issue::new("$", "the document must be a JSON object"));
                None
            }
        };
        if let Some(o) = root {
            unknown_keys(o, "", &["meta", "app", "config", "schema", "data"], issues);
        }
        AppDoc {
            meta: read_meta(root.and_then(|o| o.get("meta")), issues),
            app: read_app(root.and_then(|o| o.get("app")), issues),
            config: read_config(root.and_then(|o| o.get("config")), issues),
            schema: read_schema(root.and_then(|o| o.get("schema")), issues),
            data: read_data(root.and_then(|o| o.get("data")), issues),
        }
    }

    fn check(&self, issues: &mut Vec<Issue>) {
        if let Some(problem) = check_app_name(&self.app.name) {
            issues.push(Issue::new("app.name", problem));
        }

        // A missing secret is not a problem: the platform generates one
        // when the app is made. A secret that *is* given has to be worth
        // something — a short one is a key somebody can guess.
        if self.config.auth.is_enabled() {
            if let Some(s) = self.config.auth.secret.as_deref() {
                if s.len() < 8 {
                    issues.push(Issue::new(
                        "config.auth.secret",
                        "must be at least 8 characters (32 or more is recommended)",
                    ));
                }
            }
        }
        // Provider credentials are not required *here*: they normally come
        // from SECRET_<PROVIDER>_CLIENT_ID / _CLIENT_SECRET. A provider that
        // is enabled and still has none is reported by
        // [`incomplete_providers`](AppDoc::incomplete_providers), not refused.
        if self.config.auth.redis.enabled
            && self
                .config
                .auth
                .redis
                .url
                .as_deref()
                .unwrap_or("")
                .is_empty()
        {
            issues.push(Issue::new(
                "config.auth.redis.url",
                "is required when redis is enabled",
            ));
        }

        self.check_database(&self.config.database, "config.database", issues);
        if let Some(db) = &self.config.auth.database {
            self.check_database(db, "config.auth.database", issues);
        }
        self.check_storage(&self.config.storage, issues);
        self.check_schema(&self.schema, issues);
        self.check_data(&self.schema, &self.data, issues);
    }

    /// The promise in `meta.includesSecrets`, held to the document.
    ///
    /// The flag says what the document holds, and the document is read
    /// again to see whether it says so: a document that carries a
    /// secret and says it carries none is refused, because a shared
    /// document that leaks a credential by accident is the worst thing
    /// this platform can do.
    ///
    /// It is a separate door from [`check`](AppDoc::check) because it is
    /// about the file: a document read from the environment is checked
    /// *before* the environment fills anything in, so that a file which
    /// lies about its own secrets is refused even when the environment
    /// happens to supply one.
    fn check_secret_promise(&self, issues: &mut Vec<Issue>) {
        if self.meta.includes_secrets {
            return;
        }
        for path in self.secret_paths() {
            issues.push(Issue::new(
                path,
                "is a secret, and the document says meta.includesSecrets is false",
            ));
        }
    }

    fn check_database(&self, db: &DatabaseConfig, path: &str, issues: &mut Vec<Issue>) {
        if db.needs_url() && db.url.as_deref().unwrap_or("").is_empty() {
            issues.push(Issue::new(
                format!("{path}.url"),
                format!("is required for a \"{}\" database", db.raw_type),
            ));
        }
    }

    fn check_storage(&self, storage: &StorageConfig, issues: &mut Vec<Issue>) {
        match storage.kind {
            StorageKind::Local => match &storage.local {
                None => issues.push(Issue::new(
                    "config.storage.local",
                    "is required when storage type is \"local\"",
                )),
                Some(l) => {
                    if l.base_path.is_empty() {
                        issues.push(Issue::new(
                            "config.storage.local.basePath",
                            "must not be empty",
                        ));
                    }
                    let public_url = l.public_url.trim();
                    if !public_url.is_empty()
                        && !(public_url.starts_with("http://")
                            || public_url.starts_with("https://"))
                    {
                        issues.push(Issue::new(
                            "config.storage.local.publicUrl",
                            "must be an http:// or https:// URL",
                        ));
                    }
                }
            },
            StorageKind::S3 => match &storage.s3 {
                None => issues.push(Issue::new(
                    "config.storage.s3",
                    "is required when storage type is \"s3\"",
                )),
                Some(s3) => {
                    if s3.endpoint.as_deref().unwrap_or("").is_empty() {
                        issues.push(Issue::new("config.storage.s3.endpoint", "is required"));
                    }
                    if s3.bucket.as_deref().unwrap_or("").is_empty() {
                        issues.push(Issue::new("config.storage.s3.bucket", "is required"));
                    }
                }
            },
        }
    }

    fn check_schema(&self, schema: &Schema, issues: &mut Vec<Issue>) {
        for (name, def) in schema {
            let path = format!("schema.{name}");
            if !is_name(name) {
                issues.push(Issue::new(
                    path.clone(),
                    format!(
                        "collection name {name:?} must be letters, digits or _, starting with a letter"
                    ),
                ));
            }
            let primaries: Vec<&str> = def
                .columns
                .iter()
                .filter(|(_, c)| c.primary)
                .map(|(n, _)| n.as_str())
                .collect();
            if primaries.len() > 1 {
                issues.push(Issue::new(
                    path.clone(),
                    format!(
                        "declares {} primary keys ({}) but a collection has one",
                        primaries.len(),
                        primaries.join(", ")
                    ),
                ));
            }
            for (cname, col) in &def.columns {
                let cpath = format!("{path}.columns.{cname}");
                if !is_name(cname) {
                    issues.push(Issue::new(
                        cpath.clone(),
                        format!(
                            "column name {cname:?} must be letters, digits or _, starting with a letter"
                        ),
                    ));
                }
                if col.auto_increment && !(col.primary && col.kind == ColumnType::Integer) {
                    issues.push(Issue::new(
                        cpath.clone(),
                        "autoIncrement is only valid on an integer primary key",
                    ));
                }
                // A default is the value a row gets when the caller
                // leaves the column out, so it has to be a value the
                // column can hold. A text column whose default is a
                // number is a promise the platform cannot keep.
                if let Some(default) = &col.default {
                    if !default.is_null() && !col.kind.accepts(default) {
                        issues.push(Issue::new(
                            format!("{cpath}.default"),
                            format!(
                                "{} does not fit a {} column",
                                describe(default),
                                col.raw_type
                            ),
                        ));
                    }
                }
            }
        }
    }

    /// `data` must fit `schema` where the collection is declared. Undeclared
    /// collections are left alone — the app creates them on first write.
    fn check_data(&self, schema: &Schema, data: &Data, issues: &mut Vec<Issue>) {
        for (name, rows) in data {
            let Some(def) = schema.get(name) else {
                continue;
            };
            for (i, row) in rows.iter().enumerate() {
                let base = format!("data.{name}[{i}]");
                issues.extend(check_row(def, name, row, &base));
            }
        }
    }

    /// The document as a [`Value`], secrets included.
    pub fn to_value(&self) -> Value {
        let mut o = Object::new();
        o.set("meta", meta_to_value(&self.meta));
        o.set("app", app_meta_to_value(&self.app));
        o.set("config", config_to_value(&self.config));
        o.set("schema", schema_to_value(&self.schema));
        o.set("data", data_to_value(&self.data));
        Value::Object(o)
    }

    /// Indented JSON, for a file a human will edit. Scalars are printed by
    /// `mosql::to_json`, so string escaping is not re-implemented here.
    pub fn to_json_pretty(&self) -> String {
        let mut out = String::new();
        write_pretty(&self.to_value(), 0, &mut out);
        out.push('\n');
        out
    }

    /// [`to_json_redacted`](AppDoc::to_json_redacted), indented.
    pub fn to_json_pretty_redacted(&self) -> String {
        let mut copy = self.clone();
        copy.redact();
        copy.redact_urls();
        let mut out = String::new();
        write_pretty(&copy.to_value(), 0, &mut out);
        out.push('\n');
        out
    }
}

fn column_list(def: &CollectionDef) -> String {
    let mut names: Vec<&str> = def.columns.keys().map(String::as_str).collect();
    names.sort_unstable();
    names.join(", ")
}

/// A short, language-neutral description for "does not fit" messages.
fn describe(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Int(_) => "an integer",
        Value::Float(_) => "a number",
        Value::Str(_) | Value::Date(_) => "a string",
        Value::Array(_) => "an array",
        Value::Object(_) => "an object",
    }
}

fn write_pretty(v: &Value, indent: usize, out: &mut String) {
    let pad = "  ".repeat(indent);
    let pad_inner = "  ".repeat(indent + 1);
    match v {
        Value::Object(o) if !o.is_empty() => {
            out.push_str("{\n");
            for (i, (k, val)) in o.iter().enumerate() {
                out.push_str(&pad_inner);
                out.push_str(&to_json(&Value::str(k.clone())));
                out.push_str(": ");
                write_pretty(val, indent + 1, out);
                if i + 1 < o.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            out.push_str(&pad);
            out.push('}');
        }
        Value::Array(a) if !a.is_empty() => {
            out.push_str("[\n");
            for (i, val) in a.iter().enumerate() {
                out.push_str(&pad_inner);
                write_pretty(val, indent + 1, out);
                if i + 1 < a.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            out.push_str(&pad);
            out.push(']');
        }
        other => out.push_str(&to_json(other)),
    }
}

// ---------------------------------------------------------------- writing ---

fn meta_to_value(m: &Meta) -> Value {
    let mut o = Object::new();
    o.set("nanobaseVersion", Value::str(m.nanobase_version.clone()));
    if let Some(version) = m.config_version {
        o.set("configVersion", Value::Int(version));
    }
    o.set("includesData", Value::Bool(m.includes_data));
    o.set("includesSecrets", Value::Bool(m.includes_secrets));
    Value::Object(o)
}

fn app_meta_to_value(a: &AppMeta) -> Value {
    let mut o = Object::new();
    o.set("name", Value::str(a.name.clone()));
    o.set("type", Value::str(a.app_type.as_str()));
    match &a.description {
        Some(d) => o.set("description", Value::str(d.clone())),
        None => o.set("description", Value::Null),
    }
    Value::Object(o)
}

fn config_to_value(c: &AppConfig) -> Value {
    let mut o = Object::new();
    o.set("auth", auth_to_value(&c.auth));
    o.set("database", database_to_value(&c.database));
    o.set("storage", storage_to_value(&c.storage));
    o.set("email", c.email.clone().unwrap_or(Value::Null));
    o.set("acl", acl_to_value(&c.acl));
    o.set("cors", cors_to_value(&c.cors));
    o.set("webhooks", webhooks_to_value(&c.webhooks));
    Value::Object(o)
}

/// The outbound webhooks, as the document carries them.
fn webhooks_to_value(c: &WebhookConfig) -> Value {
    let mut o = Object::new();
    o.set("enabled", Value::Bool(c.enabled));
    o.set(
        "events",
        Value::Array(c.events.iter().map(|e| Value::str(e.clone())).collect()),
    );
    let mut endpoints = Vec::new();
    for endpoint in &c.endpoints {
        let mut e = Object::new();
        e.set("id", Value::str(endpoint.id.clone()));
        e.set("url", Value::str(endpoint.url.clone()));
        if !endpoint.secret.is_empty() {
            e.set("secret", Value::str(endpoint.secret.clone()));
        }
        if !endpoint.events.is_empty() {
            e.set(
                "events",
                Value::Array(
                    endpoint
                        .events
                        .iter()
                        .map(|e| Value::str(e.clone()))
                        .collect(),
                ),
            );
        }
        e.set("signature", Value::str(endpoint.signature.name()));
        if !endpoint.signature_header.is_empty() {
            e.set(
                "signatureHeader",
                Value::str(endpoint.signature_header.clone()),
            );
        }
        if endpoint.auth.kind() != "none" {
            e.set("auth", endpoint.auth.to_value());
        }
        if !endpoint.headers.is_empty() {
            let mut h = Object::new();
            for (name, value) in &endpoint.headers {
                h.set(name.clone(), Value::str(value.clone()));
            }
            e.set("headers", Value::Object(h));
        }
        endpoints.push(Value::Object(e));
    }
    o.set("endpoints", Value::Array(endpoints));
    Value::Object(o)
}

fn auth_to_value(a: &AuthConfig) -> Value {
    let mut o = Object::new();
    if let Some(db) = &a.database {
        o.set("database", database_to_value(db));
    }
    if let Some(secret) = &a.secret {
        o.set("secret", Value::str(secret.clone()));
    }
    if !a.providers.is_empty() {
        let mut p = Object::new();
        for (name, provider) in &a.providers {
            p.set(name.clone(), provider_to_value(provider));
        }
        o.set("providers", Value::Object(p));
    }
    let mut f = Object::new();
    f.set("emailPassword", Value::Bool(a.features.email_password));
    o.set("features", Value::Object(f));
    let mut r = Object::new();
    r.set("enabled", Value::Bool(a.redis.enabled));
    if let Some(url) = &a.redis.url {
        r.set("url", Value::str(url.clone()));
    }
    o.set("redis", Value::Object(r));
    Value::Object(o)
}

fn provider_to_value(p: &Provider) -> Value {
    let mut o = Object::new();
    o.set("enabled", Value::Bool(p.enabled));
    if let Some(id) = &p.client_id {
        o.set("clientId", Value::str(id.clone()));
    }
    if let Some(secret) = &p.client_secret {
        o.set("clientSecret", Value::str(secret.clone()));
    }
    Value::Object(o)
}

fn database_to_value(d: &DatabaseConfig) -> Value {
    let mut o = Object::new();
    o.set("type", Value::str(d.raw_type.clone()));
    if let Some(provider) = &d.provider {
        o.set("provider", Value::str(provider.as_str()));
    }
    if let Some(url) = &d.url {
        o.set("url", Value::str(url.clone()));
    }
    if let Some(token) = &d.token {
        o.set("token", Value::str(token.clone()));
    }
    Value::Object(o)
}

fn storage_to_value(s: &StorageConfig) -> Value {
    let mut o = Object::new();
    o.set("type", Value::str(s.kind.as_str()));
    if let Some(l) = &s.local {
        let mut lo = Object::new();
        lo.set("basePath", Value::str(l.base_path.clone()));
        if !l.public_url.trim().is_empty() {
            lo.set("publicUrl", Value::str(l.public_url.clone()));
        }
        o.set("local", Value::Object(lo));
    }
    if let Some(x) = &s.s3 {
        let mut so = Object::new();
        if let Some(v) = &x.endpoint {
            so.set("endpoint", Value::str(v.clone()));
        }
        if let Some(v) = &x.bucket {
            so.set("bucket", Value::str(v.clone()));
        }
        if let Some(v) = &x.region {
            so.set("region", Value::str(v.clone()));
        }
        if let Some(v) = &x.access_key {
            so.set("accessKey", Value::str(v.clone()));
        }
        if let Some(v) = &x.secret_key {
            so.set("secretKey", Value::str(v.clone()));
        }
        if x.force_path_style {
            so.set("forcePathStyle", Value::Bool(true));
        }
        o.set("s3", Value::Object(so));
    }
    Value::Object(o)
}

fn acl_to_value(a: &AclConfig) -> Value {
    let mut o = Object::new();
    o.set("enabled", Value::Bool(a.enabled));
    o.set("rules", Value::Array(a.rules.clone()));
    Value::Object(o)
}

fn cors_to_value(c: &CorsConfig) -> Value {
    let mut o = Object::new();
    o.set("enabled", Value::Bool(c.enabled));
    o.set(
        "origins",
        Value::Array(c.origins.iter().map(|o| Value::str(o.clone())).collect()),
    );
    o.set("allowCredentials", Value::Bool(c.allow_credentials));
    o.set("maxAge", Value::Int(c.max_age as i64));
    Value::Object(o)
}

fn schema_to_value(schema: &Schema) -> Value {
    let mut out = Object::new();
    for (name, def) in schema {
        let mut cols = Object::new();
        for (cname, col) in &def.columns {
            cols.set(cname.clone(), column_to_value(col));
        }
        let mut d = Object::new();
        d.set("columns", Value::Object(cols));
        out.set(name.clone(), Value::Object(d));
    }
    Value::Object(out)
}

fn column_to_value(c: &ColumnDef) -> Value {
    let mut o = Object::new();
    o.set("type", Value::str(c.raw_type.clone()));
    if c.primary {
        o.set("primary", Value::Bool(true));
    }
    if c.auto_increment {
        o.set("autoIncrement", Value::Bool(true));
    }
    if c.not_null {
        o.set("notNull", Value::Bool(true));
    }
    if c.unique {
        o.set("unique", Value::Bool(true));
    }
    if let Some(d) = &c.default {
        o.set("default", d.clone());
    }
    Value::Object(o)
}

fn data_to_value(data: &Data) -> Value {
    let mut out = Object::new();
    for (name, rows) in data {
        out.set(name.clone(), Value::Array(rows.clone()));
    }
    Value::Object(out)
}

// ---------------------------------------------------------- section readers ---

/// Check one row against the columns a collection declares.
///
/// The checks are the ones the `data` block of a document gets, and they
/// are the checks a row written through the API gets: the fields must be
/// columns, the values must fit their column, and a `notNull` column
/// without a default must be there.
///
/// `base` is the path the problems are reported under — `data.todos[0]`
/// for a document, `todos.title` for a row on its way in.
pub fn check_row(def: &CollectionDef, name: &str, row: &Value, base: &str) -> Vec<Issue> {
    let mut issues = Vec::new();
    let Some(obj) = row.as_object() else {
        issues.push(Issue::new(base.to_string(), "must be an object"));
        return issues;
    };
    for (field, value) in obj.iter() {
        let Some(col) = def.columns.get(field) else {
            issues.push(Issue::new(
                format!("{base}.{field}"),
                format!(
                    "is not a column of {name:?}; declared: {}",
                    column_list(def)
                ),
            ));
            continue;
        };
        if value.is_null() {
            continue;
        }
        if !col.kind.accepts(value) {
            issues.push(Issue::new(
                format!("{base}.{field}"),
                format!("{} does not fit a {} column", describe(value), col.raw_type),
            ));
        }
    }
    for (cname, col) in &def.columns {
        if obj.get(cname).is_some() || col.primary && col.auto_increment {
            continue;
        }
        if col.not_null && col.default.is_none() {
            issues.push(Issue::new(
                format!("{base}.{cname}"),
                "is required: the column is notNull and has no default",
            ));
        }
    }
    issues
}

/// Check a row the platform is writing.
///
/// The platform's own fields — the row's id, and the times it was made
/// and changed — are the platform's to write: a row that carries one of
/// them is not carrying a field the collection does not have, so the
/// check does not say so. A field that *is* a column stays: its value is
/// checked, and its presence counts towards a column that is required.
pub fn check_stored_row(def: &CollectionDef, name: &str, row: &Value, base: &str) -> Vec<Issue> {
    let Some(object) = row.as_object() else {
        return check_row(def, name, row, base);
    };
    let mut kept = Object::new();
    for (field, value) in object.iter() {
        if RESERVED_FIELDS.contains(&field.as_str()) && !def.columns.contains_key(field) {
            continue;
        }
        kept.set(field.clone(), value.clone());
    }
    check_row(def, name, &Value::Object(kept), base)
}

/// Report every key in `o` that the platform does not know.
///
/// A document is executable policy, so a key that is quietly ignored is a
/// policy that is quietly wider than it looks like: `config.acl.rulez`
/// instead of `config.acl.rules` is an app with no rules, and an app with
/// no rules is open. Each unknown key is reported with its own path, so
/// that the person who wrote the document is told *where* it is.
fn unknown_keys(o: &Object, path: &str, known: &[&str], issues: &mut Vec<Issue>) {
    for key in o.keys() {
        if !known.contains(&key) {
            let full = if path.is_empty() {
                key.to_string()
            } else {
                format!("{path}.{key}")
            };
            issues.push(Issue::new(full, "is not a key this platform knows"));
        }
    }
}

fn read_meta(v: Option<&Value>, issues: &mut Vec<Issue>) -> Meta {
    let mut m = Meta::default();
    let Some(x) = v else { return m };
    let Some(o) = x.as_object() else {
        issues.push(Issue::new("meta", "must be an object"));
        return m;
    };
    unknown_keys(
        o,
        "meta",
        &[
            "nanobaseVersion",
            "configVersion",
            "includesData",
            "includesSecrets",
        ],
        issues,
    );
    if let Some(s) = opt_str(o, "nanobaseVersion") {
        m.nanobase_version = s.to_string();
    }
    m.includes_data = opt_bool(o, "includesData", false);
    m.includes_secrets = opt_bool(o, "includesSecrets", false);
    // The shape of the document: a document from a newer platform is
    // refused whole, not half-loaded. A version below one is not a
    // shape at all — the first shape is 1.
    match o.get("configVersion") {
        None => {}
        Some(Value::Int(version)) => {
            if *version > CONFIG_VERSION {
                issues.push(Issue::new(
                    "meta.configVersion",
                    format!(
                        "is {version}, and this platform knows up to {CONFIG_VERSION}: the document is from a newer platform"
                    ),
                ));
            } else if *version < 1 {
                issues.push(Issue::new(
                    "meta.configVersion",
                    format!("is {version}, and the first shape of a document is 1"),
                ));
            }
            m.config_version = Some(*version);
        }
        Some(_) => issues.push(Issue::new("meta.configVersion", "must be an integer")),
    }
    m
}

fn read_app(v: Option<&Value>, issues: &mut Vec<Issue>) -> AppMeta {
    let mut a = AppMeta {
        name: String::new(),
        app_type: AppType::Local,
        description: None,
    };
    let Some(x) = v else {
        issues.push(Issue::new("app", "is required: a document needs a name"));
        return a;
    };
    let Some(o) = x.as_object() else {
        issues.push(Issue::new("app", "must be an object"));
        return a;
    };
    unknown_keys(o, "app", &["name", "type", "description"], issues);
    a.name = req_str(o, "name", "app.name", issues)
        .unwrap_or_default()
        .to_string();
    a.description = opt_str(o, "description").map(str::to_string);
    match opt_str(o, "type") {
        Some(t) => match AppType::parse(t) {
            Some(kind) => a.app_type = kind,
            None => issues.push(Issue::new(
                "app.type",
                format!("must be \"local\" or \"remote\", not {t:?}"),
            )),
        },
        None => a.app_type = AppType::Local,
    }
    a
}

fn read_config(v: Option<&Value>, issues: &mut Vec<Issue>) -> AppConfig {
    let mut c = AppConfig::default();
    // The `config` block is optional: a document with only a name is a
    // valid app, and it gets the defaults — SQLite, local storage, no
    // auth, no rules. The block is there for the apps that need to say
    // something different, not to be filled in.
    let Some(x) = v else {
        return c;
    };
    let Some(o) = x.as_object() else {
        issues.push(Issue::new("config", "must be an object"));
        return c;
    };
    unknown_keys(
        o,
        "config",
        &[
            "auth", "database", "storage", "email", "acl", "cors", "webhooks",
        ],
        issues,
    );
    c.auth = read_auth(o.get("auth"), issues);
    // The `database` block is optional too: an app that says nothing
    // about its engine gets the default — a SQLite file. A block that
    // is there but says nothing is a different thing, and is refused.
    c.database = read_database(o.get("database"), "config.database", issues, false);
    c.storage = read_storage(o.get("storage"), issues);
    c.email = read_email(o.get("email"), issues);
    c.acl = read_acl(o.get("acl"), issues);
    c.cors = read_cors(o.get("cors"), issues);
    c.webhooks = read_webhooks(o.get("webhooks"), issues);
    c
}

/// The webhook block, read on its own.
///
/// The platform reads it as part of an application's document. A
/// deployment that names its webhooks in its own configuration — a
/// Worker, say — reads it here: the shape is the same either way.
pub fn webhooks_from_value(v: &Value) -> Result<WebhookConfig, ConfigError> {
    let mut issues = Vec::new();
    let config = read_webhooks(Some(v), &mut issues);
    if issues.is_empty() {
        Ok(config)
    } else {
        Err(ConfigError::new(issues))
    }
}

/// The outbound webhooks: where the news goes, and how it is signed.
fn read_webhooks(v: Option<&Value>, issues: &mut Vec<Issue>) -> WebhookConfig {
    let mut c = WebhookConfig::default();
    let Some(x) = v else { return c };
    if x.is_null() {
        return c;
    }
    let Some(o) = x.as_object() else {
        issues.push(Issue::new("config.webhooks", "must be an object"));
        return c;
    };
    unknown_keys(
        o,
        "config.webhooks",
        &["enabled", "events", "endpoints"],
        issues,
    );
    c.enabled = opt_bool(o, "enabled", false);
    c.events = read_events(o.get("events"), "config.webhooks.events", issues);

    match o.get("endpoints") {
        None | Some(Value::Null) => {}
        Some(Value::Array(items)) => {
            for (at, item) in items.iter().enumerate() {
                let path = format!("config.webhooks.endpoints[{at}]");
                let Some(eo) = item.as_object() else {
                    issues.push(Issue::new(path, "must be an object"));
                    continue;
                };
                unknown_keys(
                    eo,
                    &path,
                    &[
                        "id",
                        "url",
                        "secret",
                        "events",
                        "signature",
                        "signatureHeader",
                        "auth",
                        "headers",
                    ],
                    issues,
                );
                let Some(id) = req_str(eo, "id", &path, issues) else {
                    continue;
                };
                let Some(url) = req_str(eo, "url", &path, issues) else {
                    continue;
                };
                if !url.starts_with("https://") {
                    issues.push(Issue::new(
                        format!("{path}.url"),
                        "must be an https URL: a webhook carries a secret",
                    ));
                }
                let secret = opt_str(eo, "secret").unwrap_or("").to_string();
                let events = read_events(eo.get("events"), &format!("{path}.events"), issues);
                let signature = match opt_str(eo, "signature") {
                    Some(name) => match crate::webhooks::signature_of(name) {
                        Some(signature) => signature,
                        None => {
                            issues.push(Issue::new(
                                format!("{path}.signature"),
                                format!(
                                    "unknown signature {name:?}; expected one of none, standard, hmac-sha256, base64"
                                ),
                            ));
                            crate::adapter::Signature::Standard
                        }
                    },
                    None => crate::adapter::Signature::Standard,
                };
                if signature != crate::adapter::Signature::None && secret.is_empty() {
                    issues.push(Issue::new(
                        format!("{path}.secret"),
                        "a signed endpoint needs a secret",
                    ));
                }
                let signature_header = opt_str(eo, "signatureHeader").unwrap_or("").to_string();
                let auth = read_credential(eo.get("auth"), &format!("{path}.auth"), issues);
                let mut headers = Vec::new();
                match eo.get("headers") {
                    None | Some(Value::Null) => {}
                    Some(Value::Object(h)) => {
                        for (name, value) in h.iter() {
                            match value.as_str() {
                                Some(v) => headers.push((name.clone(), v.to_string())),
                                None => issues.push(Issue::new(
                                    format!("{path}.headers.{name}"),
                                    "must be a string",
                                )),
                            }
                        }
                    }
                    Some(_) => {
                        issues.push(Issue::new(format!("{path}.headers"), "must be an object"))
                    }
                }
                c.endpoints.push(WebhookEndpointConfig {
                    id: id.to_string(),
                    url: url.to_string(),
                    secret,
                    events,
                    signature,
                    signature_header,
                    auth,
                    headers,
                });
            }
        }
        Some(_) => issues.push(Issue::new(
            "config.webhooks.endpoints",
            "must be an array of endpoints",
        )),
    }
    c
}

/// The credential a request carries.
///
/// The four kinds are the four ways a provider is usually told who is
/// calling: a bearer token, a user and a password, a header of the
/// caller's own, or nothing at all.
fn read_credential(v: Option<&Value>, path: &str, issues: &mut Vec<Issue>) -> crate::adapter::Auth {
    use crate::adapter::Auth;
    let Some(x) = v else { return Auth::None };
    if x.is_null() {
        return Auth::None;
    }
    let Some(o) = x.as_object() else {
        issues.push(Issue::new(path, "must be an object"));
        return Auth::None;
    };
    unknown_keys(
        o,
        path,
        &["kind", "token", "user", "password", "name", "value"],
        issues,
    );
    let kind = opt_str(o, "kind").unwrap_or("none");
    match kind {
        "none" => Auth::None,
        "bearer" => match req_str(o, "token", path, issues) {
            Some(token) => Auth::Bearer {
                token: token.to_string(),
            },
            None => Auth::None,
        },
        "basic" => {
            let user = opt_str(o, "user").unwrap_or("").to_string();
            let password = opt_str(o, "password").unwrap_or("").to_string();
            if password.is_empty() {
                issues.push(Issue::new(format!("{path}.password"), "is required"));
            }
            Auth::Basic { user, password }
        }
        "header" => {
            let Some(name) = req_str(o, "name", path, issues) else {
                return Auth::None;
            };
            let value = opt_str(o, "value").unwrap_or("").to_string();
            Auth::Header {
                name: name.to_string(),
                value,
            }
        }
        other => {
            issues.push(Issue::new(
                format!("{path}.kind"),
                format!(
                    "unknown credential {other:?}; expected one of none, bearer, basic, header"
                ),
            ));
            Auth::None
        }
    }
}

/// The secrets a credential holds, and the field each is called.
fn credential_secrets(auth: &crate::adapter::Auth) -> Vec<(&'static str, String)> {
    use crate::adapter::Auth;
    match auth {
        Auth::None => Vec::new(),
        Auth::Bearer { token } => vec![("token", token.clone())],
        Auth::Basic { password, .. } => vec![("password", password.clone())],
        Auth::Header { value, .. } => vec![("value", value.clone())],
    }
}

/// Take the secret out of a credential, unless it is a reference.
///
/// A reference is a pointer rather than a secret, and the document keeps
/// it: the pointer is what the platform follows.
fn redact_credential(auth: &mut crate::adapter::Auth) {
    use crate::adapter::Auth;
    match auth {
        Auth::None => {}
        Auth::Bearer { token } => {
            if !token.is_empty() && !is_reference(token) {
                token.clear();
            }
        }
        Auth::Basic { password, .. } => {
            if !password.is_empty() && !is_reference(password) {
                password.clear();
            }
        }
        Auth::Header { value, .. } => {
            if !value.is_empty() && !is_reference(value) {
                value.clear();
            }
        }
    }
}

/// The list of events a webhook may carry.
fn read_events(v: Option<&Value>, path: &str, issues: &mut Vec<Issue>) -> Vec<String> {
    let mut out = Vec::new();
    let Some(x) = v else { return out };
    let Some(items) = x.as_array() else {
        issues.push(Issue::new(path, "must be an array of event names"));
        return out;
    };
    for item in items {
        match item.as_str() {
            Some(name) if crate::webhooks::EVENTS.contains(&name) => out.push(name.to_string()),
            Some(name) => issues.push(Issue::new(
                path,
                format!(
                    "unknown event {name:?}; expected one of {}",
                    crate::webhooks::EVENTS.join(", ")
                ),
            )),
            None => issues.push(Issue::new(path, "must be an array of event names")),
        }
    }
    out
}

fn read_auth(v: Option<&Value>, issues: &mut Vec<Issue>) -> AuthConfig {
    let mut a = AuthConfig::default();
    let Some(x) = v else { return a };
    if x.is_null() {
        return a;
    }
    let Some(o) = x.as_object() else {
        issues.push(Issue::new("config.auth", "must be an object"));
        return a;
    };
    unknown_keys(
        o,
        "config.auth",
        &[
            "features",
            "providers",
            "secret",
            "database",
            "redis",
            "anonymous",
        ],
        issues,
    );
    if let Some(db) = o.get("database").filter(|d| !d.is_null()) {
        a.database = Some(read_database(
            Some(db),
            "config.auth.database",
            issues,
            false,
        ));
    }
    a.secret = opt_str(o, "secret").map(str::to_string);
    if let Some(p) = o.get("providers").filter(|p| !p.is_null()) {
        match p.as_object() {
            Some(providers) => {
                for (name, provider) in providers.iter() {
                    // A name the engine does not know is a provider that
                    // is enabled and never signs anybody in. The typo is
                    // the mistake; the name is where it is caught.
                    if !AUTH_PROVIDERS.contains(&name.as_str()) {
                        issues.push(Issue::new(
                            format!("config.auth.providers.{name}"),
                            format!(
                                "{name:?} is not an identity provider this platform knows; expected one of {}",
                                AUTH_PROVIDERS.join(", ")
                            ),
                        ));
                    }
                    a.providers.insert(
                        name.clone(),
                        read_provider(provider, &format!("config.auth.providers.{name}"), issues),
                    );
                }
            }
            None => issues.push(Issue::new(
                "config.auth.providers",
                "must be an object of provider name -> settings",
            )),
        }
    }
    if let Some(f) = o.get("features").filter(|f| !f.is_null()) {
        match f.as_object() {
            Some(fo) => {
                unknown_keys(fo, "config.auth.features", &["emailPassword"], issues);
                a.features.email_password = opt_bool(fo, "emailPassword", false);
            }
            None => issues.push(Issue::new("config.auth.features", "must be an object")),
        }
    }
    if let Some(r) = o.get("redis").filter(|r| !r.is_null()) {
        match r.as_object() {
            Some(ro) => {
                unknown_keys(ro, "config.auth.redis", &["enabled", "url"], issues);
                a.redis.enabled = opt_bool(ro, "enabled", false);
                a.redis.url = opt_str(ro, "url").map(str::to_string);
            }
            None => issues.push(Issue::new("config.auth.redis", "must be an object")),
        }
    }
    a
}

fn read_provider(v: &Value, path: &str, issues: &mut Vec<Issue>) -> Provider {
    let mut p = Provider::default();
    let Some(o) = v.as_object() else {
        issues.push(Issue::new(path, "must be an object"));
        return p;
    };
    unknown_keys(o, path, &["enabled", "clientId", "clientSecret"], issues);
    p.enabled = opt_bool(o, "enabled", false);
    p.client_id = opt_str(o, "clientId").map(str::to_string);
    p.client_secret = opt_str(o, "clientSecret").map(str::to_string);
    p
}

fn read_database(
    v: Option<&Value>,
    path: &str,
    issues: &mut Vec<Issue>,
    required: bool,
) -> DatabaseConfig {
    let mut d = DatabaseConfig::default();
    let Some(x) = v.filter(|x| !x.is_null()) else {
        if required {
            issues.push(Issue::new(format!("{path}.type"), "is required"));
        }
        return d;
    };
    let Some(o) = x.as_object() else {
        issues.push(Issue::new(path, "must be an object"));
        return d;
    };
    unknown_keys(o, path, &["type", "provider", "url", "token"], issues);
    // The cloud, when the user names one. It is read before the type,
    // because a provider says which protocol it speaks: a document that
    // says `provider: "neon"` and no type means PostgreSQL.
    let mut provider = None;
    if let Some(name) = opt_str(o, "provider") {
        match DbProvider::parse(name) {
            Some(p) => provider = Some(p),
            None => issues.push(Issue::new(
                format!("{path}.provider"),
                format!(
                    "unknown provider {name:?}; expected one of {}",
                    DbProvider::all_names().join(", ")
                ),
            )),
        }
    }
    // Whether the type was written down, and whether it was understood:
    // a provider that disagrees with a type is a problem, but a type
    // that was not understood is already a problem of its own.
    let mut type_given = false;
    let mut type_understood = false;
    // Whether the engine is known at all — a provider that names one
    // says which engine it is, so the engine is known even when the
    // type was not written down.
    let mut kind_known = false;
    match opt_str(o, "type") {
        Some(t) => {
            type_given = true;
            match DbKind::parse(t) {
                Some((kind, _)) => {
                    type_understood = true;
                    kind_known = true;
                    d.kind = kind;
                    d.raw_type = t.to_string();
                }
                None => issues.push(Issue::new(
                    format!("{path}.type"),
                    format!(
                        "unknown database {t:?}; expected one of {}",
                        DbKind::all_names().join(", ")
                    ),
                )),
            }
        }
        None => match provider {
            Some(p) => {
                d.kind = p.kind();
                d.raw_type = p.kind().as_str().to_string();
                kind_known = true;
            }
            None => issues.push(Issue::new(format!("{path}.type"), "is required")),
        },
    }
    d.url = opt_str(o, "url").map(str::to_string);
    d.token = opt_str(o, "token").map(str::to_string);
    d.provider = provider;
    // The two have to agree. A Turso database is libSQL, a Neon database
    // is PostgreSQL, and a document that says `type: "postgres"` and
    // `provider: "turso"` is asking for two different databases at once.
    if let Some(p) = d.provider {
        if type_given && type_understood && p.kind() != d.kind {
            issues.push(Issue::new(
                format!("{path}.provider"),
                format!(
                    "the {} provider speaks {}, but the type says {}",
                    p.as_str(),
                    p.kind().as_str(),
                    d.raw_type
                ),
            ));
        }
    }
    // A field the engine does not have is refused. A credential for a
    // local file is a credential nobody asked for, and a URL for an
    // in-process database is a place the rows are not: the provider's
    // own fields are the provider's, and no others'.
    if kind_known {
        if d.url.is_some() && !d.kind.takes_url() {
            issues.push(Issue::new(
                format!("{path}.url"),
                format!("is not a field the {} engine has", d.kind.as_str()),
            ));
        }
        if d.token.is_some() && !d.kind.takes_token() {
            issues.push(Issue::new(
                format!("{path}.token"),
                format!("is not a field the {} engine has", d.kind.as_str()),
            ));
        }
    }
    d
}

fn read_storage(v: Option<&Value>, issues: &mut Vec<Issue>) -> StorageConfig {
    let mut s = StorageConfig::default();
    let Some(x) = v.filter(|x| !x.is_null()) else {
        return s;
    };
    let Some(o) = x.as_object() else {
        issues.push(Issue::new("config.storage", "must be an object"));
        return s;
    };
    unknown_keys(o, "config.storage", &["type", "local", "s3"], issues);
    // Whether the type was understood: a block is only refused when the
    // storage it belongs to is known, because otherwise the type itself
    // is the mistake and naming two would say nothing new.
    let mut kind_understood = false;
    match opt_str(o, "type") {
        Some(t) => match StorageKind::parse(t) {
            Some(kind) => {
                s.kind = kind;
                kind_understood = true;
            }
            None => issues.push(Issue::new(
                "config.storage.type",
                format!("unknown storage type {t:?}; expected \"local\" or \"s3\""),
            )),
        },
        None => issues.push(Issue::new("config.storage.type", "is required")),
    }
    if let Some(l) = o.get("local").filter(|l| !l.is_null()) {
        s.local = Some(read_local(l, issues));
    }
    if let Some(x) = o.get("s3").filter(|x| !x.is_null()) {
        s.s3 = Some(read_s3(x, issues));
    }
    // A block that is not the selected provider's is refused: the
    // provider's own fields live under their own block, and a document
    // that carries two of them is asking for two storages at once.
    if kind_understood {
        match s.kind {
            StorageKind::Local => {
                if o.get("s3").filter(|x| !x.is_null()).is_some() {
                    issues.push(Issue::new(
                        "config.storage.s3",
                        "is not the storage this app uses; the storage type is \"local\"",
                    ));
                }
                // And the block that is not the app's is not the app's:
                // the exported document carries one block, the one the
                // type names.
                s.s3 = None;
            }
            StorageKind::S3 => {
                if o.get("local").filter(|x| !x.is_null()).is_some() {
                    issues.push(Issue::new(
                        "config.storage.local",
                        "is not the storage this app uses; the storage type is \"s3\"",
                    ));
                }
                s.local = None;
            }
        }
    }
    s
}

/// The mail block, read against the provider it names.
///
/// The block is typed now: it names the provider it talks to, and the
/// fields it has are that provider's. A field of another provider is
/// refused — a Twilio account number in a Resend configuration is a
/// secret nobody can use, and a document that carries one has said
/// something it does not mean.
///
/// The block is kept as it was written, so the export is lossless; what
/// is added is the reading of it.
fn read_email(v: Option<&Value>, issues: &mut Vec<Issue>) -> Option<Value> {
    let x = v.filter(|x| !x.is_null())?;
    let Some(o) = x.as_object() else {
        issues.push(Issue::new("config.email", "must be an object"));
        return Some(x.clone());
    };
    // The provider, which decides what the block may say.
    let provider = match opt_str(o, "provider") {
        Some(p) => {
            let name = p.to_ascii_lowercase();
            if EMAIL_PROVIDERS.contains(&name.as_str()) {
                name
            } else {
                issues.push(Issue::new(
                    "config.email.provider",
                    format!(
                        "unknown mail provider {p:?}; expected one of {}",
                        EMAIL_PROVIDERS.join(", ")
                    ),
                ));
                // The rest of the block is still read, so that one run
                // says everything that is wrong with it.
                "smtp".to_string()
            }
        }
        None => {
            issues.push(Issue::new(
                "config.email.provider",
                "is required; the provider decides which fields the block has",
            ));
            "smtp".to_string()
        }
    };
    let own = email_provider_fields(&provider);
    // The keys every provider has.
    for key in o.keys() {
        let common = matches!(key, "enabled" | "provider" | "from" | "replyTo");
        if !common && !own.contains(&key) {
            issues.push(Issue::new(
                format!("config.email.{key}"),
                format!("is not a field the {provider} provider has"),
            ));
        }
    }
    // The fields the provider cannot do without. The API key is not
    // among them: it comes from the environment, and a document that
    // leaves it out is complete once the environment has spoken.
    let enabled = opt_bool(o, "enabled", true);
    if enabled {
        for field in email_provider_required(&provider) {
            if o.get(field)
                .and_then(Value::as_str)
                .unwrap_or("")
                .is_empty()
            {
                issues.push(Issue::new(
                    format!("config.email.{field}"),
                    format!("is required for the {provider} provider"),
                ));
            }
        }
        if o.get("from")
            .and_then(Value::as_str)
            .unwrap_or("")
            .is_empty()
        {
            issues.push(Issue::new(
                "config.email.from",
                "is required when email is enabled",
            ));
        }
    }
    Some(x.clone())
}

fn read_local(v: &Value, issues: &mut Vec<Issue>) -> LocalStorage {
    let mut l = LocalStorage::default();
    let Some(o) = v.as_object() else {
        issues.push(Issue::new(
            "config.storage.local",
            "must be an object with basePath and, at most, a publicUrl",
        ));
        return l;
    };
    unknown_keys(
        o,
        "config.storage.local",
        &["basePath", "publicUrl"],
        issues,
    );
    if let Some(p) = opt_str(o, "basePath") {
        l.base_path = p.to_string();
    }
    if let Some(p) = opt_str(o, "publicUrl") {
        l.public_url = p.to_string();
    }
    l
}

fn read_s3(v: &Value, issues: &mut Vec<Issue>) -> S3Storage {
    let mut s = S3Storage::default();
    let Some(o) = v.as_object() else {
        issues.push(Issue::new(
            "config.storage.s3",
            "must be an object with endpoint and bucket",
        ));
        return s;
    };
    unknown_keys(
        o,
        "config.storage.s3",
        &[
            "endpoint",
            "bucket",
            "region",
            "accessKey",
            "secretKey",
            "forcePathStyle",
        ],
        issues,
    );
    s.endpoint = opt_str(o, "endpoint").map(str::to_string);
    s.bucket = opt_str(o, "bucket").map(str::to_string);
    s.region = opt_str(o, "region").map(str::to_string);
    s.access_key = opt_str(o, "accessKey").map(str::to_string);
    s.secret_key = opt_str(o, "secretKey").map(str::to_string);
    s.force_path_style = opt_bool(o, "forcePathStyle", false);
    s
}

/// The five words a field's rule may be.
///
/// `everyone` is anybody, including a caller with no credential at all;
/// `user` is anybody who is neither the owner nor an admin; `never` is
/// nobody.
const FIELD_ROLES: [&str; 5] = ["everyone", "user", "admin", "owner", "never"];

/// The fields the platform keeps for itself.
///
/// An app may not close them: `id` is the row's own identity, and the
/// two timestamps are the platform's record of when it was written.
const PLATFORM_FIELDS: [&str; 3] = ["id", "createdAt", "updatedAt"];

/// Check the shape of a rule's `fields` block.
///
/// The rule is: a map of field name to a rule about that field, where
/// the rule is one of the five words, or an object with `read` and/or
/// `write` — and each of those is a word or a check.
fn check_fields(value: &Value, path: &str, issues: &mut Vec<Issue>) {
    let Some(fields) = value.as_object() else {
        issues.push(Issue::new(path, "must be an object of field name -> rule"));
        return;
    };
    if fields.is_empty() {
        issues.push(Issue::new(
            path,
            "must not be empty: a field rule that says nothing says nothing",
        ));
        return;
    }
    for (name, rule) in fields.iter() {
        let field_path = format!("{path}.{name}");
        if PLATFORM_FIELDS.contains(&name.as_str()) {
            issues.push(Issue::new(
                field_path.clone(),
                "is a field the platform keeps, and may not be closed by the app",
            ));
            continue;
        }
        if !is_name(name) {
            issues.push(Issue::new(
                field_path.clone(),
                format!("field name {name:?} must be letters, digits or _, starting with a letter"),
            ));
            continue;
        }
        check_field_rule(rule, &field_path, issues);
    }
}

/// Check the rule about one field: a word, or an object with `read` and
/// `write`.
fn check_field_rule(rule: &Value, path: &str, issues: &mut Vec<Issue>) {
    let Some(text) = rule.as_str() else {
        let Some(o) = rule.as_object() else {
            issues.push(Issue::new(
                path,
                format!(
                    "must be one of {}, or an object with read and write",
                    FIELD_ROLES.join(", ")
                ),
            ));
            return;
        };
        if o.is_empty() {
            issues.push(Issue::new(
                path,
                "says nothing: a field rule must have read or write",
            ));
            return;
        }
        for (key, value) in o.iter() {
            let key_path = format!("{path}.{key}");
            match key.as_str() {
                "read" | "write" => {
                    if let Some(word) = value.as_str() {
                        if !FIELD_ROLES.contains(&word) {
                            issues.push(Issue::new(
                                key_path,
                                format!("must be one of {}, or a check", FIELD_ROLES.join(", ")),
                            ));
                        }
                    } else if !value.is_object() {
                        issues.push(Issue::new(
                            key_path,
                            format!("must be one of {}, or a check", FIELD_ROLES.join(", ")),
                        ));
                    }
                }
                _ => issues.push(Issue::new(
                    key_path,
                    "is not a key this platform knows: a field rule has read and write",
                )),
            }
        }
        return;
    };
    if !FIELD_ROLES.contains(&text) {
        issues.push(Issue::new(
            path,
            format!(
                "must be one of {}, or an object with read and write",
                FIELD_ROLES.join(", ")
            ),
        ));
    }
}

/// The operators a check may use.
///
/// The evaluator understands more — `$regex`, `$expr`, `$type`, `$mod`,
/// `$elemMatch`, `$all`, `$size` — and a check may not use them: a check
/// is data, and data cannot run. A rule that means one thing on one
/// engine and another thing on the next is not a rule.
const CHECK_OPERATORS: [&str; 12] = [
    "$eq", "$ne", "$gt", "$gte", "$lt", "$lte", "$in", "$nin", "$exists", "$and", "$or", "$not",
];

/// Whether a value is a scalar: a string, a number, a boolean or null.
fn is_scalar(value: &Value) -> bool {
    matches!(
        value,
        Value::Str(_) | Value::Int(_) | Value::Float(_) | Value::Bool(_) | Value::Null
    )
}

/// Check a filter — the shape of a `check` or a `result`.
///
/// A filter's keys are either the operators, or the fields of the row
/// the filter is about. A field's value is a scalar, an array, or
/// another filter — which is how `{ "owner": { "$eq": "…" } }` is
/// written.
fn check_filter(value: &Value, path: &str, issues: &mut Vec<Issue>) {
    let Some(o) = value.as_object() else {
        issues.push(Issue::new(path, "must be an object"));
        return;
    };
    for (key, child) in o.iter() {
        let key_path = format!("{path}.{key}");
        if key.starts_with('$') {
            check_operator(key, child, &key_path, issues);
        } else if child.is_object() {
            // A field tested with operators: `{ "owner": { "$eq": "…" } }`.
            check_operator_object(child, &key_path, issues);
        } else if !child.is_array() && !is_scalar(child) {
            issues.push(Issue::new(
                key_path,
                "must be a value, an array, or a set of operators",
            ));
        }
    }
}

/// Check an object whose keys are all operators.
fn check_operator_object(value: &Value, path: &str, issues: &mut Vec<Issue>) {
    let Some(o) = value.as_object() else {
        issues.push(Issue::new(path, "must be an object of operators"));
        return;
    };
    for (key, child) in o.iter() {
        let key_path = format!("{path}.{key}");
        if !key.starts_with('$') {
            issues.push(Issue::new(
                key_path,
                "is not an operator: a field is tested with operators, not the other way about",
            ));
            continue;
        }
        check_operator(key, child, &key_path, issues);
    }
}

/// Check one operator and the value it is given.
fn check_operator(operator: &str, value: &Value, path: &str, issues: &mut Vec<Issue>) {
    if !CHECK_OPERATORS.contains(&operator) {
        issues.push(Issue::new(
            path,
            format!(
                "is not an operator a check may use; a check may use {}",
                CHECK_OPERATORS.join(", ")
            ),
        ));
        return;
    }
    match operator {
        "$and" | "$or" => {
            let Some(list) = value.as_array() else {
                issues.push(Issue::new(path, "must be an array of filters"));
                return;
            };
            for (i, sub) in list.iter().enumerate() {
                check_filter(sub, &format!("{path}[{i}]"), issues);
            }
        }
        "$not" => check_filter(value, path, issues),
        "$in" | "$nin" => {
            if !value.is_array() {
                issues.push(Issue::new(path, "must be an array of values"));
            }
        }
        "$exists" => {
            if !matches!(value, Value::Bool(_)) {
                issues.push(Issue::new(path, "must be true or false"));
            }
        }
        _ => {
            if !is_scalar(value) {
                issues.push(Issue::new(path, "must be a single value"));
            }
        }
    }
}

/// The id of a rule that has none.
///
/// The name says which rule it is, so it must not change from one read
/// to the next: the same document read twice gives the same ids, and
/// the same rule keeps its id when it is moved. It is made of the
/// rule's own contents and its place in the list, so two rules that
/// say different things do not share one.
fn new_rule_id(rule: &Value, at: usize) -> String {
    let digest = checksum_of(rule);
    format!("r{at}_{}", &digest[..16])
}

fn read_acl(v: Option<&Value>, issues: &mut Vec<Issue>) -> AclConfig {
    let mut a = AclConfig::default();
    let Some(x) = v.filter(|x| !x.is_null()) else {
        return a;
    };
    let Some(o) = x.as_object() else {
        issues.push(Issue::new("config.acl", "must be an object"));
        return a;
    };
    unknown_keys(o, "config.acl", &["enabled", "rules"], issues);
    a.enabled = opt_bool(o, "enabled", false);
    if let Some(rules) = o.get("rules").filter(|r| !r.is_null()) {
        match rules.as_array() {
            Some(list) => {
                // A rule has exactly the keys the evaluator knows. A
                // misspelled `check` that is quietly ignored is a rule
                // that quietly allows more than it looks like it allows,
                // so it is refused here — at the door, where the person
                // who wrote the document is still listening.
                let mut named_rules: Vec<Value> = Vec::with_capacity(list.len());
                for (i, rule) in list.iter().enumerate() {
                    let Some(ro) = rule.as_object() else {
                        named_rules.push(rule.clone());
                        continue;
                    };
                    let path = format!("config.acl.rules[{i}]");
                    // A rule without an id is given one here. The
                    // evaluator refuses a rule it cannot name, and a
                    // rule it cannot name is a rule that breaks the
                    // whole application the moment access control is
                    // turned on. The id is filled in rather than the
                    // rule refused: the rule is what the person meant.
                    let named = ro
                        .get("id")
                        .and_then(|v| v.as_str())
                        .map(|id| !id.is_empty())
                        .unwrap_or(false);
                    if !named {
                        let mut with_id = ro.clone();
                        with_id.set("id", Value::str(new_rule_id(rule, i)));
                        named_rules.push(Value::Object(with_id));
                    } else {
                        named_rules.push(rule.clone());
                    }
                    for key in ro.keys() {
                        if !uflite::acl::RULE_KEYS.contains(&key) {
                            issues.push(Issue::new(
                                format!("{path}.{key}"),
                                "is not a key this platform knows",
                            ));
                        }
                    }
                    // The shape of the `fields` block is checked here,
                    // even though what it *means* is not yet enforced.
                    // A rule that says nothing — an empty field rule, a
                    // field the platform keeps, a word that is not one
                    // of the five — is a rule that says less than it
                    // looks like it says, and that is the mistake this
                    // whole check exists to catch.
                    if let Some(fields) = ro.get("fields").filter(|f| !f.is_null()) {
                        check_fields(fields, &format!("{path}.fields"), issues);
                    }
                    // A check and a result are filters, and a filter may
                    // only use the operators a check may use.
                    for key in ["check", "result"] {
                        if let Some(filter) = ro.get(key).filter(|f| !f.is_null()) {
                            check_filter(filter, &format!("{path}.{key}"), issues);
                        }
                    }
                }
                a.rules = named_rules;
            }
            None => issues.push(Issue::new("config.acl.rules", "must be an array")),
        }
    }
    a
}

fn read_cors(v: Option<&Value>, issues: &mut Vec<Issue>) -> CorsConfig {
    let mut c = CorsConfig::default();
    let Some(x) = v.filter(|x| !x.is_null()) else {
        return c;
    };
    let Some(o) = x.as_object() else {
        issues.push(Issue::new("config.cors", "must be an object"));
        return c;
    };
    unknown_keys(
        o,
        "config.cors",
        &["enabled", "allowCredentials", "maxAge", "origins"],
        issues,
    );
    c.enabled = opt_bool(o, "enabled", false);
    c.allow_credentials = opt_bool(o, "allowCredentials", false);
    match o.get("maxAge") {
        Some(Value::Int(max_age)) => {
            if *max_age < 0 {
                issues.push(Issue::new("config.cors.maxAge", "must not be negative"));
            } else {
                c.max_age = *max_age as u64;
            }
        }
        Some(Value::Null) | None => {}
        Some(_) => issues.push(Issue::new("config.cors.maxAge", "must be a number")),
    }
    if let Some(origins) = o.get("origins").filter(|o| !o.is_null()) {
        match origins.as_array() {
            Some(list) => {
                for origin in list {
                    match origin.as_str() {
                        Some(origin) => c.origins.push(origin.to_string()),
                        None => issues.push(Issue::new(
                            "config.cors.origins",
                            "every origin must be a string",
                        )),
                    }
                }
            }
            None => issues.push(Issue::new("config.cors.origins", "must be an array")),
        }
    }
    c
}

fn read_schema(v: Option<&Value>, issues: &mut Vec<Issue>) -> Schema {
    let mut out = Schema::new();
    let Some(x) = v.filter(|x| !x.is_null()) else {
        return out;
    };
    let Some(o) = x.as_object() else {
        issues.push(Issue::new(
            "schema",
            "must be an object of collection name -> { columns: {…} }",
        ));
        return out;
    };
    for (name, collection) in o.iter() {
        let path = format!("schema.{name}");
        if !is_name(name) {
            issues.push(Issue::new(
                path.clone(),
                format!(
                    "collection name {name:?} must be letters, digits or _, starting with a letter"
                ),
            ));
        }
        if RESERVED_COLLECTIONS.contains(&name.as_str()) {
            issues.push(Issue::new(
                path.clone(),
                format!("is a name the platform keeps: a collection may not be called {name:?}"),
            ));
        }
        let mut def = CollectionDef::default();
        if let Some(co) = collection.as_object() {
            unknown_keys(co, &path, &["columns"], issues);
        }
        let columns = collection
            .as_object()
            .and_then(|c| c.get("columns"))
            .and_then(Value::as_object);
        match columns {
            Some(cols) if !cols.is_empty() => {
                for (cname, col) in cols.iter() {
                    read_column(cname, col, &path, &mut def, issues);
                }
            }
            _ => issues.push(Issue::new(
                format!("{path}.columns"),
                "is required and must be a non-empty object",
            )),
        }
        out.insert(name.clone(), def);
    }
    out
}

fn read_column(
    name: &str,
    v: &Value,
    path: &str,
    def: &mut CollectionDef,
    issues: &mut Vec<Issue>,
) {
    let cpath = format!("{path}.columns.{name}");
    if !is_name(name) {
        issues.push(Issue::new(
            cpath.clone(),
            format!("column name {name:?} must be letters, digits or _, starting with a letter"),
        ));
    }
    let Some(o) = v.as_object() else {
        issues.push(Issue::new(cpath, "must be an object with a \"type\""));
        return;
    };
    // The fields the platform writes on every row may not be columns.
    // `id` is the exception: as the primary key it *is* the platform's
    // id.
    if RESERVED_FIELDS.contains(&name) && !(name == "id" && opt_bool(o, "primary", false)) {
        issues.push(Issue::new(
            cpath.clone(),
            format!("is a field the platform keeps: a column may not be called {name:?}"),
        ));
    }
    unknown_keys(
        o,
        &cpath,
        &[
            "type",
            "primary",
            "autoIncrement",
            "notNull",
            "unique",
            "default",
        ],
        issues,
    );
    let raw = opt_str(o, "type").unwrap_or("");
    let Some(kind) = ColumnType::parse(raw) else {
        issues.push(Issue::new(
            format!("{cpath}.type"),
            format!(
                "unknown column type {raw:?}; expected integer, real, text, boolean, datetime or json"
            ),
        ));
        return;
    };
    let mut col = ColumnDef::new(kind);
    col.raw_type = raw.to_string();
    col.primary = opt_bool(o, "primary", false);
    col.auto_increment = opt_bool(o, "autoIncrement", false);
    col.not_null = opt_bool(o, "notNull", false);
    col.unique = opt_bool(o, "unique", false);
    col.default = o.get("default").cloned().filter(|d| !d.is_null());
    def.columns.insert(name.to_string(), col);
}

fn read_data(v: Option<&Value>, issues: &mut Vec<Issue>) -> Data {
    let mut out = Data::new();
    let Some(x) = v.filter(|x| !x.is_null()) else {
        return out;
    };
    let Some(o) = x.as_object() else {
        issues.push(Issue::new(
            "data",
            "must be an object of collection name -> array of rows",
        ));
        return out;
    };
    for (name, rows) in o.iter() {
        let path = format!("data.{name}");
        let Some(list) = rows.as_array() else {
            issues.push(Issue::new(path, "must be an array of row objects"));
            continue;
        };
        let mut vec = Vec::with_capacity(list.len());
        for (i, row) in list.iter().enumerate() {
            if !row.is_object() {
                issues.push(Issue::new(format!("{path}[{i}]"), "must be an object"));
                continue;
            }
            vec.push(row.clone());
        }
        out.insert(name.clone(), vec);
    }
    out
}

// ---------------------------------------------------------------- secrets ---
//
// A config file is committed, shared and exported; a secret is none of those.
// So a document may leave a secret out and have it supplied by the
// environment. `SECRET_*` is the only prefix honoured, which keeps an
// unrelated variable from silently configuring a platform.
//
// A document may also *point* at a secret instead of carrying it: the
// reference `${SECRET_EMAIL_API_KEY}` says which secret is meant without
// saying what it is. A reference is not a value — it is a pointer to one —
// so it is not redacted, it does not break the promise in
// `meta.includesSecrets`, and it survives an export as a reference rather
// than as an empty credential that looks operational.

/// The name of a secret, if this text is a reference to one.
///
/// The form is `${SECRET_NAME}`: the name of a variable in an approved
/// secret source. Only `SECRET_*` names are references, because that is
/// the only prefix the source holds.
pub fn secret_reference(text: &str) -> Option<&str> {
    let name = text.strip_prefix("${")?.strip_suffix("}")?;
    if !name.starts_with("SECRET_") || name.len() <= "SECRET_".len() {
        return None;
    }
    Some(name)
}

/// Whether this text looks like a reference, whatever it names.
///
/// `${something}` is a pointer somebody meant to be a secret, and a
/// pointer to nothing is a configuration that cannot work.
fn looks_like_reference(text: &str) -> bool {
    text.starts_with("${") && text.ends_with('}')
}

/// Whether this text is a reference to a secret.
fn is_reference(text: &str) -> bool {
    secret_reference(text).is_some()
}

/// The secret references in a document's configuration, resolved.
///
/// Every string of the form `${SECRET_NAME}` in the `config` block is
/// replaced with the value the source holds for it. A reference the
/// source does not hold is reported, with its path: a configuration
/// that points at a secret that is not there is a configuration that
/// cannot work, and saying so is better than storing the pointer and
/// failing later.
///
/// The configuration is the only part of the document that is walked: a
/// row may hold a `${...}` of its own, and that is the row's business.
pub fn resolve_references(value: &Value, secrets: &Secrets) -> (Value, Vec<Issue>) {
    let mut issues = Vec::new();
    let mut out = value.clone();
    let Some(config) = value.get("config") else {
        return (out, issues);
    };
    let resolved = resolve_in(config, "config", secrets, &mut issues);
    if let Value::Object(o) = &mut out {
        o.set("config", resolved);
    }
    (out, issues)
}

/// The references in one value, resolved.
fn resolve_in(value: &Value, path: &str, secrets: &Secrets, issues: &mut Vec<Issue>) -> Value {
    match value {
        Value::Str(text) => match secret_reference(text) {
            Some(name) => match secrets.get(name) {
                Some(secret) => Value::str(secret),
                None => {
                    issues.push(Issue::new(
                        path,
                        format!("refers to {name}, which is not set"),
                    ));
                    value.clone()
                }
            },
            None => {
                if looks_like_reference(text) {
                    issues.push(Issue::new(
                        path,
                        "is not a secret reference; a reference looks like ${SECRET_NAME}",
                    ));
                }
                value.clone()
            }
        },
        Value::Object(object) => {
            let mut out = Object::new();
            for (key, child) in object.iter() {
                let child_path = format!("{path}.{key}");
                out.set(key.clone(), resolve_in(child, &child_path, secrets, issues));
            }
            Value::Object(out)
        }
        Value::Array(list) => {
            let mut out = Vec::with_capacity(list.len());
            for (index, child) in list.iter().enumerate() {
                let child_path = format!("{path}[{index}]");
                out.push(resolve_in(child, &child_path, secrets, issues));
            }
            Value::Array(out)
        }
        other => other.clone(),
    }
}

/// Secrets supplied outside the document, normally the environment.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Secrets {
    vars: BTreeMap<String, String>,
}

impl Secrets {
    /// Every `SECRET_*` variable in the process environment.
    pub fn from_env() -> Self {
        let mut vars = BTreeMap::new();
        for (k, v) in std::env::vars() {
            if k.starts_with("SECRET_") {
                vars.insert(k, v);
            }
        }
        Secrets { vars }
    }

    /// A fixed set, for tests and for a platform that keeps secrets elsewhere.
    pub fn from_pairs<'a, I>(pairs: I) -> Self
    where
        I: IntoIterator<Item = (&'a str, &'a str)>,
    {
        Secrets {
            vars: pairs
                .into_iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        }
    }

    /// Look one up by its full name, `SECRET_JWT_SECRET` for instance.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.vars.get(name).map(String::as_str)
    }

    pub fn len(&self) -> usize {
        self.vars.len()
    }

    pub fn is_empty(&self) -> bool {
        self.vars.is_empty()
    }

    /// `SECRET_JWT_SECRET`, if set.
    pub fn jwt_secret(&self) -> Option<&str> {
        self.get("SECRET_JWT_SECRET")
    }

    /// `SECRET_<PROVIDER>_CLIENT_ID`, for any provider name.
    pub fn provider_client_id(&self, provider: &str) -> Option<&str> {
        self.get(&provider_var(provider, "CLIENT_ID"))
    }

    /// `SECRET_<PROVIDER>_CLIENT_SECRET`, for any provider name.
    pub fn provider_client_secret(&self, provider: &str) -> Option<&str> {
        self.get(&provider_var(provider, "CLIENT_SECRET"))
    }
}

/// `google` -> `SECRET_GOOGLE_CLIENT_ID`.
fn provider_var(provider: &str, field: &str) -> String {
    let mut name = String::from("SECRET_");
    for c in provider.chars() {
        if c.is_ascii_alphanumeric() {
            name.push(c.to_ascii_uppercase());
        } else {
            name.push('_');
        }
    }
    name.push('_');
    name.push_str(field);
    name
}

impl AppDoc {
    /// This document with every missing secret filled in from `secrets`.
    ///
    /// The environment wins only where the file is silent: a value written in
    /// the file is a deliberate choice for that app, and overriding it from a
    /// variable named after a *different* app would be a surprising way to
    /// leak one app's credentials into another.
    pub fn overlay(&self, secrets: &Secrets) -> AppDoc {
        let mut doc = self.clone();
        // A secret the environment supplies is a secret the document
        // now holds, so the flag follows it. The file's own promise was
        // already held to the file, before any of this happened.
        let mut filled = false;

        if doc.config.auth.secret.is_none() {
            if let Some(secret) = secrets.jwt_secret().filter(|s| !s.is_empty()) {
                doc.config.auth.secret = Some(secret.to_string());
                filled = true;
            }
        }
        for (name, provider) in doc.config.auth.providers.iter_mut() {
            if provider.client_id.as_deref().unwrap_or("").is_empty() {
                provider.client_id = secrets
                    .provider_client_id(name)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
            }
            if provider.client_secret.as_deref().unwrap_or("").is_empty() {
                if let Some(secret) = secrets
                    .provider_client_secret(name)
                    .filter(|s| !s.is_empty())
                {
                    provider.client_secret = Some(secret.to_string());
                    filled = true;
                }
            }
        }

        filled |= fill_database(
            &mut doc.config.database,
            secrets,
            "SECRET_DATA_DB_URL",
            "SECRET_DATA_DB_TOKEN",
        );
        if let Some(db) = doc.config.auth.database.as_mut() {
            filled |= fill_database(db, secrets, "SECRET_AUTH_DB_URL", "SECRET_AUTH_DB_TOKEN");
        }

        if let Some(s3) = doc.config.storage.s3.as_mut() {
            if s3.endpoint.as_deref().unwrap_or("").is_empty() {
                s3.endpoint = secrets.get("SECRET_S3_ENDPOINT").map(str::to_string);
            }
            if s3.access_key.as_deref().unwrap_or("").is_empty() {
                if let Some(key) = secrets
                    .get("SECRET_S3_ACCESS_KEY")
                    .filter(|s| !s.is_empty())
                {
                    s3.access_key = Some(key.to_string());
                    filled = true;
                }
            }
            if s3.secret_key.as_deref().unwrap_or("").is_empty() {
                if let Some(key) = secrets
                    .get("SECRET_S3_SECRET_KEY")
                    .filter(|s| !s.is_empty())
                {
                    s3.secret_key = Some(key.to_string());
                    filled = true;
                }
            }
        }

        // The mail block is filled in according to the provider it
        // names: the HTTP providers have an API key and SMTP has a
        // password, and the environment supplies the one the provider
        // actually uses.
        if let Some(Value::Object(email)) = doc.config.email.as_mut() {
            let provider = email
                .get("provider")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_ascii_lowercase();
            let own = email_provider_fields(&provider);
            if own.contains(&"apiKey")
                && email
                    .get("apiKey")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .is_empty()
            {
                if let Some(key) = secrets
                    .get("SECRET_EMAIL_API_KEY")
                    .filter(|s| !s.is_empty())
                {
                    email.set("apiKey", Value::str(key));
                    filled = true;
                }
            }
            if own.contains(&"password")
                && email
                    .get("password")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .is_empty()
            {
                if let Some(password) = secrets
                    .get("SECRET_EMAIL_PASSWORD")
                    .filter(|s| !s.is_empty())
                {
                    email.set("password", Value::str(password));
                    filled = true;
                }
            }
        }

        if filled {
            doc.meta.includes_secrets = true;
        }

        doc
    }

    /// Enabled providers that still have no credentials after [`overlay`].
    ///
    /// Not an import error — the app is otherwise fine — but the OAuth flow
    /// cannot start, so the user is told instead of finding out at runtime.
    pub fn incomplete_providers(&self) -> Vec<&str> {
        self.config
            .auth
            .providers
            .iter()
            .filter(|(_, p)| {
                p.enabled
                    && (p.client_id.as_deref().unwrap_or("").is_empty()
                        || p.client_secret.as_deref().unwrap_or("").is_empty())
            })
            .map(|(name, _)| name.as_str())
            .collect()
    }
}

/// Fill in a database's URL and token from the environment.
///
/// Says whether a *secret* was filled in: a token is a secret whatever
/// it is, and a URL is a secret only when it carries a password. A
/// value that was already in the file is not counted — the file's own
/// promise is held to the file, and this is about what the environment
/// adds.
fn fill_database(db: &mut DatabaseConfig, secrets: &Secrets, url: &str, token: &str) -> bool {
    let mut filled = false;
    if db.url.as_deref().unwrap_or("").is_empty() {
        db.url = secrets.get(url).map(str::to_string);
        filled |= has_credentials(db.url.as_deref());
    }
    if db.token.as_deref().unwrap_or("").is_empty() {
        db.token = secrets.get(token).map(str::to_string);
        filled |= db.token.as_deref().is_some_and(|t| !t.is_empty());
    }
    filled
}
