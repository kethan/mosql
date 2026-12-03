//! The native face of the engine: one core, three databases.
//!
//! This crate is the common core. It holds the engine — the routes, the
//! models, the SQL builders — the HTTP server, the blob store and the
//! configuration, and it knows how to run a statement against *a*
//! database without knowing which database that is.
//!
//! The three variants are the crates beside it:
//!
//! | crate | database | driver |
//! |---|---|---|
//! | `mosql-native-sqlite` | SQLite | `rusqlite` |
//! | `mosql-native-postgres` | PostgreSQL | `tokio-postgres` |
//! | `mosql-native-mysql` | MySQL | `mysql_async` |
//!
//! Each of them is a small program: it reads the configuration, opens
//! its database, and hands it to [`run`]. Everything after that is the
//! core, so the three servers are the same server with a different
//! database underneath — and no driver's dependency is in the core.

pub mod blob;
pub mod cli;
pub mod config;
pub mod database;
pub mod server;
pub mod store;

use std::process::ExitCode;
use std::sync::Arc;

use better_auth_core::auth::{Auth, AuthConfig, Mailer};
use better_auth_core::models;
use nanobase::httpclient::{CurlHttpClient, SyncHttpClient};

pub use cli::{Cli, Command};
pub use config::Config;
pub use database::{BoxFuture, Database};
pub use server::Engine;
pub use store::SqlStore;

/// The runtime the server runs on.
///
/// It is made here rather than in the variant, so that there is one
/// runtime in the process: the variant opens its database on it, and the
/// core serves on it.
pub fn runtime() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("cannot start the runtime: {error}"))
}

/// The program's entry point, shared by the three variants.
///
/// Everything a native server does is here: read the command line, read
/// the configuration, open the database, make the tables, build the
/// engine, serve. A variant supplies the one thing the core cannot know
/// — how to open *its* database — and that is all a variant is.
///
/// ```text
/// mosql_native::serve("mosql-native-sqlite", |_runtime, config| {
///     Ok(Arc::new(Sqlite::open(&config.database_url)?) as Arc<dyn Database>)
/// });
/// ```
pub fn serve(
    name: &str,
    open: impl FnOnce(&tokio::runtime::Runtime, &Config) -> Result<Arc<dyn Database>, String>,
) -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let cli = match Cli::parse(&arguments) {
        Ok(cli) => cli,
        Err(message) => {
            eprintln!("{name}: {message}");
            eprintln!("{}", cli::usage(name));
            return ExitCode::from(2);
        }
    };
    match cli.command {
        Command::Help => {
            println!("{}", cli::usage(name));
            return ExitCode::SUCCESS;
        }
        Command::Version => {
            println!("{name} {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        _ => {}
    }
    let runtime = match runtime() {
        Ok(runtime) => runtime,
        Err(message) => {
            eprintln!("{name}: {message}");
            return ExitCode::FAILURE;
        }
    };
    let config = match Config::from_env() {
        Ok(config) => config,
        Err(message) => {
            eprintln!("{name}: {message}");
            return ExitCode::FAILURE;
        }
    };
    let config = cli.apply(config);
    if cli.command == Command::Serve {
        if let Err(message) = config.require_server() {
            eprintln!("{name}: {message}");
            return ExitCode::FAILURE;
        }
    }
    let database = match open(&runtime, &config) {
        Ok(database) => database,
        Err(message) => {
            eprintln!("{name}: {message}");
            return ExitCode::FAILURE;
        }
    };
    match cli.command {
        Command::Check => match check(&runtime, database.as_ref()) {
            Ok(()) => {
                println!("{name}: the database answers");
                ExitCode::SUCCESS
            }
            Err(message) => {
                eprintln!("{name}: {message}");
                ExitCode::FAILURE
            }
        },
        Command::Migrate => match runtime.block_on(create_schema(database.as_ref())) {
            Ok(()) => {
                println!("{name}: the tables are there");
                ExitCode::SUCCESS
            }
            Err(message) => {
                eprintln!("{name}: {message}");
                ExitCode::FAILURE
            }
        },
        _ => match run(&runtime, config, database) {
            Ok(()) => ExitCode::SUCCESS,
            Err(message) => {
                eprintln!("{name}: {message}");
                ExitCode::FAILURE
            }
        },
    }
}

/// Ask the database a question it can answer everywhere.
///
/// The statement is the same in all three dialects, which is the point:
/// the check is about the connection, not about the database.
pub fn check(runtime: &tokio::runtime::Runtime, database: &dyn Database) -> Result<(), String> {
    runtime
        .block_on(database.execute("SELECT 1", &[]))
        .map(|_| ())
        .map_err(|error| format!("the database does not answer: {error}"))
}

/// The mailer, when the environment names one.
///
/// The key is the whole of the configuration that matters: Resend's own
/// address is the default, and the address the mail comes from is
/// whatever the deployment verified with the domain.
fn mailer() -> Option<Arc<dyn Mailer>> {
    let key = std::env::var("RESEND_API_KEY").ok()?;
    if key.trim().is_empty() {
        return None;
    }
    match better_auth_core::mail::from_env() {
        Ok(mailer) => Some(Arc::new(mailer)),
        Err(message) => {
            eprintln!("mosql-native: {message}");
            None
        }
    }
}

/// Run the server.
///
/// The database is opened by the variant and handed over here. The core
/// makes the tables, builds the engine around the store, and serves.
pub fn run(
    runtime: &tokio::runtime::Runtime,
    config: Config,
    database: Arc<dyn Database>,
) -> Result<(), String> {
    // The tables. They are made before the first request, so the server
    // never answers a request against a database it has not prepared.
    runtime
        .block_on(create_schema(database.as_ref()))
        .map_err(|error| format!("cannot prepare the database: {error}"))?;

    let store = Arc::new(SqlStore::new(database));
    let mut auth_config = AuthConfig::new(&config.base_url, config.secret.clone());
    auth_config.allowed_origins = config.allowed_origins.clone();
    auth_config.require_email_verification = config.require_email_verification;
    auth_config.allow_anonymous = config.allow_anonymous;
    // The mailer, when the deployment has a key for one. Without a key
    // there is no mailer, and the routes that would send mail say so
    // rather than pretending it went out.
    let mailer = mailer();
    let auth = Auth::new(store, auth_config)
        .with_http(Arc::new(SyncHttpClient(CurlHttpClient)))
        .with_mailer_opt(mailer);

    let blobs = match &config.blob_dir {
        Some(directory) => Some(
            blob::Blobs::open(directory)
                .map_err(|error| format!("cannot open the blob store: {error}"))?,
        ),
        None => None,
    };

    let engine = Arc::new(Engine {
        auth: Arc::new(auth),
        blobs,
    });

    let handle = runtime.handle().clone();
    let server = engine.clone();
    let handler = move |request| {
        let engine = server.clone();
        let handle = handle.clone();
        handle.block_on(async move { engine.handle(request).await })
    };

    eprintln!("mosql-native: listening on {}", config.listen);
    nanobase::http::serve(config.listen, config.threads, handler)
        .map_err(|error| format!("cannot serve on {}: {error}", config.listen))
}

/// Make the tables the engine needs.
///
/// The schema is one string of statements, built for the dialect the
/// driver reports. Each statement is run on its own, because a driver
/// that speaks the extended query protocol will not take two statements
/// in one message.
pub async fn create_schema(database: &dyn Database) -> Result<(), String> {
    let schema = models::schema_sql(database.dialect());
    for statement in statements(&schema) {
        database
            .execute(statement, &[])
            .await
            .map_err(|error| format!("{statement}: {error}"))?;
    }
    Ok(())
}

/// The statements in a schema, one at a time.
fn statements(schema: &str) -> Vec<&str> {
    schema
        .split(';')
        .map(|statement| statement.trim())
        .filter(|statement| !statement.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use mosql_core::driver::Dialect;

    #[test]
    fn the_schema_is_split_into_statements() {
        let schema = models::schema_sql(Dialect::Sqlite);
        let statements = statements(&schema);
        assert!(statements.len() >= 5, "{} statements", statements.len());
        for statement in &statements {
            assert!(!statement.contains(';'), "{statement}");
            assert!(statement.starts_with("CREATE"), "{statement}");
        }
    }

    #[test]
    fn the_schema_is_the_same_for_every_dialect_in_shape() {
        for dialect in [Dialect::Sqlite, Dialect::Postgres, Dialect::Mysql] {
            let schema = models::schema_sql(dialect);
            for model in ["user", "session", "account", "verification", "twoFactor"] {
                assert!(
                    schema.contains(model),
                    "{dialect:?} has no table for {model}"
                );
            }
        }
    }
}
