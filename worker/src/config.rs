//! What the deployment binds, and how the engine should use it.
//!
//! A Worker has no environment of its own: the bindings, the secrets and
//! the addresses all come from the host, in the configuration the host
//! hands over at start-up. What the host says is *which* capabilities the
//! deployment has — a database, maybe a cache, maybe a bucket — and the
//! engine turns that into the three adapters it will use.
//!
//! # The configuration
//!
//! ```json
//! {
//!   "baseUrl": "https://auth.example.com",
//!   "secret": "the signing key",
//!   "allowedOrigins": ["https://app.example.com"],
//!   "database": { "kind": "d1" },
//!   "cache": { "kind": "kv", "binding": "CACHE" },
//!   "blobs": { "kind": "r2", "binding": "BUCKET" }
//! }
//! ```
//!
//! Each of the three is a *capability*, and each has a kind:
//!
//! | capability | kinds |
//! | --- | --- |
//! | `database` | `d1`, `sql` |
//! | `cache` | `kv`, `redis`, `none` |
//! | `blobs` | `r2`, `s3`, `none` |
//!
//! The two that talk to the platform's own bindings — `d1` and `kv` and
//! `r2` — name the binding they use, so one deployment can hold more than
//! one of each. The ones that talk to a service — `sql`, `redis`, `s3` —
//! name the service instead, and the host is what reaches it.
//!
//! # The older shape still works
//!
//! The first version of the Worker took two booleans, `cache` and
//! `blobs`, and always used D1. A configuration in that shape is still
//! read: `cache: true` is a KV cache and `blobs: true` is an R2 bucket,
//! exactly as before.

use mosql::Value;
use mosql_core::driver::Dialect;

/// Where the sessions live.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Database {
    /// Cloudflare D1.
    ///
    /// The host holds the binding, so the host runs the statement: the
    /// engine hands over the SQL and the parameters and reads back the
    /// rows.
    D1 {
        /// The name of the binding on the host.
        binding: String,
    },
    /// A serverless database that speaks its own HTTP protocol.
    ///
    /// The engine speaks the protocol — libSQL's pipeline, Neon's `/sql`,
    /// TiDB's proxy, Vitess' `Execute` — and asks the host to make the
    /// request. The URL says which one it is, the same way it does
    /// everywhere else in this repository.
    Serverless {
        /// The connection URL. Its scheme says which provider it is.
        url: String,
    },
}

impl Database {
    /// The dialect the statements are written in.
    pub fn dialect(&self) -> Dialect {
        match self {
            Database::D1 { .. } => Dialect::Sqlite,
            Database::Serverless { url, .. } => dialect_of(url),
        }
    }
}

/// The dialect a serverless URL names.
///
/// The URL says which provider it is, and the provider says which SQL it
/// speaks. A URL that cannot be read is SQLite, because that is what the
/// engine has always written and it is the only dialect it can be sure of
/// without the URL.
pub fn dialect_of(url: &str) -> Dialect {
    mosql_core::driver::DriverConfig::from_url(url)
        .map(|config| config.dialect)
        .unwrap_or(Dialect::Sqlite)
}

/// Where the sessions are cached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cache {
    /// Cloudflare KV.
    Kv {
        /// The name of the binding on the host.
        binding: String,
    },
    /// Redis, over a socket the host opens.
    ///
    /// The engine speaks RESP itself — the protocol is small, and keeping
    /// it here means it can be tested without a server — and the host
    /// supplies the socket.
    Redis {
        /// The Redis URL: `redis://[:password@]host[:port]`.
        url: String,
    },
    /// No cache. Every lookup goes to the database.
    None,
}

/// Where the blobs live.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Blobs {
    /// Cloudflare R2.
    R2 {
        /// The name of the binding on the host.
        binding: String,
    },
    /// S3, or anything that speaks it.
    ///
    /// The engine never sees the credentials: the host signs the request
    /// and the host holds the key. So this says *which* store, and the
    /// host works out the rest from its own environment.
    S3 {
        /// The name the host knows the S3 configuration by.
        store: String,
    },
    /// No bucket. The blob routes answer 404.
    None,
}

/// The name the host knows the S3 configuration by, when the deployment
/// says nothing.
pub const DEFAULT_S3_STORE: &str = "S3";

/// The whole configuration.
#[derive(Debug, Clone)]
pub struct Config {
    /// Where the API is reachable. The OAuth callbacks and the emailed
    /// links are built from it.
    pub base_url: String,
    /// The key the sessions are signed with.
    pub secret: Vec<u8>,
    /// The origins a browser may call the API from.
    pub allowed_origins: Vec<String>,
    /// Whether a new account has to prove it owns its email address.
    pub require_email_verification: bool,
    /// Whether a caller may sign up without an email address.
    pub allow_anonymous: bool,
    /// How long an access token lives, in seconds.
    pub access_ttl_secs: Option<i64>,
    /// How long a refresh token lives, in seconds.
    pub refresh_ttl_secs: Option<i64>,
    /// Where the sessions live.
    pub database: Database,
    /// Where the sessions are cached.
    pub cache: Cache,
    /// Where the blobs live.
    pub blobs: Blobs,
    /// Where the news goes.
    ///
    /// The same shape an application's configuration uses: a URL, a
    /// secret, the events it wants, and how the body is signed.
    pub webhooks: nanobase::config::WebhookConfig,
}

/// The name of the D1 binding, when the deployment says nothing.
pub const DEFAULT_DATABASE_BINDING: &str = "DB";
/// The name of the KV binding, when the deployment says nothing.
pub const DEFAULT_CACHE_BINDING: &str = "CACHE";
/// The name of the R2 binding, when the deployment says nothing.
pub const DEFAULT_BLOB_BINDING: &str = "BUCKET";

impl Config {
    /// Read the configuration the host handed over.
    pub fn parse(value: &Value) -> Result<Config, String> {
        let base_url = value
            .get("baseUrl")
            .and_then(|v| v.as_str())
            .ok_or("the configuration has no baseUrl")?
            .to_string();
        let secret = value
            .get("secret")
            .and_then(|v| v.as_str())
            .ok_or("the configuration has no secret")?
            .as_bytes()
            .to_vec();
        let allowed_origins = value
            .get("allowedOrigins")
            .and_then(|v| v.as_array())
            .map(|items| {
                items
                    .iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        Ok(Config {
            base_url,
            secret,
            allowed_origins,
            require_email_verification: flag(value, "requireEmailVerification"),
            allow_anonymous: flag(value, "allowAnonymous"),
            access_ttl_secs: number(value, "accessTtlSecs"),
            refresh_ttl_secs: number(value, "refreshTtlSecs"),
            database: parse_database(value.get("database")),
            cache: parse_cache(value.get("cache")),
            blobs: parse_blobs(value.get("blobs")),
            webhooks: parse_webhooks(value.get("webhooks")),
        })
    }
}

/// The webhooks the deployment named.
///
/// A block that cannot be read is no webhooks at all: a deployment
/// that mistypes its webhooks is a deployment that would rather not
/// send anything than send it wrongly.
fn parse_webhooks(value: Option<&Value>) -> nanobase::config::WebhookConfig {
    let Some(value) = value else {
        return nanobase::config::WebhookConfig::default();
    };
    if value.is_null() {
        return nanobase::config::WebhookConfig::default();
    }
    nanobase::config::webhooks_from_value(value).unwrap_or_default()
}

/// A boolean the configuration may carry.
fn flag(value: &Value, name: &str) -> bool {
    value.get(name).and_then(|v| v.as_bool()).unwrap_or(false)
}

/// A number the configuration may carry.
fn number(value: &Value, name: &str) -> Option<i64> {
    value.get(name).and_then(|v| v.as_f64()).map(|n| n as i64)
}

/// The database the deployment named.
fn parse_database(value: Option<&Value>) -> Database {
    let Some(value) = value else {
        return Database::D1 {
            binding: DEFAULT_DATABASE_BINDING.to_string(),
        };
    };
    // The older shape: no database section at all meant D1.
    if let Some(kind) = value.as_str() {
        return match kind {
            "sql" | "serverless" => Database::Serverless { url: String::new() },
            _ => Database::D1 {
                binding: DEFAULT_DATABASE_BINDING.to_string(),
            },
        };
    }
    let kind = value
        .get("kind")
        .and_then(|v| v.as_str())
        .unwrap_or("d1")
        .to_ascii_lowercase();
    match kind.as_str() {
        "sql" | "serverless" => Database::Serverless {
            url: value
                .get("url")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
        },
        _ => Database::D1 {
            binding: value
                .get("binding")
                .and_then(|v| v.as_str())
                .unwrap_or(DEFAULT_DATABASE_BINDING)
                .to_string(),
        },
    }
}

/// The cache the deployment named.
fn parse_cache(value: Option<&Value>) -> Cache {
    let Some(value) = value else {
        return Cache::None;
    };
    // The older shape: `cache: true` meant a KV cache, `cache: false`
    // meant none.
    if let Some(flag) = value.as_bool() {
        return if flag {
            Cache::Kv {
                binding: DEFAULT_CACHE_BINDING.to_string(),
            }
        } else {
            Cache::None
        };
    }
    let kind = value
        .get("kind")
        .and_then(|v| v.as_str())
        .unwrap_or("none")
        .to_ascii_lowercase();
    match kind.as_str() {
        "kv" => Cache::Kv {
            binding: value
                .get("binding")
                .and_then(|v| v.as_str())
                .unwrap_or(DEFAULT_CACHE_BINDING)
                .to_string(),
        },
        "redis" => Cache::Redis {
            url: value
                .get("url")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
        },
        _ => Cache::None,
    }
}

/// The bucket the deployment named.
fn parse_blobs(value: Option<&Value>) -> Blobs {
    let Some(value) = value else {
        return Blobs::None;
    };
    // The older shape: `blobs: true` meant an R2 bucket, `blobs: false`
    // meant none.
    if let Some(flag) = value.as_bool() {
        return if flag {
            Blobs::R2 {
                binding: DEFAULT_BLOB_BINDING.to_string(),
            }
        } else {
            Blobs::None
        };
    }
    let kind = value
        .get("kind")
        .and_then(|v| v.as_str())
        .unwrap_or("none")
        .to_ascii_lowercase();
    match kind.as_str() {
        "r2" => Blobs::R2 {
            binding: value
                .get("binding")
                .and_then(|v| v.as_str())
                .unwrap_or(DEFAULT_BLOB_BINDING)
                .to_string(),
        },
        "s3" => Blobs::S3 {
            store: value
                .get("store")
                .and_then(|v| v.as_str())
                .unwrap_or(DEFAULT_S3_STORE)
                .to_string(),
        },
        _ => Blobs::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The configuration, as the host would hand it over.
    fn config(text: &str) -> Config {
        let value = mosql::parse_json(text).expect("json");
        Config::parse(&value).expect("config")
    }

    #[test]
    fn a_configuration_without_capabilities_is_d1_and_nothing_else() {
        let config = config(r#"{"baseUrl":"https://a.test","secret":"s"}"#);
        assert_eq!(
            config.database,
            Database::D1 {
                binding: DEFAULT_DATABASE_BINDING.to_string()
            }
        );
        assert_eq!(config.cache, Cache::None);
        assert_eq!(config.blobs, Blobs::None);
    }

    #[test]
    fn the_older_booleans_are_still_read() {
        let config =
            config(r#"{"baseUrl":"https://a.test","secret":"s","cache":true,"blobs":true}"#);
        assert_eq!(
            config.cache,
            Cache::Kv {
                binding: DEFAULT_CACHE_BINDING.to_string()
            }
        );
        assert_eq!(
            config.blobs,
            Blobs::R2 {
                binding: DEFAULT_BLOB_BINDING.to_string()
            }
        );
    }

    #[test]
    fn a_serverless_database_is_named_by_its_url() {
        let config = config(
            r#"{"baseUrl":"https://a.test","secret":"s",
                "database":{"kind":"sql","url":"postgres://u:p@ep.neon.tech/db"}}"#,
        );
        assert_eq!(config.database.dialect(), Dialect::Postgres);
    }

    #[test]
    fn a_redis_cache_is_named_by_its_url() {
        let config = config(
            r#"{"baseUrl":"https://a.test","secret":"s",
                "cache":{"kind":"redis","url":"redis://host:6379"}}"#,
        );
        assert_eq!(
            config.cache,
            Cache::Redis {
                url: "redis://host:6379".to_string()
            }
        );
    }

    #[test]
    fn an_s3_bucket_is_named_by_the_store_the_host_knows_it_by() {
        let config = config(
            r#"{"baseUrl":"https://a.test","secret":"s",
                "blobs":{"kind":"s3"}}"#,
        );
        assert_eq!(
            config.blobs,
            Blobs::S3 {
                store: DEFAULT_S3_STORE.to_string()
            }
        );
    }
}
