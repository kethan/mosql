# mosql-native-mysql

The authentication engine as a native server, over **MySQL** — and over
**MariaDB**, which speaks the same wire protocol.

This is the [`mosql-native`](../mosql-native) core with one driver
underneath: [`mysql_async`](https://crates.io/crates/mysql_async) for the
protocol, with Rustls for the TLS and a pure-Rust `flate2` for the
compression — so the binary links no OpenSSL and no system zlib.

## Running it

```sh
export MOSQL_DATABASE_URL='mysql://user:secret@localhost:3306/auth'
export BETTER_AUTH_SECRET='a secret of at least thirty-two characters'
export BETTER_AUTH_URL='http://localhost:8787'
mosql-native-mysql
```

The command line knows three things besides that:

```text
mosql-native-mysql --check      # is the database there?
mosql-native-mysql --migrate    # make the tables, and stop
mosql-native-mysql --help
```

`MOSQL_DATABASE_POOL` says how many connections are kept open; the
default is eight. A URL that asks for TLS gets it; one that does not is
made in the clear, which is what a local server wants.

## The driver

The values travel positionally, and the answer says how many rows the
statement changed and what id it generated — the two the engine needs
after an insert.

## The tests

`tests/container.rs` runs the whole thing twice: against a real MySQL
and against a real MariaDB, each a container started by Testcontainers
and reached over the wire by the very driver the binary uses. Nothing
is stubbed — the tables are made by the engine's own schema, and the
statements are the ones the engine writes.

The test needs Docker. Where there is none it says so and stops,
rather than failing for a reason that has nothing to do with the code.

## Licence

ISC, as the rest of the repository.
