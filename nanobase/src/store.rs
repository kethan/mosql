//! The platform's own data, in SQLite.
//!
//! Six tables: `meta` for the signing key, `users` for accounts, `apps` for
//! the app list, `revisions` for the history of the configurations that have
//! been applied, `plans` for the change plans that have been made, and
//! `api_keys` for the credentials a program holds. An app's
//! *configuration* is stored as one JSON document
//! rather than exploded into columns, because the platform never queries inside
//! it — it hands the whole document to whoever serves the app. The things that
//! *are* queried (`id`, `name`, `created_at`) are columns.
//!
//! `name` is `UNIQUE COLLATE NOCASE`, so the database itself refuses two apps
//! that differ only in case. That invariant is too important to leave to a
//! check in one code path.

use std::path::{Path, PathBuf};

use mosql::Value;
use uflite::error::{Error, Result};

use crate::config::AppDoc;
use crate::platform::{
    AppRecord, BoxFuture, ConfigCheck, ConfigPlan, ConfigRevision, PasswordCost, PasswordHash,
    Platform, PlatformStore, User,
};
use crate::sqlite::Connection;

/// The schema. Written with `IF NOT EXISTS` so opening an existing file is
/// harmless, and so a new column can be added here without a migration step
/// for as long as the old rows are still readable.
const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS meta (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS users (
    id          TEXT PRIMARY KEY,
    email       TEXT NOT NULL UNIQUE COLLATE NOCASE,
    iterations  INTEGER NOT NULL,
    salt        TEXT NOT NULL,
    hash        TEXT NOT NULL,
    created_at  TEXT NOT NULL,
    alg         TEXT,
    m           INTEGER,
    t           INTEGER,
    p           INTEGER
);

CREATE TABLE IF NOT EXISTS apps (
    id          TEXT PRIMARY KEY,
    name        TEXT NOT NULL UNIQUE COLLATE NOCASE,
    created_at  TEXT NOT NULL,
    document    TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS revisions (
    id          TEXT PRIMARY KEY,
    app         TEXT NOT NULL,
    created_at  TEXT NOT NULL,
    author      TEXT NOT NULL,
    version     INTEGER NOT NULL,
    checksum    TEXT NOT NULL,
    summary     TEXT NOT NULL,
    status      TEXT NOT NULL,
    config      TEXT NOT NULL,
    secrets     TEXT NOT NULL,
    schema      TEXT
);

CREATE TABLE IF NOT EXISTS plans (
    id            TEXT PRIMARY KEY,
    app           TEXT NOT NULL,
    created_at    TEXT NOT NULL,
    author        TEXT NOT NULL,
    status        TEXT NOT NULL,
    summary       TEXT NOT NULL,
    services      TEXT NOT NULL,
    changes       TEXT NOT NULL,
    base_checksum TEXT NOT NULL,
    target_checksum TEXT NOT NULL,
    config        TEXT NOT NULL,
    secrets       TEXT NOT NULL,
    checks        TEXT NOT NULL DEFAULT '[]',
    revision      TEXT
);

CREATE TABLE IF NOT EXISTS api_keys (
    id           TEXT PRIMARY KEY,
    name         TEXT NOT NULL,
    hash         TEXT NOT NULL,
    preview      TEXT NOT NULL,
    app          TEXT,
    scopes       TEXT NOT NULL,
    expires_at   INTEGER,
    created_at   TEXT NOT NULL,
    last_used_at INTEGER,
    revoked      INTEGER NOT NULL DEFAULT 0
);
";

/// A platform catalog in one SQLite file.
#[derive(Clone)]
pub struct SqliteStore {
    path: PathBuf,
}

/// Add a column to a table when it is not there yet.
///
/// The schema is written with `IF NOT EXISTS`, which leaves an existing
/// table exactly as it was. A column added to the schema therefore has to
/// be added here as well, for the databases that were made before it.
fn add_column(conn: &Connection, table: &str, column: &str, decl: &str) -> Result<()> {
    for row in conn.query(&format!("PRAGMA table_info({table})"), &[])? {
        if row.get("name").and_then(Value::as_str) == Some(column) {
            return Ok(());
        }
    }
    conn.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {column} {decl}"))
}

/// A JSON value out of a row, read back.
///
/// The value is written as text, because the store never looks inside
/// it: the plan is handed to whoever asks for it, whole.
fn json_value(row: &crate::sqlite::Row, column: &str, id: &str) -> Result<Value> {
    let text = row
        .get(column)
        .and_then(Value::as_str)
        .ok_or_else(|| Error::internal(format!("plans.{column} for {id} is not text")))?;
    mosql::parse_json(text)
        .map_err(|e| Error::internal(format!("plan {id} has an unreadable {column}: {e}")))
}

/// A list of names out of a row, read back.
fn json_list(row: &crate::sqlite::Row, column: &str, id: &str) -> Result<Vec<String>> {
    let value = json_value(row, column, id)?;
    Ok(value
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default())
}

impl SqliteStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        SqliteStore { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The directory the database sits in — the root that per-app data
    /// directories hang off.
    pub fn root(&self) -> PathBuf {
        self.path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."))
    }

    /// Open the database, creating it and its schema if needed.
    fn connect(&self) -> Result<Connection> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|e| Error::internal(format!("cannot create {}: {e}", dir.display())))?;
        }
        let conn = Connection::open(&self.path)?;
        conn.execute_batch(SCHEMA)?;
        // `CREATE TABLE IF NOT EXISTS` leaves a table that already exists
        // alone, so the columns added to the schema above have to be added
        // here for a database that was made before them.
        for (column, decl) in [
            ("alg", "TEXT"),
            ("m", "INTEGER"),
            ("t", "INTEGER"),
            ("p", "INTEGER"),
        ] {
            add_column(&conn, "users", column, decl)?;
        }
        // The revisions table grew a column: the paths that held a
        // secret. A database made before it has the table without them,
        // and the column is added here — empty, because a history that
        // does not say where a secret was is still a history.
        add_column(&conn, "revisions", "secrets", "TEXT NOT NULL DEFAULT '[]'")?;
        // And one more: the collections the application declared at that
        // revision. A database made before it has the table without the
        // column, and the column is added here — empty, because a
        // revision that does not say what the collections were is still
        // a revision.
        add_column(&conn, "revisions", "schema", "TEXT")?;
        // The plans table grew a column too: what was checked when the
        // plan was made. A database made before it has the table without
        // them, and the column is added here — empty, because a plan
        // that was not checked says nothing about what answered.
        add_column(&conn, "plans", "checks", "TEXT NOT NULL DEFAULT '[]'")?;
        Ok(conn)
    }

    /// Import a platform document written by an earlier version.
    ///
    /// The first release kept its state in a JSON file. Rather than make
    /// everyone start over, a JSON file beside the database is read once and
    /// then renamed out of the way. Returns whether an import happened.
    ///
    /// The file is read with the operating system, so this is not part of a
    /// build without one.
    #[cfg(feature = "native")]
    pub fn migrate_from_json(&self) -> Result<bool> {
        let legacy = self.path.with_extension("json");
        if !legacy.exists() {
            return Ok(false);
        }
        let conn = self.connect()?;
        let already = conn.query_one("SELECT COUNT(*) AS n FROM users", &[])?;
        let users: i64 = already
            .and_then(|r| r.at(0).cloned())
            .and_then(|v| match v {
                Value::Int(i) => Some(i),
                _ => None,
            })
            .unwrap_or(0);
        if users > 0 {
            // The database is already in use; leave the old file alone rather
            // than overwrite live data with stale data.
            return Ok(false);
        }

        let platform = crate::platform::FileStore::new(&legacy).load_now()?;
        self.save_now(&conn, &platform)?;

        let done = self.path.with_extension("json.migrated");
        match std::fs::rename(&legacy, &done) {
            Ok(()) => Ok(true),
            // Another process migrated it first. Its save and this one wrote
            // the same rows, so there is nothing left to do.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(Error::internal(format!(
                "cannot retire {}: {e}",
                legacy.display()
            ))),
        }
    }
}

impl PlatformStore for SqliteStore {
    fn load(&self) -> BoxFuture<'_, Result<Platform>> {
        Box::pin(async move {
            let conn = self.connect()?;
            self.load_now(&conn)
        })
    }

    fn save(&self, platform: &Platform) -> BoxFuture<'_, Result<()>> {
        // The catalog is small, so the future owns a copy: it then borrows only
        // `self`, which is what `'_` in the signature promises.
        let platform = platform.clone();
        Box::pin(async move {
            let conn = self.connect()?;
            self.save_now(&conn, &platform)
        })
    }
}

impl SqliteStore {
    fn load_now(&self, conn: &Connection) -> Result<Platform> {
        let mut platform = Platform::default();

        for row in conn.query("SELECT key, value FROM meta", &[])? {
            let Some(name) = row.get("key").and_then(Value::as_str) else {
                continue;
            };
            let value = row.get("value").and_then(Value::as_str).unwrap_or_default();
            match name {
                "jwtSecret" => platform.jwt_secret = value.to_string(),
                // Where each app's keys are: a directory of previews and
                // row ids, and nothing that can be used as a key.
                "keyIndex" => {
                    let parsed = mosql::parse_json(value)
                        .map_err(|_| Error::internal("meta.keyIndex is not JSON"))?;
                    if let Value::Array(list) = parsed {
                        for item in list {
                            let directory = crate::platform::KeyDirectory::from_value(&item)
                                .ok_or_else(|| {
                                    Error::internal("meta.keyIndex has a bad directory")
                                })?;
                            platform.key_index.push(directory);
                        }
                    }
                }
                _ => {}
            }
        }

        for row in conn.query(
            "SELECT id, email, iterations, salt, hash, created_at, alg, m, t, p FROM users
             ORDER BY created_at, id",
            &[],
        )? {
            let text = |name: &str| -> Result<String> {
                row.get(name)
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .ok_or_else(|| Error::internal(format!("users.{name} is not text")))
            };
            let number = |name: &str| -> Result<u32> {
                match row.get(name) {
                    Some(Value::Int(i)) => u32::try_from(*i)
                        .map_err(|_| Error::internal(format!("users.{name} is out of range"))),
                    _ => Err(Error::internal(format!("users.{name} is not an integer"))),
                }
            };
            // A row with no algorithm named was written before Argon2id,
            // and its count is PBKDF2 rounds.
            let cost = match row.get("alg").and_then(Value::as_str) {
                Some("argon2id") => PasswordCost::Argon2id {
                    memory_kib: number("m")?,
                    passes: number("t")?,
                    lanes: number("p")?,
                },
                _ => PasswordCost::Pbkdf2(number("iterations")?),
            };
            let salt = row
                .get("salt")
                .and_then(Value::as_str)
                .and_then(crate::crypto::b64url_decode)
                .ok_or_else(|| Error::internal("users.salt is not base64url"))?;
            let hash = row
                .get("hash")
                .and_then(Value::as_str)
                .and_then(crate::crypto::b64url_decode)
                .ok_or_else(|| Error::internal("users.hash is not base64url"))?;
            platform.users.push(User {
                id: text("id")?,
                email: text("email")?,
                password: PasswordHash { cost, salt, hash },
                created_at: text("created_at")?,
            });
        }

        // The keys of an older platform, which lived in the platform's
        // own table. They are read into the legacy list and moved into
        // their apps; the table is kept so nothing is lost before that
        // happens.
        for row in conn.query(
            "SELECT id, name, hash, preview, app, scopes, expires_at, created_at,
                    last_used_at, revoked
             FROM api_keys ORDER BY created_at, id",
            &[],
        )? {
            let text = |name: &str| -> Result<String> {
                row.get(name)
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .ok_or_else(|| Error::internal(format!("api_keys.{name} is not text")))
            };
            let scopes = text("scopes")?;
            platform.legacy_keys.push(crate::apikey::LegacyKey {
                id: text("id")?,
                name: text("name")?,
                hash: text("hash")?,
                preview: text("preview")?,
                app: row
                    .get("app")
                    .and_then(Value::as_str)
                    .filter(|app| !app.is_empty())
                    .map(str::to_string),
                scopes: if scopes.is_empty() {
                    Vec::new()
                } else {
                    scopes.split(',').map(str::to_string).collect()
                },
                expires_at: match row.get("expires_at") {
                    Some(Value::Int(at)) => Some(*at),
                    _ => None,
                },
                created_at: text("created_at")?,
                last_used_at: match row.get("last_used_at") {
                    Some(Value::Int(at)) => Some(*at),
                    _ => None,
                },
                revoked: matches!(row.get("revoked"), Some(Value::Int(1))),
            });
        }

        for row in conn.query(
            "SELECT id, created_at, document FROM apps ORDER BY name COLLATE NOCASE",
            &[],
        )? {
            let id = row
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| Error::internal("apps.id is not text"))?
                .to_string();
            let created_at = row
                .get("created_at")
                .and_then(Value::as_str)
                .ok_or_else(|| Error::internal("apps.created_at is not text"))?
                .to_string();
            let document = row
                .get("document")
                .and_then(Value::as_str)
                .ok_or_else(|| Error::internal(format!("apps.document for {id} is not text")))?;
            // Read the shape only: the document was validated when it was
            // stored, and re-validating every app on every start would make
            // startup cost grow with the app count for no gain.
            let doc = AppDoc::read_str(document).map_err(|e| {
                Error::internal(format!("app {id} has an unreadable document: {e}"))
            })?;
            platform.apps.push(AppRecord {
                id,
                created_at,
                doc,
            });
        }

        for row in conn.query(
            "SELECT id, app, created_at, author, version, checksum, summary, status, config, secrets, schema
             FROM revisions ORDER BY created_at, id",
            &[],
        )? {
            let id = row
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| Error::internal("revisions.id is not text"))?
                .to_string();
            let app = row
                .get("app")
                .and_then(Value::as_str)
                .ok_or_else(|| Error::internal("revisions.app is not text"))?
                .to_string();
            let created_at = row
                .get("created_at")
                .and_then(Value::as_str)
                .ok_or_else(|| Error::internal("revisions.created_at is not text"))?
                .to_string();
            let author = row
                .get("author")
                .and_then(Value::as_str)
                .ok_or_else(|| Error::internal("revisions.author is not text"))?
                .to_string();
            let version = match row.get("version") {
                Some(Value::Int(version)) => *version,
                _ => 1,
            };
            let checksum = row
                .get("checksum")
                .and_then(Value::as_str)
                .ok_or_else(|| Error::internal("revisions.checksum is not text"))?
                .to_string();
            let summary = row
                .get("summary")
                .and_then(Value::as_str)
                .ok_or_else(|| Error::internal("revisions.summary is not text"))?
                .to_string();
            let status = row
                .get("status")
                .and_then(Value::as_str)
                .ok_or_else(|| Error::internal("revisions.status is not text"))?
                .to_string();
            let config = row
                .get("config")
                .and_then(Value::as_str)
                .ok_or_else(|| Error::internal(format!("revisions.config for {id} is not text")))?;
            let config = mosql::parse_json(config).map_err(|e| {
                Error::internal(format!("revision {id} has an unreadable config: {e}"))
            })?;
            // The column is new, so an old row may not have it, and a
            // history without the paths is still a history.
            let secrets = row.get("secrets").and_then(Value::as_str).unwrap_or("[]");
            let secrets = mosql::parse_json(secrets)
                .ok()
                .and_then(|value| {
                    value.as_array().map(|list| {
                        list.iter()
                            .filter_map(|v| v.as_str().map(str::to_string))
                            .collect()
                    })
                })
                .unwrap_or_default();
            // The column is new, so an old row may not have it, and a
            // history without the collections is still a history.
            let schema = row
                .get("schema")
                .and_then(Value::as_str)
                .and_then(|text| mosql::parse_json(text).ok())
                .filter(|schema| schema.as_object().is_some());
            platform.revisions.push(ConfigRevision {
                id,
                app,
                created_at,
                author,
                version,
                checksum,
                summary,
                status,
                config,
                schema,
                secrets,
            });
        }

        // The change plans that have been made.
        Self::load_plans(conn, &mut platform)?;

        Ok(platform)
    }

    /// The change plans that have been made, read back.
    ///
    /// A plan holds the configuration as the world sees it: no secret
    /// is in it.
    fn load_plans(conn: &Connection, platform: &mut Platform) -> Result<()> {
        for row in conn.query(
            "SELECT id, app, created_at, author, status, summary, services, changes,
             base_checksum, target_checksum, config, secrets, checks, revision
             FROM plans ORDER BY created_at, id",
            &[],
        )? {
            let id = row
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| Error::internal("plans.id is not text"))?
                .to_string();
            let app = row
                .get("app")
                .and_then(Value::as_str)
                .ok_or_else(|| Error::internal("plans.app is not text"))?
                .to_string();
            let created_at = row
                .get("created_at")
                .and_then(Value::as_str)
                .ok_or_else(|| Error::internal("plans.created_at is not text"))?
                .to_string();
            let author = row
                .get("author")
                .and_then(Value::as_str)
                .ok_or_else(|| Error::internal("plans.author is not text"))?
                .to_string();
            let status = row
                .get("status")
                .and_then(Value::as_str)
                .ok_or_else(|| Error::internal("plans.status is not text"))?
                .to_string();
            let summary = row
                .get("summary")
                .and_then(Value::as_str)
                .ok_or_else(|| Error::internal("plans.summary is not text"))?
                .to_string();
            let services = json_list(&row, "services", &id)?;
            let changes = json_value(&row, "changes", &id)?;
            let base_checksum = row
                .get("base_checksum")
                .and_then(Value::as_str)
                .ok_or_else(|| Error::internal("plans.base_checksum is not text"))?
                .to_string();
            let target_checksum = row
                .get("target_checksum")
                .and_then(Value::as_str)
                .ok_or_else(|| Error::internal("plans.target_checksum is not text"))?
                .to_string();
            let config = json_value(&row, "config", &id)?;
            let secrets = json_list(&row, "secrets", &id)?;
            let checks: Vec<ConfigCheck> = json_value(&row, "checks", &id)?
                .as_array()
                .map(|list| list.iter().filter_map(ConfigCheck::from_value).collect())
                .unwrap_or_default();
            let revision = row
                .get("revision")
                .and_then(Value::as_str)
                .map(str::to_string);
            platform.plans.push(ConfigPlan {
                id,
                app,
                created_at,
                author,
                status,
                summary,
                services,
                changes,
                base_checksum,
                target_checksum,
                config,
                secrets,
                checks,
                revision,
            });
        }
        Ok(())
    }

    fn save_now(&self, conn: &Connection, platform: &Platform) -> Result<()> {
        conn.transaction(|conn| {
            // The catalog is a few kilobytes and `save` is handed the whole of
            // it, so replacing each table outright is both simpler and faster
            // than diffing to decide what changed. The transaction is what
            // makes that safe: a crash leaves the previous state intact.
            conn.execute_batch(
                "DELETE FROM meta; DELETE FROM users; DELETE FROM apps; DELETE FROM api_keys;
                 DELETE FROM revisions; DELETE FROM plans;",
            )?;

            conn.execute(
                "INSERT INTO meta (key, value) VALUES (?1, ?2)",
                &[
                    Value::str("jwtSecret"),
                    Value::str(platform.jwt_secret.clone()),
                ],
            )?;

            for user in &platform.users {
                let (iterations, alg, m, t, p) = match user.password.cost {
                    PasswordCost::Pbkdf2(iterations) => (iterations, None, None, None, None),
                    PasswordCost::Argon2id {
                        memory_kib,
                        passes,
                        lanes,
                    } => (
                        0,
                        Some("argon2id"),
                        Some(memory_kib),
                        Some(passes),
                        Some(lanes),
                    ),
                };
                conn.execute(
                    "INSERT INTO users (id, email, iterations, salt, hash, created_at, alg, m, t, p)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                    &[
                        Value::str(user.id.clone()),
                        Value::str(user.email.clone()),
                        Value::Int(i64::from(iterations)),
                        Value::str(crate::crypto::b64url_encode(&user.password.salt)),
                        Value::str(crate::crypto::b64url_encode(&user.password.hash)),
                        Value::str(user.created_at.clone()),
                        alg.map_or(Value::Null, Value::str),
                        m.map_or(Value::Null, |v| Value::Int(i64::from(v))),
                        t.map_or(Value::Null, |v| Value::Int(i64::from(v))),
                        p.map_or(Value::Null, |v| Value::Int(i64::from(v))),
                    ],
                )?;
            }

            for app in &platform.apps {
                conn.execute(
                    "INSERT INTO apps (id, name, created_at, document)
                     VALUES (?1, ?2, ?3, ?4)",
                    &[
                        Value::str(app.id.clone()),
                        Value::str(app.doc.app.name.clone()),
                        Value::str(app.created_at.clone()),
                        Value::str(app.doc.to_json()),
                    ],
                )?;
            }

            // The history of the configurations that have been applied.
            // A revision holds the configuration as the world sees it:
            // the secrets are not in it.
            for revision in &platform.revisions {
                conn.execute(
                    "INSERT INTO revisions
                     (id, app, created_at, author, version, checksum, summary, status, config, secrets, schema)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                    &[
                        Value::str(revision.id.clone()),
                        Value::str(revision.app.clone()),
                        Value::str(revision.created_at.clone()),
                        Value::str(revision.author.clone()),
                        Value::Int(revision.version),
                        Value::str(revision.checksum.clone()),
                        Value::str(revision.summary.clone()),
                        Value::str(revision.status.clone()),
                        Value::str(mosql::to_json(&revision.config)),
                        Value::str(mosql::to_json(&Value::Array(
                            revision.secrets.iter().map(Value::str).collect(),
                        ))),
                        match &revision.schema {
                            Some(schema) => Value::str(mosql::to_json(schema)),
                            None => Value::Null,
                        },
                    ],
                )?;
            }

            // The change plans that have been made. A plan holds the
            // configuration as the world sees it: no secret is in it.
            for plan in &platform.plans {
                conn.execute(
                    "INSERT INTO plans
                     (id, app, created_at, author, status, summary, services, changes,
                      base_checksum, target_checksum, config, secrets, checks, revision)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
                    &[
                        Value::str(plan.id.clone()),
                        Value::str(plan.app.clone()),
                        Value::str(plan.created_at.clone()),
                        Value::str(plan.author.clone()),
                        Value::str(plan.status.clone()),
                        Value::str(plan.summary.clone()),
                        Value::str(mosql::to_json(&Value::Array(
                            plan.services.iter().map(Value::str).collect(),
                        ))),
                        Value::str(mosql::to_json(&plan.changes)),
                        Value::str(plan.base_checksum.clone()),
                        Value::str(plan.target_checksum.clone()),
                        Value::str(mosql::to_json(&plan.config)),
                        Value::str(mosql::to_json(&Value::Array(
                            plan.secrets.iter().map(Value::str).collect(),
                        ))),
                        Value::str(mosql::to_json(&Value::Array(
                            plan.checks.iter().map(ConfigCheck::to_value).collect(),
                        ))),
                        match &plan.revision {
                            Some(revision) => Value::str(revision.clone()),
                            None => Value::Null,
                        },
                    ],
                )?;
            }

            // Where each app's keys are. The directory holds a preview
            // and a row id — nothing that can be used as a key.
            conn.execute(
                "INSERT INTO meta (key, value) VALUES (?1, ?2)",
                &[
                    Value::str("keyIndex"),
                    Value::str(mosql::to_json(&Value::Array(
                        platform
                            .key_index
                            .iter()
                            .map(crate::platform::KeyDirectory::to_value)
                            .collect(),
                    ))),
                ],
            )?;

            // The keys of an older platform, which have not been moved
            // into their apps yet. They stay in the table until they
            // have, so nothing is lost in the meantime.
            for key in &platform.legacy_keys {
                conn.execute(
                    "INSERT INTO api_keys
                     (id, name, hash, preview, app, scopes, expires_at, created_at,
                      last_used_at, revoked)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                    &[
                        Value::str(key.id.clone()),
                        Value::str(key.name.clone()),
                        Value::str(key.hash.clone()),
                        Value::str(key.preview.clone()),
                        match &key.app {
                            Some(app) => Value::str(app.clone()),
                            None => Value::Null,
                        },
                        Value::str(key.scopes.join(",")),
                        match key.expires_at {
                            Some(at) => Value::Int(at),
                            None => Value::Null,
                        },
                        Value::str(key.created_at.clone()),
                        match key.last_used_at {
                            Some(at) => Value::Int(at),
                            None => Value::Null,
                        },
                        Value::Int(i64::from(key.revoked)),
                    ],
                )?;
            }
            Ok(())
        })
    }
}

/// The plain SQL the store runs, for a test that the schema and the queries
/// agree with each other.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_creates_six_tables() {
        let conn = Connection::open_memory().unwrap();
        conn.execute_batch(SCHEMA).unwrap();
        let tables: Vec<String> = conn
            .query(
                "SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name",
                &[],
            )
            .unwrap()
            .iter()
            .filter_map(|r| r.at(0).and_then(Value::as_str).map(str::to_string))
            .collect();
        assert_eq!(
            tables,
            vec!["api_keys", "apps", "meta", "plans", "revisions", "users"]
        );
    }

    #[test]
    fn app_names_are_unique_ignoring_case() {
        let conn = Connection::open_memory().unwrap();
        conn.execute_batch(SCHEMA).unwrap();
        conn.execute(
            "INSERT INTO apps (id, name, created_at, document) VALUES (?1, ?2, ?3, ?4)",
            &[
                Value::str("a1"),
                Value::str("Todos"),
                Value::str("2026-01-01T00:00:00Z"),
                Value::str("{}"),
            ],
        )
        .unwrap();
        let err = conn
            .execute(
                "INSERT INTO apps (id, name, created_at, document) VALUES (?1, ?2, ?3, ?4)",
                &[
                    Value::str("a2"),
                    Value::str("todos"),
                    Value::str("2026-01-01T00:00:00Z"),
                    Value::str("{}"),
                ],
            )
            .unwrap_err();
        assert_eq!(err.status(), 409, "a duplicate name must be a conflict");
    }

    #[test]
    fn a_row_reads_back_what_was_written() {
        let conn = Connection::open_memory().unwrap();
        conn.execute_batch(SCHEMA).unwrap();
        conn.execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2)",
            &[Value::str("k"), Value::str("hello")],
        )
        .unwrap();
        let rows = conn.query("SELECT key, value FROM meta", &[]).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].get("key"), Some(&Value::str("k")));
        assert_eq!(rows[0].get("value"), Some(&Value::str("hello")));
        assert_eq!(rows[0].get("missing"), None);
    }

    #[test]
    fn json_is_stored_as_text() {
        let conn = Connection::open_memory().unwrap();
        conn.execute_batch(SCHEMA).unwrap();
        let doc = mosql::parse_json(r#"{"a":[1,2,{"b":null}]}"#).unwrap();
        conn.execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2)",
            &[Value::str("k"), doc.clone()],
        )
        .unwrap();
        let back = conn
            .query_one("SELECT value FROM meta WHERE key = 'k'", &[])
            .unwrap()
            .unwrap();
        assert_eq!(
            back.get("value").and_then(Value::as_str),
            Some(mosql::to_json(&doc).as_str())
        );
    }

    #[test]
    fn binding_the_wrong_number_of_parameters_is_an_error() {
        let conn = Connection::open_memory().unwrap();
        conn.execute_batch(SCHEMA).unwrap();
        let err = conn
            .execute(
                "INSERT INTO meta (key, value) VALUES (?1, ?2)",
                &[Value::str("only-one")],
            )
            .unwrap_err();
        assert_eq!(err.status(), 500);
        assert!(err.to_string().contains("parameter"), "{err}");
    }

    #[test]
    fn a_transaction_rolls_back_on_failure() {
        let conn = Connection::open_memory().unwrap();
        conn.execute_batch(SCHEMA).unwrap();
        conn.execute("INSERT INTO meta (key, value) VALUES ('keep', 'me')", &[])
            .unwrap();
        let result: Result<()> = conn.transaction(|conn| {
            conn.execute("DELETE FROM meta", &[])?;
            // Fails: the table has no such column.
            conn.execute("INSERT INTO meta (key, nope) VALUES ('x', 'y')", &[])?;
            Ok(())
        });
        assert!(result.is_err());
        let kept = conn
            .query_one("SELECT value FROM meta WHERE key = 'keep'", &[])
            .unwrap();
        assert_eq!(
            kept.map(|r| r.at(0).cloned()),
            Some(Some(Value::str("me"))),
            "the failed transaction must leave the row in place"
        );
    }

    #[test]
    fn a_bad_statement_is_an_internal_error() {
        let conn = Connection::open_memory().unwrap();
        let err = conn.query("SELECT * FROM no_such_table", &[]).unwrap_err();
        assert_eq!(err.status(), 500);
        assert!(err.to_string().contains("no_such_table"), "{err}");
    }

    #[test]
    fn each_column_type_reads_back_as_its_own_value() {
        let conn = Connection::open_memory().unwrap();
        let row = conn
            .query_one("SELECT NULL AS n, 1 AS i, 1.5 AS f, 'x' AS s", &[])
            .unwrap()
            .unwrap();
        assert_eq!(row.get("n"), Some(&Value::Null));
        assert_eq!(row.get("i"), Some(&Value::Int(1)));
        assert_eq!(row.get("f"), Some(&Value::Float(1.5)));
        assert_eq!(row.get("s"), Some(&Value::str("x")));
    }

    #[test]
    fn a_text_column_coerces_a_bound_integer() {
        // `meta.value` is declared TEXT, so SQLite applies TEXT affinity and
        // the integer 1 comes back as "1". This is why every column in the
        // schema has the affinity its values need: a boolean bound to the
        // INTEGER `users.iterations` stays an integer, and only a string is
        // ever bound to `meta.value`.
        let conn = Connection::open_memory().unwrap();
        conn.execute_batch(SCHEMA).unwrap();
        conn.execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2)",
            &[Value::str("k"), Value::Int(1)],
        )
        .unwrap();
        let row = conn
            .query_one("SELECT value FROM meta", &[])
            .unwrap()
            .unwrap();
        assert_eq!(row.get("value"), Some(&Value::str("1")));
    }

    #[test]
    fn an_integer_column_keeps_an_integer() {
        let conn = Connection::open_memory().unwrap();
        conn.execute_batch(SCHEMA).unwrap();
        conn.execute(
            "INSERT INTO users (id, email, iterations, salt, hash, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            &[
                Value::str("u1"),
                Value::str("a@b.co"),
                Value::Int(600_000),
                Value::str("salt"),
                Value::str("hash"),
                Value::str("2026-01-01T00:00:00Z"),
            ],
        )
        .unwrap();
        let row = conn
            .query_one("SELECT iterations, email FROM users", &[])
            .unwrap()
            .unwrap();
        assert_eq!(row.get("iterations"), Some(&Value::Int(600_000)));
        assert_eq!(row.get("email"), Some(&Value::str("a@b.co")));
    }
}
