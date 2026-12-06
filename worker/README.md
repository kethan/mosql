# The authentication engine, as a Cloudflare Worker

The same engine the native binary runs — every route, the same SQL, the
same records — compiled to WebAssembly and deployed as a Worker.

Nothing here is a rewrite. [`better-auth-core`](../better-auth-core) is
the engine; this crate is the part that makes it run somewhere it has no
operating system.

```
worker/
  src/            the Rust half, compiled to WebAssembly
  js/index.js     the Worker script: the half that holds the bindings
  schema.sql      the database schema
  wrangler.toml   the bindings
  build.sh        build the module
  test.sh         the whole thing, end to end, locally
  verify.sh       the gate CI runs
```

## The three capabilities

A Worker has no environment of its own, so what it can do is decided by
what the deployment binds. The host reads the environment and tells the
engine which of three capabilities it has, and of what kind:

| capability | kinds | what the engine does |
| --- | --- | --- |
| database | `d1`, `sql` | hands the statement to the host, or speaks the provider's protocol itself |
| cache | `kv`, `redis`, `none` | asks for a key, or speaks RESP itself |
| blobs | `r2`, `s3`, `none` | asks the host for a body, and the host signs it if it is S3 |

The environment says which:

| the environment has | the engine gets |
| --- | --- |
| `DATABASE_URL` | a serverless database — `postgres://…` for Neon, `libsql://…` for Turso, `mysql://…` for TiDB Cloud or PlanetScale |
| a D1 binding (`DB`) | D1 |
| `REDIS_URL` | Redis, over a socket the host opens |
| a KV binding (`CACHE`) | KV |
| `S3_BUCKET` | S3, signed by the host |
| an R2 binding (`BUCKET`) | R2 |
| none of those | no cache, no bucket |

A capability that is not there is simply not used: the authentication
routes work exactly the same with or without a cache, and the blob routes
answer 404 when there is no bucket.

## Running it

```sh
./build.sh                                   # the module
wrangler d1 execute mosql-auth --local --file=schema.sql
wrangler dev --var AUTH_SECRET:... --var AUTH_BASE_URL:http://127.0.0.1:8787
```

Then sign up:

```sh
curl -X POST http://127.0.0.1:8787/api/auth/sign-up/email \
  -H 'content-type: application/json' \
  -d '{"email":"ada@example.com","password":"correct-horse-battery","name":"Ada"}'
```

`./test.sh` does all of that and checks the answers: a sign-up, a sign-in,
the session that comes back, a blob written and read, and a sign-out that
makes the session null.

For a deployment:

```sh
wrangler d1 create mosql-auth          # then put the id in wrangler.toml
wrangler kv namespace create mosql-auth-cache
wrangler r2 bucket create mosql-auth
wrangler d1 execute mosql-auth --remote --file=schema.sql
wrangler secret put AUTH_SECRET
wrangler secret put ALLOWED_ORIGINS     # comma-separated
wrangler deploy
```

A deployment that uses a serverless database instead of D1 needs no D1
binding at all: put the URL in `DATABASE_URL` and apply
[`schema.sql`](schema.sql) — or the schema the engine builds for that
dialect — to the database itself.

## How it works

A Worker is single-threaded, and the database is a promise. Rust cannot
await a JavaScript promise without a binding layer, and the binding layer
is not something this repository wants to carry — the engine is built
from in-repo crates on purpose.

So the engine does not await. It **asks**.

The engine's request handling is an ordinary Rust future. When it needs
the database it stops, and hands the host a question:

```json
{"kind": "query", "database": "DB",
 "sql": "SELECT * FROM \"user\" WHERE \"email\" = ? LIMIT 1",
 "params": ["ada@example.com"], "rows": true}
```

The Worker script runs the statement against D1, hands back the rows, and
the engine continues where it left off. The same conversation carries
outbound HTTP, the cache and the bucket.

That is the whole trick, and it is why the engine did not have to change:
the store is still `AuthStore`, the routes are still `async fn`, and the
SQL is still built by the same code the native store uses.

The module is imported at source phase:

```js
import wasmModule from "./mosql_worker.wasm";
```

The platform compiles it when the Worker is built and hands the script a
`WebAssembly.Module`. Compiling bytes at run time is forbidden by the
runtime, so this is the only way in.

### What the host provides

Two imports, and nothing else:

| import | what it is |
| --- | --- |
| `host_now_ms() -> f64` | milliseconds since the Unix epoch |
| `host_random(ptr: *mut u8, len: usize)` | fill the buffer with random bytes |

They are the clock and the randomness, which a Worker has no other way to
get. `worker/verify.sh` reads the module's import section and fails if it
asks for anything else — a Worker has no socket, no file and no clock of
its own, and a module that reached for one would fail at run time rather
than at build time.

## The database

`DbStore` is the eight operations of `AuthStore`, and it is the same
store the native binary uses with the same SQL. The difference is one
level down: how a statement is run.

**D1.** The host holds the binding, so the host runs the statement. The
engine hands over the SQL and the parameters and reads back the rows.

**A serverless database.** The engine speaks the provider's protocol
itself — libSQL's pipeline, Neon's `/sql`, TiDB's proxy, Vitess'
`Execute` — and asks the host to make one `fetch`. The URL says which
provider it is, and the driver is the same one the rest of the repository
uses, so there is one implementation of each protocol and not two.

The statements are written for the dialect the provider speaks: double
quotes and `$1`, `$2`, … on PostgreSQL, backticks and `?` on MySQL, `?`
on SQLite. The engine knows the dialect because the provider says so.

The rows come back in the same shape the native store reads them, and the
extra `data` column is expanded the same way, so a record is a record.

## The cache

With a cache bound, sessions are cached there, keyed by session id —
which is what every authenticated request looks a session up by.

The invalidation has to be exact, because a stale session is a revoked
session that still works. A write that names a session invalidates that
one; a write that does not — a bulk revocation by user, say — invalidates
every cached session, because it may have touched any of them. The TTL is
a minute, which is the shortest lifetime the cache accepts.

**KV** is the platform's own: the engine asks the host for a key, and the
host holds the namespace.

**Redis** the engine speaks itself — RESP, in Rust, where it can be
tested without a server — and the host supplies the socket. It uses
`SCAN` rather than `KEYS`, because `KEYS` blocks the server for as long
as it takes to walk every key, and a cache that can stall the database it
sits in front of is not a cache.

Without a cache the cache is not used at all, and every lookup goes to the
database.

## The bucket

With a bucket bound, `/api/blob/<key>` stores and serves bodies:

```sh
curl -X PUT http://127.0.0.1:8787/api/blob/notes/hello.txt \
  -H 'content-type: text/plain' -d 'hello from the worker'
curl http://127.0.0.1:8787/api/blob/notes/hello.txt
curl -X DELETE http://127.0.0.1:8787/api/blob/notes/hello.txt
```

**R2** is the platform's own, and the host holds the binding.

**S3** the host signs: the request is signed with Signature Version 4 in
the Worker script, where the credentials are, so they never reach the
WebAssembly module.

A body is bytes, and the line between the module and the host is JSON —
which is text. So the body travels as base64 in both directions, and a
byte that is not a character survives the trip unchanged.

Without a bucket the routes answer 404, and nothing else changes.

## The feature switch

The engine is the same crate in both deployments, and a feature decides
which half is compiled:

| | native | Worker |
| --- | --- | --- |
| database | local SQLite | D1, or a serverless provider |
| HTTP out | `std::net` and `curl` | `fetch` |
| clock | the operating system | `host_now_ms` |
| randomness | `/dev/urandom` | `host_random` |
| storage | a JSON file | nothing |

`better-auth-core`'s `native` feature carries the first four rows, and
the Worker build turns it off. That is what keeps the WebAssembly module
free of SQLite, of sockets, of subprocesses, of threads and of a clock of
its own: those parts are not compiled in, rather than compiled in and
avoided.

## Tests

* `worker/tests/protocol.rs` plays the part of the host and answers the
  engine's questions from a real SQLite database, so the statements the
  engine writes are checked against a real engine, and the rows it reads
  back are the rows it would read from D1.
* `worker/tests/capabilities.rs` checks the other side of the same
  conversation: with a serverless database bound, the engine speaks the
  provider's protocol itself, and the host carries a `fetch` rather than
  running a statement.
* `worker/src/redis.rs` tests the RESP client against a fake Redis, so
  the cache can be checked without a server.
* `worker/tests/schema.rs` checks `schema.sql` against the schema the
  engine expects, so the file and the engine cannot drift apart.
* `worker/test.sh` runs the whole deployment locally, through Wrangler,
  and checks the answers.
