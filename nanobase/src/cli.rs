//! `nanobase` — the command line.
//!
//! Two halves today: the app document (`new`, `validate`, `redact`) and the
//! platform's own account (`init`, `login`, `me`, `status`). The server, and
//! creating apps through it, are added on top of the same types.
//!
//! Setup is interactive when it can be and scripted when it must be: `init`
//! prompts for an email and password if they are not given as flags, and never
//! prompts when they are, so a CI script or a provisioning tool can run it.
//!
//! The module lives in the library, not in the binary, because there are two
//! binaries: the server build, which listens on a socket and keeps the
//! platform in a local SQLite file, and the serverless build, which has
//! neither and keeps the platform in a serverless database. Both run the
//! same commands.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use crate::config::DbKind;
use crate::db::AppDb;
use crate::platform::PlatformStore;
#[cfg(all(feature = "native", feature = "sqlite"))]
use crate::Api;
#[cfg(feature = "curl")]
use crate::ServerlessStore;
#[cfg(any(feature = "native", feature = "serverless"))]
use crate::Service;
#[cfg(feature = "sqlite")]
use crate::SqliteStore;
use crate::{
    check_email, create_owner, issue_token, now_secs, verify_login, ApiClient, AppDoc, ConfigError,
    Platform, Secrets, VERSION,
};
use mosql::Value;
use uflite::db::block_on;

/// The usage text, which differs between the two editions: the server
/// build has a local file and a listener, and the serverless build has
/// neither.
fn usage() -> String {
    let mut text = String::from(
        r#"nanobase — a PocketBase-style backend on your own database

USAGE:
    nanobase init   [--email E] [--password P]                  create the owner
    nanobase login  <email> [--password P]                      print a session token
    nanobase me     [--token T]                                 show who a token belongs to
    nanobase status                                                setup state, app count

ACCOUNTS:
    nanobase account list                                         the people who may manage it
    nanobase account create <email> [--password P]               make one
    nanobase account show <id>                                    one of them
    nanobase account remove <id>                                  remove one

"#,
    );
    if cfg!(all(feature = "native", feature = "sqlite")) {
        text.push_str(
            r#"SERVER:
    nanobase serve [--host H] [--port P] [--data FILE]        run the HTTP API
    nanobase serve --host 0.0.0.0 --port 8090
    nanobase db serve [--host H] [--port P] [--db FILE]       serve the database over HTTP

"#,
        );
    }
    text.push_str(
        r#"KEYS:
    nanobase key list <app>                                   an app's API keys
    nanobase key create <app> --name N [--scopes a,b]         make a key
                      [--expires-in 30d]
    nanobase key show <app> <id>                              one key, in detail
    nanobase key remove <app> <id>                            remove a key
    nanobase key bind <app> <id>                              give an old key an app

"#,
    );
    text.push_str(
        r#"PUBLISHABLE KEYS:
    nanobase pubkey list <app>                                an app's publishable keys
    nanobase pubkey create <app> --name N [--expires-in 30d]  make one
    nanobase pubkey show <app> <id>                           one key, in detail
    nanobase pubkey remove <app> <id>                         remove a key

    A publishable key is in the clear: it is the one credential a page
    may hold. It is shown again, as often as anybody likes, and
    `pubkey create` prints the value and nothing else, so a script can
    take it:
        KEY=$(nanobase pubkey create todos --name "the website")

"#,
    );
    text.push_str(
        r#"APPS:
    nanobase app new <name> [--database URL] [--provider NAME] create an empty app
                                     [--database-token TOKEN]
    nanobase app import <file>                                create an app from a document
    nanobase app list                                         id, name, engine
    nanobase app show <id|name>                               everything about one app
    nanobase app export <id|name> [--out F] [--with-secrets]  write an app's document
    nanobase app rename <id|name> <new-name>
    nanobase app clone <id|name> <new-name> [--copy-data]      copy config and schema
                                     [--share-database]         the rows, or the database itself
                                     [--database URL]           the clone's own database
                                     [--provider NAME]          the cloud that database is in
    nanobase app remove <id|name> --confirm <id>
    nanobase app rows <id|name> <collection> [--filter JSON] [--limit N]
    nanobase app insert <id|name> <collection> --json ROW
    nanobase app update <id|name> <collection> --filter JSON --json CHANGES
    nanobase app delete-rows <id|name> <collection> [--filter JSON]
    nanobase new <name> [--out <file>]                         write a new, empty app document
    nanobase validate <file>                                   check a document, list every problem
    nanobase redact <file> [--out <file>]                      copy a document without its secrets
    nanobase --version
    nanobase --help

"#,
    );
    text.push_str(
        r#"PLATFORM DATABASE:
    --data FILE       where the platform keeps its state (SQLite)
    NANOBASE_DATA     used when --data is absent
    ./data/nanobase.db     the default
    --db-url URL      a serverless database the platform keeps its state in
    NANOBASE_DB_URL   used when --db-url is absent
    --db-token TOKEN  the bearer token for that database
    NANOBASE_DB_TOKEN used when --db-token is absent
    --db-provider NAME  the cloud that database is in
    NANOBASE_DB_PROVIDER  used when --db-provider is absent

    The URL says which database: postgres:// and mysql:// name the
    database itself, and http:// names a service that holds one. With
    --db-url the platform's own state lives there and the local file is
    not used.

    A URL says a protocol more often than it says a cloud. --db-provider
    names the cloud when the URL cannot: turso, d1, neon, tidb or
    planetscale. The same name may be given for an app's own database,
    as --provider.

"#,
    );
    text.push_str(
        r#"REMOTE PLATFORM:
    --url URL         talk to a running platform instead of the local file
    NANOBASE_URL      used when --url is absent
    --token TOKEN     the bearer token to send
    NANOBASE_TOKEN    used when --token is absent

    The database holds the owner's password hash and the key tokens are
    signed with. Protect it: anyone who can read it can sign in.

EXAMPLES:
    nanobase init
    nanobase init --email ada@example.com --password "$(cat ~/.nanobase-pass)"
    nanobase login ada@example.com
    nanobase app new todos
    nanobase app import todos.json
    nanobase app export todos --out todos.json
    nanobase validate todos.json
"#,
    );
    if cfg!(all(feature = "native", feature = "sqlite")) {
        text.push_str(
            r#"    nanobase serve --port 8090
    nanobase app list --url http://localhost:8090 --token "$TOKEN"
"#,
        );
    }
    text
}

/// Run the command line and answer with the exit code.
///
/// The two binaries are the same command line: the server build adds the
/// `serve` command and the local file, and the serverless build has
/// neither.
pub fn run(args: Vec<String>) -> u8 {
    let Some(command) = args.first().map(String::as_str) else {
        eprint!("{}", usage());
        return 2;
    };

    let rest = &args[1..];
    match command {
        "-h" | "--help" | "help" => {
            print!("{}", usage());
            0
        }
        "-V" | "--version" | "version" => {
            println!("nanobase {VERSION}");
            0
        }
        #[cfg(all(feature = "native", feature = "sqlite"))]
        "serve" => cmd_serve(rest),
        #[cfg(all(feature = "native", feature = "sqlite"))]
        "db" => cmd_db(rest),
        "init" => cmd_init(rest),
        "login" => cmd_login(rest),
        "me" => cmd_me(rest),
        "status" => cmd_status(rest),
        "app" => cmd_app(rest),
        "key" => cmd_key(rest),
        "pubkey" => cmd_pubkey(rest),
        "account" => cmd_account(rest),
        "new" => cmd_new(rest),
        "validate" => cmd_validate(rest),
        "redact" => cmd_redact(rest),
        other => {
            eprintln!("nanobase: unknown command {other:?}\n");
            eprint!("{}", usage());
            2
        }
    }
}

/// Run the HTTP API.
///
/// The platform serves the same operations the command line runs, so an
/// operator with `curl`, a script, and the `nanobase` binary all reach one
/// implementation. The listener binds every interface by default: this is a
/// server, and the address to reach it from is the operator's business.
#[cfg(all(feature = "native", feature = "sqlite"))]
fn cmd_serve(rest: &[String]) -> u8 {
    let parsed = parse_args(
        rest,
        &["host", "port", "data", "url", "cors", "rate-limit"],
        &["no-console"],
    );
    if let Some(e) = parsed.error {
        eprintln!("nanobase serve: {e}");
        return 2;
    }
    let host = parsed
        .get("host")
        .map(str::to_string)
        .or_else(|| std::env::var("NANOBASE_HOST").ok())
        .unwrap_or_else(|| "0.0.0.0".to_string());
    let port: u16 = match port_of(&parsed, std::env::var("NANOBASE_PORT").ok().as_deref()) {
        Ok(port) => port,
        Err(e) => {
            eprintln!("nanobase serve: {e}");
            return 2;
        }
    };
    let catalog = match Catalog::open(&parsed) {
        Ok(catalog) => catalog,
        Err(code) => return code,
    };
    let service = match Service::new("apps", catalog.store()) {
        Ok(service) => Arc::new(
            service
                .with_dbs(db_resolver(&parsed, &catalog))
                .with_storage(storage_resolver(&parsed, &catalog)),
        ),
        Err(e) => {
            eprintln!("nanobase serve: {e}");
            return 1;
        }
    };
    // The directories that belong to no app are said out loud. A
    // clone's rows are copied before the clone is announced, so a
    // process that stopped in the middle of one leaves a directory
    // that no app claims. It is not a half-made app — the platform
    // never held one — but it is a directory nobody knows what to do
    // with, and the operator is told which one it is.
    for orphan in orphan_app_dirs(&catalog, &service) {
        eprintln!(
            "nanobase: the directory {orphan} belongs to no app; it is what a\n\
             clone that did not finish left behind, and it may be removed."
        );
    }
    // The keys of an older platform are moved into the apps they belong
    // to before anybody asks for one. The ones that cannot be moved are
    // said out loud, and wait for somebody to say which app they are
    // for.
    match service.ensure_migrated() {
        Ok(report) => {
            for (app, _id, name) in &report.moved {
                eprintln!("nanobase: the key {name:?} now belongs to {app}.");
            }
            for id in &report.unbound {
                eprintln!(
                    "nanobase: the key {id} was made for the whole platform. \
                     Give it an app with `nanobase key bind APP {id}`."
                );
            }
            for id in &report.orphaned {
                eprintln!("nanobase: the key {id} belongs to an app that is not here.");
            }
        }
        Err(e) => eprintln!("nanobase: the old API keys could not be moved: {e}"),
    }

    // The browser's rules: which origins may call this API, and how much
    // of it any one client may have.
    let mut options = crate::middleware::HttpOptions::default_closed();
    let origins = parsed
        .get("cors")
        .map(str::to_string)
        .or_else(|| std::env::var("NANOBASE_CORS_ORIGINS").ok())
        .unwrap_or_default();
    if !origins.trim().is_empty() {
        options.cors = crate::middleware::CorsPolicy::from_origins(&origins);
    }
    let rate_limit = match parsed.get("rate-limit").map(str::to_string) {
        Some(text) => match text.trim().parse::<u32>() {
            Ok(0) => None,
            Ok(per_minute) => Some(per_minute),
            Err(_) => {
                eprintln!("nanobase serve: --rate-limit needs a number");
                return 2;
            }
        },
        None => match std::env::var("NANOBASE_RATE_LIMIT")
            .ok()
            .and_then(|v| v.trim().parse::<u32>().ok())
        {
            Some(0) => None,
            Some(per_minute) => Some(per_minute),
            None => None,
        },
    };
    if let Some(per_minute) = rate_limit {
        options = options.with_rate_limit(per_minute, std::time::Duration::from_secs(60));
    }

    // The webhooks: the platform's own configuration says where each
    // application's news goes, and the application says so in its own
    // document. The dispatcher reads that document when a row changes.
    let webhooks = {
        let service = Arc::clone(&service);
        crate::webhooks::Dispatcher::new(
            Arc::new(crate::CurlHttpClient),
            Arc::new(move |app: &str| service.webhooks_for(app).ok()),
        )
    };
    let api = Arc::new(
        Api::with_options(Arc::clone(&service), options)
            .with_db_tester(db_tester(&parsed, &catalog))
            .with_storage_tester(storage_tester(&parsed, &catalog))
            // A document may point at a secret instead of carrying it,
            // and the environment is where the pointer is followed.
            .with_secrets(Secrets::from_env())
            .with_webhooks(Arc::new(webhooks)),
    );
    let addr = format!("{host}:{port}");
    let socket = match addr.parse::<std::net::SocketAddr>() {
        Ok(socket) => socket,
        Err(_) => {
            eprintln!("nanobase serve: {addr} is not an address");
            return 2;
        }
    };
    let console = !parsed.has("no-console");
    println!("nanobase {VERSION} serving on http://{addr}");
    println!("  api:  http://{addr}/api");
    if console {
        println!("  ui:   http://{addr}/");
    }
    if let Some(per_minute) = rate_limit {
        println!("  limit: {per_minute} requests a minute per client");
    }
    if !origins.trim().is_empty() {
        println!("  cors: {origins}");
    }
    let result = crate::http::serve(socket, 8, move |req| {
        // The console comes first: it is the one thing that is answered
        // without a token.
        if console {
            if let Some(response) = crate::console::respond(&req) {
                return response;
            }
        }
        api.handle(req)
    });
    if let Err(e) = result {
        eprintln!("nanobase serve: {e}");
        return 1;
    }
    0
}

/// A way to try a database configuration and see whether it answers.
///
/// The console asks this before saving a URL, so an operator finds out
/// that the URL is wrong while they are still looking at it.
#[cfg(all(feature = "native", feature = "sqlite"))]
fn db_tester(_parsed: &Parsed, catalog: &Catalog) -> crate::api::DbTester {
    let root = catalog.root().unwrap_or_else(|| PathBuf::from("."));
    Arc::new(
        move |app_key: &str, config: &crate::config::DatabaseConfig| {
            // In the app's own directory, because that is where the
            // database would live if the configuration were saved.
            let path = root.join("apps").join(app_key);
            let db = crate::db::factory::open(config, &path).map_err(|e| e.to_string())?;
            // The database is asked whether it is there, and its answer
            // is the answer: a database that cannot be reached is not a
            // connection that works.
            db.ping().map_err(|e| e.to_string())?;
            db.collections().map_err(|e| e.to_string())
        },
    )
}

/// A way to try a storage configuration and see whether it answers.
///
/// The same idea as the database one: the host opens the configuration
/// — in the app's own directory — and says whether the storage
/// answered, so that an operator finds out that the bucket is wrong
/// while they are still looking at it.
#[cfg(all(feature = "native", feature = "sqlite"))]
fn storage_tester(_parsed: &Parsed, catalog: &Catalog) -> crate::api::StorageTester {
    let root = catalog.root().unwrap_or_else(|| PathBuf::from("."));
    Arc::new(
        move |app_key: &str, config: &crate::config::StorageConfig| {
            // In the app's own directory, because that is where the
            // files would live if the configuration were saved.
            let config = files_beside_the_app(config, &root, app_key);
            let storage = crate::storage::storage_service(&config, crate::CurlHttpClient)
                .map_err(|e| e.to_string())?;
            // The storage is asked for its objects, and its answer is
            // the answer: a bucket that cannot be reached is not a
            // connection that works.
            let page = storage
                .find(&uflite::storage::StorageQuery::default())
                .map_err(|e| e.to_string())?;
            Ok(page.data.len())
        },
    )
}

/// The database service: the platform's rows over HTTP.
///
/// This is what the serverless build talks to. The server build keeps the
/// platform in a local file and serves it itself; the serverless build
/// has neither, so the platform lives in a database reached over HTTP —
/// this service, or a Cloudflare Worker in front of a D1 database.
#[cfg(all(feature = "native", feature = "sqlite"))]
fn cmd_db(rest: &[String]) -> u8 {
    let Some(sub) = rest.first().map(String::as_str) else {
        eprintln!("nanobase db: a subcommand is required\n");
        eprintln!("  serve [--host H] [--port P] [--db FILE]   serve the database over HTTP");
        return 2;
    };
    if sub != "serve" {
        eprintln!("nanobase db: unknown subcommand {sub:?}\n");
        eprintln!("  serve [--host H] [--port P] [--db FILE]   serve the database over HTTP");
        return 2;
    }
    let parsed = parse_args(&rest[1..], &["host", "port", "db"], &[]);
    if let Some(e) = parsed.error {
        eprintln!("nanobase db serve: {e}");
        return 2;
    }
    let host = parsed
        .get("host")
        .map(str::to_string)
        .or_else(|| std::env::var("NANOBASE_HOST").ok())
        .unwrap_or_else(|| "127.0.0.1".to_string());
    let port: u16 = match parsed.get("port").map(str::to_string) {
        Some(p) => match p.parse() {
            Ok(port) => port,
            Err(_) => {
                eprintln!("nanobase db serve: --port needs a number");
                return 2;
            }
        },
        None => 8091,
    };
    let path = parsed
        .get("db")
        .map(PathBuf::from)
        .or_else(|| std::env::var("NANOBASE_DB").ok().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("./data/service.db"));
    if let Some(dir) = path.parent() {
        if let Err(e) = std::fs::create_dir_all(dir) {
            eprintln!("nanobase db serve: cannot create {}: {e}", dir.display());
            return 1;
        }
    }
    let db = match crate::db::sqlite::SqliteDb::open(&path) {
        Ok(db) => Arc::new(db),
        Err(e) => {
            eprintln!("nanobase db serve: {e}");
            return 1;
        }
    };
    let server = Arc::new(crate::db::DbServer::new(db));
    let addr = format!("{host}:{port}");
    let socket = match addr.parse::<std::net::SocketAddr>() {
        Ok(socket) => socket,
        Err(_) => {
            eprintln!("nanobase db serve: {addr} is not an address");
            return 2;
        }
    };
    println!("nanobase {VERSION} serving the database on http://{addr}");
    println!("  database: {}", path.display());
    let result = crate::http::serve(socket, 8, move |req| server.handle_http(&req));
    if let Err(e) = result {
        eprintln!("nanobase db serve: {e}");
        return 1;
    }
    0
}

// ------------------------------------------------------------------ args ---

/// Split flags from positional arguments.
///
/// `--flag value` and a bare `--flag` are different things, so both lists are
/// given: flags that take a value, and flags that stand alone. A caller that
/// forgets one gets a usage error instead of a silent misparse.
struct Parsed {
    values: Vec<(String, String)>,
    flags: Vec<String>,
    positional: Vec<String>,
    error: Option<String>,
}

impl Parsed {
    fn get(&self, name: &str) -> Option<&str> {
        self.values
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    fn has(&self, name: &str) -> bool {
        self.flags.iter().any(|f| f == name)
    }

    fn first(&self) -> Option<&str> {
        self.positional.first().map(String::as_str)
    }

    fn second(&self) -> Option<&str> {
        self.positional.get(1).map(String::as_str)
    }
}

fn parse_args(rest: &[String], valued: &[&str], flags: &[&str]) -> Parsed {
    let mut values = Vec::new();
    let mut seen_flags = Vec::new();
    let mut positional = Vec::new();
    let mut error = None;
    let mut i = 0;
    while i < rest.len() {
        let arg = rest[i].as_str();
        if let Some(name) = arg.strip_prefix("--") {
            if valued.contains(&name) {
                if i + 1 >= rest.len() {
                    error = Some(format!("--{name} needs a value"));
                    break;
                }
                values.push((name.to_string(), rest[i + 1].clone()));
                i += 2;
            } else if flags.contains(&name) {
                seen_flags.push(name.to_string());
                i += 1;
            } else {
                error = Some(format!("unknown option --{name}"));
                break;
            }
        } else {
            positional.push(arg.to_string());
            i += 1;
        }
    }
    Parsed {
        values,
        flags: seen_flags,
        positional,
        error,
    }
}

/// The port the server listens on.
///
/// The flag wins. The environment says it too, because a container says
/// everything in the environment, and a port is the one thing every
/// container has to be told.
///
/// A port of zero is not a port: it means "any free one", and a server
/// that answers where nobody knows is not reachable — so it is refused
/// rather than obeyed.
#[cfg(all(feature = "native", feature = "sqlite"))]
fn port_of(parsed: &Parsed, from_env: Option<&str>) -> Result<u16, String> {
    if let Some(text) = parsed.get("port") {
        return match text.trim().parse::<u16>() {
            Ok(0) | Err(_) => Err("--port needs a port number".to_string()),
            Ok(port) => Ok(port),
        };
    }
    if let Some(text) = from_env {
        return match text.trim().parse::<u16>() {
            Ok(0) | Err(_) => Err("NANOBASE_PORT needs a port number".to_string()),
            Ok(port) => Ok(port),
        };
    }
    Ok(8090)
}

/// Where the platform's state lives: `--data`, then `NANOBASE_DATA`, then
/// `./data/nanobase.db`.
#[cfg(feature = "sqlite")]
fn data_path(parsed: &Parsed) -> PathBuf {
    parsed
        .get("data")
        .map(PathBuf::from)
        .or_else(|| std::env::var("NANOBASE_DATA").ok().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("./data/nanobase.db"))
}

/// Where the platform's own state lives.
///
/// This is the owner's choice, and it is chosen at run time rather than
/// at build time:
///
/// * a SQLite file beside the binary's data directory — the default,
///   and the only choice in a build with no network client;
/// * a database reached over the network — a serverless PostgreSQL, a
///   serverless MySQL, a Turso, a D1, or a service that speaks this
///   platform's app-database protocol.
///
/// The platform's state and an app's rows are separate decisions. An
/// owner may keep the catalog in a local file while the apps live in
/// Neon, or keep the catalog in Neon while the apps live wherever they
/// like. Nothing here assumes the two are the same kind of thing.
enum Catalog {
    /// A local SQLite file.
    #[cfg(feature = "sqlite")]
    File(SqliteStore),
    /// A database reached over the network.
    #[cfg(feature = "curl")]
    Serverless(ServerlessStore),
}

/// The URL the catalog opens, with a separately given token folded in.
///
/// A token that was given on its own — `--db-token`, or
/// `NANOBASE_DB_TOKEN` — goes where the provider expects it: in the
/// query for libSQL and D1, and in the user information for the SQL
/// engines. A URL that already has credentials keeps them: it is a
/// complete connection string.
#[cfg(feature = "curl")]
fn catalog_url(
    url: &str,
    token: Option<&str>,
    provider: Option<crate::config::DbProvider>,
) -> String {
    if provider.is_some() || crate::db::provider::is_provider_url(url) {
        return crate::db::factory::with_token_for(url, token, provider);
    }
    url.to_string()
}

impl Catalog {
    /// The catalog the command is pointed at.
    ///
    /// `--db-url` — or `NANOBASE_DB_URL` — says the platform's state
    /// lives in a database reached over the network, and it wins over the
    /// local file. With no such URL, the local file is used, and a build
    /// without one says so.
    fn open(parsed: &Parsed) -> Result<Catalog, u8> {
        let url = parsed
            .get("db-url")
            .map(str::to_string)
            .or_else(|| std::env::var("NANOBASE_DB_URL").ok());
        if let Some(url) = url.as_deref().map(str::trim).filter(|u| !u.is_empty()) {
            return Catalog::open_remote(url, parsed);
        }
        #[cfg(feature = "sqlite")]
        {
            Ok(Catalog::File(SqliteStore::new(data_path(parsed))))
        }
        #[cfg(not(feature = "sqlite"))]
        {
            eprintln!("nanobase: this build has no local file; name the database with\n");
            eprintln!("  --db-url URL, or NANOBASE_DB_URL in the environment.");
            Err(2)
        }
    }

    /// The catalog in a database reached over the network.
    ///
    /// The URL says which one it is. A `postgres://` or `mysql://` URL
    /// names the database itself, and the platform speaks its protocol
    /// — so the catalog can live in a serverless PostgreSQL or a
    /// serverless MySQL with no service in front of it. An `http://` URL
    /// names a service that holds a database and speaks this platform's
    /// own protocol.
    #[cfg(feature = "curl")]
    fn open_remote(url: &str, parsed: &Parsed) -> Result<Catalog, u8> {
        let token = parsed
            .get("db-token")
            .map(str::to_string)
            .or_else(|| std::env::var("NANOBASE_DB_TOKEN").ok());
        // Which cloud the platform's own state is in. With no name, the
        // URL says it, as it always did.
        let provider = match parsed
            .get("db-provider")
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(str::to_string)
            .or_else(|| {
                std::env::var("NANOBASE_DB_PROVIDER")
                    .ok()
                    .map(|p| p.trim().to_string())
                    .filter(|p| !p.is_empty())
            }) {
            Some(name) => match crate::config::DbProvider::parse(&name) {
                Some(p) => Some(p),
                None => {
                    eprintln!(
                        "nanobase: unknown provider {name:?}; expected one of {}",
                        crate::config::DbProvider::all_names().join(", ")
                    );
                    return Err(2);
                }
            },
            None => None,
        };
        let db: Arc<dyn crate::db::AppDb> =
            if provider.is_some() || crate::db::provider::is_provider_url(url) {
                let client: Arc<dyn crate::httpclient::HttpClient> =
                    Arc::new(crate::httpclient::CurlHttpClient);
                let url = catalog_url(url, token.as_deref(), provider);
                Arc::new(
                    crate::db::provider::ProviderDb::new_with_provider(&url, provider, client)
                        .map_err(|e| {
                            eprintln!("nanobase: {e}");
                            1
                        })?,
                )
            } else {
                let mut db =
                    crate::db::http::HttpDb::new(url, Arc::new(crate::httpclient::CurlHttpClient));
                if let Some(token) = token.clone() {
                    db = db.with_token(token);
                }
                Arc::new(db)
            };
        Ok(Catalog::Serverless(ServerlessStore::new(db, url)))
    }

    /// The store the service and the commands read through.
    fn store(&self) -> Arc<dyn PlatformStore> {
        match self {
            #[cfg(feature = "sqlite")]
            Catalog::File(store) => Arc::new(store.clone()),
            #[cfg(feature = "curl")]
            Catalog::Serverless(store) => Arc::new(store.clone()),
        }
    }

    /// The platform's state.
    fn load(&self) -> Result<Platform, u8> {
        match self {
            #[cfg(feature = "sqlite")]
            Catalog::File(store) => load_platform(store),
            #[cfg(feature = "curl")]
            Catalog::Serverless(store) => block_on(store.load()).map_err(|e| {
                eprintln!("nanobase: {e}");
                1
            }),
        }
    }

    /// Write the platform's state back.
    fn save(&self, platform: &Platform) -> Result<(), u8> {
        let store = self.store();
        block_on(store.save(platform)).map_err(|e| {
            eprintln!("nanobase: {e}");
            1
        })
    }

    /// Where the state lives, for the command line to print.
    fn describe(&self) -> String {
        match self {
            #[cfg(feature = "sqlite")]
            Catalog::File(store) => store.path().display().to_string(),
            #[cfg(feature = "curl")]
            Catalog::Serverless(store) => store.url().to_string(),
        }
    }

    /// The directory the apps' own data hangs off, when there is one.
    fn root(&self) -> Option<PathBuf> {
        match self {
            #[cfg(feature = "sqlite")]
            Catalog::File(store) => Some(store.root()),
            #[cfg(feature = "curl")]
            Catalog::Serverless(_) => None,
        }
    }
}

/// The platform's state, from a local file.
///
/// An install that predates SQLite kept its state in a JSON file beside
/// where the database now lives. Bring it across once, before the first
/// read; the file is renamed so this cannot run twice.
#[cfg(feature = "sqlite")]
fn load_platform(store: &SqliteStore) -> Result<Platform, u8> {
    if let Err(e) = store.migrate_from_json() {
        eprintln!("nanobase: {e}");
        return Err(1);
    }
    block_on(store.load()).map_err(|e| {
        eprintln!("nanobase: {e}");
        1
    })
}

// -------------------------------------------------------------- platform ---

fn cmd_init(rest: &[String]) -> u8 {
    let parsed = parse_args(
        rest,
        &[
            "email",
            "password",
            "data",
            "db-url",
            "db-provider",
            "db-token",
        ],
        &[],
    );
    if let Some(e) = parsed.error {
        eprintln!("nanobase init: {e}");
        return 2;
    }
    let catalog = match Catalog::open(&parsed) {
        Ok(catalog) => catalog,
        Err(code) => return code,
    };
    let mut platform = match catalog.load() {
        Ok(p) => p,
        Err(code) => return code,
    };
    if !platform.needs_setup() {
        eprintln!(
            "nanobase: this platform already has an owner ({}).",
            platform
                .owner()
                .map(|u| u.email.as_str())
                .unwrap_or("unknown")
        );
        eprintln!("         run `nanobase login` to get a session token.");
        return 1;
    }

    let email = match parsed.get("email").map(str::to_string) {
        Some(e) => e,
        None => match prompt("Email: ") {
            Some(e) => e,
            None => {
                eprintln!("nanobase init: no email given and nothing to read");
                return 2;
            }
        },
    };

    let password = match parsed
        .get("password")
        .map(str::to_string)
        .or_else(|| std::env::var("NANOBASE_PASSWORD").ok())
    {
        Some(p) => p,
        None => {
            // There is no portable way to stop a terminal echoing in `std`,
            // so say so rather than let someone type a password believing it
            // is hidden.
            eprintln!("(the password is shown as you type it; use --password or");
            eprintln!(" NANOBASE_PASSWORD to avoid that)");
            match prompt("Password: ") {
                Some(p) => p,
                None => {
                    eprintln!("nanobase init: no password given and nothing to read");
                    return 2;
                }
            }
        }
    };

    if let Err(e) = check_email(&email) {
        eprintln!("nanobase init: {e}");
        return 1;
    }

    platform.ensure_jwt_secret();
    let user = match create_owner(&mut platform, &email, &password, now_secs()) {
        Ok(u) => u,
        Err(e) => {
            eprintln!("nanobase init: {e}");
            return 1;
        }
    };
    if let Err(e) = catalog.save(&platform) {
        eprintln!("nanobase: {e}");
        return 1;
    }

    println!("Owner created: {}", user.email);
    println!("Platform database: {}", catalog.describe());
    println!("Next: nanobase login {}", user.email);
    0
}

fn cmd_login(rest: &[String]) -> u8 {
    let parsed = parse_args(
        rest,
        &["password", "data", "db-url", "db-provider", "db-token"],
        &[],
    );
    if let Some(e) = parsed.error {
        eprintln!("nanobase login: {e}");
        return 2;
    }
    let Some(email) = parsed.first().map(str::to_string) else {
        eprintln!("nanobase login: an email is required\n");
        eprintln!("example: nanobase login ada@example.com");
        return 2;
    };
    let catalog = match Catalog::open(&parsed) {
        Ok(catalog) => catalog,
        Err(code) => return code,
    };
    let platform = match catalog.load() {
        Ok(p) => p,
        Err(code) => return code,
    };
    if platform.needs_setup() {
        eprintln!("nanobase: this platform has no owner yet; run `nanobase init` first.");
        return 1;
    }

    let password = match parsed
        .get("password")
        .map(str::to_string)
        .or_else(|| std::env::var("NANOBASE_PASSWORD").ok())
    {
        Some(p) => p,
        None => match prompt("Password: ") {
            Some(p) => p,
            None => {
                eprintln!("nanobase login: no password given and nothing to read");
                return 2;
            }
        },
    };

    let user = match verify_login(&platform, &email, &password) {
        Ok(u) => u,
        Err(e) => {
            eprintln!("nanobase: {e}");
            return 1;
        }
    };
    println!(
        "{}",
        issue_token(
            user,
            platform.jwt_key(),
            now_secs(),
            crate::SESSION_TTL_SECS
        )
    );
    0
}

fn cmd_me(rest: &[String]) -> u8 {
    let parsed = parse_args(
        rest,
        &["token", "data", "db-url", "db-provider", "db-token"],
        &[],
    );
    if let Some(e) = parsed.error {
        eprintln!("nanobase me: {e}");
        return 2;
    }
    let Some(token) = parsed
        .get("token")
        .map(str::to_string)
        .or_else(|| std::env::var("NANOBASE_TOKEN").ok())
    else {
        eprintln!("nanobase me: a token is required (--token or NANOBASE_TOKEN)");
        return 2;
    };
    let catalog = match Catalog::open(&parsed) {
        Ok(catalog) => catalog,
        Err(code) => return code,
    };
    let platform = match catalog.load() {
        Ok(p) => p,
        Err(code) => return code,
    };
    match crate::jwt::decode(&token, platform.jwt_key(), now_secs()) {
        Ok(claims) => {
            println!("user:  {} ({})", claims.email, claims.role);
            println!("id:    {}", claims.sub);
            println!("expires: {}", crate::iso8601(claims.exp));
            0
        }
        Err(e) => {
            eprintln!("nanobase: {e}");
            1
        }
    }
}

fn cmd_status(rest: &[String]) -> u8 {
    let parsed = parse_args(rest, &["data", "db-url", "db-provider", "db-token"], &[]);
    if let Some(e) = parsed.error {
        eprintln!("nanobase status: {e}");
        return 2;
    }
    let catalog = match Catalog::open(&parsed) {
        Ok(catalog) => catalog,
        Err(code) => return code,
    };
    let platform = match catalog.load() {
        Ok(p) => p,
        Err(code) => return code,
    };
    println!("platform database: {}", catalog.describe());
    if platform.needs_setup() {
        println!("owner:         none — run `nanobase init`");
    } else {
        println!(
            "owner:         {}",
            platform
                .owner()
                .map(|u| u.email.as_str())
                .unwrap_or("unknown")
        );
    }
    println!("apps:          {}", platform.apps.len());
    0
}

/// Read one line from stdin, trimmed. `None` when there is nothing to read —
/// a closed pipe, or no terminal at all.
fn prompt(label: &str) -> Option<String> {
    use std::io::{BufRead, Write};
    let mut stdout = std::io::stdout().lock();
    stdout.write_all(label.as_bytes()).ok()?;
    stdout.flush().ok()?;
    let mut line = String::new();
    let stdin = std::io::stdin();
    let mut handle = stdin.lock();
    let read = handle.read_line(&mut line).ok()?;
    if read == 0 {
        return None;
    }
    let trimmed = line.trim_end_matches(['\r', '\n']).to_string();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

// ----------------------------------------------------------- app documents ---

/// The API keys: `nanobase key list|create|show|remove|bind`.
///
/// A key is a credential a program holds. It belongs to one app: it is
/// made for that app, it may only see that app, and it lives in that
/// app's own database. The platform keeps a directory of which keys
/// exist and which app they belong to, and nothing that could be used
/// as a key.
fn cmd_key(rest: &[String]) -> u8 {
    let Some(sub) = rest.first().map(String::as_str) else {
        eprintln!("nanobase key: what should it do?\n");
        eprintln!("  nanobase key list APP");
        eprintln!("  nanobase key create APP --name NAME [--scopes a,b] [--expires-in 30d]");
        eprintln!("  nanobase key show APP ID");
        eprintln!("  nanobase key remove APP ID");
        eprintln!("  nanobase key bind APP ID");
        return 2;
    };
    let parsed = parse_args(
        &rest[1..],
        &[
            "name",
            "scopes",
            "expires-in",
            "expires-at",
            "data",
            "url",
            "token",
            "db-url",
            "db-provider",
            "db-token",
        ],
        &[],
    );
    if let Some(e) = parsed.error {
        eprintln!("nanobase key: {e}");
        return 2;
    }
    // The server holds the state when the command is talking to one,
    // and the local file holds it otherwise. Only one of the two is
    // opened: a command that asks a server about its keys must not
    // touch this machine's platform file at all.
    let client = api_client(&parsed);
    let platform = match &client {
        Some(_) => None,
        None => {
            let catalog = match Catalog::open(&parsed) {
                Ok(catalog) => catalog,
                Err(code) => return code,
            };
            let platform = match catalog.load() {
                Ok(p) => p,
                Err(code) => return code,
            };
            if platform.needs_setup() {
                eprintln!("nanobase: this platform has no owner yet; run `nanobase init` first.");
                return 1;
            }
            Some(platform)
        }
    };

    match sub {
        "list" => {
            let Some(app) = parsed.first().map(str::to_string) else {
                eprintln!("nanobase key list: an app is required");
                return 2;
            };
            if let Some(client) = &client {
                let value = match client.request("GET", &format!("/api/apps/{app}/keys"), None) {
                    Ok(v) => v,
                    Err(e) => {
                        eprintln!("nanobase: {e}");
                        return 1;
                    }
                };
                return print_keys(&value, platform.as_ref());
            }
            let Some(platform) = platform.as_ref() else {
                return 1;
            };
            let service = match service_or_exit(&parsed) {
                Some(service) => service,
                None => return 1,
            };
            let keys = match service.list_keys(&app) {
                Ok(keys) => keys,
                Err(e) => {
                    eprintln!("nanobase: {e}");
                    return 1;
                }
            };
            let code = print_key_rows(&keys, Some(platform));
            report_waiting_keys(platform);
            code
        }
        "create" => {
            let Some(app) = parsed.first().map(str::to_string) else {
                eprintln!("nanobase key create: an app is required");
                return 2;
            };
            let Some(name) = parsed.get("name").map(str::to_string) else {
                eprintln!("nanobase key create: --name is required");
                return 2;
            };
            let scopes = match parsed.get("scopes") {
                Some(list) => list
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<String>>(),
                None => vec![crate::apikey::SCOPE_ROWS_READ.to_string()],
            };
            if let Some(unknown) = crate::apikey::first_unknown_scope(&scopes) {
                eprintln!(
                    "nanobase key create: there is no scope called {unknown}\n\
                     the scopes are: {}",
                    crate::apikey::SCOPES.join(", ")
                );
                return 2;
            }
            let expires_at = match expiry_of(&parsed) {
                Ok(at) => at,
                Err(message) => {
                    eprintln!("nanobase key create: {message}");
                    return 2;
                }
            };
            if let Some(client) = &client {
                let mut body = mosql::Object::new();
                body.set("name", Value::str(name.clone()));
                body.set(
                    "scopes",
                    Value::Array(scopes.iter().map(|s| Value::str(s.clone())).collect()),
                );
                if let Some(at) = expires_at {
                    body.set("expiresAt", Value::Int(at));
                }
                let value = match client.request(
                    "POST",
                    &format!("/api/apps/{app}/keys"),
                    Some(&Value::Object(body)),
                ) {
                    Ok(v) => v,
                    Err(e) => {
                        eprintln!("nanobase: {e}");
                        return 1;
                    }
                };
                let secret = value
                    .get("secret")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string();
                return print_secret(&secret);
            }
            let service = match service_or_exit(&parsed) {
                Some(service) => service,
                None => return 1,
            };
            let (_, secret) = match service.create_key(&app, name, scopes, expires_at) {
                Ok(pair) => pair,
                Err(e) => {
                    eprintln!("nanobase: {e}");
                    return 1;
                }
            };
            print_secret(&secret)
        }
        "show" => {
            let (Some(app), Some(id)) = (
                parsed.first().map(str::to_string),
                parsed.second().map(str::to_string),
            ) else {
                eprintln!("nanobase key show: an app and a key id are required");
                return 2;
            };
            if let Some(client) = &client {
                let value = match client.request("GET", &format!("/api/apps/{app}/keys/{id}"), None)
                {
                    Ok(v) => v,
                    Err(e) => {
                        eprintln!("nanobase: {e}");
                        return 1;
                    }
                };
                return print_one_key(&value, None);
            }
            let service = match service_or_exit(&parsed) {
                Some(service) => service,
                None => return 1,
            };
            let key = match service.find_key(&app, &id) {
                Ok(key) => key,
                Err(e) => {
                    eprintln!("nanobase: {e}");
                    return 1;
                }
            };
            print_one_key(&crate::keys::to_public_row(&key), platform.as_ref())
        }
        "remove" => {
            let (Some(app), Some(id)) = (
                parsed.first().map(str::to_string),
                parsed.second().map(str::to_string),
            ) else {
                eprintln!("nanobase key remove: an app and a key id are required");
                return 2;
            };
            if let Some(client) = &client {
                let value =
                    match client.request("DELETE", &format!("/api/apps/{app}/keys/{id}"), None) {
                        Ok(v) => v,
                        Err(e) => {
                            eprintln!("nanobase: {e}");
                            return 1;
                        }
                    };
                println!(
                    "removed {}",
                    value.get("name").and_then(|v| v.as_str()).unwrap_or("")
                );
                return 0;
            }
            let service = match service_or_exit(&parsed) {
                Some(service) => service,
                None => return 1,
            };
            let removed = match service.remove_key(&app, &id) {
                Ok(removed) => removed,
                Err(e) => {
                    eprintln!("nanobase: {e}");
                    return 1;
                }
            };
            println!(
                "removed {}",
                removed.get("name").and_then(|v| v.as_str()).unwrap_or("")
            );
            0
        }
        "bind" => {
            // A key from an older platform, which was made for the whole
            // platform rather than for an app. It is given an app here,
            // and from then on it is that app's key.
            let (Some(app), Some(id)) = (
                parsed.first().map(str::to_string),
                parsed.second().map(str::to_string),
            ) else {
                eprintln!("nanobase key bind: an app and a key id are required");
                return 2;
            };
            if client.is_some() {
                eprintln!(
                    "nanobase key bind: this binds a key of a platform on this machine.\n\
                     A server's keys are bound by its owner, in the console."
                );
                return 2;
            }
            let service = match service_or_exit(&parsed) {
                Some(service) => service,
                None => return 1,
            };
            match service.bind_legacy_key(&app, &id) {
                Ok(key) => {
                    println!(
                        "bound {} to {}",
                        key.get("name")
                            .and_then(|v| v.as_str())
                            .unwrap_or("the key"),
                        app
                    );
                    0
                }
                Err(e) => {
                    eprintln!("nanobase: {e}");
                    1
                }
            }
        }
        other => {
            eprintln!("nanobase key: unknown subcommand {other:?}\n");
            eprintln!("  nanobase key list APP");
            eprintln!("  nanobase key create APP --name NAME [--scopes a,b] [--expires-in 30d]");
            eprintln!("  nanobase key show APP ID");
            eprintln!("  nanobase key remove APP ID");
            eprintln!("  nanobase key bind APP ID");
            2
        }
    }
}

/// The keys of an older platform that have not been moved yet.
///
/// They are said out loud, because a key that has not been moved into
/// an app cannot be used: it waits for somebody to say which app it is
/// for.
fn report_waiting_keys(platform: &crate::platform::Platform) -> u8 {
    if platform.legacy_keys.is_empty() {
        return 0;
    }
    eprintln!();
    eprintln!("These keys are from an older platform and have no app yet:");
    for key in &platform.legacy_keys {
        let app = key.app.clone().unwrap_or_else(|| "none".to_string());
        eprintln!("  {}  {}  (app: {})", key.id, key.name, app);
    }
    eprintln!();
    eprintln!("Bind one to an app with `nanobase key bind APP ID`.");
    0
}

/// The keys, as a table.
fn print_key_rows(keys: &[Value], platform: Option<&crate::platform::Platform>) -> u8 {
    if keys.is_empty() {
        println!("no API keys yet");
        return 0;
    }
    println!(
        "{:<22} {:<20} {:<14} {:<20} EXPIRES",
        "ID", "NAME", "SCOPES", "APP"
    );
    for key in keys {
        let text = |name: &str| {
            key.get(name)
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string()
        };
        // The app is named rather than numbered: a person reading a
        // list wants to know which app it is for. A server says the
        // name in the answer; a platform on this machine is asked.
        let app = match key.get("appName").and_then(|v| v.as_str()) {
            Some(name) if !name.is_empty() => name.to_string(),
            _ => platform
                .and_then(|platform| {
                    platform
                        .find_app(&text("app"))
                        .map(|record| record.doc.app.name.clone())
                })
                .unwrap_or_else(|| text("app")),
        };
        let scopes = match key.get("scopes").and_then(|v| v.as_array()) {
            Some(list) if !list.is_empty() => list
                .iter()
                .filter_map(|v| v.as_str())
                .collect::<Vec<&str>>()
                .join(","),
            _ => "-".to_string(),
        };
        println!(
            "{:<22} {:<20} {:<14} {:<20} {}",
            text("id"),
            text("name"),
            scopes,
            app,
            match key.get("expiresAt").and_then(|v| v.as_str()) {
                Some(at) if !at.is_empty() => at.to_string(),
                _ => "never".to_string(),
            }
        );
    }
    0
}

/// The keys, as the API sends them.
fn print_keys(value: &Value, platform: Option<&crate::platform::Platform>) -> u8 {
    let keys = value
        .get("items")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    print_key_rows(&keys, platform)
}

/// One key, in words.
fn print_one_key(key: &Value, platform: Option<&crate::platform::Platform>) -> u8 {
    let text = |name: &str| {
        key.get(name)
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string()
    };
    println!("id:        {}", text("id"));
    println!("name:      {}", text("name"));
    println!("preview:   {}", text("preview"));
    let scopes = match key.get("scopes").and_then(|v| v.as_array()) {
        Some(list) if !list.is_empty() => list
            .iter()
            .filter_map(|v| v.as_str())
            .collect::<Vec<&str>>()
            .join(", "),
        _ => "-".to_string(),
    };
    println!("scopes:    {scopes}");
    let app = match key.get("appName").and_then(|v| v.as_str()) {
        Some(name) if !name.is_empty() => name.to_string(),
        _ => platform
            .and_then(|platform| {
                platform
                    .find_app(&text("app"))
                    .map(|record| record.doc.app.name.clone())
            })
            .unwrap_or_else(|| text("app")),
    };
    println!("app:       {app}");
    println!("created:   {}", text("createdAt"));
    println!("last used: {}", text("lastUsedAt"));
    0
}

/// The key itself, and the warning that comes with it.
fn print_secret(secret: &str) -> u8 {
    println!("{secret}");
    eprintln!();
    eprintln!("This is the only time the key is shown. Put it in your secret store.");
    0
}

/// When a key stops working, from `--expires-in 30d` or `--expires-at`.
fn expiry_of(parsed: &Parsed) -> Result<Option<i64>, String> {
    if let Some(at) = parsed.get("expires-at") {
        return match at.trim().parse::<i64>() {
            Ok(seconds) => Ok(Some(seconds)),
            Err(_) => Err("--expires-at must be a number of seconds since the epoch".to_string()),
        };
    }
    let Some(text) = parsed.get("expires-in") else {
        return Ok(None);
    };
    let text = text.trim().to_ascii_lowercase();
    let (number, unit) = match text.chars().last() {
        Some(last) if !last.is_ascii_digit() => (&text[..text.len() - 1], last.to_string()),
        _ => (text.as_str(), "d".to_string()),
    };
    let amount: i64 = number
        .trim()
        .parse()
        .map_err(|_| "--expires-in needs a number, like 30d".to_string())?;
    let seconds = match unit.as_str() {
        "s" => amount,
        "m" => amount * 60,
        "h" => amount * 3_600,
        "d" => amount * 86_400,
        "w" => amount * 604_800,
        other => return Err(format!("--expires-in: unknown unit {other:?}")),
    };
    Ok(Some(now_secs() + seconds))
}

// ------------------------------------------------------- publishable keys ---

/// The publishable keys of an app: `nanobase pubkey list|create|show|remove`.
///
/// A publishable key is the credential a browser may hold. It is in
/// the clear — that is what makes it publishable — so it is shown
/// again, as often as anybody likes, and the command that makes one
/// prints the value and nothing else:
///
/// ```sh
/// KEY=$(nanobase pubkey create todos --name "the website")
/// ```
///
/// There is no "shown only once" here and no secret to put in a
/// secret store. What the key may read is the application's own
/// business: the rules say what a `public` caller may read, and the
/// key may read that and nothing else.
/// The people who may manage the platform.
///
/// The same four answers as the console and the API give: the list,
/// one of them, one made, and one taken away. The password is asked
/// for only when it is needed, and it is never printed.
fn cmd_account(rest: &[String]) -> u8 {
    let mut out: Vec<u8> = Vec::new();
    cmd_account_to(rest, &mut out)
}

/// The command, with somewhere to write what it has to say.
///
/// The output goes to a writer rather than straight to the screen, so
/// that what the command says can be read by a test.
fn cmd_account_to(rest: &[String], out: &mut dyn Write) -> u8 {
    let Some(sub) = rest.first().map(String::as_str) else {
        eprintln!("nanobase account: what should it do?\n");
        eprintln!("  nanobase account list");
        eprintln!("  nanobase account create EMAIL [--password P]");
        eprintln!("  nanobase account show ID");
        eprintln!("  nanobase account remove ID");
        return 2;
    };
    let parsed = parse_args(
        &rest[1..],
        &[
            "password",
            "data",
            "url",
            "token",
            "db-url",
            "db-provider",
            "db-token",
        ],
        &[],
    );
    if let Some(e) = parsed.error {
        eprintln!("nanobase account: {e}");
        return 2;
    }
    // The server holds the state when the command is talking to one,
    // and the local file holds it otherwise. Only one of the two is
    // opened: a command that asks a server about its people must not
    // touch this machine's platform file at all.
    let client = api_client(&parsed);
    if client.is_none() {
        let catalog = match Catalog::open(&parsed) {
            Ok(catalog) => catalog,
            Err(code) => return code,
        };
        let platform = match catalog.load() {
            Ok(p) => p,
            Err(code) => return code,
        };
        if platform.needs_setup() {
            eprintln!("nanobase: this platform has no owner yet; run `nanobase init` first.");
            return 1;
        }
    }

    match sub {
        "list" => {
            if let Some(client) = &client {
                let value = match client.request("GET", "/api/v1/platform/accounts", None) {
                    Ok(v) => v,
                    Err(e) => {
                        eprintln!("nanobase: {e}");
                        return 1;
                    }
                };
                return print_accounts(&value, out);
            }
            let Some(service) = service_or_exit(&parsed) else {
                return 1;
            };
            let accounts = match service.list_users() {
                Ok(accounts) => accounts,
                Err(e) => {
                    eprintln!("nanobase: {e}");
                    return 1;
                }
            };
            print_account_rows(&accounts, out)
        }
        "create" => {
            let Some(email) = parsed.first().map(str::to_string) else {
                eprintln!("nanobase account create: an email address is required");
                return 2;
            };
            let password = match password_of(&parsed, "nanobase account create") {
                Some(password) => password,
                None => return 2,
            };
            if let Some(client) = &client {
                let mut body = mosql::Object::new();
                body.set("email", Value::str(email.clone()));
                body.set("password", Value::str(password));
                let value = match client.request(
                    "POST",
                    "/api/v1/platform/accounts",
                    Some(&Value::Object(body)),
                ) {
                    Ok(v) => v,
                    Err(e) => {
                        eprintln!("nanobase: {e}");
                        return 1;
                    }
                };
                return print_one_account(&value, out);
            }
            let Some(service) = service_or_exit(&parsed) else {
                return 1;
            };
            let account = match service.add_user(&email, &password) {
                Ok(account) => account,
                Err(e) => {
                    eprintln!("nanobase: {e}");
                    return 1;
                }
            };
            print_one_account(&account, out)
        }
        "show" => {
            let Some(id) = parsed.first().map(str::to_string) else {
                eprintln!("nanobase account show: an id is required");
                return 2;
            };
            if let Some(client) = &client {
                let value =
                    match client.request("GET", &format!("/api/v1/platform/accounts/{id}"), None) {
                        Ok(v) => v,
                        Err(e) => {
                            eprintln!("nanobase: {e}");
                            return 1;
                        }
                    };
                return print_one_account(&value, out);
            }
            let Some(service) = service_or_exit(&parsed) else {
                return 1;
            };
            let accounts = match service.list_users() {
                Ok(accounts) => accounts,
                Err(e) => {
                    eprintln!("nanobase: {e}");
                    return 1;
                }
            };
            let Some(account) = accounts
                .iter()
                .find(|account| account.get("id").and_then(|v| v.as_str()) == Some(id.as_str()))
            else {
                eprintln!("nanobase: no such account");
                return 1;
            };
            print_one_account(account, out)
        }
        "remove" => {
            let Some(id) = parsed.first().map(str::to_string) else {
                eprintln!("nanobase account remove: an id is required");
                return 2;
            };
            if let Some(client) = &client {
                let value = match client.request(
                    "DELETE",
                    &format!("/api/v1/platform/accounts/{id}"),
                    None,
                ) {
                    Ok(v) => v,
                    Err(e) => {
                        eprintln!("nanobase: {e}");
                        return 1;
                    }
                };
                let email = value
                    .get("email")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string();
                writeln!(out, "removed: {email}").ok();
                return 0;
            }
            let Some(service) = service_or_exit(&parsed) else {
                return 1;
            };
            let account = match service.remove_user(&id) {
                Ok(account) => account,
                Err(e) => {
                    eprintln!("nanobase: {e}");
                    return 1;
                }
            };
            let email = account
                .get("email")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            writeln!(out, "removed: {email}").ok();
            0
        }
        other => {
            eprintln!("nanobase account: {other:?} is not something it does\n");
            eprintln!("  nanobase account list");
            eprintln!("  nanobase account create EMAIL [--password P]");
            eprintln!("  nanobase account show ID");
            eprintln!("  nanobase account remove ID");
            2
        }
    }
}

/// The password, asked for once.
///
/// The flag and the environment come first: a password in a shell
/// history is a password that has been written down somewhere else.
fn password_of(parsed: &Parsed, command: &str) -> Option<String> {
    if let Some(password) = parsed.get("password") {
        return Some(password.to_string());
    }
    if let Ok(password) = std::env::var("NANOBASE_PASSWORD") {
        if !password.is_empty() {
            return Some(password);
        }
    }
    // There is no portable way to stop a terminal echoing in `std`, so
    // say so rather than let someone type a password believing it is
    // hidden.
    eprintln!("(the password is shown as you type it; use --password or");
    eprintln!(" NANOBASE_PASSWORD to avoid that)");
    match prompt("Password: ") {
        Some(password) => Some(password),
        None => {
            eprintln!("{command}: no password given and nothing to read");
            None
        }
    }
}

/// The people, as the commands print them.
fn print_accounts(value: &Value, out: &mut dyn Write) -> u8 {
    let accounts = value
        .get("items")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    print_account_rows(&accounts, out)
}

fn print_account_rows(accounts: &[Value], out: &mut dyn Write) -> u8 {
    if accounts.is_empty() {
        writeln!(out, "no accounts").ok();
        return 0;
    }
    for account in accounts {
        let text = |name: &str| {
            account
                .get(name)
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string()
        };
        writeln!(out, "{:<24}  {}", text("email"), text("id")).ok();
    }
    0
}

/// One person, in words.
fn print_one_account(account: &Value, out: &mut dyn Write) -> u8 {
    let text = |name: &str| {
        account
            .get(name)
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string()
    };
    writeln!(out, "id:        {}", text("id")).ok();
    writeln!(out, "email:     {}", text("email")).ok();
    writeln!(out, "created:   {}", text("createdAt")).ok();
    0
}

fn cmd_pubkey(rest: &[String]) -> u8 {
    let mut out = std::io::stdout();
    cmd_pubkey_to(rest, &mut out)
}

/// The command, with somewhere to write what it has to say.
///
/// The output goes to a writer rather than straight to the screen, so
/// that what the command says can be read by a test — and so that the
/// value a script takes is the value, and nothing but the value.
fn cmd_pubkey_to(rest: &[String], out: &mut dyn Write) -> u8 {
    let Some(sub) = rest.first().map(String::as_str) else {
        eprintln!("nanobase pubkey: what should it do?\n");
        eprintln!("  nanobase pubkey list APP");
        eprintln!("  nanobase pubkey create APP --name NAME [--expires-in 30d]");
        eprintln!("  nanobase pubkey show APP ID");
        eprintln!("  nanobase pubkey remove APP ID");
        return 2;
    };
    let parsed = parse_args(
        &rest[1..],
        &[
            "name",
            "expires-in",
            "expires-at",
            "data",
            "url",
            "token",
            "db-url",
            "db-provider",
            "db-token",
        ],
        &[],
    );
    if let Some(e) = parsed.error {
        eprintln!("nanobase pubkey: {e}");
        return 2;
    }
    // The arguments are read before anything is opened: a command that
    // is missing something says so without touching the platform.
    let plan = match pubkey_plan(sub, &parsed) {
        Ok(plan) => plan,
        Err(message) => {
            eprintln!("{message}");
            return 2;
        }
    };
    // The server holds the state when the command is talking to one,
    // and the local file holds it otherwise. Only one of the two is
    // opened: a command that asks a server about its keys must not
    // touch this machine's platform file at all.
    if let Some(client) = api_client(&parsed) {
        return match pubkey_remote(&client, &plan, out) {
            Ok(code) => code,
            Err(e) => {
                eprintln!("nanobase: {e}");
                1
            }
        };
    }
    let catalog = match Catalog::open(&parsed) {
        Ok(catalog) => catalog,
        Err(code) => return code,
    };
    let platform = match catalog.load() {
        Ok(p) => p,
        Err(code) => return code,
    };
    if platform.needs_setup() {
        eprintln!("nanobase: this platform has no owner yet; run `nanobase init` first.");
        return 1;
    }
    let service = match service_or_exit(&parsed) {
        Some(service) => service,
        None => return 1,
    };
    match pubkey_local(&service, &plan, out) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("nanobase: {e}");
            1
        }
    }
}

/// What a `nanobase pubkey` command is asking for.
#[derive(Debug, PartialEq)]
enum PubkeyOp {
    /// Every publishable key the app has.
    List,
    /// A new one, with a name and an optional expiry.
    Create {
        name: String,
        expires_at: Option<i64>,
    },
    /// One of them, in detail.
    Show { id: String },
    /// One of them, gone.
    Remove { id: String },
}

/// The command, read from the arguments.
#[derive(Debug, PartialEq)]
struct PubkeyPlan {
    /// What is being asked for.
    op: PubkeyOp,
    /// The application the keys belong to, by its id or by its name.
    app: String,
}

/// The command, read from the arguments.
///
/// The refusal names the subcommand, the way the other commands do:
/// `nanobase pubkey create: --name is required`.
fn pubkey_plan(sub: &str, parsed: &Parsed) -> Result<PubkeyPlan, String> {
    // The subcommand is read first: a command nobody knows is said so
    // before anything else is asked of it.
    let known = matches!(sub, "list" | "create" | "show" | "remove");
    if !known {
        return Err(format!(
            "nanobase pubkey: unknown subcommand {sub:?}\n\n  \
             nanobase pubkey list APP\n  \
             nanobase pubkey create APP --name NAME [--expires-in 30d]\n  \
             nanobase pubkey show APP ID\n  \
             nanobase pubkey remove APP ID"
        ));
    }
    let app = parsed
        .first()
        .map(str::to_string)
        .ok_or_else(|| format!("nanobase pubkey {sub}: an app is required"))?;
    let op = match sub {
        "list" => PubkeyOp::List,
        "create" => {
            let name = parsed
                .get("name")
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_string)
                .ok_or_else(|| "nanobase pubkey create: --name is required".to_string())?;
            let expires_at =
                expiry_of(parsed).map_err(|e| format!("nanobase pubkey create: {e}"))?;
            PubkeyOp::Create { name, expires_at }
        }
        "show" => PubkeyOp::Show {
            id: parsed
                .second()
                .map(str::to_string)
                .ok_or_else(|| "nanobase pubkey show: a key id is required".to_string())?,
        },
        "remove" => PubkeyOp::Remove {
            id: parsed
                .second()
                .map(str::to_string)
                .ok_or_else(|| "nanobase pubkey remove: a key id is required".to_string())?,
        },
        // Every other subcommand was refused above.
        _ => PubkeyOp::List,
    };
    Ok(PubkeyPlan { op, app })
}

/// The publishable keys of an app, from the platform on this machine.
///
/// The service is asked directly: the keys live in the app's own
/// rows, and the command that made them is the command that reads
/// them.
fn pubkey_local(service: &Service, plan: &PubkeyPlan, out: &mut dyn Write) -> Result<u8, String> {
    match &plan.op {
        PubkeyOp::List => {
            let keys = service
                .list_publishable_keys(&plan.app)
                .map_err(|e| e.to_string())?;
            print_pubkey_rows(&keys, out)
        }
        PubkeyOp::Create { name, expires_at } => {
            let record = service
                .create_publishable_key(&plan.app, name.clone(), *expires_at)
                .map_err(|e| e.to_string())?;
            print_pubkey_value(&record, out)
        }
        PubkeyOp::Show { id } => {
            let key = service
                .find_publishable_key(&plan.app, id)
                .map_err(|e| e.to_string())?;
            print_one_pubkey(&key.to_value(), out)
        }
        PubkeyOp::Remove { id } => {
            let removed = service
                .remove_publishable_key(&plan.app, id)
                .map_err(|e| e.to_string())?;
            writeln!(out, "removed {}", text_of(&removed, "name")).map_err(|e| e.to_string())?;
            Ok(0)
        }
    }
}

/// The publishable keys of an app, from a running platform.
///
/// The management surface is asked, with the header that says which
/// app the request is about: the same routes the console uses, so a
/// script and the console reach one implementation.
fn pubkey_remote(client: &ApiClient, plan: &PubkeyPlan, out: &mut dyn Write) -> Result<u8, String> {
    let app = plan.app.as_str();
    let base = "/api/v1/management/publishable-keys";
    match &plan.op {
        PubkeyOp::List => {
            let value = client.request_for_app(app, "GET", base, None)?;
            let items = value
                .get("items")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            print_pubkey_rows(&items, out)
        }
        PubkeyOp::Create { name, expires_at } => {
            let mut body = mosql::Object::new();
            body.set("name", Value::str(name.clone()));
            if let Some(at) = expires_at {
                body.set("expiresAt", Value::Int(*at));
            }
            let value = client.request_for_app(app, "POST", base, Some(&Value::Object(body)))?;
            print_pubkey_value(&value, out)
        }
        PubkeyOp::Show { id } => {
            let value = client.request_for_app(app, "GET", &format!("{base}/{id}"), None)?;
            print_one_pubkey(&value, out)
        }
        PubkeyOp::Remove { id } => {
            let value = client.request_for_app(app, "DELETE", &format!("{base}/{id}"), None)?;
            writeln!(out, "removed {}", text_of(&value, "name")).map_err(|e| e.to_string())?;
            Ok(0)
        }
    }
}

/// The key itself, and nothing else.
///
/// A publishable key is not a secret: it is shown again, as often as
/// anybody likes. So the command that makes one prints the value and
/// stops — a script takes the value as it is, and there is nothing
/// around it to read past.
fn print_pubkey_value(record: &Value, out: &mut dyn Write) -> Result<u8, String> {
    let key = text_of(record, "key");
    if key.is_empty() {
        return Err("the platform did not return the key".to_string());
    }
    writeln!(out, "{key}").map_err(|e| e.to_string())?;
    Ok(0)
}

/// The publishable keys of an app, as a list.
///
/// The value is in the list, because a publishable key is in the
/// clear: a list that hid it would be a list nobody could use.
fn print_pubkey_rows(keys: &[Value], out: &mut dyn Write) -> Result<u8, String> {
    if keys.is_empty() {
        writeln!(out, "no publishable keys yet").map_err(|e| e.to_string())?;
        return Ok(0);
    }
    for key in keys {
        writeln!(out, "{}  {}", text_of(key, "id"), text_of(key, "name"))
            .map_err(|e| e.to_string())?;
        writeln!(out, "  {}", text_of(key, "key")).map_err(|e| e.to_string())?;
        writeln!(
            out,
            "  expires: {} · last used: {} · {} · version {}",
            moment_of(key, "expiresAt"),
            moment_of(key, "lastUsedAt"),
            state_of(key),
            text_of(key, "version"),
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(0)
}

/// One publishable key, in words.
fn print_one_pubkey(key: &Value, out: &mut dyn Write) -> Result<u8, String> {
    let rows: [(&str, String); 9] = [
        ("id:", text_of(key, "id")),
        ("name:", text_of(key, "name")),
        ("key:", text_of(key, "key")),
        ("app:", text_of(key, "app")),
        ("created:", text_of(key, "createdAt")),
        ("expires:", moment_of(key, "expiresAt")),
        ("last used:", moment_of(key, "lastUsedAt")),
        ("state:", state_of(key).to_string()),
        ("version:", text_of(key, "version")),
    ];
    for (label, value) in rows {
        writeln!(out, "{label:<11}{value}").map_err(|e| e.to_string())?;
    }
    Ok(0)
}

/// One field of a record, as text.
fn text_of(record: &Value, name: &str) -> String {
    match record.get(name) {
        Some(Value::Str(text)) => text.clone(),
        Some(Value::Int(number)) => number.to_string(),
        Some(Value::Float(number)) => number.to_string(),
        Some(Value::Bool(flag)) => flag.to_string(),
        _ => String::new(),
    }
}

/// A moment, as it is written down — or "never".
fn moment_of(record: &Value, name: &str) -> String {
    match record.get(name).and_then(|v| v.as_str()) {
        Some(text) if !text.is_empty() => text.to_string(),
        _ => "never".to_string(),
    }
}

/// Whether a key works: active, revoked, or expired.
///
/// The expiry is a moment, and the moments are all written in one
/// way — UTC, to the second — so they can be compared as they are.
fn state_of(record: &Value) -> &'static str {
    if matches!(record.get("revoked"), Some(Value::Bool(true))) {
        return "revoked";
    }
    let expires = record
        .get("expiresAt")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    if !expires.is_empty() && expires <= crate::platform::iso8601(now_secs()).as_str() {
        return "expired";
    }
    "active"
}

#[cfg(all(test, feature = "curl"))]
mod pubkey_tests {
    use super::*;
    use std::io::Read as _;

    /// A service with one app in it, and that app's rows in memory.
    fn service() -> Service {
        let store = Arc::new(crate::platform::MemoryStore::new());
        // The handles are kept: an app's rows live in one database, and
        // a second handle would be a second database.
        let dbs: Arc<Mutex<BTreeMap<String, Arc<crate::db::memory::MemoryDb>>>> =
            Arc::new(Mutex::new(BTreeMap::new()));
        let opened = Arc::clone(&dbs);
        let service = Service::new("apps", store as Arc<dyn crate::platform::PlatformStore>)
            .expect("a service")
            .with_dbs(Arc::new(move |record: &crate::platform::AppRecord| {
                let mut dbs = opened.lock().expect("not poisoned");
                let db = dbs
                    .entry(record.id.clone())
                    .or_insert_with(|| Arc::new(crate::db::memory::MemoryDb::new()))
                    .clone();
                Ok(db as Arc<dyn crate::db::AppDb>)
            }));
        service
            .create(AppDoc::empty("todos".to_string()))
            .expect("an app");
        service
    }

    /// The plan of a command, from the arguments it was given.
    fn plan(args: &[&str]) -> Result<PubkeyPlan, String> {
        let owned: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        let sub = owned.first().map(String::as_str).unwrap_or("list");
        let parsed = parse_args(&owned[1..], &["name", "expires-in", "expires-at"], &[]);
        pubkey_plan(sub, &parsed)
    }

    /// What a command said, as text.
    fn said(out: Vec<u8>) -> String {
        String::from_utf8(out).expect("text")
    }

    #[test]
    fn the_help_says_what_the_command_does() {
        let help = usage();
        assert!(help.contains("nanobase pubkey list"), "{help}");
        assert!(help.contains("nanobase pubkey create"), "{help}");
        assert!(help.contains("nanobase pubkey show"), "{help}");
        assert!(help.contains("nanobase pubkey remove"), "{help}");
        // The help says the key is in the clear, and does not say it is
        // a secret.
        assert!(help.contains("in the clear"), "{help}");
    }

    #[test]
    fn the_command_is_read_from_its_arguments() {
        assert_eq!(plan(&["list", "todos"]).expect("a plan").op, PubkeyOp::List);
        assert_eq!(
            plan(&["create", "todos", "--name", "the website"])
                .expect("a plan")
                .op,
            PubkeyOp::Create {
                name: "the website".to_string(),
                expires_at: None
            }
        );
        assert_eq!(
            plan(&["show", "todos", "pk_1"]).expect("a plan").op,
            PubkeyOp::Show {
                id: "pk_1".to_string()
            }
        );
        assert_eq!(
            plan(&["remove", "todos", "pk_1"]).expect("a plan").op,
            PubkeyOp::Remove {
                id: "pk_1".to_string()
            }
        );
        // The app is the one the command was given.
        assert_eq!(plan(&["list", "todos"]).expect("a plan").app, "todos");
    }

    #[test]
    fn an_expiry_is_read_from_the_arguments() {
        let plan =
            plan(&["create", "todos", "--name", "web", "--expires-in", "30d"]).expect("a plan");
        match plan.op {
            PubkeyOp::Create { expires_at, .. } => {
                let at = expires_at.expect("an expiry");
                assert!(at > now_secs(), "the expiry is in the future: {at}");
                assert!(at <= now_secs() + 30 * 86_400, "thirty days: {at}");
            }
            other => panic!("the command is not a creation: {other:?}"),
        }
    }

    #[test]
    fn a_command_that_is_missing_something_says_so() {
        assert!(plan(&["list"])
            .expect_err("a refusal")
            .contains("an app is required"));
        assert!(plan(&["create", "todos"])
            .expect_err("a refusal")
            .contains("--name is required"));
        assert!(plan(&["show", "todos"])
            .expect_err("a refusal")
            .contains("a key id is required"));
        assert!(plan(&["remove", "todos"])
            .expect_err("a refusal")
            .contains("a key id is required"));
        assert!(plan(&["frobnicate", "todos"])
            .expect_err("a refusal")
            .contains("unknown subcommand"));
    }

    #[test]
    fn the_credential_is_the_only_thing_the_command_says() {
        let service = service();
        let mut out: Vec<u8> = Vec::new();
        let code = pubkey_local(
            &service,
            &plan(&["create", "todos", "--name", "the website"]).expect("a plan"),
            &mut out,
        )
        .expect("a key");
        assert_eq!(code, 0);
        let said = said(out);
        // The value is in the clear, and it names the app it is for.
        let key = said.trim();
        assert!(key.starts_with(crate::pubkey::KEY_PREFIX), "{said}");
        let app = crate::pubkey::app_of(key).expect("the app it names");
        assert!(app.starts_with("app_"), "{said}");
        // And there is nothing else: a script takes the value as it is,
        // and there is nothing to read around it.
        assert_eq!(said.lines().count(), 1, "{said}");
        assert!(said.ends_with('\n'), "{said}");
    }

    #[test]
    fn a_publishable_key_is_made_and_read_back_and_removed() {
        let service = service();
        let mut out: Vec<u8> = Vec::new();
        pubkey_local(
            &service,
            &plan(&["create", "todos", "--name", "the website"]).expect("a plan"),
            &mut out,
        )
        .expect("a key");
        let key = said(out).trim().to_string();

        // The list shows the value, because the value is in the clear.
        let mut out: Vec<u8> = Vec::new();
        pubkey_local(
            &service,
            &plan(&["list", "todos"]).expect("a plan"),
            &mut out,
        )
        .expect("a list");
        let list = said(out);
        assert!(list.contains(&key), "{list}");
        assert!(list.contains("the website"), "{list}");
        assert!(list.contains("active"), "{list}");

        // The id is what a removal takes.
        let keys = service.list_publishable_keys("todos").expect("the keys");
        let id = keys[0]
            .get("id")
            .and_then(|v| v.as_str())
            .expect("an id")
            .to_string();

        let mut out: Vec<u8> = Vec::new();
        pubkey_local(
            &service,
            &plan(&["show", "todos", id.as_str()]).expect("a plan"),
            &mut out,
        )
        .expect("the key");
        let shown = said(out);
        assert!(shown.contains(&key), "{shown}");
        assert!(shown.contains("state:"), "{shown}");
        assert!(shown.contains("version:"), "{shown}");

        let mut out: Vec<u8> = Vec::new();
        pubkey_local(
            &service,
            &plan(&["remove", "todos", id.as_str()]).expect("a plan"),
            &mut out,
        )
        .expect("the removal");
        assert!(said(out).contains("removed the website"));
        assert!(service
            .list_publishable_keys("todos")
            .expect("the keys")
            .is_empty());
    }

    #[test]
    fn a_clone_says_whether_it_keeps_the_source_credentials() {
        // The clone has a signing secret of its own, and the answer
        // says so: the operator is told what happened to the
        // credentials.
        let service = service();
        let summary = service
            .clone_app("todos", &crate::clone::CloneRequest::named("todos-staging"))
            .expect("a clone");
        assert!(!summary.inherits_credentials, "the default is its own");
        let mut out: Vec<u8> = Vec::new();
        print_clone_summary(&summary.to_value(), &mut out);
        let spoken = said(out);
        assert!(spoken.contains("signing secret of its own"), "{spoken}");

        // And the operator who means it asks for it.
        let summary = service
            .clone_app(
                "todos",
                &crate::clone::CloneRequest::named("todos-staging-2").with_credentials(),
            )
            .expect("a clone");
        assert!(summary.inherits_credentials, "as asked");
        let mut out: Vec<u8> = Vec::new();
        print_clone_summary(&summary.to_value(), &mut out);
        let spoken = said(out);
        assert!(
            spoken.contains("keeps the source's credentials"),
            "{spoken}"
        );
    }

    #[test]
    fn an_app_with_no_publishable_keys_says_so() {
        let service = service();
        let mut out: Vec<u8> = Vec::new();
        pubkey_local(
            &service,
            &plan(&["list", "todos"]).expect("a plan"),
            &mut out,
        )
        .expect("a list");
        assert!(said(out).contains("no publishable keys yet"));
    }

    #[test]
    fn a_command_with_nothing_to_do_says_what_it_could_do() {
        let mut out: Vec<u8> = Vec::new();
        assert_eq!(cmd_pubkey_to(&[], &mut out), 2);
        assert_eq!(
            cmd_pubkey_to(&[String::from("frobnicate")], &mut out),
            2,
            "a subcommand nobody knows"
        );
    }

    /// A server that answers one request, and remembers what it was
    /// asked.
    fn one_shot(reply: &str) -> (String, Arc<Mutex<String>>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
        let address = listener.local_addr().expect("the address");
        let seen = Arc::new(Mutex::new(String::new()));
        let sink = Arc::clone(&seen);
        let reply = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\
             connection: close\r\n\r\n{}",
            reply.len(),
            reply
        );
        std::thread::spawn(move || {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let mut head: Vec<u8> = Vec::new();
            let mut byte = [0u8; 1];
            while stream.read(&mut byte).unwrap_or(0) == 1 {
                head.push(byte[0]);
                if head.ends_with(b"\r\n\r\n") {
                    break;
                }
            }
            *sink.lock().expect("not poisoned") = String::from_utf8_lossy(&head).to_string();
            // The body, if the request has one, is read before the
            // answer is written. A client that is still writing when
            // the other end closes the socket is told the connection
            // was reset — and Windows says so where Linux does not.
            let length = String::from_utf8_lossy(&head)
                .split("\r\n")
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    if name.trim().eq_ignore_ascii_case("content-length") {
                        value.trim().parse::<usize>().ok()
                    } else {
                        None
                    }
                })
                .unwrap_or(0);
            let mut body = vec![0u8; length];
            let mut read = 0;
            while read < length {
                match stream.read(&mut body[read..]) {
                    Ok(0) => break,
                    Ok(n) => read += n,
                    Err(_) => break,
                }
            }
            let _ = stream.write_all(reply.as_bytes());
            // The answer is out and the client's half is closed: the
            // socket is not dropped from under a client that is still
            // writing.
            let _ = stream.shutdown(std::net::Shutdown::Write);
        });
        (format!("http://{address}"), seen)
    }

    #[test]
    fn the_remote_command_says_which_app_it_is_about() {
        let (url, seen) = one_shot(r#"{"items":[]}"#);
        let client = ApiClient::from_options(Some(&url), Some("tok")).expect("a client");
        let mut out: Vec<u8> = Vec::new();
        let code = pubkey_remote(
            &client,
            &plan(&["list", "todos"]).expect("a plan"),
            &mut out,
        )
        .expect("a list");
        assert_eq!(code, 0);
        let head = seen.lock().expect("not poisoned").clone();
        assert!(
            head.starts_with("GET /api/v1/management/publishable-keys HTTP/1.1"),
            "{head}"
        );
        assert!(
            head.to_lowercase().contains("x-nanobase-app: todos"),
            "{head}"
        );
    }

    #[test]
    fn the_remote_command_asks_for_the_key_it_made() {
        let (url, seen) = one_shot(
            r#"{"id":"pk_1","name":"the website","key":"nbk_pub_app_1.abcdefghijklmnopqrstuv","app":"app_1","expiresAt":null,"createdAt":"2026-01-01T00:00:00Z","lastUsedAt":null,"revoked":false,"version":0}"#,
        );
        let client = ApiClient::from_options(Some(&url), Some("tok")).expect("a client");
        let mut out: Vec<u8> = Vec::new();
        let code = pubkey_remote(
            &client,
            &plan(&["create", "todos", "--name", "the website"]).expect("a plan"),
            &mut out,
        )
        .expect("a key");
        assert_eq!(code, 0);
        // The value is on its own, and it is the whole of what was said.
        assert_eq!(
            said(out),
            "nbk_pub_app_1.abcdefghijklmnopqrstuv\n",
            "the value and nothing else"
        );
        let head = seen.lock().expect("not poisoned").clone();
        assert!(
            head.starts_with("POST /api/v1/management/publishable-keys HTTP/1.1"),
            "{head}"
        );
        assert!(
            head.to_lowercase().contains("x-nanobase-app: todos"),
            "{head}"
        );
    }
}

/// The command for the platform's own people, on this machine.
#[cfg(all(test, feature = "curl", feature = "sqlite"))]
mod account_file_tests {
    use super::*;
    use std::path::Path;

    /// A platform on this machine, in a directory of its own.
    fn platform_file(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("nanobase-cli-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("the directory");
        root.join("data").join("nanobase.db")
    }

    /// A platform with one owner on it.
    fn platform_with_owner(data: &Path) -> String {
        let store = SqliteStore::new(data.to_path_buf());
        let mut platform = load_platform(&store).expect("the platform");
        crate::platform::create_owner_with(
            &mut platform,
            "ada@example.com",
            "correct horse",
            now_secs(),
            1,
        )
        .expect("the owner");
        block_on(store.save(&platform)).expect("the save");
        data.to_string_lossy().to_string()
    }

    #[test]
    fn the_command_says_what_it_should_do() {
        let mut out: Vec<u8> = Vec::new();
        let code = cmd_account_to(&[], &mut out);
        assert_eq!(code, 2);
    }

    #[test]
    fn a_person_may_be_made_and_may_then_be_removed() {
        let data = platform_file("account");
        let flag = platform_with_owner(&data);

        // The list holds the owner and nobody else.
        let mut out: Vec<u8> = Vec::new();
        let code = cmd_account_to(
            &[String::from("list"), String::from("--data"), flag.clone()],
            &mut out,
        );
        assert_eq!(code, 0);
        let spoken = String::from_utf8(out).expect("text");
        assert!(spoken.contains("ada@example.com"), "{spoken}");
        assert_eq!(spoken.lines().count(), 1, "{spoken}");

        // A person is made.
        let mut out: Vec<u8> = Vec::new();
        let code = cmd_account_to(
            &[
                String::from("create"),
                String::from("grace@example.com"),
                String::from("--password"),
                String::from("correct horse battery"),
                String::from("--data"),
                flag.clone(),
            ],
            &mut out,
        );
        assert_eq!(code, 0);
        let spoken = String::from_utf8(out).expect("text");
        assert!(spoken.contains("grace@example.com"), "{spoken}");
        // The password is never said back.
        assert!(!spoken.contains("correct horse"), "{spoken}");

        // The list holds both of them now.
        let mut out: Vec<u8> = Vec::new();
        let code = cmd_account_to(
            &[String::from("list"), String::from("--data"), flag.clone()],
            &mut out,
        );
        assert_eq!(code, 0);
        let spoken = String::from_utf8(out).expect("text");
        assert!(spoken.contains("grace@example.com"), "{spoken}");
        assert_eq!(spoken.lines().count(), 2, "{spoken}");

        // And the person may be removed.
        let id = spoken
            .lines()
            .find(|line| line.contains("grace@example.com"))
            .and_then(|line| line.split_whitespace().last())
            .expect("an id")
            .to_string();
        let mut out: Vec<u8> = Vec::new();
        let code = cmd_account_to(
            &[
                String::from("remove"),
                id,
                String::from("--data"),
                flag.clone(),
            ],
            &mut out,
        );
        assert_eq!(code, 0);
        let spoken = String::from_utf8(out).expect("text");
        assert!(spoken.contains("removed: grace@example.com"), "{spoken}");
    }

    #[test]
    fn the_last_person_may_not_be_removed() {
        let data = platform_file("account-last");
        let flag = platform_with_owner(&data);
        let mut out: Vec<u8> = Vec::new();
        let code = cmd_account_to(
            &[
                String::from("remove"),
                String::from("whoever"),
                String::from("--data"),
                flag,
            ],
            &mut out,
        );
        assert_eq!(code, 1);
    }

    #[test]
    fn an_address_may_not_be_taken_twice() {
        let data = platform_file("account-twice");
        let flag = platform_with_owner(&data);
        let mut out: Vec<u8> = Vec::new();
        let code = cmd_account_to(
            &[
                String::from("create"),
                String::from("ada@example.com"),
                String::from("--password"),
                String::from("correct horse battery"),
                String::from("--data"),
                flag,
            ],
            &mut out,
        );
        assert_eq!(code, 1);
    }
}

/// The command on the platform on this machine, in a file of its own.
///
/// The edition with a local file is the one that has one, so this is
/// where the whole path is walked: a platform file, an owner, an app,
/// and a publishable key made through the command line and found again
/// through it.
#[cfg(all(test, feature = "curl", feature = "sqlite"))]
mod pubkey_file_tests {
    use super::*;

    /// A platform on this machine, in a directory of its own.
    fn platform_file(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("nanobase-cli-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("the directory");
        root.join("data").join("nanobase.db")
    }

    #[test]
    fn the_command_works_on_the_platform_on_this_machine() {
        let data = platform_file("pubkey");
        // The owner first: a platform with no owner is waiting for one,
        // and the command says so rather than making a key.
        let store = SqliteStore::new(data.clone());
        let mut platform = load_platform(&store).expect("the platform");
        crate::platform::create_owner_with(
            &mut platform,
            "ada@example.com",
            "correct horse",
            now_secs(),
            1,
        )
        .expect("the owner");
        block_on(store.save(&platform)).expect("the save");

        let flag = data.to_string_lossy().to_string();
        let parsed = parse_args(&[String::from("--data"), flag.clone()], &["data"], &[]);
        let service = service_or_exit(&parsed).expect("a service");
        service
            .create(AppDoc::empty("todos".to_string()))
            .expect("an app");

        // The command makes a key, and says the value and nothing else.
        let mut out: Vec<u8> = Vec::new();
        let code = cmd_pubkey_to(
            &[
                String::from("create"),
                String::from("todos"),
                String::from("--name"),
                String::from("the website"),
                String::from("--data"),
                flag.clone(),
            ],
            &mut out,
        );
        assert_eq!(code, 0);
        let spoken = String::from_utf8(out).expect("text");
        let key = spoken.trim().to_string();
        assert!(key.starts_with(crate::pubkey::KEY_PREFIX), "{spoken}");
        assert_eq!(spoken.lines().count(), 1, "{spoken}");

        // And the list finds it again, in the same file.
        let mut out: Vec<u8> = Vec::new();
        let code = cmd_pubkey_to(
            &[
                String::from("list"),
                String::from("todos"),
                String::from("--data"),
                flag.clone(),
            ],
            &mut out,
        );
        assert_eq!(code, 0);
        assert!(String::from_utf8(out).expect("text").contains(&key));

        let _ = std::fs::remove_dir_all(
            data.parent()
                .and_then(|p| p.parent())
                .unwrap_or(data.parent().unwrap_or(&data)),
        );
    }
}

fn cmd_new(rest: &[String]) -> u8 {
    let parsed = parse_args(rest, &["out"], &[]);
    if let Some(e) = parsed.error {
        eprintln!("nanobase new: {e}");
        return 2;
    }
    let Some(name) = parsed.first().map(str::to_string) else {
        eprintln!("nanobase new: an app name is required\n");
        eprintln!("example: nanobase new todos --out todos.json");
        return 2;
    };
    let doc = AppDoc::empty(name);
    if let Err(e) = doc.validate() {
        return report_config(&e);
    }
    write_out(parsed.get("out"), &doc.to_json_pretty())
}

fn cmd_validate(rest: &[String]) -> u8 {
    let parsed = parse_args(rest, &["out"], &[]);
    if let Some(e) = parsed.error {
        eprintln!("nanobase validate: {e}");
        return 2;
    }
    let Some(path) = parsed.first().map(str::to_string) else {
        eprintln!("nanobase validate: a file path is required");
        return 2;
    };
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("nanobase: cannot read {path}: {e}");
            return 1;
        }
    };
    let secrets = Secrets::from_env();
    let doc = match AppDoc::load(&text, &secrets) {
        Ok(d) => d,
        Err(e) => return report_config(&e),
    };

    let undeclared = doc.undeclared_data_collections();
    let incomplete = doc.incomplete_providers();
    println!("{path}: ok");
    println!(
        "  app       {} ({})",
        doc.app.name,
        doc.app.app_type.as_str()
    );
    match doc.config.database.provider_name() {
        Some(cloud) => println!("  database  {} ({})", doc.config.database.raw_type, cloud),
        None => println!("  database  {}", doc.config.database.raw_type),
    }
    println!("  storage   {}", doc.config.storage.kind.as_str());
    println!(
        "  auth      {}",
        if doc.config.auth.is_enabled() {
            "enabled"
        } else {
            "off"
        }
    );
    println!("  schema    {} collection(s)", doc.schema.len());
    let rows: usize = doc.data.values().map(Vec::len).sum();
    println!("  data      {rows} row(s)");
    if !undeclared.is_empty() {
        println!(
            "  note      data for undeclared collection(s): {}",
            undeclared.join(", ")
        );
    }
    if !incomplete.is_empty() {
        println!(
            "  note      provider(s) with no credentials: {} \
                     (set SECRET_<PROVIDER>_CLIENT_ID / _CLIENT_SECRET)",
            incomplete.join(", ")
        );
    }
    if let Some(path) = parsed.get("out") {
        return write_out(Some(path), &doc.to_json_pretty());
    }
    0
}

fn cmd_redact(rest: &[String]) -> u8 {
    let parsed = parse_args(rest, &["out"], &[]);
    if let Some(e) = parsed.error {
        eprintln!("nanobase redact: {e}");
        return 2;
    }
    let Some(path) = parsed.first().map(str::to_string) else {
        eprintln!("nanobase redact: a file path is required");
        return 2;
    };
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("nanobase: cannot read {path}: {e}");
            return 1;
        }
    };
    match AppDoc::parse(&text) {
        Ok(doc) => write_out(parsed.get("out"), &doc.to_json_pretty_redacted()),
        Err(e) => report_config(&e),
    }
}

fn report_config(err: &ConfigError) -> u8 {
    eprintln!("nanobase: {} problem(s)", err.issues.len());
    for issue in &err.issues {
        eprintln!("  {issue}");
    }
    1
}

fn write_out(path: Option<&str>, body: &str) -> u8 {
    match path {
        None => {
            print!("{body}");
            0
        }
        Some(p) => match std::fs::write(p, body) {
            Ok(()) => {
                eprintln!("nanobase: wrote {p}");
                0
            }
            Err(e) => {
                eprintln!("nanobase: cannot write {p}: {e}");
                1
            }
        },
    }
}

// ------------------------------------------------------------------- apps ---

fn cmd_app(rest: &[String]) -> u8 {
    let Some(sub) = rest.first().map(String::as_str) else {
        eprintln!("nanobase app: a subcommand is required\n");
        eprintln!("  new <name> | import <file> | list | show <id|name> | export <id|name>");
        eprintln!("  rename <id|name> <new-name> | clone <id|name> <new-name>");
        eprintln!("  remove <id|name> --confirm <id>");
        return 2;
    };
    let args = &rest[1..];
    match sub {
        "new" => app_new(args),
        "import" => app_import(args),
        "list" => app_list(args),
        "show" => app_show(args),
        "export" => app_export(args),
        "rename" => app_rename(args),
        "clone" => app_clone(args),
        "remove" | "rm" | "delete" => app_remove(args),
        "rows" => app_rows(args),
        "insert" => app_insert(args),
        "update" => app_update(args),
        "delete-rows" => app_delete_rows(args),
        other => {
            eprintln!("nanobase app: unknown subcommand {other:?}\n");
            eprintln!("  new | import | list | show | export | rename | clone | remove");
            eprintln!("  rows | insert | update | delete-rows");
            2
        }
    }
}

/// Load the platform, or report why that is impossible.
/// The app service, over the same store the command line uses.
///
/// Every app command goes through it, so the command line and the API are
/// one code path: an event fires for a change made either way.
fn service_or_exit(parsed: &Parsed) -> Option<Service> {
    let catalog = match Catalog::open(parsed) {
        Ok(catalog) => catalog,
        Err(code) => {
            let _ = code;
            return None;
        }
    };
    match Service::new("apps", catalog.store()) {
        Ok(svc) => Some(
            svc.with_dbs(db_resolver(parsed, &catalog))
                .with_storage(storage_resolver(parsed, &catalog)),
        ),
        Err(e) => {
            eprintln!("nanobase: {e}");
            None
        }
    }
}

/// What opened an app's database: the engine, where it is, and the token
/// that opens it.
#[derive(PartialEq)]
struct DbSettings {
    kind: DbKind,
    url: Option<String>,
    token: Option<String>,
}

/// The open database handles, one per app: the settings that opened it
/// and the handle itself.
type OpenApps = Mutex<BTreeMap<String, (DbSettings, Arc<dyn AppDb>)>>;

/// The open storage services, one per app.
type OpenStorages = Mutex<BTreeMap<String, OpenStorage>>;

/// One app's storage service, and the configuration it was made from.
struct OpenStorage {
    config: crate::config::StorageConfig,
    storage: Arc<dyn crate::storage::AppStorage>,
}

/// How an app's rows are reached.
///
/// The app's document says which engine they are in; this opens it. A
/// local app's rows live in `apps/<id>/app.db` beside the platform's own
/// database.
///
/// The handle is kept, so a request does not open the database again for
/// every row it reads. A change to the app's database settings replaces
/// it, because the old handle points at the old engine.
fn db_resolver(_parsed: &Parsed, catalog: &Catalog) -> crate::service::DbResolver {
    let root = catalog.root().unwrap_or_else(|| PathBuf::from("."));
    let open: OpenApps = Mutex::new(BTreeMap::new());
    Arc::new(move |record: &crate::platform::AppRecord| {
        let database = &record.doc.config.database;
        let settings = DbSettings {
            kind: database.kind,
            url: database.url.clone(),
            token: database.token.clone(),
        };
        let mut open = open.lock().expect("not poisoned");
        if let Some((known, db)) = open.get(&record.id) {
            if known == &settings {
                return Ok(db.clone());
            }
        }
        let path = root.join("apps").join(&record.id);
        let db = crate::db::factory::open(&record.doc.config.database, &path)?;
        open.insert(record.id.clone(), (settings, db.clone()));
        Ok(db)
    })
}

/// The app directories that belong to no app.
///
/// The catalog is the list of apps, and an app's directory is named
/// after the app it belongs to. A directory that no app claims is what
/// a clone that did not finish left behind: the rows were copied into
/// it, and the clone was never announced.
///
/// The directories are named, not removed: the platform does not throw
/// an app's data away when the app goes, and a directory nobody
/// remembers is not a thing to delete on a guess.
#[cfg(all(feature = "native", feature = "sqlite"))]
fn orphan_app_dirs(catalog: &Catalog, service: &Arc<Service>) -> Vec<String> {
    let Some(root) = catalog.root() else {
        return Vec::new();
    };
    let apps = match service.platform() {
        Ok(platform) => platform,
        Err(_) => return Vec::new(),
    };
    let known: std::collections::BTreeSet<String> =
        apps.apps.iter().map(|app| app.id.clone()).collect();
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(root.join("apps")) else {
        return out;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !known.contains(&name) && looks_like_an_app_id(&name) {
            out.push(entry.path().to_string_lossy().to_string());
        }
    }
    out.sort();
    out
}

/// Is this the name an app's directory has?
///
/// The id is `app_` and twenty-four hexadecimal digits, so a
/// directory that is named any other way is not the platform's.
#[cfg(all(feature = "native", feature = "sqlite"))]
fn looks_like_an_app_id(name: &str) -> bool {
    let Some(digits) = name.strip_prefix("app_") else {
        return false;
    };
    digits.len() == 24 && digits.chars().all(|c| c.is_ascii_hexdigit())
}

/// How an app's files are reached.
///
/// The app's document says where they are: a directory on this machine,
/// or a bucket on an S3-compatible service. The service is made from
/// that, and kept, so a request does not make a new one every time.
///
/// The requests go out over `curl`, which is the only transport in this
/// build that speaks `https://` — and a bucket is nearly always over
/// TLS.
fn storage_resolver(_parsed: &Parsed, catalog: &Catalog) -> crate::storage::StorageResolver {
    let root = catalog.root().unwrap_or_else(|| PathBuf::from("."));
    let open: OpenStorages = Mutex::new(BTreeMap::new());
    Arc::new(move |record: &crate::platform::AppRecord| {
        let config = files_beside_the_app(&record.doc.config.storage, &root, &record.id);
        let mut open = open.lock().expect("not poisoned");
        if let Some(known) = open.get(&record.id) {
            if known.config == config {
                return Ok(known.storage.clone());
            }
        }
        let storage = crate::storage::storage_service(&config, crate::CurlHttpClient)?;
        open.insert(
            record.id.clone(),
            OpenStorage {
                config,
                storage: storage.clone(),
            },
        );
        Ok(storage)
    })
}

/// An app's storage configuration, with the local directory where the
/// app's files belong.
///
/// A relative `basePath` is resolved against the app's own directory,
/// beside its database: two apps never share a directory, and an app's
/// files travel with the app. An absolute path is taken as it is.
fn files_beside_the_app(
    config: &crate::config::StorageConfig,
    root: &std::path::Path,
    id: &str,
) -> crate::config::StorageConfig {
    let mut config = config.clone();
    if let Some(local) = config.local.as_mut() {
        let path = std::path::PathBuf::from(&local.base_path);
        if !path.is_absolute() {
            local.base_path = root
                .join("apps")
                .join(id)
                .join(path)
                .to_string_lossy()
                .into_owned();
        }
    }
    config
}

/// The API client, when the command is pointed at a running platform.
///
/// `--url` (or `NANOBASE_URL`) makes the command a thin client: it asks the
/// platform over HTTP instead of opening the database, so a script and the
/// platform's own API reach exactly the same code.
fn api_client(parsed: &Parsed) -> Option<ApiClient> {
    ApiClient::from_options(parsed.get("url"), parsed.get("token"))
}

/// One app, as the commands print it.
///
/// The same shape whether it came from the local database or from the API,
/// so a command prints the same thing either way.
struct AppView {
    id: String,
    name: String,
    app_type: String,
    database: String,
    storage: String,
    auth: bool,
    acl: bool,
    created_at: String,
    schema: Vec<(String, usize)>,
    seed_rows: usize,
    doc: AppDoc,
}

/// The engine an app's rows are in, and the cloud when it names one.
///
/// `postgres (neon)` says both: the protocol the rows speak, and the
/// cloud they are in.
fn database_line(doc: &AppDoc) -> String {
    match doc.config.database.provider_name() {
        Some(cloud) => format!("{} ({cloud})", doc.config.database.raw_type),
        None => doc.config.database.raw_type.clone(),
    }
}

impl AppView {
    /// A view of an app in the local database.
    fn of(record: &crate::platform::AppRecord) -> AppView {
        let doc = record.doc.clone();
        let schema = doc
            .schema
            .iter()
            .map(|(name, def)| (name.clone(), def.columns.len()))
            .collect();
        let seed_rows = doc.data.values().map(Vec::len).sum();
        let database = database_line(&doc);
        AppView {
            id: record.id.clone(),
            name: doc.app.name.clone(),
            app_type: doc.app.app_type.as_str().to_string(),
            database,
            storage: doc.config.storage.kind.as_str().to_string(),
            auth: doc.config.auth.is_enabled(),
            acl: doc.config.acl.enabled,
            created_at: record.created_at.clone(),
            schema,
            seed_rows,
            doc,
        }
    }

    /// A view of an app as the API returns it.
    fn from_value(value: &Value) -> Option<AppView> {
        let id = value.get("id")?.as_str()?.to_string();
        let created_at = value
            .get("createdAt")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let doc = AppDoc::from_value(value.get("doc")?).ok()?;
        let schema = doc
            .schema
            .iter()
            .map(|(name, def)| (name.clone(), def.columns.len()))
            .collect();
        let seed_rows = doc.data.values().map(Vec::len).sum();
        let database = database_line(&doc);
        Some(AppView {
            id,
            name: doc.app.name.clone(),
            app_type: doc.app.app_type.as_str().to_string(),
            database,
            storage: doc.config.storage.kind.as_str().to_string(),
            auth: doc.config.auth.is_enabled(),
            acl: doc.config.acl.enabled,
            created_at,
            schema,
            seed_rows,
            doc,
        })
    }
}

/// Print the app's details, the way `app show` does.
fn print_app(view: &AppView, root: Option<&std::path::Path>) {
    println!("name:       {}", view.name);
    println!("id:         {}", view.id);
    println!("type:       {}", view.app_type);
    println!("created:    {}", view.created_at);
    println!("database:   {}", view.database);
    println!("storage:    {}", view.storage);
    println!("auth:       {}", if view.auth { "enabled" } else { "off" });
    println!("acl:        {}", if view.acl { "enabled" } else { "off" });
    if let Some(root) = root {
        println!("data dir:   {}", root.join(&view.id).display());
    }
    println!("schema:     {} collection(s)", view.schema.len());
    for (name, columns) in &view.schema {
        println!("  {name}: {columns} column(s)");
    }
    println!("seed rows:  {}", view.seed_rows);
}

#[cfg(all(test, feature = "curl"))]
mod tests {
    use super::*;

    #[test]
    fn a_catalog_token_goes_where_the_provider_expects_it() {
        // The SQL engines take the token as the password.
        assert_eq!(
            catalog_url("postgres://host/mydb", Some("s3cret"), None),
            "postgres://:s3cret@host/mydb"
        );
        // libSQL takes it in the query.
        assert_eq!(
            catalog_url("libsql://db.turso.io", Some("s3cret"), None),
            "libsql://db.turso.io?authToken=s3cret"
        );
        // A URL that already has credentials keeps them.
        assert_eq!(
            catalog_url("postgres://me:pass@host/mydb", Some("s3cret"), None),
            "postgres://me:pass@host/mydb"
        );
        // And a URL that is not a provider's is left alone: the token
        // goes in a header there, not in the URL.
        assert_eq!(
            catalog_url("http://db.example.com/app", Some("s3cret"), None),
            "http://db.example.com/app"
        );
    }

    #[test]
    fn a_named_cloud_says_where_the_token_goes() {
        // The cloud decides, not the scheme: a Turso database behind an
        // `https://` URL still takes its token in the query, and a Neon
        // one still takes it as the password.
        assert_eq!(
            catalog_url(
                "https://db.turso.io",
                Some("s3cret"),
                Some(crate::config::DbProvider::Turso)
            ),
            "https://db.turso.io?authToken=s3cret"
        );
        assert_eq!(
            catalog_url(
                "https://ep-cool.aws.neon.tech/mydb",
                Some("s3cret"),
                Some(crate::config::DbProvider::Neon)
            ),
            "https://:s3cret@ep-cool.aws.neon.tech/mydb"
        );
    }
}

/// The port the server listens on.
///
/// The tests are in a module of their own because the function is only
/// in the editions that have a listener.
#[cfg(all(test, feature = "native", feature = "sqlite"))]
mod port_tests {
    use super::*;

    #[test]
    fn the_port_comes_from_the_flag_then_the_environment() {
        let parsed = parse_args(
            &[String::from("--port"), String::from("9000")],
            &["port"],
            &[],
        );
        // The flag wins over the environment.
        assert_eq!(port_of(&parsed, Some("9001")), Ok(9000));
        // With no flag, the environment says it.
        let parsed = parse_args(&[], &["port"], &[]);
        assert_eq!(port_of(&parsed, Some("9001")), Ok(9001));
        // And with neither, the platform's own port.
        assert_eq!(port_of(&parsed, None), Ok(8090));
    }

    #[test]
    fn a_port_that_is_not_a_port_is_refused() {
        let parsed = parse_args(
            &[String::from("--port"), String::from("zero")],
            &["port"],
            &[],
        );
        assert!(port_of(&parsed, None).is_err(), "the flag is refused");
        let parsed = parse_args(&[], &["port"], &[]);
        assert!(
            port_of(&parsed, Some("zero")).is_err(),
            "the environment is refused"
        );
        // And a port of zero is refused: it means "any free one", and a
        // server that answers where nobody knows is not reachable.
        let parsed = parse_args(&[String::from("--port"), String::from("0")], &["port"], &[]);
        assert!(port_of(&parsed, None).is_err(), "zero is not a port");
        assert!(port_of(&parsed, Some("0")).is_err(), "zero is not a port");
    }
}

fn platform_or_exit(parsed: &Parsed) -> Option<Platform> {
    match Catalog::open(parsed) {
        Ok(catalog) => match catalog.load() {
            Ok(p) => Some(p),
            Err(code) => {
                let _ = code;
                None
            }
        },
        Err(code) => {
            let _ = code;
            None
        }
    }
}

fn save_or_exit(parsed: &Parsed, platform: &Platform) -> Option<()> {
    match Catalog::open(parsed) {
        Ok(catalog) => match catalog.save(platform) {
            Ok(()) => Some(()),
            Err(code) => {
                let _ = code;
                None
            }
        },
        Err(code) => {
            let _ = code;
            None
        }
    }
}

/// The database an app is to have, from the command line.
///
/// `--provider` says which cloud it is — turso, d1, neon, tidb or
/// planetscale — and `--database` says where it is. With a cloud named,
/// the engine follows the cloud: a Neon database is PostgreSQL, a TiDB
/// one is MySQL, and the URL is only the connection string.
///
/// Without a cloud named, the URL says what it can: a `libsql://` URL is
/// libSQL, a `postgres://` URL is PostgreSQL. A URL that says nothing —
/// an `http://` service, a host that looks like nothing in particular —
/// is refused, because there is no safe guess to make about it.
fn database_from_options(parsed: &Parsed) -> Result<Option<crate::config::DatabaseConfig>, String> {
    let url = parsed
        .get("database")
        .map(str::trim)
        .filter(|u| !u.is_empty());
    let provider = match parsed
        .get("provider")
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        Some(name) => Some(crate::config::DbProvider::parse(name).ok_or_else(|| {
            format!(
                "unknown provider {name:?}; expected one of {}",
                crate::config::DbProvider::all_names().join(", ")
            )
        })?),
        None => None,
    };
    if url.is_none() && provider.is_none() {
        return Ok(None);
    }
    let Some(url) = url else {
        return Err("--provider needs a --database URL to go with it".to_string());
    };
    let kind = match provider {
        Some(p) => p.kind(),
        None => crate::config::DatabaseConfig::kind_from_url(url).ok_or_else(|| {
            format!(
                "the URL {url:?} names no engine; say which cloud it is with --provider {}, or use a provider URL (libsql://, d1://, postgres://, mysql://)",
                crate::config::DbProvider::all_names().join("|")
            )
        })?,
    };
    Ok(Some(crate::config::DatabaseConfig {
        kind,
        raw_type: kind.as_str().to_string(),
        url: Some(url.to_string()),
        token: parsed
            .get("database-token")
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_string),
        provider,
    }))
}

fn app_new(rest: &[String]) -> u8 {
    let parsed = parse_args(
        rest,
        &[
            "data",
            "url",
            "token",
            "database",
            "database-token",
            "provider",
            "db-url",
            "db-token",
            "db-provider",
        ],
        &[],
    );
    if let Some(e) = parsed.error {
        eprintln!("nanobase app new: {e}");
        return 2;
    }
    let Some(name) = parsed.first().map(str::to_string) else {
        eprintln!("nanobase app new: an app name is required\n");
        eprintln!("example: nanobase app new todos");
        return 2;
    };
    if let Some(problem) = crate::config::check_app_name(&name) {
        eprintln!("nanobase app new: app name {problem}");
        return 1;
    }
    // The database, when the command names one.
    let database = match database_from_options(&parsed) {
        Ok(database) => database,
        Err(e) => {
            eprintln!("nanobase app new: {e}");
            return 2;
        }
    };
    if let Some(client) = api_client(&parsed) {
        // The platform makes the app; the command only asks and prints.
        let mut body = mosql::Object::new();
        body.set("name", Value::str(name.clone()));
        if let Some(database) = &database {
            // A full document, so the platform sees the cloud as well
            // as the engine and the URL.
            let mut app = mosql::Object::new();
            app.set("name", Value::str(name.clone()));
            app.set("type", Value::str("remote"));
            body.set("app", Value::Object(app));
            let mut config = mosql::Object::new();
            config.set("database", database.to_value());
            body.set("config", Value::Object(config));
        }
        let value = match client.request("POST", "/api/apps", Some(&Value::Object(body))) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("nanobase: {e}");
                return 1;
            }
        };
        let Some(view) = AppView::from_value(&value) else {
            eprintln!("nanobase: the platform sent an app this command cannot read");
            return 1;
        };
        println!("Created {}", view.name);
        println!("  id:        {}", view.id);
        println!("  created:   {}", view.created_at);
        println!("  database:  {}", view.database);
        return 0;
    }
    let service = match service_or_exit(&parsed) {
        Some(svc) => svc,
        None => return 1,
    };
    if service.platform().map(|p| p.needs_setup()).unwrap_or(false) {
        eprintln!("nanobase: this platform has no owner yet; run `nanobase init` first.");
        return 1;
    }
    let mut doc = AppDoc::empty(name);
    if let Some(database) = database {
        doc.config.database = database;
        // The rows live in someone else's database, so the app is a
        // remote one.
        doc.app.app_type = crate::config::AppType::Remote;
    }
    // What the app's rows are in, said before the document is moved.
    let engine = doc.config.database.raw_type.clone();
    let cloud = doc.config.database.provider_name().map(str::to_string);
    let record = match service.create(doc) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("nanobase: {e}");
            return 1;
        }
    };
    let id = record
        .get("id")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    let name = record
        .get("doc")
        .and_then(|d| d.get("app"))
        .and_then(|a| a.get("name"))
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    let created = record
        .get("createdAt")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    println!("Created {name}");
    println!("  id:        {id}");
    println!("  created:   {created}");
    let root = Catalog::open(&parsed)
        .ok()
        .and_then(|catalog| catalog.root());
    if let Some(root) = root {
        println!("  data:      {}", root.join("apps").join(&id).display());
    }
    match cloud {
        Some(cloud) => println!("  database:  {engine} ({cloud})"),
        None => println!("  database:  {engine} (default — edit the document to change it)"),
    }
    0
}

fn app_import(rest: &[String]) -> u8 {
    let parsed = parse_args(
        rest,
        &["data", "url", "token", "db-url", "db-provider", "db-token"],
        &[],
    );
    if let Some(e) = parsed.error {
        eprintln!("nanobase app import: {e}");
        return 2;
    }
    let Some(path) = parsed.first().map(str::to_string) else {
        eprintln!("nanobase app import: a file path is required\n");
        eprintln!("example: nanobase app import todos.json");
        return 2;
    };
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("nanobase: cannot read {path}: {e}");
            return 1;
        }
    };
    let secrets = Secrets::from_env();
    let doc = match AppDoc::load(&text, &secrets) {
        Ok(d) => d,
        Err(e) => return report_config(&e),
    };
    if let Some(client) = api_client(&parsed) {
        // The platform holds the apps; the document goes to it whole.
        let value = match client.request("POST", "/api/apps", Some(&doc.to_value())) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("nanobase: {e}");
                return 1;
            }
        };
        let id = value.get("id").and_then(|v| v.as_str()).unwrap_or_default();
        println!("Imported {}", doc.app.name);
        println!("  id: {id}");
        return 0;
    }
    let mut platform = match platform_or_exit(&parsed) {
        Some(p) => p,
        None => return 1,
    };
    if platform.needs_setup() {
        eprintln!("nanobase: this platform has no owner yet; run `nanobase init` first.");
        return 1;
    }
    // Importing over an app of the same name replaces it: that is what a user
    // with an edited export means, and creating a second app called the same
    // thing would be the surprise.
    if let Some(existing) = platform.app_by_name(&doc.app.name) {
        let id = existing.id.clone();
        let name = doc.app.name.clone();
        if let Err(e) = platform.replace_app(&id, doc) {
            eprintln!("nanobase: {e}");
            return 1;
        }
        if save_or_exit(&parsed, &platform).is_none() {
            return 1;
        }
        println!("Updated {name} ({id})");
        return 0;
    }
    let (name, id) = match platform.create_app(doc, now_secs()) {
        Ok(app) => (app.doc.app.name.clone(), app.id.clone()),
        Err(e) => {
            eprintln!("nanobase: {e}");
            return 1;
        }
    };
    if save_or_exit(&parsed, &platform).is_none() {
        return 1;
    }
    println!("Imported {name}");
    println!("  id: {id}");
    0
}

/// The rows of an app's collection.
///
/// The same operation whether the platform is reached through its API or
/// opened directly, so a script and the platform agree.
fn app_rows(rest: &[String]) -> u8 {
    let parsed = parse_args(
        rest,
        &[
            "data",
            "url",
            "token",
            "filter",
            "limit",
            "offset",
            "db-url",
            "db-provider",
            "db-token",
        ],
        &[],
    );
    if let Some(e) = parsed.error {
        eprintln!("nanobase app rows: {e}");
        return 2;
    }
    let (Some(app), Some(collection)) = (parsed.first(), parsed.second()) else {
        eprintln!("nanobase app rows: an app and a collection are required");
        return 2;
    };
    let filter = match filter_of(&parsed) {
        Ok(filter) => filter,
        Err(e) => {
            eprintln!("nanobase app rows: {e}");
            return 2;
        }
    };
    let rows = if let Some(client) = api_client(&parsed) {
        let mut path = format!("/api/apps/{app}/db/{collection}");
        let query = query_string(&parsed, &filter);
        if !query.is_empty() {
            path.push('?');
            path.push_str(&query);
        }
        match client.request("GET", &path, None) {
            Ok(value) => match value.get("items").and_then(|v| v.as_array()) {
                Some(items) => items.clone(),
                None => Vec::new(),
            },
            Err(e) => {
                eprintln!("nanobase: {e}");
                return 1;
            }
        }
    } else {
        let Some(service) = service_or_exit(&parsed) else {
            return 1;
        };
        match service.find_rows(
            app,
            collection,
            &filter,
            limit_of(&parsed),
            offset_of(&parsed),
        ) {
            Ok(rows) => rows,
            Err(e) => {
                eprintln!("nanobase: {e}");
                return 1;
            }
        }
    };
    if rows.is_empty() {
        println!("no rows");
        return 0;
    }
    for row in &rows {
        println!("{}", mosql::to_json(row));
    }
    0
}

/// Put a row in an app's collection.
fn app_insert(rest: &[String]) -> u8 {
    let parsed = parse_args(
        rest,
        &[
            "data",
            "url",
            "token",
            "json",
            "db-url",
            "db-provider",
            "db-token",
        ],
        &[],
    );
    if let Some(e) = parsed.error {
        eprintln!("nanobase app insert: {e}");
        return 2;
    }
    let (Some(app), Some(collection)) = (parsed.first(), parsed.second()) else {
        eprintln!("nanobase app insert: an app and a collection are required");
        return 2;
    };
    let Some(text) = parsed.get("json") else {
        eprintln!("nanobase app insert: --json is required");
        return 2;
    };
    let row = match mosql::parse_json(text) {
        Ok(row) => row,
        Err(e) => {
            eprintln!("nanobase app insert: --json is not JSON: {e}");
            return 2;
        }
    };
    let inserted = if let Some(client) = api_client(&parsed) {
        let mut body = mosql::Object::new();
        body.set("row", row);
        match client.request(
            "POST",
            &format!("/api/apps/{app}/db/{collection}"),
            Some(&Value::Object(body)),
        ) {
            Ok(value) => value,
            Err(e) => {
                eprintln!("nanobase: {e}");
                return 1;
            }
        }
    } else {
        let Some(service) = service_or_exit(&parsed) else {
            return 1;
        };
        match service.insert_row(app, collection, &row) {
            Ok(row) => row,
            Err(e) => {
                eprintln!("nanobase: {e}");
                return 1;
            }
        }
    };
    println!("{}", mosql::to_json(&inserted));
    0
}

/// Change the rows of an app's collection that match a filter.
fn app_update(rest: &[String]) -> u8 {
    let parsed = parse_args(
        rest,
        &[
            "data",
            "url",
            "token",
            "filter",
            "json",
            "db-url",
            "db-provider",
            "db-token",
        ],
        &[],
    );
    if let Some(e) = parsed.error {
        eprintln!("nanobase app update: {e}");
        return 2;
    }
    let (Some(app), Some(collection)) = (parsed.first(), parsed.second()) else {
        eprintln!("nanobase app update: an app and a collection are required");
        return 2;
    };
    let Some(text) = parsed.get("json") else {
        eprintln!("nanobase app update: --json is required");
        return 2;
    };
    let changes = match mosql::parse_json(text) {
        Ok(changes) => changes,
        Err(e) => {
            eprintln!("nanobase app update: --json is not JSON: {e}");
            return 2;
        }
    };
    let filter = match filter_of(&parsed) {
        Ok(filter) => filter,
        Err(e) => {
            eprintln!("nanobase app update: {e}");
            return 2;
        }
    };
    let updated = if let Some(client) = api_client(&parsed) {
        let mut body = mosql::Object::new();
        body.set("filter", filter);
        body.set("changes", changes);
        match client.request(
            "PATCH",
            &format!("/api/apps/{app}/db/{collection}"),
            Some(&Value::Object(body)),
        ) {
            Ok(value) => value,
            Err(e) => {
                eprintln!("nanobase: {e}");
                return 1;
            }
        }
    } else {
        let Some(service) = service_or_exit(&parsed) else {
            return 1;
        };
        match service.update_row(app, collection, &filter, &changes) {
            Ok(row) => row,
            Err(e) => {
                eprintln!("nanobase: {e}");
                return 1;
            }
        }
    };
    println!("{}", mosql::to_json(&updated));
    0
}

/// Take the rows of an app's collection that match a filter out.
fn app_delete_rows(rest: &[String]) -> u8 {
    let parsed = parse_args(
        rest,
        &[
            "data",
            "url",
            "token",
            "filter",
            "db-url",
            "db-provider",
            "db-token",
        ],
        &[],
    );
    if let Some(e) = parsed.error {
        eprintln!("nanobase app delete-rows: {e}");
        return 2;
    }
    let (Some(app), Some(collection)) = (parsed.first(), parsed.second()) else {
        eprintln!("nanobase app delete-rows: an app and a collection are required");
        return 2;
    };
    let filter = match filter_of(&parsed) {
        Ok(filter) => filter,
        Err(e) => {
            eprintln!("nanobase app delete-rows: {e}");
            return 2;
        }
    };
    let removed = if let Some(client) = api_client(&parsed) {
        let mut path = format!("/api/apps/{app}/db/{collection}");
        let query = query_string(&parsed, &filter);
        if !query.is_empty() {
            path.push('?');
            path.push_str(&query);
        }
        match client.request("DELETE", &path, None) {
            Ok(value) => value.get("removed").and_then(|v| v.as_f64()).unwrap_or(0.0) as u64,
            Err(e) => {
                eprintln!("nanobase: {e}");
                return 1;
            }
        }
    } else {
        let Some(service) = service_or_exit(&parsed) else {
            return 1;
        };
        match service.remove_rows(app, collection, &filter) {
            Ok(removed) => removed,
            Err(e) => {
                eprintln!("nanobase: {e}");
                return 1;
            }
        }
    };
    println!("{removed} row(s) removed");
    0
}

/// The filter a command asks for.
fn filter_of(parsed: &Parsed) -> Result<Value, String> {
    match parsed.get("filter") {
        None => Ok(Value::Object(mosql::Object::new())),
        Some(text) => mosql::parse_json(text).map_err(|e| format!("--filter is not JSON: {e}")),
    }
}

/// The query string a request carries: the filter, the limit, the offset.
fn query_string(parsed: &Parsed, filter: &Value) -> String {
    let mut parts: Vec<String> = Vec::new();
    let filter_text = mosql::to_json(filter);
    if filter_text != "{}" {
        parts.push(format!(
            "filter={}",
            crate::http::percent_encode(&filter_text)
        ));
    }
    if let Some(limit) = parsed.get("limit") {
        parts.push(format!("limit={}", crate::http::percent_encode(limit)));
    }
    if let Some(offset) = parsed.get("offset") {
        parts.push(format!("offset={}", crate::http::percent_encode(offset)));
    }
    parts.join("&")
}

/// A number a command asked for.
fn limit_of(parsed: &Parsed) -> Option<u64> {
    parsed.get("limit").and_then(|v| v.parse().ok())
}

/// A number a command asked for.
fn offset_of(parsed: &Parsed) -> Option<u64> {
    parsed.get("offset").and_then(|v| v.parse().ok())
}

fn app_list(rest: &[String]) -> u8 {
    let parsed = parse_args(
        rest,
        &["data", "url", "token", "db-url", "db-provider", "db-token"],
        &[],
    );
    if let Some(e) = parsed.error {
        eprintln!("nanobase app list: {e}");
        return 2;
    }
    let mut views: Vec<AppView> = Vec::new();
    if let Some(client) = api_client(&parsed) {
        let value = match client.request("GET", "/api/apps", None) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("nanobase: {e}");
                return 1;
            }
        };
        if let Some(items) = value.get("items").and_then(|v| v.as_array()) {
            for item in items {
                if let Some(view) = AppView::from_value(item) {
                    views.push(view);
                }
            }
        }
    } else {
        let platform = match platform_or_exit(&parsed) {
            Some(p) => p,
            None => return 1,
        };
        for name in platform.app_names() {
            if let Some(app) = platform.app_by_name(name) {
                views.push(AppView::of(app));
            }
        }
    }
    if views.is_empty() {
        println!("no apps yet — `nanobase app new <name>` creates one");
        return 0;
    }
    println!("NAME                           ID                       TYPE       DATABASE");
    for view in &views {
        println!(
            "{:<30} {:<24} {:<10} {}",
            view.name, view.id, view.app_type, view.database
        );
    }
    0
}

fn app_show(rest: &[String]) -> u8 {
    let parsed = parse_args(
        rest,
        &["data", "url", "token", "db-url", "db-provider", "db-token"],
        &[],
    );
    if let Some(e) = parsed.error {
        eprintln!("nanobase app show: {e}");
        return 2;
    }
    let Some(key) = parsed.first().map(str::to_string) else {
        eprintln!("nanobase app show: an app id or name is required");
        return 2;
    };
    if let Some(client) = api_client(&parsed) {
        let value = match client.request("GET", &format!("/api/apps/{key}"), None) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("nanobase: {e}");
                return 1;
            }
        };
        let Some(view) = AppView::from_value(&value) else {
            eprintln!("nanobase: the platform sent an app this command cannot read");
            return 1;
        };
        print_app(&view, None);
        return 0;
    }
    let platform = match platform_or_exit(&parsed) {
        Some(p) => p,
        None => return 1,
    };
    let Some(app) = platform.find_app(&key) else {
        eprintln!("nanobase: no app for {key:?}");
        return 1;
    };
    let view = AppView::of(app);
    let root = Catalog::open(&parsed).ok().and_then(|c| c.root());
    print_app(
        &view,
        root.as_ref().map(|root| root.join("apps")).as_deref(),
    );
    0
}

fn app_export(rest: &[String]) -> u8 {
    // The secrets are out unless they are asked for: an export is a
    // document somebody else reads, and a document with the database
    // password in it is not a document anybody else should have.
    let parsed = parse_args(
        rest,
        &[
            "out",
            "data",
            "url",
            "token",
            "db-url",
            "db-provider",
            "db-token",
        ],
        &["with-secrets"],
    );
    if let Some(e) = parsed.error {
        eprintln!("nanobase app export: {e}");
        return 2;
    }
    let Some(key) = parsed.first().map(str::to_string) else {
        eprintln!("nanobase app export: an app id or name is required");
        return 2;
    };
    let doc = if let Some(client) = api_client(&parsed) {
        // The platform hands the document out without its secrets; the
        // owner may ask for them, and this is the owner asking.
        let path = if parsed.has("with-secrets") {
            format!("/api/apps/{key}?includeSecrets=true")
        } else {
            format!("/api/apps/{key}")
        };
        let value = match client.request("GET", &path, None) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("nanobase: {e}");
                return 1;
            }
        };
        match AppView::from_value(&value) {
            Some(view) => view.doc,
            None => {
                eprintln!("nanobase: the platform sent an app this command cannot read");
                return 1;
            }
        }
    } else {
        let platform = match platform_or_exit(&parsed) {
            Some(p) => p,
            None => return 1,
        };
        let Some(app) = platform.find_app(&key) else {
            eprintln!("nanobase: no app for {key:?}");
            return 1;
        };
        app.doc.clone()
    };
    let body = if parsed.has("with-secrets") {
        doc.to_json_pretty()
    } else {
        doc.to_json_pretty_redacted()
    };
    write_out(parsed.get("out"), &body)
}

fn app_rename(rest: &[String]) -> u8 {
    let parsed = parse_args(
        rest,
        &["data", "url", "token", "db-url", "db-provider", "db-token"],
        &[],
    );
    if let Some(e) = parsed.error {
        eprintln!("nanobase app rename: {e}");
        return 2;
    }
    let (Some(key), Some(new_name)) = (
        parsed.first().map(str::to_string),
        parsed.second().map(str::to_string),
    ) else {
        eprintln!("nanobase app rename: needs an app and a new name\n");
        eprintln!("example: nanobase app rename todos todo-list");
        return 2;
    };
    if let Some(client) = api_client(&parsed) {
        let mut app = mosql::Object::new();
        app.set("name", Value::str(new_name.clone()));
        let mut body = mosql::Object::new();
        body.set("app", Value::Object(app));
        let value = match client.request(
            "PATCH",
            &format!("/api/apps/{key}"),
            Some(&Value::Object(body)),
        ) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("nanobase: {e}");
                return 1;
            }
        };
        let id = value.get("id").and_then(|v| v.as_str()).unwrap_or_default();
        println!("Renamed to {new_name} ({id})");
        return 0;
    }
    let mut platform = match platform_or_exit(&parsed) {
        Some(p) => p,
        None => return 1,
    };
    let id = match platform.rename_app(&key, &new_name) {
        Ok(app) => app.id.clone(),
        Err(e) => {
            eprintln!("nanobase: {e}");
            return 1;
        }
    };
    if save_or_exit(&parsed, &platform).is_none() {
        return 1;
    }
    println!("Renamed to {new_name} ({id})");
    0
}

fn app_clone(rest: &[String]) -> u8 {
    let parsed = parse_args(
        rest,
        &[
            "data",
            "url",
            "token",
            "db-url",
            "db-provider",
            "db-token",
            "database",
            "database-token",
            "provider",
        ],
        &["copy-data", "share-database", "inherit-credentials"],
    );
    if let Some(e) = parsed.error {
        eprintln!("nanobase app clone: {e}");
        return 2;
    }
    let (Some(key), Some(new_name)) = (
        parsed.first().map(str::to_string),
        parsed.second().map(str::to_string),
    ) else {
        eprintln!("nanobase app clone: needs an app and a new name\n");
        eprintln!("example: nanobase app clone todos todos-staging");
        return 2;
    };
    // What happens to the rows. The default is that they do not come:
    // a clone that quietly shared a live database would be a way to
    // write to production by accident.
    let data = if parsed.has("share-database") {
        crate::clone::CloneData::Share
    } else if parsed.has("copy-data") {
        crate::clone::CloneData::Copy
    } else {
        crate::clone::CloneData::Omit
    };
    // Which cloud the clone's own database is in, when the command says.
    let provider = match parsed
        .get("provider")
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        Some(name) => match crate::config::DbProvider::parse(name) {
            Some(p) => Some(p),
            None => {
                eprintln!(
                    "nanobase app clone: unknown provider {name:?}; expected one of {}",
                    crate::config::DbProvider::all_names().join(", ")
                );
                return 2;
            }
        },
        None => None,
    };
    let request = crate::clone::CloneRequest {
        name: new_name.clone(),
        data,
        database: parsed.get("database").map(str::to_string),
        token: parsed.get("database-token").map(str::to_string),
        provider,
        // The credentials: the clone has a signing secret of its own,
        // and it does not carry the source's bucket keys or its OAuth
        // client's secret, unless the operator says it should.
        inherit_credentials: parsed.has("inherit-credentials"),
    };
    if let Some(client) = api_client(&parsed) {
        let mut body = mosql::Object::new();
        body.set("name", Value::str(new_name.clone()));
        body.set("data", Value::str(data.as_str()));
        if let Some(url) = request.database.as_deref() {
            body.set("database", Value::str(url));
        }
        if let Some(token) = request.token.as_deref() {
            body.set("token", Value::str(token));
        }
        if let Some(provider) = request.provider {
            body.set("provider", Value::str(provider.as_str()));
        }
        if request.inherit_credentials {
            body.set("inheritCredentials", Value::Bool(true));
        }
        let value = match client.request(
            "POST",
            &format!("/api/apps/{key}/clone"),
            Some(&Value::Object(body)),
        ) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("nanobase: {e}");
                return 1;
            }
        };
        let mut out = std::io::stdout();
        print_clone_summary(&value, &mut out);
        return 0;
    }
    let service = match service_or_exit(&parsed) {
        Some(service) => service,
        None => return 1,
    };
    let summary = match service.clone_app(&key, &request) {
        Ok(summary) => summary,
        Err(e) => {
            eprintln!("nanobase: {e}");
            return 1;
        }
    };
    let mut out = std::io::stdout();
    print_clone_summary(&summary.to_value(), &mut out);
    0
}

/// What a clone did, in words.
///
/// The last line is the one that matters: whether the clone's rows live
/// in a database of their own, in the source's database, or nowhere yet.
fn print_clone_summary(summary: &Value, out: &mut dyn Write) {
    let id = summary.get("id").and_then(|v| v.as_str()).unwrap_or("");
    let name = summary.get("name").and_then(|v| v.as_str()).unwrap_or("");
    let rows = summary
        .get("rowsCopied")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0) as usize;
    let shares = summary
        .get("sharesDatabase")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let has = summary
        .get("hasDatabase")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let inherits = summary
        .get("inheritsCredentials")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let _ = writeln!(out, "Cloned to {name} ({id})");
    if shares {
        let _ = writeln!(out, "  the clone and the source share one database");
    } else if rows > 0 {
        let _ = writeln!(out, "  copied {rows} row(s) into the clone's own database");
    } else {
        let _ = writeln!(
            out,
            "  configuration and schema only; the rows were not copied"
        );
    }
    if inherits {
        let _ = writeln!(out, "  the clone keeps the source's credentials");
    } else {
        let _ = writeln!(
            out,
            "  the clone has a signing secret of its own; the source's"
        );
        let _ = writeln!(
            out,
            "    keys, bucket and OAuth client were not carried over"
        );
    }
    if !has {
        let _ = writeln!(out, "  the clone has no database yet; give it one with");
        let _ = writeln!(out, "    nanobase app update {name} --database URL");
    }
}

fn app_remove(rest: &[String]) -> u8 {
    let parsed = parse_args(
        rest,
        &[
            "confirm",
            "data",
            "url",
            "token",
            "db-url",
            "db-provider",
            "db-token",
        ],
        &[],
    );
    if let Some(e) = parsed.error {
        eprintln!("nanobase app remove: {e}");
        return 2;
    }
    let Some(key) = parsed.first().map(str::to_string) else {
        eprintln!("nanobase app remove: an app id or name is required");
        return 2;
    };
    let confirm = parsed.get("confirm").unwrap_or_default().to_string();
    if let Some(client) = api_client(&parsed) {
        let mut body = mosql::Object::new();
        body.set("confirm", Value::str(confirm.clone()));
        let value = match client.request(
            "DELETE",
            &format!("/api/apps/{key}"),
            Some(&Value::Object(body)),
        ) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("nanobase: {e}");
                return 1;
            }
        };
        let id = value.get("id").and_then(|v| v.as_str()).unwrap_or_default();
        let name = AppView::from_value(&value)
            .map(|v| v.name)
            .unwrap_or_else(|| key.clone());
        println!("Deleted {name} ({id})");
        println!("  the app's data directory was left in place");
        return 0;
    }
    let service = match service_or_exit(&parsed) {
        Some(svc) => svc,
        None => return 1,
    };
    let removed = match service.remove(&key, &confirm) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("nanobase: {e}");
            return 1;
        }
    };
    let id = removed
        .get("id")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    let name = removed
        .get("doc")
        .and_then(|d| d.get("app"))
        .and_then(|a| a.get("name"))
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    println!("Deleted {name} ({id})");
    println!("  the app's data directory was left in place:");
    let root = Catalog::open(&parsed)
        .ok()
        .and_then(|catalog| catalog.root());
    if let Some(root) = root {
        println!("  {}", root.join("apps").join(&id).display());
    }
    0
}
