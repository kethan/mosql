# nanobase

A PocketBase-style backend platform that runs on your own database.

One binary. It keeps a platform database of **apps**, and each app brings its
own database, auth providers, storage bucket and permission rules. The runtime
API is per-app and flat: `/api/v1/{collection}`, with the app named by the
`x-nanobase-app` header rather than in the path. The versioned API has
three surfaces: `/api/v1/platform` for the owner of the installation,
`/api/v1/management` for one application, and `/api/v1` for the
application's own rows and files.

**A small, pinned dependency set.** JSON, the query builder, the in-memory
engine and permission evaluation come from [`mosql`](../rust) and
[`uflite`](../uflite). SQLite is compiled into the binary from the official
amalgamation in [`vendor/sqlite`](vendor/sqlite) (public domain, the same
copy `rusqlite` ships), with every optional feature omitted at the preprocessor
level — that is the lever a prebuilt library does not give. Building needs a C
compiler; that is the only tool beyond Rust itself.

Seven crates come from a registry, and every one of them is pinned in
[`Cargo.toml`](Cargo.toml): the six cryptographic primitives
(`sha2`, `hmac`, `pbkdf2`, `scrypt`, `argon2`, `aes-gcm`) and the HTTP request
parser (`httparse`). The primitives are there for a measured reason — the
hand-written SHA-256 this crate used to carry ran at 233 MB/s where the same
construction reaches 1.27 GB/s on a CPU with the SHA extensions, and Argon2id
turns a login from 417 ms into 20 ms — and the parser reads a request head in
a third of the time the hand-written one did. The JSON layer brings
`serde_json` along behind it. `verify.sh` writes the list down, so that adding
one of them is a deliberate act.

Release binary today: **~2.8 MB** (SQLite is ~0.9 MB of it, the console
~0.2 MB), against a 3 MB budget that [`verify.sh`](verify.sh) enforces.
The serverless edition is **~1.3 MB**: no SQLite, no listener, no local
file, and no console.

## The console

`nanobase serve` serves the platform's own web interface at `/`:

```
nanobase 0.1.0 serving on http://127.0.0.1:8090
  api:  http://127.0.0.1:8090/api
  ui:   http://127.0.0.1:8090/
```

It is five files compiled into the binary — `ui/index.html`,
`ui/console.css`, `ui/console.js`, `ui/pages.js` and `ui/app.js` — so
there is nothing to install and nothing to deploy beside the
executable. There is no framework and no build step: the console is
plain JavaScript that talks to the same HTTP API the command line talks
to, so anything it can do a script can do.

**The platform's own pages:**

| page | what it does |
| --- | --- |
| **Overview** | is the platform up, who is signed in, and how much it holds |
| **Apps** | the apps, searched by name or id, paged, with a card each |
| **New app** | creates an app and opens it |
| **Accounts** | the people who may sign in and manage the platform: make one, change the address or the password, remove one |
| **API keys** | make a key, limit it to an app and to what it may do, make it expire, and remove it |
| **Publishable keys** | the keys a browser may hold, and what they may read |
| **Events** | what the platform knows about happening |

**An application's own tabs**, sixteen of them, one for each thing the
platform can do to an app:

| tab | what it does |
| --- | --- |
| **Overview** | what the app is, as the platform sees it, and the collections it declares |
| **Database** | the engine, the URL and the token — with a **Test connection** button that tries the configuration before it is saved |
| **Storage** | the disk or the bucket the app's files live in |
| **Auth** | email and password, the identity providers, and the app's own signing secret |
| **Users** | the app's own people: make one, change the role or the password, remove one — and try the app's own sign-in and sign-up |
| **Collections** | the collections the app declares, and the columns of each |
| **Rows** | the rows, paged, with the ability to add, change and remove them |
| **Access** | the rules: permissions, an effect, and an optional condition |
| **CORS** | the origins allowed to read this app's answers, and the preflight cache |
| **Email** | the mail provider, and the fields that provider has |
| **Keys** | the app's API keys |
| **Publishable** | the app's publishable keys |
| **Methods** | the methods the app answers, and a way to call one |
| **Files** | the app's files: upload one, take one away |
| **Config** | the whole configuration as JSON, with **Validate**, **Plan**, **Check**, **Apply**, the history and the plans |
| **Clone** | a copy of the app: the rows omitted, copied or shared, and whether it inherits the source's credentials |

The console's own tests live in `nanobase/ui/console.test.mjs` and run
with `node --test`. They load the real page and the real scripts into a
small document of their own, sign in, and walk every page and every
tab: a page that throws throws there. `./verify.sh ui` runs them.

That document has no layout, so it cannot see how the console looks.
`nanobase/ui/browser-review.mjs` is the other half: a real Chromium, the
real page, every page and every tab walked, a screenshot of each, and
every console error and failed request collected.

```sh
npm install --no-save puppeteer-core
node nanobase/ui/browser-review.mjs
```

It starts a platform of its own on a port of its own, with a file of
its own — nothing it does touches an installation somebody else is
using. `CHROME_PATH` says which browser, and `BASE` says which platform
to walk instead of one of its own.

The review found what the document could not: the sign-in card stayed
on the page after the sign-in, because a rule that sets `display` beats
the browser's own `[hidden] { display: none }`, and the console was
drawn behind the card before one. The stylesheet now keeps the
attribute working, and a test keeps it working.

### API keys

A **session token** is a person. An **API key** is a program. The owner
makes a key for the thing that needs one, and the key can be limited:

| limit | what it does |
| --- | --- |
| a **name** | so the key can be found in a list six months later |
| its **app** | a key belongs to one app: it may only touch that app, and may only see that app in a list |
| a **scope** | `rows:read`, `rows:write`, `files:read`, `files:write`, `apps:read`, `apps:write`, `admin` |
| an **expiry** | the key stops working on its own |

```
nanobase key create todos --name "the deploy script" --scopes rows:read,rows:write --expires-in 30d
nanobase key list todos
nanobase key show todos key_djf2qK9rsqIK
nanobase key remove todos key_djf2qK9rsqIK
```

The key is shown once, when it is made. The platform keeps a hash of it,
so there is no second chance to read it — the same bargain as a
password, except that the hash is a fast SHA-256 rather than a slow
PBKDF2, because there is nothing to guess about 256 random bits.

The key itself lives in the app's own database, beside that app's rows,
and the platform keeps only a directory of which keys exist and which
app they belong to. A platform file that is read cannot be used to work
out anybody's key.

A key goes in a request like a token:

```
curl http://127.0.0.1:8090/api/apps/todos/db/todos -H "Authorization: Bearer nbk_…"
curl http://127.0.0.1:8090/api/apps/todos/db/todos -H "X-Nanobase-Key: nbk_…"
```

The console has the same thing on its **API keys** page.

### Publishable keys

A **session token** is a person. An **API key** is a program. A
**publishable key** is a *browser*: it is the one credential a page may
hold, because it is not a secret.

| | an API key | a publishable key |
| --- | --- | --- |
| the value | hashed, shown once | in the clear, shown again |
| the prefix | `nbk_…` | `nbk_pub_…` |
| what it may do | what its scopes say | read the rows, and nothing else |
| where it lives | the app's own rows | the app's own rows |

The value names the application it is for — `nbk_pub_app_…` — so the
platform knows which application to ask before it reads anything, and a
key made for one application is no use against another.

What a publishable key may read is what the application's own rules say
a `public` caller may read. A rule may name that role:

```json
{ "permissions": ["public:products:list"] }
```

It may not write, may not read the application's files, and may not
reach the platform's own surfaces at all: a key that is in the clear
must not be a key that can do anything, or putting it in a front end is
handing over the keys to the kingdom.

```
curl -X POST http://localhost:8090/api/v1/management/publishable-keys \
  -H 'x-nanobase-app: todos' -H 'authorization: Bearer …' \
  -H 'content-type: application/json' \
  -d '{"name":"the website"}'
```

The answer carries the key, and so does every answer after it: the key
is not a secret, so there is no second chance that it would have to be
shown once.

The command line has the same thing, and `create` prints the value and
nothing else — no "shown only once", and nothing to read around it, so
a script can take the value as it is:

```
nanobase pubkey create todos --name "the website"
nanobase pubkey list todos
nanobase pubkey show todos pk_djf2qK9rsqIK
nanobase pubkey remove todos pk_djf2qK9rsqIK
```

```
KEY=$(nanobase pubkey create todos --name "the website")
```

The console has a **Publishable keys** page beside its **API keys** one:
the key is made there, copied out of it, and revoked there.

### Security

Three things a browser needs and forgets, and the platform has all
three. None of them changes what a request *means* — a CORS header that
is missing changes nothing for `curl`, and a security header changes
nothing for any client at all.

**Security headers** are on every answer, the console's HTML included:
`Content-Security-Policy`, `X-Content-Type-Options: nosniff`,
`X-Frame-Options: DENY`, `Referrer-Policy: no-referrer`,
`Cross-Origin-Resource-Policy`, `Cross-Origin-Opener-Policy`,
`X-Permitted-Cross-Domain-Policies` and a `Permissions-Policy` that
turns the device APIs off. The content policy differs by what is being
answered: an API answer may load nothing at all, and the console may load
only its own script and stylesheet.

**CORS** is per origin, at two levels. The platform's list comes from
`--cors` or `NANOBASE_CORS_ORIGINS`; an app may have its own in
`config.cors`:

```json
{"enabled": true, "origins": ["http://localhost:3000"],
 "allowCredentials": false, "maxAge": 600}
```

An app with CORS of its own uses it; an app without one inherits the
platform's. An origin that is not on the list gets no
`Access-Control-Allow-Origin` header, and the browser refuses to hand it
the answer — which is the right answer, not a missing one.

**The rate limit** is off by default. `--rate-limit 120` (or
`NANOBASE_RATE_LIMIT`) allows that many requests a minute per client
address, over a sliding window, and answers `429` with a `Retry-After`
when a client goes over.

**A password hash never leaves the platform.** The owner's PBKDF2 hash
and salt are kept in the platform's file and are not part of any answer:
`POST /api/auth/login` and `GET /api/auth/me` return the id, the email
and the date, and nothing else.

```
nanobase serve --host 127.0.0.1 --port 8090 --cors "http://localhost:3000" --rate-limit 120
```

## Building it

The crate is a normal Cargo crate:

```
cd nanobase
cargo build --release
cargo test
```

A machine with no route to crates.io — the sandbox this crate is
developed in, for one — cannot fetch the dependencies or the toolchain
by the usual road. The crates come from the `Fetch crates` workflow,
which leaves them in `.bench-scratch/artifacts`, and the toolchain
comes from npm, which publishes the components of a Rust toolchain as
ordinary packages:

```
scripts/fetch-toolchain.py       # the latest stable, into .toolchain
. .toolchain/env.sh              # PATH, CARGO_HOME, offline
cd nanobase && cargo test
```

The script lays the toolchain out the way rustup does and the crates
out as a vendored source, so Cargo resolves and builds with no network
at all.

## Two editions

The platform ships as two binaries built from the same crate. They share one
command line and one implementation; they differ in what they are allowed to
reach for.

| | **full** (`nanobase`) | **serverless** (`nanobase-serverless`) |
| --- | --- | --- |
| Release size | ~1.8 MB | ~0.8 MB |
| Platform state | one local SQLite file (`--data`) | a serverless database (`--db-url`) |
| Listener | yes — `nanobase serve` | **no** — there is no TCP code in the binary |
| Local database | yes — SQLite, vendored and compiled in | no |
| Build | `cargo build --release` | `cargo build --release --no-default-features --features serverless` |

The split is enforced by Cargo features, not by convention: `native` brings
the TCP server, the file-backed platform store and the `std::net` transport;
`serverless` brings the HTTP transport and the serverless platform store;
`sqlite` brings the vendored engine. The serverless binary contains no
listener, no SQLite and no local file — the platform's own state lives in a
serverless database, and the app's data lives wherever the app says.

The serverless edition needs to be told where the platform's state is:

```
$ nanobase-serverless init --email ada@example.com --password '…' \
    --db-url http://127.0.0.1:8091
Owner created: ada@example.com
Platform database: http://127.0.0.1:8091

$ nanobase-serverless app list --db-url http://127.0.0.1:8091
```

`--db-url` (or `$NANOBASE_DB_URL`) and `--db-token` (or
`$NANOBASE_DB_TOKEN`) are the serverless edition's `--data` and `--token`.
`nanobase db serve` — the full edition's database-over-HTTP server — is what
a serverless deployment points at.

## Status

| Piece | State |
| --- | --- |
| App documents (read, validate, write) | done — 44 tests |
| Secret handling (`SECRET_*`, redaction) | done |
| Owner account: first run, sign in, tokens | done — 43 tests |
| Creating apps: new, import, list, show, export, rename, clone, remove | done — 28 tests |
| A clone's isolation: its own secret, no keys, no people | done — 7 tests |
| Platform store (SQLite: owner, apps, signing key) | done — 27 tests |
| Service layer: events, hooks, custom methods | done — 7 tests |
| HTTP API and the server | done — 19 tests |
| Command line as an API client | done |
| Two editions: full (TCP, local SQLite) and serverless (no TCP, no file) | done — one command line, two binaries |
| The console: accounts, apps, and seventeen tabs per app | done — five files inside the binary, and 22 tests of its own |
| The console in a real browser | done — `nanobase/ui/browser-review.mjs` walks every page and every tab in Chromium, and writes a screenshot of each |
| Security headers, CORS (platform and per app), rate limit | done |
| API keys with a scope, an app and an expiry | done — the command line and the console |
| App database: memory, SQLite, HTTP, TCP | done — 6 tests |
| Serving an app's rows over the API | done — 8 tests |
| SQL engines (Postgres, MySQL) | done — the drivers speak Neon, TiDB Cloud and PlanetScale over HTTP |
| Naming the cloud instead of reading it out of the URL | done — `provider` in the document, `--provider` on the command line, a dropdown in the console |

## What an app document is

The JSON file `nanobase import` reads and `nanobase export` writes:

```json
{
  "meta":   { "nanobaseVersion": "1.0.0", "includesData": true },
  "app":    { "name": "todos", "type": "local" },
  "config": {
    "auth":     { "features": { "emailPassword": true } },
    "database": { "type": "sqlite" },
    "storage":  { "type": "local",
                  "local": { "basePath": "./data/files",
                             "publicUrl": "http://localhost:3000/files" } },
    "email": null,
    "acl":   { "enabled": true, "rules": [] }
  },
  "schema": { "todos": { "columns": {
                "id":    { "type": "integer", "primary": true, "autoIncrement": true },
                "title": { "type": "text", "notNull": true } } } },
  "data":   { "todos": [ { "title": "Launch" } ] }
}
```

Three rules the validator enforces, because each one catches a mistake that
would otherwise surface later as a query error:

* **`data` must fit `schema`.** An unknown field, an integer in a text column,
  or a missing `notNull` value is refused with the exact field path —
  `data.todos[0].title: an integer does not fit a text column`.
* **A column type is what it says.** `1` is not text, `"1"` is not an integer,
  `"true"` is not a boolean. Seed data that only works because an engine
  coerces it is a bug.
* **`data` may name a collection `schema` does not declare.** The app creates
  the table on first write, so that is legal — but it is reported, because a
  typo in `schema` otherwise produces a silent new table.

Column types: `integer`, `real`, `text`, `boolean`, `datetime`, `json` — plus
the aliases a user is likely to write (`string`, `number`, `timestamp`, …).
Databases: `sqlite` (default), `libsql`/`turso`, `postgres`/`neon`/`supabase`,
`mysql`/`planetscale`, `d1`, `memory`.

## Secrets

A config file is committed, shared and exported. A secret is none of those.
So a document may leave one out and have it supplied by the environment:

```
SECRET_JWT_SECRET=…
SECRET_GOOGLE_CLIENT_ID=…      SECRET_GOOGLE_CLIENT_SECRET=…
SECRET_DATA_DB_URL=…           SECRET_DATA_DB_TOKEN=…
SECRET_S3_ENDPOINT=…           SECRET_S3_ACCESS_KEY=…  SECRET_S3_SECRET_KEY=…
```

Only `SECRET_*` is honoured, so an unrelated variable cannot silently configure
a platform. The environment fills in what the file leaves **empty**; a value
written in the file is a deliberate choice for that app and wins.

`nanobase redact` writes the same document with every secret replaced by
`null` and `meta.includesSecrets` set to `false` — the version that is safe to
commit or hand to someone.

## First run

```
$ nanobase init
Email: ada@example.com
Password: ················
Owner created: ada@example.com
Platform database: /tmp/nbtest/nanobase.db
Next: nanobase login ada@example.com

$ nanobase login ada@example.com --password '…'
eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiJ1Y…

$ nanobase me --token eyJhbGci…
user:  ada@example.com (owner)
id:    ubf1e7459446e5cc1c4cbe8b9b8f62b17
expires: 2026-11-25T09:41:19Z
```

V1 has exactly one account — the owner — and it can do everything. A second
`init` is refused with a 409.

**The password is never stored.** What lands in the platform database's
`users` table is a PBKDF2 hash with a random 16-byte salt and 600,000 rounds,
as three columns — `iterations`, `salt`, `hash` (base64url):

The iteration count is stored beside the hash, so it can be raised later
without invalidating passwords already issued.

**A failed login does not say why.** An unknown email and a wrong password
return the same status and the same message, and an unknown email still runs a
hash — otherwise the response time reveals which addresses have accounts.

**Tokens are signed, not encrypted**, so they carry only who the caller is:
id, email, role, issue and expiry. No database URL, no storage key, no rule set
— a token is handed to a browser, and anyone holding it can read every byte.
Per-app configuration is resolved server-side from the app id.

## Platform state

The platform keeps its own state in **one SQLite file** (`--data`, default
`./data/nanobase.db`), with three tables:

| table | holds |
| --- | --- |
| `meta` | the key tokens are signed with |
| `users` | the owner: id, email, PBKDF2 parameters and hash, created time |
| `apps` | one row per app: `id`, `name` (unique, case-insensitive), `created_at`, and the app document as JSON |

The app document is stored whole rather than split into columns, because the
platform never queries inside it — it hands it to whatever serves the app. The
database runs in WAL mode with a 5 s busy timeout, so the CLI and a server can
use it at the same time. A save is one transaction that rewrites all three
tables; a crash midway leaves the previous state intact.

Installs from the first release kept their state in a JSON file. If a
`nanobase.json` sits beside the database and the database has no owner yet, it
is imported once on the next command and the file is renamed to
`nanobase.json.migrated`. It is never imported over a database that is in use.

## Apps

An app is one document plus an identity: an id, a name, and a directory of its
own for whatever data it holds.

```
$ nanobase app new todos
Created todos
  id:        app_e553fa2d3fb4fabf580ff7be
  data:      /tmp/nb2/apps/app_e553fa2d3fb4fabf580ff7be
  database:  sqlite (default — edit the document to change it)

$ nanobase app import notes.json
Imported notes
  id: app_e4ad43bf1f84c6c5a2bfa212

$ nanobase app list
NAME                           ID                       TYPE       DATABASE
notes                          app_e4ad43bf1f84c6c5a2bfa212 local      sqlite
todo-list                      app_e553fa2d3fb4fabf580ff7be local      sqlite
```

**Each app gets its own directory** under the platform's root — that is what
"each app gets its own database" means for the engines that are files rather
than servers. For SQLite with no explicit path the app's database is
`apps/<id>/app.db`.

**Names are unique, ids are forever.** Renaming keeps the id, so a token, a
config or a URL path referring to the app keeps working. Name comparisons are
case-insensitive: `Todos` and `todos` are one app.

**`clone` copies the shape, not the rows.** It is for trying a schema change or
standing up a staging copy of the structure; duplicating a live table is the
surprise, not the expectation.

**A clone gets credentials of its own.** The source's signing secret, its
bucket keys, its OAuth client's secret, its mail provider's key, its API keys,
its publishable keys and its people are the source's, and a clone is very often
the app that is deployed where anybody can reach it. So the clone signs its own
tokens, and it starts with no keys and no accounts of its own. `--inherit-
credentials` says otherwise, for the operator who means the clone to speak as
the source, and the answer says which happened.

**A clone that cannot be finished is not there at all.** The rows are copied
before the clone is announced, so a failure — or a crash — leaves an app that
was never there rather than one whose rows are missing.

**Deleting needs the id, not the name.** Deleting removes data, and a name is
something a person types by accident — an id is not.

```
$ nanobase app remove notes
nanobase: refusing to delete app_e4ad43bf1f84c6c5a2bfa212:
          pass --confirm app_e4ad43bf1f84c6c5a2bfa212
```

The app's data directory is deliberately left in place, so a deletion can be
undone by hand if it was a mistake.

**Importing over an existing name replaces it** rather than creating a second
app called the same thing — that is what a user with an edited export means.

## The API

Everything the platform can do is an HTTP route, so the command line is
one client among others and a program that embeds the platform reaches
the same operations.

```
nanobase serve [--host H] [--port P]        run the API (default 0.0.0.0:8090)
```

| route | what it does |
|---|---|
| `GET /api/health` | is it up |
| `POST /api/auth/login` | email and password in, a bearer token out |
| `GET /api/auth/me` | who the token belongs to |
| `GET /api/apps` | the apps |
| `POST /api/apps` | make one — `{"name": "todos"}` or a whole document |
| `GET /api/apps/{id}` | one app, by id or name |
| `PUT /api/apps/{id}` | replace its document |
| `PATCH /api/apps/{id}` | change part of its document |
| `DELETE /api/apps/{id}` | remove it — `{"confirm": "<id>"}` |
| `GET /api/apps/{id}/methods` | the custom methods |
| `POST /api/apps/{id}/methods/{name}` | call one — `{"args": ["…"]}` |
| `GET /api/apps/{id}/db` | the collections an app has |
| `GET /api/apps/{id}/db/{collection}` | the rows — `?filter={…}&limit=…&offset=…` |
| `POST /api/apps/{id}/db/{collection}` | put a row in |
| `PATCH /api/apps/{id}/db/{collection}` | change the rows that match — `{"filter": …, "changes": …}` |
| `DELETE /api/apps/{id}/db/{collection}` | take the rows that match out |
| `GET /api/events` | the events a successful change fires |

Every route but `health` and `login` wants `Authorization: Bearer <token>`.

### The versioned API

A second API, for the app's own rows rather than for the platform. The
app is named by a header — `x-nanobase-app`, carrying the app's id or its
name — and the collection by the path:

| route | what it does |
|---|---|
| `GET /api/v1/health` | is the process up |
| `GET /api/v1/{collection}` | the rows — `?$limit=…&$skip=…&field=…&field[$op]=…` |
| `POST /api/v1/{collection}` | put a row in |
| `GET /api/v1/{collection}/{id}` | one row |
| `PUT /api/v1/{collection}/{id}` | replace the row — the fields the body does not name are gone |
| `PATCH /api/v1/{collection}/{id}` | change the fields given |
| `DELETE /api/v1/{collection}/{id}` | take the row out |

`platform` and `management` are the platform's own names, so they may not
be a collection's name either.

And the **application's own people**, which are the application's
business and not the platform's:

| route | what it does |
|---|---|
| `POST /api/v1/auth/signup` | make a user — `{"email": "…", "password": "…"}`, and a token |
| `POST /api/v1/auth/login` | sign in — `{"email": "…", "password": "…"}`, and a token |
| `GET /api/v1/auth/me` | who the token belongs to |
| `POST /api/v1/auth/logout` | the token is thrown away |

The token they get is the application's own: it is signed with the
application's secret and it names the application that issued it, so
another application refuses it and so does the platform. The identities
live in the application's own database — or in the one its configuration
names for them — in a collection the row routes refuse, exactly as they
refuse the API keys.

An application's own user is a `user` to that application's rules: the
rules decide what they may do, and nothing else does.

And the app's **files**, which are not rows:

| route | what it does |
|---|---|
| `GET /api/v1/storage` | the files — `?prefix=…&limit=…&cursor=…` |
| `POST /api/v1/storage` | a new file — `?key=…&contentType=…`, the bytes in the body |
| `GET /api/v1/storage/{key}` | one file — `?raw=1` for the bytes, `?download=1` for the grant |
| `DELETE /api/v1/storage/{key}` | the file, removed |

The key is the rest of the path, so a file may live in a folder. A
bucket is not written to by the platform: the answer is a signed URL
the client uploads to. The bytes are served too: `?raw=1` is the file
itself — the platform's own route for the disk, and a redirect to the
bucket's signed URL for a bucket — and `?download=1` is the grant, with
the URL to fetch them from. Reading and writing files are two scopes of
their own — `files:read` and `files:write`.

Two shapes are fixed, so a client may rely on them. A list is
`{"total": 42, "limit": 20, "skip": 0, "data": []}`, where `total` counts
the rows the caller may see — after the app's own rules, before the page
is cut. An error is
`{"name": "NotFound", "message": "…", "code": 404, "className": "not-found", "errors": {}}`.

The header says *which* app; the credential says whether the caller may
use it. A key made for one app is refused for another.

```console
$ curl -s localhost:8090/api/v1/todos \
    -H 'x-nanobase-app: todos' \
    -H 'Authorization: Bearer nbk_…'
{"total":2,"limit":20,"skip":0,"data":[{"id":"…","title":"write the thing"}]}
```

```console
$ curl -s -X POST localhost:8090/api/auth/login \
    -H 'content-type: application/json' \
    -d '{"email":"ada@example.com","password":"correct horse"}'
{"token":"eyJ…","user":{"id":"…","email":"ada@example.com",…}}
```

### The three surfaces

The versioned API is one of three, and each answers a different question:

| surface | who it is for | how the app is named |
|---|---|---|
| `/api/v1/platform` | the owner of the installation | not at all — it is global |
| `/api/v1/management` | whoever manages one application | `x-nanobase-app` |
| `/api/v1` | the application itself | `x-nanobase-app` |

The platform's surface holds the owner and the applications:

| route | what it does |
|---|---|
| `POST /api/v1/platform/auth/login` | email and password in, a bearer token out |
| `GET /api/v1/platform/auth/me` | who the token belongs to |
| `POST /api/v1/platform/auth/logout` | let the token go |
| `GET /api/v1/platform/apps` | the apps |
| `POST /api/v1/platform/apps` | make one |
| `GET /api/v1/platform/apps/{id}` | one app |
| `PATCH /api/v1/platform/apps/{id}` | change part of its document |
| `DELETE /api/v1/platform/apps/{id}` | remove it |
| `GET /api/v1/platform/health` | is the platform up |
| `GET /api/v1/platform/events` | the events a successful change fires |
| `GET /api/v1/platform/accounts` | the people who may manage the platform |
| `POST /api/v1/platform/accounts` | make one |
| `GET /api/v1/platform/accounts/{id}` | one of them |
| `PATCH /api/v1/platform/accounts/{id}` | change the address or the password |
| `DELETE /api/v1/platform/accounts/{id}` | remove one — but not the last one |

The management surface holds one application, the one the header names:

| route | what it does |
|---|---|
| `GET /api/v1/management/app` | the application |
| `PATCH /api/v1/management/app` | change part of its document |
| `GET /api/v1/management/config` | its configuration |
| `PUT /api/v1/management/config` | apply a configuration — what you name changes, what you do not name stays |
| `POST /api/v1/management/config/plan` | what an apply would change, and what it would touch |
| `POST /api/v1/management/config/apply` | apply it, and record it |
| `POST /api/v1/management/config/rollback` | go back to an earlier revision |
| `GET /api/v1/management/config-versions` | the history, newest first |
| `GET /api/v1/management/config-versions/{id}` | one revision |
| `POST /api/v1/management/config-plans` | keep a change plan, so it can be looked at and applied later |
| `GET /api/v1/management/config-plans` | the kept plans, newest first |
| `GET /api/v1/management/config-plans/{id}` | one kept plan |
| `POST /api/v1/management/config-plans/{id}/apply` | apply a kept plan, and record it |
| `POST /api/v1/management/config/validate` | check a configuration without applying it |
| `POST /api/v1/management/config/check` | whether it is valid, and whether the services it touches answer |
| `POST /api/v1/management/database/test` | test the database it names |
| `GET /api/v1/management/collections` | the collections it has |
| `POST /api/v1/management/collections` | declare one |
| `GET /api/v1/management/collections/{name}` | one collection's schema |
| `PUT /api/v1/management/collections/{name}` | replace its columns |
| `PATCH /api/v1/management/collections/{name}` | change some of its columns |
| `DELETE /api/v1/management/collections/{name}` | remove it, and its rows |
| `GET /api/v1/management/publishable-keys` | its publishable keys |
| `POST /api/v1/management/publishable-keys` | make one |
| `GET /api/v1/management/publishable-keys/{id}` | one publishable key |
| `PATCH /api/v1/management/publishable-keys/{id}` | change its name or its expiry |
| `DELETE /api/v1/management/publishable-keys/{id}` | remove it |
| `GET /api/v1/management/keys` | its keys |
| `POST /api/v1/management/keys` | make one |
| `GET /api/v1/management/keys/{id}` | one key |
| `PATCH /api/v1/management/keys/{id}` | change its name or its scopes |
| `DELETE /api/v1/management/keys/{id}` | revoke it |
| `GET /api/v1/management/methods` | its custom methods |
| `POST /api/v1/management/methods/{name}` | call one |
| `GET /api/v1/management/users` | the application's own people |
| `POST /api/v1/management/users` | make one — the owner may, whether the application takes sign-ups or not |
| `GET /api/v1/management/users/{id}` | one of them |
| `PATCH /api/v1/management/users/{id}` | change the address, the password, the role or the verified mark |
| `DELETE /api/v1/management/users/{id}` | remove one |
| `GET /api/v1/management/health` | the services it runs |
| `GET /api/v1/management/status` | how it stands |

The header names the application; it does not authorize it. The name is
resolved to the application's own id, and the credential is checked
against that — so a key made for one application cannot reach another.

**Two sets of people, and they do not mix.** The platform's own
accounts may manage the platform: each signs in with its own email and
password, and the last one may not be removed. An application's own
people are the application's: they sign in to the application and not to
the platform, and the token they are given is signed by the
application's **own** secret — so another application refuses it, and so
does the platform. The password is hashed with Argon2id, and the hash
never leaves the application's own database, nor the answer: what comes
back is the id, the address, the role, whether the address is verified,
and the two times.

A configuration is applied, not swapped in: the sections it names are
the caller's, and the ones it does not name are still there — the
database, the rules, the providers. The secrets are in the same case:
the platform never shows them, so a caller cannot send them back, and
the ones the caller does not change stay.

Every apply is recorded. The application and the revision that
describes it are written together, so the history and the application
never disagree about what is in force — and a write that fails leaves
the application exactly as it was. A revision holds the configuration as
the world sees it, the collections the application declared, and the
*paths* that held a secret, so a rollback can say what the caller has to
give again; the secrets themselves stay in the application's own
document, and a rollback keeps the ones the application still has. The
checksum of a revision covers what it holds — the configuration and the
collections — so a revision that changed the schema does not carry the
checksum of a change to the configuration alone. The rollback is a
revision of its own: the history is never erased.

A collection is declared, not written by hand. The editor takes the
columns and puts them in the application's own document, and the
document's rules decide whether the change is any good: a name the
platform keeps, a column that is a field the platform writes, a type
that is not a type — each is refused by the same check that refuses
them in a file, and the refusal names the field. The change is
recorded as a revision, the way a change to the configuration is, and
the revision says what the collections became. A collection that is
removed takes its rows with it, and the answer says how many rows went
— so it does not happen by accident. The declaration goes first and the
rows go after it: a store that refuses the write leaves the rows where
they were, and a removal whose rows cannot go puts the collection back,
so the application is as it was either way:

```bash
curl -X POST http://localhost:8090/api/v1/management/collections \
  -H 'x-nanobase-app: todos' -H 'authorization: Bearer …' \
  -H 'content-type: application/json' \
  -d '{"name":"notes","columns":{"title":{"type":"text"}}}'
```

The routes under `/api` above are the platform's own under their older
names, and both answer the same way. They stay for the clients that
know them.

## Where an app's rows live

An app's document says which engine its rows are in. The rows themselves
are collections of documents — the same shape everywhere — so the code
that serves an app does not change when the engine does.

Every engine that is not local is reached over HTTP, so the outbound
client is on the hot path of every read and every write. It is
measured, and the measurement is in
[http-benchmark.md](../http-benchmark.md): a request through a child
process costs six milliseconds over plain HTTP and ten over TLS, where
the same request over a kept connection costs twenty-five microseconds
and ninety. So the client keeps its connections, and the TLS comes from
the system's libcurl called in this process rather than from a `curl`
that is spawned once per request. The child process is still there, for
a machine that has the binary and not the library.

| engine | where the rows are |
|---|---|
| `memory` | in the process, and gone when it stops |
| `sqlite` | a local file, one table per collection |
| `libsql`, `d1` | a serverless database behind an HTTP API |
| `postgres`, `mysql` | Neon, TiDB Cloud and PlanetScale, in their own APIs over HTTPS |

### Naming the cloud

A URL says a protocol more often than it says a cloud. `postgres://`
names PostgreSQL — and Neon, Vercel Postgres and Supabase all speak it,
in different ways. `mysql://` names MySQL — and TiDB Cloud and
PlanetScale both speak it over HTTP, and they are not interchangeable.

So the cloud may be named, and the name is what the platform uses:

```json
"database": { "type": "postgres", "provider": "neon",
              "url": "https://ep-cool.us-east-2.aws.neon.tech/mydb",
              "token": "…" }
```

The names are `turso`, `d1`, `neon`, `tidb` and `planetscale`, with the
spellings people use (`libsql`, `cloudflare`, `pscale`, `tidbcloud`,
`vercel`, `supabase`) accepted as well. A named cloud says which engine
it is, so `type` may be left out; a `type` that disagrees with the cloud
is refused, with both names in the message. The same name may be given
on the command line — `--provider NAME` for an app's database,
`--db-provider NAME` for the platform's own — and in the console, where
it is a dropdown beside the engine.

`AppDb` is the seam: the operations an app needs, and nothing else. The
filters are documents, not SQL — `{"done": false}` finds the rows that are
not done — and the matcher is the same one the in-process engine uses, so
a query means the same thing in every engine.

The two remote engines speak one protocol: a JSON request per operation,
a JSON reply per operation, over HTTP or over a socket. `DbServer` is the
other end of it, over any `AppDb`, so a deployment can put an app's rows
on another machine.

A service that holds an app's rows can ask for a token, and over a socket
the token rides in a header line before the request, the way HTTP would
carry it:

```text
authorization: Bearer s3cret
{"op":"find","collection":"todos","query":{"done":false}}
```

A request without the right token is refused, over HTTP and over a
socket alike.

### Reading an app's rows from the service

The service reaches an app's rows through a resolver: the host says how an
app's document turns into an open database, and the service does the rest.
The service never opens an engine itself, so the platform and a program
that embeds it can reach the same rows the same way.

```rust
use std::sync::Arc;
use nanobase::db::AppDb;
use nanobase::service::DbResolver;

let resolver: DbResolver = Arc::new(|record| {
    let db = nanobase::db::factory::open(&record.doc.config.database, &path)?;
    Ok(db as Arc<dyn AppDb>)
});
let service = Service::new("apps", store)?.with_dbs(resolver);

service.insert_row("todos", "notes", &mosql::Value::str("hello"))?;
let rows = service.find_rows("todos", "notes", &filter, Some(10), None)?;
```

A row that goes in, changes or comes out fires the same events as any
other change — `created`, `updated`, `removed` — so a listener sees them
whatever route made them. The context names the app the rows belong to
(`app`), the row's own id (`id`) and the collection in the method name
(`db.insert:notes`).

## Events, hooks and custom methods

The service is the one path every change takes, whether it comes from the
command line, the API, or a program that embeds the platform. It fires an
event after a successful change — `created`, `updated`, `patched`,
`removed` — runs `before` and `after` hooks around a call, and hosts
custom methods.

```rust
use std::sync::Arc;
use nanobase::{Event, Service};

let service = Arc::new(Service::new("apps", store)?);
service.on(Event::Created, Arc::new(move |ctx| {
    println!("created {:?}", ctx.id);
}));
service.method("count", Arc::new(|svc, _args| {
    Ok(mosql::Value::Int(svc.list()?.len() as i64))
}));
```

## Webhooks

When a row changes, the application can say who should hear about it. The
endpoints are part of the application's own configuration, and each one is
a URL, a secret, and the events it wants:

```json
{ "webhooks": {
    "enabled": true,
    "endpoints": [{
      "id": "primary",
      "url": "https://example.com/hook",
      "secret": "${SECRET_HOOK}",
      "events": ["record.created", "record.updated"],
      "signature": "standard"
    }] } }
```

The body is one envelope whatever the receiver is:

```json
{ "id": "evt_…", "type": "record.created",
  "createdAt": "2026-12-04T15:04:05Z", "app": "todos", "data": { … } }
```

and it is signed, so the receiver can tell it came from here:

```
X-Nanobase-Signature: t=1750000000,v1=<hex HMAC-SHA256(secret, "{t}.{body}")>
```

The `signature` may be `standard`, `hmac-sha256` (the hex style GitHub
uses), `base64` (the style Shopify uses), or `none`. An endpoint may also
carry its own credential — a bearer token, a user and a password, or a
header of its own — and its own headers. A receiver that wants something
different is a different configuration, not different code: the request is
made by one adapter, `nanobase/src/adapter.rs`, and every provider of every
service in this platform is the same adapter with a different URL.

The four events are `record.created`, `record.updated`, `record.patched`
and `record.deleted`. A row that is **replaced** — a `PUT` — is an
update; a row that is **changed in part** — a `PATCH` — is a patch, and
the two are told apart so a receiver may hear about one and not the
other. An application's own document is not a row, and it is never
carried out to the application's receivers.

The routes are under the management surface, with the application named by
the header:

```
GET  /api/v1/management/webhooks             where the news goes
PUT  /api/v1/management/webhooks             change where the news goes
POST /api/v1/management/webhooks/endpoints   add an endpoint, and leave the others be
GET  /api/v1/management/webhooks/deliveries  what was delivered, and what was not
POST /api/v1/management/webhooks/test        ask the endpoint whether it answers
```

`POST …/endpoints` adds one endpoint and keeps the ones that are there,
secrets and all: a caller that adds an endpoint does not thereby change
the others. The body is the endpoint, and it may say whether the
webhooks are on — `{"endpoint": { … }, "enabled": true}`. What it does
not say is left as it was. `PUT …/webhooks` is the whole block, and what
it does not name is gone.

A URL the platform may not reach — one that is not HTTPS, one that names
the machine the platform is on, one that is a private or loopback address,
or one whose name resolves to such an address — is refused before the
request is made.

In a Worker the host decides *when* the news is carried and the Worker
carries it: `POST /_nanobase/webhooks/deliver`, signed with the
deployment's own key, and the request goes out through the host's `fetch`.
The Worker carries the same events the server does — it knows the
platform's own word for a change to a row, so `{"method": "db.insert:notes"}`
is the same event here as it is on a server — and it keeps the same
bounded log of what was delivered, read at
`GET /_nanobase/webhooks/deliveries`.

## CLI

```
nanobase serve   [--host H] [--port P]              run the HTTP API and the console
nanobase serve   --cors ORIGINS --rate-limit N     allow browser origins, limit requests
nanobase init   [--email E] [--password P]   create the owner (prompts if omitted)
nanobase login  <email> [--password P]       print a session token
nanobase me     [--token T]                  show who a token belongs to
nanobase status                            setup state, app count
nanobase account list                     the people who may manage the platform
nanobase account create <email>           make one
nanobase account show <id>                one of them
nanobase account remove <id>              remove one
nanobase app new <name>                    create an empty app
nanobase app import <file>                 create an app from a document
nanobase app list                          id, name, engine
nanobase app show <id|name>                everything about one app
nanobase app export <id|name> [--out F] [--redact]
nanobase app rename <id|name> <new-name>
nanobase app clone <id|name> <new-name> [--data omit|copy|share]
                         [--database URL] [--inherit-credentials]
nanobase app remove <id|name> --confirm <id>
nanobase app rows <id|name> <collection> [--filter JSON] [--limit N]
nanobase app insert <id|name> <collection> --json ROW
nanobase app update <id|name> <collection> --filter JSON --json CHANGES
nanobase app delete-rows <id|name> <collection> [--filter JSON]
nanobase key list <app>                   an app's API keys
nanobase key create <app> --name N        make a key
nanobase key show <app> <id>              one key
nanobase key remove <app> <id>            remove a key
nanobase pubkey list <app>                an app's publishable keys
nanobase pubkey create <app> --name N     make one
nanobase pubkey show <app> <id>           one publishable key
nanobase pubkey remove <app> <id>         remove one
nanobase new <name> [--out <file>]           write a new, empty app document
nanobase validate <file>                     check a document, list every problem
nanobase redact <file> [--out <file>]        copy a document without its secrets
```

All of them take `--data <file>` for the platform's state, defaulting to
`$NANOBASE_DATA` and then `./data/nanobase.db`. Passwords can come from
`NANOBASE_PASSWORD` instead of a flag, which keeps them out of a shell history.

In the serverless edition there is no `--data`: the platform's state is a
serverless database named with `--db-url` (`$NANOBASE_DB_URL`), and
`--db-token` (`$NANOBASE_DB_TOKEN`) is the bearer token for it. `nanobase
serve` and `nanobase db serve` are not in that binary at all — there is no
listener to serve.

The app commands can also talk to a running platform instead of the local
file, which makes them thin API clients:

```
nanobase app list --url http://localhost:8090 --token "$TOKEN"
```

`--url` (or `$NANOBASE_URL`) picks the platform; `--token` (or
`$NANOBASE_TOKEN`) is the bearer token to send. Without them the command
works on the local database.

`validate` reports **all** problems in one pass, from both reading and
checking, each with its field path:

```
$ nanobase validate broken.json
nanobase: 5 problem(s)
  config.database.type: unknown database "weaviate"; expected one of memory, sqlite, …
  config.storage.type: unknown storage type "ftp"; expected "local" or "s3"
  app.name: may only contain letters, digits, spaces, - and _
  schema.todos.columns.userId: autoIncrement is only valid on an integer primary key
  data.todos[0].title: an integer does not fit a text column
```

## A todo app, end to end

[`examples/todo/`](examples/todo) is a walkthrough for Windows: build the
binary, start it, create an app, put rows in it with `curl`, and open a
plain HTML page that talks to those rows. It also has a
[`serve.ps1`](examples/todo/serve.ps1) — a static file server small enough
to read before running, so the page is served over HTTP rather than from
the disk.

## Deploying

The platform is one binary and one directory: there is no runtime to
install, and the platform's own state is a SQLite file beside the
applications' data.

```
docker build -f nanobase/Dockerfile -t nanobase:latest .
docker compose -f docker-compose.prod.yml up -d --build
```

The image carries the binary, `curl` — which is how the platform speaks
HTTPS when it has no TLS stack of its own — and the certificate bundle
that makes an answer from a bucket trustworthy. The published image is
`ghcr.io/kethan/mosql`, with a tag per release.

[docs/deployment.md](docs/deployment.md) is the guide: the plain binary, the
settings an operator decides, the reverse proxy in front of it, the backup,
and the checklist before the traffic arrives.

## Develop

The documents that say what this is and what it is becoming:

| Document | What it holds |
|---|---|
| [docs/app-config.md](docs/app-config.md) | The application document, field by field |
| [docs/deployment.md](docs/deployment.md) | Running it: the image, the settings, the proxy, the backup |
| [docs/app-config-review.md](docs/app-config-review.md) | The review of that document, and the gaps in it |
| [docs/architecture.md](docs/architecture.md) | The target architecture and the implementation contract — the three API surfaces, the service configurations, the phases, and what is implemented today |
| [docs/tenancy.md](docs/tenancy.md) | Organizations, teams and the ownership model |

```
./verify.sh            fmt, clippy, tests, serverless edition, publish dry-run, size budget
./verify.sh --quick    same, minus the dry-run (offline sandboxes)
./verify.sh serverless only the serverless edition's compile and tests
```

The last step of `verify.sh` fails if the release binary grows past 3 MB. It is
a tripwire for an accidental dependency, not a target to shave bytes against;
the room left is for the HTTP server and the query runtime. The same step
measures the serverless binary and fails if it is not *smaller* than the full
one — a feature gate that quietly stops excluding the listener is exactly the
regression the two editions exist to prevent.
