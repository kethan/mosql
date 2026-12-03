# mosql-native

The authentication engine as a native server: **one common core**, and
**three database variants** that reuse it.

| crate | database | driver |
|---|---|---|
| [`mosql-native`](../mosql-native) | — the common core | — |
| [`mosql-native-sqlite`](../mosql-native-sqlite) | SQLite | `rusqlite` |
| [`mosql-native-postgres`](../mosql-native-postgres) | PostgreSQL | `tokio-postgres` |
| [`mosql-native-mysql`](../mosql-native-mysql) | MySQL | `mysql_async` |

The core holds the engine, the HTTP server, the blob store and the
configuration. It does **not** hold a database: it asks for one through
the `Database` trait, and the variant answers. That is the whole design —
the three servers are the same program with a different driver underneath,
and a driver's dependency never reaches the core.

## The same API as the Worker

The native server answers the same routes the Worker does: every route
in `better_auth_core::routes`, with a blob API beside them when a
directory of blobs was named. The statements are the same ones the Worker
writes, built by `better_auth_core::sql` for the dialect the driver
reports, so a deployment can move from a Worker to a server without
changing what is stored.

## Running it

Everything is configuration by environment:

| variable | meaning |
|---|---|
| `MOSQL_DATABASE_URL` | **Required.** The database. A path or `sqlite://…` for SQLite, a `postgres://…` URL for PostgreSQL, a `mysql://…` URL for MySQL. |
| `BETTER_AUTH_SECRET` | **Required.** The HS256 signing key, 32 characters or more. |
| `BETTER_AUTH_URL` | **Required.** The public origin, e.g. `https://app.example.com`. |
| `MOSQL_LISTEN` | The address to listen on. Default `0.0.0.0:8787`. |
| `BETTER_AUTH_TRUSTED_ORIGINS` | Comma-separated origins allowed for CORS and as redirect targets. |
| `MOSQL_BLOB_DIR` | A directory for the blob API. Without it, the blob routes answer 404. |
| `MOSQL_THREADS` | How many connections are served at once. Default: the machine's parallelism. |
| `MOSQL_DATABASE_POOL` | How many database connections are kept open. Default 8. |
| `RESEND_API_KEY` | The key of the mail provider. Without it there is no mailer, and the routes that would send mail say so. |
| `RESEND_FROM` | The address the mail comes from. Required with a key. |
| `RESEND_REPLY_TO` | The address a reply goes to, if there is one. |
| `RESEND_API` | Where the provider is. Default `https://api.resend.com`. |
| `BETTER_AUTH_REQUIRE_EMAIL_VERIFICATION` | `1` to refuse sign-in until the address is verified. |
| `BETTER_AUTH_DISABLE_ANONYMOUS` | `1` to turn anonymous sign-in off. |

```sh
export MOSQL_DATABASE_URL='sqlite://./auth.db'
export BETTER_AUTH_SECRET='a secret of at least thirty-two characters'
export BETTER_AUTH_URL='http://localhost:8787'
mosql-native-sqlite
```

The PostgreSQL and MySQL variants take the same environment, with their
own URL:

```sh
export MOSQL_DATABASE_URL='postgres://user:secret@localhost:5432/auth'
export MOSQL_DATABASE_URL='mysql://user:secret@localhost:3306/auth'
```

## What is where

```
mosql-native/
  src/database.rs   the trait the variants implement
  src/store.rs      the engine's store, over that trait
  src/server.rs     the routes, and the blob API
  src/blob.rs       the blob store: files on a disk
  src/config.rs     the environment
  src/cli.rs        the command line: --check, --migrate, and the rest
  src/lib.rs        run(): make the tables, build the engine, serve
```

The three variants are a page each: read the configuration, open the
database, hand it over.

## The tables

The schema is the engine's, built for the dialect the driver reports:
`user`, `session`, `account`, `verification` and `twoFactor`, with the
extra fields a record carries in one JSON column. The server makes the
tables when it starts, so nothing has to be run first.

## The tests

The suites are real, and they are the reason the drivers are written the
way they are:

- the SQLite suite runs the whole engine against a SQLite file — a
  sign-up, a sign-in, a session read back, a wrong password refused,
  and eight sign-ups served at once;
- the PostgreSQL and MySQL suites run it against a PostgreSQL, a MySQL
  and a MariaDB in containers, reached over the wire by the very driver
  the binary uses. Those suites need Docker; where there is none they
  say so and stop, rather than failing for a reason that has nothing to
  do with the code.

`./verify.sh` is the gate: formatting, clippy, the tests, and the
dependency list. Each stage can be run on its own — `./verify.sh
clippy` — so that CI can give each one its own step.

## Licence

ISC, as the rest of the repository.
