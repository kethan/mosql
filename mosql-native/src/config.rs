//! The configuration: what the server is told, and by whom.
//!
//! A native server has an environment, so everything comes from it: the
//! database's URL, the address to listen on, the signing key, the public
//! origin, and the directory the blobs live in. Nothing here names a
//! database — the URL is passed on to the variant, which knows what it
//! can make of it.

use std::net::SocketAddr;
use std::path::PathBuf;

/// The configuration of the server.
#[derive(Debug, Clone)]
pub struct Config {
    /// The address the server listens on.
    pub listen: SocketAddr,
    /// The public origin of this server, e.g. `https://app.example.com`.
    pub base_url: String,
    /// The HS256 key.
    pub secret: Vec<u8>,
    /// Origins allowed for CORS and as redirect targets.
    pub allowed_origins: Vec<String>,
    /// The database's URL. The variant reads it.
    pub database_url: String,
    /// Where the blobs are kept, if there are any.
    pub blob_dir: Option<PathBuf>,
    /// How many connections are served at once.
    pub threads: usize,
    /// How many connections the driver keeps open.
    pub pool_size: usize,
    /// Refuse password sign-in until the address is verified.
    pub require_email_verification: bool,
    /// Allow a sign-in that names nobody.
    pub allow_anonymous: bool,
}

/// The environment variable the database's URL comes from.
pub const DATABASE_URL: &str = "MOSQL_DATABASE_URL";

impl Config {
    /// Read the configuration from the environment.
    ///
    /// Only the database is required here. The signing key and the public
    /// origin are needed to *serve*, not to talk to the database, so they
    /// are checked by [`Config::require_server`] instead — that way a
    /// `--check` or a `--migrate` needs nothing but the database's URL.
    pub fn from_env() -> Result<Config, String> {
        let database_url = std::env::var(DATABASE_URL)
            .map_err(|_| format!("{DATABASE_URL} is not set: the database is required"))?;
        let base_url = std::env::var("BETTER_AUTH_URL").unwrap_or_default();
        let secret = std::env::var("BETTER_AUTH_SECRET").unwrap_or_default();
        let listen = std::env::var("MOSQL_LISTEN")
            .or_else(|_| std::env::var("BETTER_AUTH_LISTEN"))
            .unwrap_or_else(|_| "0.0.0.0:8787".to_string());
        let listen: SocketAddr = listen
            .parse()
            .map_err(|error| format!("the listen address is not usable: {error}"))?;
        let allowed_origins = std::env::var("BETTER_AUTH_TRUSTED_ORIGINS")
            .unwrap_or_default()
            .split(',')
            .map(|origin| origin.trim().to_string())
            .filter(|origin| !origin.is_empty())
            .collect();
        let blob_dir = std::env::var("MOSQL_BLOB_DIR")
            .ok()
            .filter(|dir| !dir.trim().is_empty())
            .map(PathBuf::from);
        let threads = match std::env::var("MOSQL_THREADS") {
            Ok(value) => value
                .trim()
                .parse::<usize>()
                .map_err(|_| "MOSQL_THREADS must be a number".to_string())?
                .max(1),
            Err(_) => std::thread::available_parallelism()
                .map(|count| count.get().max(2))
                .unwrap_or(4),
        };
        let pool_size = match std::env::var("MOSQL_DATABASE_POOL") {
            Ok(value) => value
                .trim()
                .parse::<usize>()
                .map_err(|_| "MOSQL_DATABASE_POOL must be a number".to_string())?
                .max(1),
            Err(_) => 8,
        };
        Ok(Config {
            listen,
            base_url,
            secret: secret.into_bytes(),
            allowed_origins,
            database_url,
            blob_dir,
            threads,
            pool_size,
            require_email_verification: flag("BETTER_AUTH_REQUIRE_EMAIL_VERIFICATION"),
            allow_anonymous: !flag("BETTER_AUTH_DISABLE_ANONYMOUS"),
        })
    }

    /// Check that the configuration is complete enough to serve.
    ///
    /// The database alone is enough to open a connection and make the
    /// tables; a server also needs to know where it is and how to sign
    /// what it hands out.
    pub fn require_server(&self) -> Result<(), String> {
        if self.base_url.trim().is_empty() {
            return Err("BETTER_AUTH_URL is not set: the public origin is required".to_string());
        }
        if self.secret.len() < 32 {
            return Err("BETTER_AUTH_SECRET must be at least 32 characters".to_string());
        }
        Ok(())
    }
}

/// A flag in the environment: set, and true.
fn flag(name: &str) -> bool {
    match std::env::var(name) {
        Ok(value) => {
            let value = value.trim().to_ascii_lowercase();
            value == "1" || value == "true" || value == "yes" || value == "on"
        }
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_listen_address_is_read() {
        let listen: SocketAddr = "127.0.0.1:9000".parse().expect("an address");
        assert_eq!(listen.port(), 9000);
    }
}
