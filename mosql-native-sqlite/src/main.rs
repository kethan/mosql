//! The native engine over SQLite.
//!
//! ```text
//! mosql-native-sqlite
//! ```
//!
//! Everything is configuration by environment: `MOSQL_DATABASE_URL`
//! (the SQLite file, or `:memory:`), `MOSQL_LISTEN`,
//! `BETTER_AUTH_SECRET` and `BETTER_AUTH_URL`. See the core's README.

use std::process::ExitCode;
use std::sync::Arc;

use mosql_native::Database;
use mosql_native_sqlite::Sqlite;

fn main() -> ExitCode {
    // Everything the program does is in the core: this variant supplies
    // the one thing the core cannot know, which is how to open a SQLite
    // database.
    mosql_native::serve("mosql-native-sqlite", |_runtime, config| {
        Sqlite::open(&config.database_url).map(|database| Arc::new(database) as Arc<dyn Database>)
    })
}
