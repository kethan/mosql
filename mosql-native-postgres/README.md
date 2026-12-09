# mosql-native-postgres

The authentication engine as a native server, over **PostgreSQL**.

This is the [`mosql-native`](../mosql-native) core with one driver
underneath: [`tokio-postgres`](https://crates.io/crates/tokio-postgres)
for the wire protocol,
[`deadpool-postgres`](https://crates.io/crates/deadpool-postgres) for
the connections, and Rustls for the TLS — so the binary links no
OpenSSL.

## Running it

```sh
export MOSQL_DATABASE_URL='postgres://user:secret@localhost:5432/auth'
export BETTER_AUTH_SECRET='a secret of at least thirty-two characters'
export BETTER_AUTH_URL='http://localhost:8787'
mosql-native-postgres
```

The command line knows three things besides that:

```text
mosql-native-postgres --check      # is the database there?
mosql-native-postgres --migrate    # make the tables, and stop
mosql-native-postgres --help
```

`MOSQL_DATABASE_POOL` says how many connections are kept open; the
default is eight. The `sslmode` in the URL is honoured, and without
one TLS is preferred: the server is asked for it, and a server that
does not offer it is still reached.

## The driver

The statements are prepared before they are run, because the answer
says whether the statement reads rows or changes them, and the two are
run differently. The parameters are typed, so PostgreSQL reads a null
as the type it was sent as.

## The tests

`tests/container.rs` runs the whole thing against a real PostgreSQL: a
container started by Testcontainers, reached over the wire by the very
driver the binary uses. Nothing is stubbed — the tables are made by the
engine's own schema, and the statements are the ones the engine
writes.

The test needs Docker. Where there is none it says so and stops,
rather than failing for a reason that has nothing to do with the code.

## Licence

ISC, as the rest of the repository.
