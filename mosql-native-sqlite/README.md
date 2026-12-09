# mosql-native-sqlite

The authentication engine as a native server, over **SQLite**.

This is the [`mosql-native`](../mosql-native) core with one driver
underneath: [`rusqlite`](https://crates.io/crates/rusqlite), with SQLite
compiled from source, so the binary carries no shared library to find.

## Running it

```sh
export MOSQL_DATABASE_URL='sqlite://./auth.db'
export BETTER_AUTH_SECRET='a secret of at least thirty-two characters'
export BETTER_AUTH_URL='http://localhost:8787'
mosql-native-sqlite
```

The command line knows three things besides that:

```text
mosql-native-sqlite --check      # is the database there?
mosql-native-sqlite --migrate    # make the tables, and stop
mosql-native-sqlite --help
```

`MOSQL_DATABASE_URL` is the file the database lives in, or `:memory:`
for one that does not. The tables are made when the server starts, so
nothing has to be run first.

## The driver

SQLite is a library, not a server: every call into it blocks the thread
that makes it. So the calls are made on the runtime's blocking pool,
and the connections are kept in a small pool of their own — one
connection per worker, each with its own cache of prepared statements
— with the database in WAL mode, so a reader does not wait for a writer.

An in-memory database belongs to the connection that opened it, so the
pool keeps exactly one connection for it: a pool of connections would
be a pool of *different* databases, each with its own half of the data.

## The tests

`tests/engine.rs` runs the whole thing against a real SQLite file: the
tables are made, a person signs up, signs in, and the session that
comes back is the one the database holds. A wrong password is refused,
the rows are read back with plain SQL, and eight sign-ups are served at
once.

## Licence

ISC, as the rest of the repository.
