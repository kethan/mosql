//! The native engine over PostgreSQL.
//!
//! ```text
//! mosql-native-postgres
//! ```
//!
//! Everything is configuration by environment: `MOSQL_DATABASE_URL` (a
//! `postgres://` URL), `MOSQL_LISTEN`, `BETTER_AUTH_SECRET` and
//! `BETTER_AUTH_URL`. See the core's README.

use std::process::ExitCode;
use std::sync::Arc;

use mosql_native::Database;
use mosql_native_postgres::Postgres;

fn main() -> ExitCode {
    // Everything the program does is in the core: this variant supplies
    // the one thing the core cannot know, which is how to open a
    // PostgreSQL database.
    mosql_native::serve("mosql-native-postgres", |runtime, config| {
        runtime
            .block_on(Postgres::connect(&config.database_url, config.pool_size))
            .map(|database| Arc::new(database) as Arc<dyn Database>)
    })
}
