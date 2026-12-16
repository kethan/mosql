# Status: the Rust port, the two editions, and what they cost

The numbers below were measured on the machine this was built on, on
commit `e6c4a97`. Every figure can be reproduced:

```
python3 bench/run.py --rounds 3 --out table.md
```

The harness checks parity **first**: if Rust, JavaScript and Go did not
agree on the answer, a timing comparison would be comparing different
work and the number would be worse than useless.

```
The SQL builder   — identical statement in all three. ✓
The in-memory engine — CHECK find=2831 groups=2 city=London
                      n=1667 avg=44.9622075584883 updated=2831
                    — identical in all three. ✓
```

---

## 1. Completed work

### The crates

| crate | what it is | tests |
| --- | --- | --- |
| `rust/` — **mosql** | the query builder and the in-memory engine, ported from the JavaScript `umosql`. `#![no_std]` + `alloc`, a hand-written regex and float routines, no libm. Its only dependencies are `serde` and `serde_json` — the JSON layer | 289 builder fixtures + 153 memory fixtures, byte-for-byte against the JavaScript, 10 for the JSON layer's own contract, and 13 that name the rules the JavaScript and the port have to agree on — MongoDB's NULL semantics and the JSON path |
| `uflite/` | the service layer: databases, tables, ACL evaluation, storage (local files and an S3 trait) | 110 |
| `schemaless/` | schema-less SQL collections, and the client that talks to them | 33 |
| `nanobase/` | the platform: app documents, secrets, an owner account, a platform store, a service layer with events and hooks, an HTTP API, a web console, security middleware, and the command line | 802 (full) · 306 (serverless) |
| `better-auth-core/` | a Better Auth-compatible authentication server: bearer JWT sessions, eight plugins, every social provider, OpenID Connect with verified ID tokens | 171, plus the official client **22/22** |
| `worker/` | the same engine as a Cloudflare Worker: Rust compiled to WebAssembly, D1 as the database, KV and R2 as optional adapters, and the outbound webhooks the host asks it to carry | 45, plus the end-to-end Wrangler run |
| `mosql-core/` | the serverless drivers: Turso, Cloudflare D1, Neon, TiDB Cloud and PlanetScale, from one connection URL — or from a cloud the caller names. No driver dependency, no global state, and it builds for WebAssembly | 89 |
| `mosql-native/` | the authentication engine as a native server: **one common core** and three database variants over SQLite, PostgreSQL and MySQL | 16 (core) + 4 (SQLite) + 2 (PostgreSQL) + 2 (MySQL) |

The JavaScript implementation is the oracle for parity, and the port
follows it. When `main` moved the JavaScript forward — DuckDB, the
CouchDB adapter, `mosql-file`, MongoDB's NULL semantics, the JSON path
rules — the port followed: the fixture corpus is regenerated from the
JavaScript and replayed through the Rust, and the two have to agree byte
for byte. Nineteen of the 289 fixtures disagreed after the merge, and
the port was brought back into line (`rust/tests/null_semantics.rs` and
`rust/tests/json_path.rs` name the rules).

### The two editions of the platform

The CLI and the binaries were the priority, and the split falls out of
them: **one command line, two binaries**, and the difference is what
each one is allowed to reach for.

| | **full** — `nanobase` | **serverless** — `nanobase-serverless` |
| --- | --- | --- |
| Release size | 3,006,032 bytes (2.87 MiB) | 1,358,624 bytes (1.30 MiB) — **45 % of the full one** |
| The same on Windows | 3,359,744 bytes (3.20 MiB) | 1,494,016 bytes (1.42 MiB) — the PE format and its import table are larger |
| Peak RSS at `--version` | 10,148 KiB | 10,184 KiB |
| Platform state | one local SQLite file (`--data`) | a serverless database (`--db-url`) |
| Listener | `nanobase serve`, `nanobase db serve` | **none** — no TCP code in the binary |
| Local database | SQLite, vendored and compiled in | **none** |
| Build | `cargo build --release` | `cargo build --release --no-default-features --features serverless` |
| Tests | 802 | 306 (a second, separate suite) |

The release sizes are from the current tree. The Windows size, the peak
RSS and the benchmark figures below were measured on commit `e6c4a97`,
which is the commit the header names.

The split is enforced by Cargo features, not by convention:

* `native` → the TCP server, the file-backed platform store, the
  `std::net` transport.
* `serverless` → the HTTP transport, the serverless platform store.
* `sqlite` → the vendored engine.

`src/main.rs` and `src/bin/serverless.rs` are thin wrappers around one
`cli::run`, so there is a single implementation of every command and
the two editions can only differ where a feature gate says they must.

**Verified end to end, in both editions:**

| flow | full | serverless |
| --- | --- | --- |
| `init` → `login` → `me` → `status` | ✓ against a local SQLite file | ✓ against an HTTP database service |
| `app new` / `import` / `list` / `show` / `export` / `rename` / `remove` | ✓ | ✓ |
| `app insert` / `rows` against a remote app database | ✓ | ✓ — a `libsql` app over the HTTP database protocol |
| `nanobase serve` (HTTP API) | ✓ | **absent by design** |
| `nanobase db serve` (database over HTTP) | ✓ | **absent by design** |

The serverless store keeps the whole platform in **one row of one
collection**: a serverless database cannot hold a transaction open
while a password is hashed, and the platform's state is small enough
that one row is the right shape for it.

**The Worker is complete and unchanged.** D1 is the durable source of
truth, `fetch` is the outbound HTTP, and the host provides the clock
and the randomness. The module is imported at source phase and has
exactly two imports — `host.host_now_ms` and `host.host_random` —
which `worker/verify.sh` reads out of the module and fails if it asks
for anything else. The Better Auth `AuthStore` eight-operation
boundary and the equivalent D1 row decoding are preserved.

### The database matrix, and a clone that says what it does

An app's rows used to live in a local SQLite file, with a remote
escape hatch behind an HTTP service. They now live in whatever engine
the app's document names, behind one `AppDb` and one contract: a
collection of documents, the filters are `mosql`'s matcher, and the
operations are the same in every engine.

| engine | how it is reached | what it is |
| --- | --- | --- |
| `sqlite` | a local file | the default; vendored and compiled in |
| `memory` | in the process | gone when the process stops |
| `libsql` / `turso` | the libSQL pipeline | Turso, in its own protocol |
| `d1` | the D1 query API | Cloudflare D1 |
| `postgres` | the `/sql` API | Neon, Vercel Postgres |
| `mysql` | TiDB's proxy, Vitess' `Execute` | TiDB Cloud, PlanetScale |
| `http://` | a service speaking this platform's protocol | anything with a service in front |
| `tcp://` | a socket | the same protocol, over a socket |

The provider adapter is the odd one out: it speaks the *database's*
protocol rather than this platform's, which is what lets an app's rows
live in Neon or Turso with no database service in front of them. It
needs no new dependency — `mosql-core/` already speaks all five
protocols over HTTP — and the rows are stored the way the local file
stores them: one table per collection, an `id` and a `data` column
holding the row as JSON.

**The platform's own state is the owner's choice, and is chosen at run
time.** `--db-url postgres://…` puts the catalog in a serverless
PostgreSQL; with no such URL the local file is used.

**Cloning an app says what happens to the rows.** `omit` — the
default — starts the clone without copied rows. `copy` asks for a
destination database and copies the rows into it, and copying into the
source's own URL is refused. `share` keeps the source's database, and
so its token with it. A clone of an app in a serverless database gets
**no database at all** until somebody names one: `DbKind::None` is
that state — a schema, rules and auth, and nowhere to put the rows
yet — rather than a clone that quietly shares production rows.

**The clone's document is the source's document — without the
credentials.** The same schema, the same rules, the same auth
settings. The *secrets* are the exception, and they are the exception
on purpose: the signing secret, the OAuth client's secret, the
bucket's keys, the mail provider's key, the identity database and
the session cache are the source's own, and a clone is very often the
application that is deployed where anybody can reach it. So the clone
is given a signing secret **of its own**, and the rest are taken away
rather than copied. The operator who means the clone to speak as the
source says so — `--inherit-credentials`, or `inheritCredentials` in
the body — and the answer says which of the two happened.

The *database* is chosen by the clone's own policy, as before: a
clone that does not share the source's database does not inherit its
database token either.

**A clone starts with no keys and no people.** The API keys, the
publishable keys and the accounts live in the application's own rows,
and a copy takes the application's *data*, not its *credentials*: a
copied password hash is the source's password sitting in somebody
else's rows, and a copied key is a key made for another application.
Two applications that **share** a database keep their credentials
apart even so — a key belongs to an application, each application is
shown only its own keys, and neither may change or remove the
other's.

**A clone that cannot be finished is never there.** The rows are
copied one at a time, and a copy that fails half way is undone: the
rows it wrote are removed, and the clone was never announced in the
first place, so the person who asked for it gets an error and no app
rather than an app that is quietly incomplete. The order is the
point: the rows go in first and the application is announced
afterwards, so a process that stops in the middle leaves an
application that was never announced rather than one whose rows are
missing. What such a crash leaves on disk is a directory that belongs
to no application, and the platform says so when it starts.

### Naming the cloud, instead of reading it out of the URL

A URL says a protocol more often than it says a cloud, and there are
deployments where only the operator knows which cloud it is.

* `postgres://` names **PostgreSQL**. Neon, Vercel Postgres and
  Supabase all speak it — and their endpoints, their sessions and their
  errors are different. A `postgres://` URL whose host is a gateway or a
  proxy says nothing at all.
* `mysql://` names **MySQL**. TiDB Cloud and PlanetScale both speak it
  over HTTP, and they are not interchangeable: the endpoint, the session
  and the error are all different. A MySQL host that is neither is
  *refused* rather than guessed at, because a guess sends the request
  to the wrong place with no warning.

So the user may now **name the cloud**, and the name is what the
platform uses:

```json
"config": { "database": { "type": "postgres", "provider": "neon",
                          "url": "https://ep-cool.us-east-2.aws.neon.tech/mydb",
                          "token": "…" } }
```

* **In the document** — `config.database.provider`, and
  `config.auth.database.provider` beside it. The names are `turso`,
  `d1`, `neon`, `tidb` and `planetscale`, with the spellings people use
  (`libsql`, `cloudflare`, `pscale`, `tidbcloud`, `vercel`, `supabase`)
  accepted as well.
* **On the command line** — `--provider NAME` for an app's database
  (`app new`, `app clone`), and `--db-provider NAME` (or
  `NANOBASE_DB_PROVIDER`) for the platform's own state.
* **In the console** — a dropdown beside the engine, which says
  *Automatic — read from the URL* until it is changed.

The rules around it are short, and each one is a decision rather than a
guess:

* A named cloud **says which engine it is**: a Neon database is
  PostgreSQL, so a document that names the cloud and no engine is
  complete. A document that names both and disagrees — `type:
  "postgres"` with `provider: "turso"` — is refused, with both names in
  the message.
* A named cloud **wins over the URL's shape**: `https://…` is a console
  URL, not a driver's URL, and the driver needs only the host. The
  request then goes where the cloud says, over HTTPS, because a
  provider's endpoint is always HTTPS.
* The cloud also decides **where the credential goes** — the query for
  libSQL and D1, the password for the SQL engines — whatever the URL's
  scheme says.
* A URL that names a cloud of its own (`?provider=tidb`) and a cloud
  the configuration names have to **agree**; two instructions that
  contradict each other are a mistake, and the error says so.

With no name, nothing changes: the URL is read as it always was.

### The accounts, and the people of an application

Two sets of people, and they do not mix.

**The platform's people** may manage the platform: make an
application, read its secrets, remove it. They live in the platform's
own store, and each is an account of their own — an address, a
password, and a session token that is theirs.

| route | what it does |
| --- | --- |
| `GET /api/v1/platform/accounts` | the people who may manage the platform |
| `POST /api/v1/platform/accounts` | make one |
| `GET /api/v1/platform/accounts/:id` | one of them |
| `PATCH /api/v1/platform/accounts/:id` | change the address or the password |
| `DELETE /api/v1/platform/accounts/:id` | remove one — but not the last one |

**An application's own people** are its own. They sign in to the
application and not to the platform, and the token they are given is
signed by the application's **own** secret: another application refuses
it, and so does the platform.

| route | what it does |
| --- | --- |
| `POST /api/v1/auth/signup` | join the application, if it takes sign-ups |
| `POST /api/v1/auth/login` | sign in to the application |
| `GET /api/v1/auth/me` | who am I, to this application |
| `POST /api/v1/auth/logout` | give the token up |
| `GET /api/v1/management/users` | the application's own people |
| `POST /api/v1/management/users` | make one — the owner may, whether the application takes sign-ups or not |
| `GET /api/v1/management/users/:id` | one of them |
| `PATCH /api/v1/management/users/:id` | change the address, the password, the role or the verified mark |
| `DELETE /api/v1/management/users/:id` | remove one |

The password is hashed with Argon2id, and the hash never leaves the
application's own database — nor the answer: what comes back is the id,
the address, the role, whether the address is verified, and the two
times. The people live in the application's own collection,
`_nanobase_users`, which the row routes refuse to reach.

Three things had to be true, and each of them was a bug until it was
not:

* **An application that takes a password must have a signing secret.**
  It signs its own tokens, and there is nowhere else to get one. The
  platform gives it one when the application is made, when the
  configuration is changed, and when the platform is opened — so an
  application that was given a password after it was made still signs
  anybody in.
* **A rule must have an id.** The evaluator refuses a rule it cannot
  name, and a rule it cannot name breaks the whole application the
  moment access control is turned on. A rule without one is given one
  at the door, and it keeps it.
* **A missing person is a 404, an address that is taken is a 409, and a
  password that breaks a rule is a 422** — not a 500. The caller can
  do something about each of them, and a 500 would tell them nothing.

### The console and the platform's security

The platform now has a web interface of its own, and the three
protections a browser needs. Both are in the binary: three files
compiled in with `include_str!`, so there is nothing to install and
nothing to deploy beside the executable.

**The console** is plain JavaScript — no framework, no build step —
talking to the same HTTP API the command line talks to. It is five
files: a shell, a stylesheet, and three scripts.

It has the platform's own pages — **Overview**, **Apps**, **Accounts**,
**API keys**, **Publishable keys** and **Events** — and seventeen tabs
for an application: **Overview**, **Database**, **Storage**, **Auth**,
**Users**, **Collections**, **Rows**, **Access**, **CORS**, **Email**,
**Webhooks**, **Keys**, **Publishable**, **Methods**, **Files**,
**Config** and **Clone**. The database tab has a **Test connection**
button that tries the configuration *before* it is saved, so a wrong URL
is found while the operator is still looking at it. The **Users** tab may
try the application's own sign-in and sign-up, and shows the token they
answer with — the same route a front end calls, and the one that proves
the application's own signing secret works. The **Webhooks** tab says
where the application's changes go, adds an endpoint, sends a test, and
shows what was delivered and what the receiver said.

| file | what it is |
| --- | --- |
| `nanobase/ui/index.html` | the shell: header, sidebar, panel, dialog, toast |
| `nanobase/ui/console.css` | the design system — light and dark, responsive down to a phone |
| `nanobase/ui/console.js` | the client: helpers, the API client, the router, sign-in, the shell, the widgets and the dialogs |
| `nanobase/ui/pages.js` | the platform's own pages: overview, apps, accounts, keys, publishable keys, events |
| `nanobase/ui/app.js` | an application's seventeen tabs |
| `nanobase/ui/console.test.mjs` | the console's own tests — 23 of them, run by `node --test` |
| `nanobase/ui/testdom.mjs` | a small document for those tests: no dependency, no browser |
| `nanobase/src/console.rs` | compiles the five files in and serves them at `/`, `/console.css`, `/console.js`, `/pages.js` and `/app.js` |

The console's tests are not decoration. They load the real page and the
real scripts, sign in, and walk every page and every tab; a page that
throws throws there. `./verify.sh ui` runs them.

**Security headers** are on every answer, the console's HTML included:
`Content-Security-Policy`, `X-Content-Type-Options`, `X-Frame-Options`,
`Referrer-Policy`, `Cross-Origin-Resource-Policy`,
`Cross-Origin-Opener-Policy`, `X-Permitted-Cross-Domain-Policies` and a
`Permissions-Policy` that turns the device APIs off. The content policy
differs by what is answered: an API answer may load nothing at all, and
the console may load only its own script and stylesheet.

**CORS** is per origin at two levels. The platform's list comes from
`--cors` or `NANOBASE_CORS_ORIGINS`; an app may have its own in
`config.cors`, which is what the console's CORS tab writes. An app with
CORS of its own uses it; an app without one inherits the platform's. An
origin that is not on the list gets **no** `Access-Control-Allow-Origin`
header, and the browser refuses to hand it the answer.

**The rate limit** is off by default. `--rate-limit N` (or
`NANOBASE_RATE_LIMIT`) allows that many requests a minute per client
address over a sliding window, and answers `429` with a `Retry-After`.

The comparison that started this — the Node `helmet` package — was
useful for the *list* of headers and for the shape of the answer, and
then unnecessary for the rest: the Rust platform has no `express`, no
`helmet`, no `cors` and no `express-rate-limit`, so there is nothing to
configure and nothing to keep in step with a dependency. The protections
are the platform's own code, in `nanobase/src/middleware.rs`, with the
headers, the CORS rules and the sliding window each in one place and a
test beside it.

**A second leak found and closed.** An app's document holds its database
password, its token and its storage keys, and the API handed the whole
document to anybody who could read the app list: a program holding
`apps:read` could read every app's credentials. The export was
redacted; the API was not.

The document the API hands out now has its secrets taken out, the same
way the shareable export does — the URL is still there, because it says
which database it is, but not the password in it. Beside the document
the answer says which fields hold a secret (`config.database.token`, and
so on), so an editor can say "there is a token here" without being told
the token. The **owner** — the platform's own root credential — may ask
for them with `?includeSecrets=true`; a program with a key may not, and
is told so. The console sends only the fields a person actually
changed, so a save that did not mean to touch a secret does not wipe it,
and the connection test uses the platform's own password rather than the
client's.

**One leak found and closed.** `User::to_value` said "never the password
hash" in its own comment and then put the hash — and the salt — into
every answer that carried a user. `POST /api/auth/login` and
`GET /api/auth/me` were handing the owner's PBKDF2 hash to anybody who
asked. The stored shape and the public shape are now two different
functions, and a test asserts that no answer contains `"hash"` or
`"salt"`.

**Windows, with a todo app.** `nanobase/examples/todo/` is the
walkthrough: build, `init`, `serve`, create the app, put rows in it with
`curl`, and open a plain HTML page that talks to those rows. It ships a
`serve.ps1` — a static file server small enough to read before running —
so the page is served over HTTP rather than from the disk, because a
`file://` page cannot read an `http://` answer.

### An app's own rules

An app may say who may do what with its rows. The rules are JSON in the
app's document (`config.acl`), the evaluator is `uflite`'s, and the
answer is the same in every engine — the rules are about the rows, not
about the database they are in.

| rule | what it does |
| --- | --- |
| `role:resource:method` | `editor:tasks:update` — the role may update the `tasks` resource. A `*` is a wildcard |
| `{{user}}` and `{{role}}` | the caller's own id and role, substituted before the rule is judged |
| a **deny** rule | beats every allow: the rules are OR-ed for allows, and a deny is final |

A check is made against **the row**, not the request: a rule that says
"you may change a task that is not done" is about the row's state now.
A list is filtered row by row **before** the page is taken, so the page
a caller sees is a page of rows they may see. The platform owner is
above the rules — the owner wrote them — and so is a credential with the
`admin` scope. An app with no rules, or with them switched off, is open.

| file | what it is |
| --- | --- |
| `nanobase/src/acl.rs` | the policy, the caller, the substitutions, the checks, the list filter |
| `nanobase/src/service.rs` | the enforced methods: every row operation is made through them |
| `uflite/src/acl.rs` | the evaluator both editions share |
| `nanobase/tests/acl.rs` | 6 tests: hidden rows, unmatched rules, the owner, refused writes, ownership, an open app |

### The history of a configuration

Every apply is recorded, and the record is written **with** the
application — the change and the revision that describes it are one
write, so the history and the application can never disagree about what
is in force. A store that refuses the write leaves the application
exactly as it was: the change is taken back and the revision is
removed, and the answer says the apply failed. A half-applied
configuration is not a state this platform is in.

| route | what it does |
| --- | --- |
| `POST /api/v1/management/config/plan` | what an apply would change — the paths, the values as the world sees them, and the services it would touch. It writes nothing down |
| `POST /api/v1/management/config/apply` | makes the change and records it |
| `PUT /api/v1/management/config` | the same apply |
| `POST /api/v1/management/config/rollback` | applies an earlier revision again |
| `GET /api/v1/management/config-versions` | the history, newest first |
| `GET /api/v1/management/config-versions/{id}` | one revision |
| `POST /api/v1/management/config-plans` | keeps a change plan: what an apply would change, written down so that it can be looked at and applied later |
| `GET /api/v1/management/config-plans` | the kept plans, newest first |
| `GET /api/v1/management/config-plans/{id}` | one kept plan, with the configuration it proposes |
| `POST /api/v1/management/config-plans/{id}/apply` | applies a kept plan, and records it as a revision of its own |

**A revision holds no secret.** It holds the configuration as the world
sees it — redacted, the way every other answer is — and the *paths*
that held a secret: `config.database.token`, `config.database.url`. The
value was never written down, so it cannot leak and it cannot be
restored. The secret stays in the application's own document, where it
was.

**A rollback does not take the credentials away.** Laying an old
revision over the application keeps the secrets the application still
has: the rollback changes the configuration, not the credentials. The
secrets the revision held and the application no longer has are named
in `missingSecrets` — the paths the caller has to give again, said
plainly rather than lost quietly. The rollback is a revision of its
own, so the history is never erased.

**One application's history is never another's.** A revision belongs to
the application it was made for, and the platform keeps the last
`REVISION_LIMIT` of each application's own history.

| file | what it is |
| --- | --- |
| `nanobase/src/platform.rs` | the revision: the id, the app, the time, the author, the version, the checksum, the summary, the status, the configuration and the secret paths |
| `nanobase/src/store.rs` | the `revisions` table in the native store, written with the platform and read back with it |
| `nanobase/src/store_serverless.rs` | the serverless store keeps the whole platform in one row, and the revisions with it |
| `nanobase/src/service.rs` | the atomic apply: the application and the revision, or neither |
| `nanobase/src/api/v1/management.rs` | the plan, the apply, the rollback and the history |
| `nanobase/tests/revisions.rs` | 12 tests: the apply that is recorded, the configuration in force, the plan, the refusal, the redaction, the rollback, the secrets a rollback keeps, the secrets a rollback cannot restore, the revision that is not there, the app that cannot see another's history, the failed write, and the history in order and kept to its limit |

### The cache of a configuration

The platform store is the source of truth. The cache is a copy of what
the store last said, and it is never the authority.

**The key carries the application and the revision.** An entry is read
at one revision and is only served at that one: after an apply, the
entry from the earlier revision describes a configuration that is no
longer in force, and it is not served. The revision is in the key and
not the checksum because the revision is the thing that changes — two
configurations may have the same checksum, and only one of them is in
force.

**A miss reads the platform again**, for the application that was asked
about and no other. One application's configuration is never served for
another's.

**An apply replaces what was kept.** The configuration that was applied
goes into the cache under the revision that applied it, so the next
read is a hit and a read of an earlier revision is not.

**A write that fails leaves nothing behind.** The apply is taken back,
the revision is removed, and the cached configuration is forgotten: the
configuration in force is the one that was there before, and a cache
that served the one that was never applied would be lying.

**A document that changes is read again.** An update, a patch, a
removal, or the platform read from the store once more all forget what
was cached.

**The cache holds no secret.** It holds the configuration as the world
sees it — the redacted one — so a cache that is dumped, logged or
shared carries nothing that has to be kept.

| file | what it is |
| --- | --- |
| `nanobase/src/cache.rs` | the cache: one entry per application and revision, the configuration as the world sees it, and its checksum |
| `nanobase/src/service.rs` | the reading of it: a miss reads the platform, an apply replaces what was kept, and a document that changes is read again |
| `nanobase/tests/config_cache.rs` | 5 tests: the miss, the isolation between two applications, the apply that replaces the stale entry, the failed write, and the key that carries the revision |

### The configuration itself: typed, and holding pointers

Two things the configuration could not say before.

**The provider decides what its block may say.** The configuration was
validated as a whole: a document that named `resend` and carried an
SMTP password was accepted, and nobody could say it was wrong. Now:

- an unknown provider is refused, with its path and the list of the
  ones there are;
- a field of a provider that was not chosen is refused — a Twilio
  account number in a Resend configuration is a credential nobody can
  use;
- the storage, database and mail blocks are checked against the
  provider they name, and the block that is not the app's is carried
  out of the export;
- the mail block is typed: `provider` is required, and each of the
  seven providers has its own fields and the one it cannot do without.

**A document may point at a secret.** The exact text `${SECRET_NAME}`
is a pointer, and it is resolved from an approved source — the
environment for the server, and whatever an embedder hands the API.
The pointer is resolved inside `config` and only there; a pointer to
anything but a `SECRET_*` name is refused; a pointer with nothing
behind it is refused before the apply, with the path of the field; and
the redaction keeps the pointer, so an export is still a document
somebody can use. The resolved value is the platform's to hold: it
lives in the application's own document, and it is never in a
revision, in a log, in an error or in a diagnostic.

A pointer is not a secret value: `meta.includesSecrets` is about
values, so a document that only points at its secrets does not set the
flag — and the document the platform *holds* says so once the pointer
has been followed.

| file | what it is |
| --- | --- |
| `nanobase/src/config.rs` | the typed rules, and the parsing, the resolution and the redaction of a reference |
| `nanobase/src/api.rs` | the API's own source, and `Api::with_secrets` |
| `nanobase/docs/app-config.schema.json` | the same contract, machine-readable |
| `nanobase/tests/provider_config.rs` | 12 tests: the provider rules, and the refusals they earn |
| `nanobase/tests/secrets.rs` | 8 tests: the resolution, the refusal, the redaction and the wiring |

### API keys

A **session token** is a person. An **API key** is a program. Until now
the platform had only the first, so a front end on another origin, a
script, a cron job — anything that is not the owner — had to borrow the
owner's token, which is the platform's most powerful credential and the
one with the longest life.

**A key belongs to exactly one app.** It is made for that app, it may
only see that app, it lists that app only, and it lives in that app's
own database — in the internal collection `_api_keys`, which is not one
of the app's collections and which the row routes refuse. The platform
keeps a **directory**: the app, the key's preview and the id of the row
that holds the key. The hash, the scopes and the expiry are in the app's
database and nowhere else, so a platform file that is read cannot be
used to work out anybody's key.

A key is made in the console (**API keys** in the sidebar) or from the
command line (`nanobase key create APP --name …`), and it can be limited
in four ways:

| limit | what it does |
| --- | --- |
| a **name** | so the key can be found in a list six months later |
| **scopes** | `apps:read`, `apps:write`, `rows:read`, `rows:write`, `files:read`, `files:write`, `admin` — a key that may only read rows may not read the app list, and says so with `403` |
| its **app** | a key belongs to one app: it sees that app only, and lists that app only |
| an **expiry** | a date after which the key is refused with `401 EXPIRED_KEY` |

The secret is shown **once**, at the moment it is made, and only its
SHA-256 hash is stored: a leaked database of platform state does not
leak a usable key. A key can be revoked, and a revoked key is refused
with `401 REVOKED_KEY`. The owner's token still exists and still works
for the privileged operations — making and revoking keys, and everything
else — but it is no longer the credential a program is expected to hold.

**Two versions, kept apart on purpose.** The *directory* has a version,
and it goes up when the app's **set** of keys changes: one is made, or
one is removed. A *key* has a version of its own, and it goes up when
the key **changes** — renamed, its scopes cut, revoked — and it does not
go up when the key is used, because the time a key was last used is not
a permission. The key's version lives in the key's own row, so the
change and the version that says so are one write and cannot disagree:
the key is in the app's database and the directory is somewhere else
entirely, and a promise that spans two stores is a promise that can be
broken by one of them failing.

**A preview may be shared.** The preview is six characters of a
256-bit key, so two keys sharing one is a one-in-sixty-eight-billion
accident. The platform keeps every candidate for a preview rather than
the first one it finds, and the secret itself decides between them —
a key is not refused because another key happened to look like it.

#### Where the key lives, and what that costs

The key's record — the hash, the scopes, the expiry, the revoked flag —
is in the app's own database, in the internal collection `_api_keys`.
The platform keeps a directory: the app, the preview, and the id of the
row. Nothing in the platform can be used as a key, and nothing in the
platform says what a key may do.

**What it buys.** A platform file that is read — a backup, a copy in a
bucket, a log — cannot be used to work out anybody's key: the hash is
in the app's database, beside that app's rows. The keys travel with the
app: an app cloned with its database shares its keys deliberately, and
an app cloned without its database starts with none. And the platform's
own store stays small — a directory, not a list of secrets.

**What it costs.**

- **Verifying a key opens the app's database.** A key is checked by
  reading the app's own row, so an app whose database is unreachable
  cannot authenticate its keys: the answer is a `500`, not a `401`. A
  platform-wide list of hashes would have kept working. That is the
  price of the platform not holding them.
- **Two stores, so no transaction across them.** Making a key writes the
  row first and the directory second, and takes the row back out again
  if the second write fails. The order is chosen so that the failure
  that cannot be undone is the harmless one: a key that exists but is
  not in the directory cannot be *used*, and a directory pointing at a
  row that is not there is a `404` at worst.
- **The key's own version is in the key's own row**, so a change and
  the version that says so are one write. A version that spanned the
  two stores would be a promise one of them could break by failing.
- **Removing an app removes its keys.** The rows are in the app's
  database and go with it, and the directory forgets them. A key that
  outlived its app would be a key with no app, which is the thing a key
  no longer is.

**Migration.** A platform from before this change is read into a legacy
list and moved into the apps the keys named. The hash comes with them,
so a secret that was shown once still works. The move is idempotent — a
row that is already there is not written twice — and it *reads* the
legacy keys rather than taking them, because an app's database that
cannot be opened stops the move with an error, and keys that had been
taken out of the platform would have been written out of it by the next
save. A key that named no app was made for the whole platform, which a
key no longer is: it waits, the platform says so when it starts, and
`nanobase key bind APP ID` gives it an app. A key whose app is gone
waits too, and is reported as orphaned.

| route | what it does |
| --- | --- |
| `GET /api/apps/{app}/keys` | the app's keys, without their hashes |
| `POST /api/apps/{app}/keys` | make a key; the secret is in the answer and nowhere else |
| `GET, PATCH, DELETE /api/apps/{app}/keys/{id}` | one key: read it, change it, remove it |

**A platform from before this change is not stranded.** Its keys are
read into a legacy list and moved into the apps they named — the hash
comes with them, so a secret that was shown once still works. A key that
named no app was made for the whole platform, which a key no longer is:
it waits, the platform says so when it starts, and
`nanobase key bind APP ID` gives it an app.

| file | what it is |
| --- | --- |
| `nanobase/src/apikey.rs` | the key: its hash, its scopes, its app, its expiry, its revocation |
| `nanobase/src/keys.rs` | the key's row in the app's own database, and the collection it lives in |
| `nanobase/src/platform.rs` | the directory: which app a presented key belongs to, and which row holds it |
| `nanobase/src/service.rs` | the key lifecycle, and the migration of an older platform's keys |
| `nanobase/src/api.rs` | the principal: the owner token or an API key, and what each may do |
| `nanobase/src/store.rs` | the native SQLite store: the directory in `meta`, the old keys in `api_keys` until they are moved |
| `nanobase/src/store_serverless.rs` | the serverless store, with the same shape |
| `nanobase/tests/apikeys.rs` | 20 tests: the lifecycle, the scopes, the app binding, the expiry, the revocation, the restart, the migration |

### Deploying

The platform is **one binary and one directory**, and the deployment is
the binary. There is no runtime to install and no database to provision
for the platform's own state: the catalog is a SQLite file beside the
applications' data.

| what | where |
|---|---|
| the image | `nanobase/Dockerfile` — a build stage that compiles the platform and the vendored SQLite, and a runtime stage that carries the binary, `curl` (the platform speaks HTTPS through it; there is no TLS stack of its own) and the certificate bundle that makes an answer from a bucket trustworthy |
| the deployment | `docker-compose.prod.yml` — one service, one volume, a health check against the platform's own `/api/health`, and the environment an operator decides |
| the release | `.github/workflows/release.yml` — a tag builds the binary for Linux (x86-64, arm64), macOS (x86-64, arm64) and Windows, builds the image, and writes a GitHub release with the archives and their checksums. The image goes to `ghcr.io/kethan/mosql` with a tag per release and with `latest` |
| **the first release** | **`v0.1.0`** — https://github.com/kethan/mosql/releases/tag/v0.1.0 — five archives (`nanobase-linux-x86_64.tar.gz` 1,468,910 bytes, `nanobase-linux-aarch64.tar.gz` 1,410,536, `nanobase-macos-aarch64.tar.gz` 1,396,744, `nanobase-macos-x86_64.tar.gz` 1,492,179, `nanobase-windows-x86_64.zip` 1,526,718) and `SHA256SUMS.txt`. The image is `ghcr.io/kethan/mosql:v0.1.0` and `:latest` |
| The release, and the runner that was not there | The first two runs of the release workflow failed, both on the runner and not on the code: the image was pushed without a registry login, and the Intel macOS build asked for `macos-13`, which GitHub retired in December 2025 — no runner claims that label, so the job waited for ever. Both are fixed (`docker/login-action`, and `macos-15-intel`) |
| the guide | `nanobase/docs/deployment.md` — the plain binary, the settings, the reverse proxy in front, the backup, and the checklist before the traffic arrives |

The build context is the repository root, because the platform crate
depends on three siblings by path; `.dockerignore` keeps everything else
out of it.

Two things were added for the deployment and are worth naming: the port
is settable by the environment (`NANOBASE_PORT`), because a container
says everything in the environment and a port is the one thing every
container has to be told; and the platform runs as a user of its own,
so that a root-owned file never lands in a mounted volume.

### The serverless drivers

`mosql-core/` is a crate that talks to the five serverless databases
that matter, **from one connection URL**, so a caller does not have to
know which one it is talking to.

| provider | dialect | endpoint |
| --- | --- | --- |
| Turso / libSQL | SQLite | `https://{host}/v2/pipeline` |
| Cloudflare D1 | SQLite | `https://api.cloudflare.com/client/v4/accounts/{acct}/d1/database/{db}/query` |
| Neon / Vercel Postgres | PostgreSQL | `https://{host}/sql` |
| TiDB Cloud Serverless | MySQL | `https://http-{host}/v1beta/sql` |
| PlanetScale | MySQL (Vitess) | `https://{host}/psdb.v1alpha1.Database/Execute` |

```rust
let driver = AnyServerlessDriver::from_url(
    "postgres://user:pass@ep-cool.us-east-2.aws.neon.tech/mydb",
    transport,
)?;
let rows = driver.execute("SELECT id FROM users WHERE age > $1", &[SqlValue::Int(18)]).await?;
```

**Two dependencies, both of them the JSON layer.** The JSON model, the parser
and the writer come from the repository's own `mosql` crate, whose only
dependencies are `serde` and `serde_json`. There is no `sqlx`, no
Diesel, no OpenSSL, no Tokio, no `url` crate, no base64 crate
and no `chrono` — and the crate builds for a WebAssembly module as
happily as for a server.

**No global state.** No `static`, no `OnceLock`, no environment variable
read inside the driver: a driver owns its configuration and its
transport, and the caller owns the driver. That is what makes it
possible to check a wire protocol with a mock transport and nothing else.

The transport is a trait, and the concrete ones are behind features: a
`curl`-backed transport for a native build — the platform's own answer
to "HTTPS without a registry" — and a host-provided `fetch` for a Worker,
which is what `worker::Fetch::Request` is.

The parameters are dealt with per dialect. PostgreSQL renumbers them to
`$1`, `$2`, …; MySQL inlines them, escaped, so a value cannot change
the statement, and refuses a float that is not finite; SQLite sends them
as arguments, with a whole number as a string, because a JSON number
cannot hold every `i64` exactly and a database row can. A `?` inside a
string, a quoted identifier or a comment is not a parameter, and the
count has to match or the statement is refused before it is sent.

TiDB and PlanetScale keep a session, and it travels with the request, so
`BEGIN` and `COMMIT` reach the same conversation; a statement that fails
gets a `ROLLBACK` before the error is returned.

### The Rust optimisation

The builder used to build a statement out of a dozen `String`s and
join them. It now writes into **one buffer**:

* `rust/src/escape.rs` — `write_escaped` appends instead of returning.
* `rust/src/ops.rs` — filters, operators and updates append.
* `rust/src/validate.rs` — identifiers append.
* `rust/src/json_path.rs` — JSON-path SQL appends.
* `rust/src/builder.rs` — `insert_many` appends columns, escaped
  values and rows into a single statement string.

### The dependencies, measured

Three parts of the platform were carrying a hand-written implementation
of something that already exists, and each was measured against the
best available version of the same thing before it was replaced.

**The cryptographic primitives are RustCrypto's.** The hand-written
SHA-256 ran at 233 MB/s; the same construction reaches 1.27 GB/s on a CPU
with the SHA extensions, because the crate dispatches to the CPU's
instructions at run time. PBKDF2 at the platform's 600,000 rounds goes
from **417 ms to 86 ms**. Argon2id arrives with the same change and
turns a *new* password's hash from 417 ms into **20 ms** — 20.8x faster,
with one allocation where the old code made thirty-two thousand. The
existing PBKDF2 hashes still verify: the algorithm, the cost and the
salt are stored beside the hash, so an existing database keeps working.

**The request parser is `httparse`'s** — the one `hyper` uses — and the
connection keeps its read buffer between requests instead of rebuilding
a reader for each one. The parser is 1.5x faster and its ninety-fifth
percentile fell by 41%; at four connections the server reaches **1.63x**
what it did (87,544 requests a second before, 142,311 now, on two
shared cores). The reply body is bytes now: it used to go through
`String::from_utf8_lossy`, which would have replaced every byte of a
file that is not valid UTF-8.

**The JSON layer is `serde_json`'s**, in its *ordered* mode:
`preserve_order` is on, so a document keeps the order of its keys through
`serde_json` and back — which the SQL depends on, because the column
order of an `INSERT` is the order of the document's keys. The parse is
1.49x faster and the write 1.73x faster, with thirteen fewer
allocations. The document model itself was measured against `indexmap`
as well and kept as it was: a document has a handful of keys, a hash
lookup costs more than walking them, and the map behind every object
doubled the size of the value that holds it.

The dependency guards were revised with them. Three of the crates'
verify scripts said "nothing from a registry", which stopped being true
when the primitives and the parser came in; they now write the pinned
list down and fail if it changes, and print the whole graph so its size
is visible rather than implied. `scripts/deps-check.py` is the shared
implementation, and it is used by every crate so the rule is the same
everywhere.

`ntex` was measured against all of this — 216 crates for a framework
whose parts this platform uses are a small fraction of what it carries
— and not used. The parts it would have replaced are the parts already
written here. The comparison is in `.bench-scratch/NTEX-RESULTS.md`.

---

## 2. Every feature: what is here, what is missing, what is planned

One table per area, one row per feature, and the state of each:

* **here** — it works, and it is tested.
* **partial** — it works, with a limit the row names.
* **missing** — it is not built, and nothing says it will be.
* **planned** — it is on the list; "Pending work" says more.
* **open** — it is a decision nobody has made yet.
* **out** — deliberately not built, and the row says why.

### Apps, and the documents that describe them

| feature | state | what it is |
| --- | --- | --- |
| Create an app | **here** | `nanobase app new`, `POST /api/apps`, or `nanobase app import` for a whole document |
| The app document | **here** | One JSON document: the name and type, the schema (collections and columns), the seed rows, and the config — database, storage, auth, ACL, CORS, email |
| Check a document | **here** | `nanobase validate` — every problem in the file at once, each with the path of the field it is in |
| Read an app | **here** | `app show`, `GET /api/apps/{id}` — by id or by name, and the answer carries the app's human-readable name |
| Change an app | **here** | `PUT` replaces the document, `PATCH` changes part of it, and a change that does not touch a secret does not wipe it |
| Change an app's configuration | **here** | `PUT /api/v1/management/config` — the configuration is laid over the app's own: the sections the caller names are theirs, the sections they do not name stay, and the secrets the platform holds stay too, because the world is never shown them and a caller cannot send back what it was not given |
| The history of a configuration | **here** | Every apply is recorded as a revision — the id, the app, the time, the author, the version, the checksum, the summary, the status, the configuration and the *paths* that held a secret, never the secret itself. `GET /api/v1/management/config-versions` reads it back, one app's history and never another's |
| A change plan | **here** | `POST /api/v1/management/config/plan` — what an apply would change, the values as the world sees them, and the services it would touch. It writes nothing down, and a configuration that does not pass is refused with the reason |
| A change plan that is kept | **here** | `POST /api/v1/management/config-plans` — the plan is written down, so it can be looked at, argued about and applied later (`POST /api/v1/management/config-plans/{id}/apply`). A plan holds no secret: a proposal that would *change* one is refused with the path of the field, a secret the application already holds is not a change and is not carried, and a reference (`${SECRET_NAME}`) is kept as the reference it is. A plan holds the checksum of the configuration it was made against, so a plan whose configuration has moved on says `stale` and is not applied. The plan, the revision and the application are written together. The plan holds what answered when it was made — the connectivity check, kept beside the change — and a service that did not answer is reported rather than refused. The plans live in the platform's own store — a table in the native one, a part of the platform document in the serverless one — so a restart does not lose them. `nanobase/tests/plans.rs`, `nanobase/tests/serverless.rs` |
| A connectivity check | **here** | `POST /api/v1/management/config/check` — two questions, answered apart: is the configuration valid, and do the services it touches answer. A document that does not pass is refused with the reason; a service that did not answer is reported, because a configuration can be valid and still point at a database that is not there. A check is three things: the service answered, the service was asked and did not answer, or the platform could not ask. The driver's own message is kept and the credentials are taken out of it — the URL's own credentials and the secret values the proposed configuration holds, the database token and the bucket's access and secret keys. It writes nothing down, and the kept plan holds what answered when it was made. The database and the storage are the services it can reach: each is asked through a host seam, so the platform never has to know where an app's files live, and a build with no seam says that it cannot say rather than saying the service is fine. The mail and the rest follow their adapters. `nanobase/tests/plans.rs` |
| An atomic apply | **here** | The application and the revision are written together: a store that refuses the write leaves the application exactly as it was, and the answer says the apply failed. A half-applied configuration is not a state this platform is in |
| A rollback | **here** | `POST /api/v1/management/config/rollback` — an earlier revision is applied again, and the rollback is a revision of its own, so the history is never erased. The secrets the application still has stay; the ones it no longer has cannot come back, and the answer names them in `missingSecrets` |
| A provider's own rules | **here** | The provider decides what its block may say: an unknown provider is refused, a field of a provider that was not chosen is refused, and the storage, database and mail blocks are checked against the provider they name. `nanobase/tests/provider_config.rs` |
| A reference to a secret | **here** | A document may point at a secret with `${SECRET_NAME}` instead of carrying it. The pointer is resolved inside `config` from an approved source — the environment for the server, `Api::with_secrets` for an embedder — a pointer with no value behind it is refused before the apply with the path of the field, and the redaction keeps the pointer. `nanobase/tests/secrets.rs` |
| The configuration cache | **here** | The platform store is the source of truth; the cache is a copy of what it last said, keyed by the application **and** the revision. A miss reads the platform again, an apply replaces what was kept, a document that changes is read again, and the cache holds the configuration as the world sees it. `nanobase/tests/config_cache.rs` |
| Export an app | **here** | Redacted by default; `--with-secrets`, or `?includeSecrets=true` for the owner |
| Rename an app | **here** | |
| Remove an app | **here** | The app's id has to be confirmed, and its keys go with it |
| Clone an app | **here** | The configuration and the schema are copied; the rows are omitted, copied or shared — on purpose. A clone of a serverless app has no database until one is named. The clone gets a signing secret **of its own** and none of the source's credentials — its bucket keys, its OAuth client's secret, its mail key, its keys or its people — unless `--inherit-credentials` says otherwise. A copy that fails is rolled back, and the clone is announced only once it is whole, so a crash leaves no half-made app |
| An app's own users signing in | **here** | The application has its own people: `POST /api/v1/auth/signup`, `POST /api/v1/auth/login` and `GET /api/v1/auth/me`, with the token signed by the application's **own** secret — so it is refused by every other application and by the platform itself. The owner may make and change them at `/api/v1/management/users`, and the console's **Users** tab may try the application's own sign-in and sign-up and shows the token they answer with |
| Versioned schema migrations | **missing** | A document is a whole schema at once; there is no path from one schema to the next |
| Scheduled jobs | **missing** | Nothing happens without a request |
| Webhooks on a change | **here** | An application's configuration names the endpoints, and a change to one of its rows is signed and carried there: `nanobase/src/webhooks.rs` makes the request, `nanobase/src/adapter.rs` is the one adapter every provider is a configuration of, and the delivery is recorded so an operator can see what the receiver said. A row that is replaced is `record.updated`, a row that is changed in part is `record.patched`, and the two are told apart. The console's **Webhooks** tab shows the endpoints and the deliveries, and adds an endpoint beside the ones that are there |
| Several rows in one request | **missing** | A row at a time; a bulk write is a loop |

### Rows, and the rules that decide who sees them

| feature | state | what it is |
| --- | --- | --- |
| Rows in every engine | **here** | The same operations in a local file, in memory, in Turso, in D1, in Neon, in TiDB, in PlanetScale, in a service over HTTP and over a socket |
| Filters | **here** | `mosql`'s matcher: comparisons, `like`, `in`, `exists`, and the logical operators |
| Paging | **here** | `page`, `perPage`, `offset`, `limit` |
| A versioned API for the app's rows | **here** | `/api/v1/{collection}` — the app is named by the `x-nanobase-app` header and the collection by the path. A list is `{total, limit, skip, data}`, where `total` counts the rows the caller may see; an error is `{name, message, code, className, errors}` |
| A row replaced whole | **here** | `PUT /api/v1/{collection}/{id}` — the body is the row, so the fields the body does not name are gone; the row keeps its id, and the row as it will be is what the app's rules and the app's columns are judged against |
| Three surfaces, one API | **here** | `/api/v1/platform` — the owner, the apps, the platform's health and events, with no app header at all. `/api/v1/management` — one application, named by the `x-nanobase-app` header: its document, its configuration, its collections, its keys, its methods. `/api/v1` — the app's own rows and files. The old `/api/...` routes are the platform's under their former names |
| The collection editor | **here** | `POST`, `PUT`, `PATCH` and `DELETE` on `/api/v1/management/collections` — a collection is declared, changed and removed without a document being written by hand. The document's own rules decide whether the change is any good, and the refusal names the field; the change is recorded as a revision, and the revision holds the collections as well as the configuration, so what the schema became can be read back. A collection that is removed takes its rows with it and says how many rows went — and the declaration is written down first, so a store that refuses the write leaves the rows where they were and a removal whose rows cannot go puts the collection back |
| Named filters on that API | **here** | `?status=active` and `?age[$gte]=18` — the operators every engine understands. An operator the API does not offer is a 400 and not a filter that quietly matches nothing |
| An app's own rules | **here** | Per-collection rules — `{"permissions": ["*:todos:list"], "check": {…}}` — with `{{user}}` and `{{role}}` filled in from the caller; the owner and the admins are not filtered, and a list is filtered row by row |
| A row's owner | **partial** | Ownership is a rule the app writes, not a column the platform keeps |
| Sorting | **missing** | The rows come back in the engine's order; there is no `sort`. The versioned API does not offer one yet either: the database layer has to sort before the page is cut, which is the same work as letting `uflite`'s service layer answer instead of the platform's own copy |
| Relations between collections | **missing** | A column is a value, not a link; there is no `expand` |
| A field's own rules | **missing** | The rules are per collection, not per field |

### Identity, and who may do what

| feature | state | what it is |
| --- | --- | --- |
| The owner's account | **here** | `nanobase init`, `nanobase login`, `POST /api/auth/login`, `GET /api/auth/me` — PBKDF2 hashing, a signed session token |
| A program instead of a person | **here** | An API key: a token with scopes, an app, an expiry and a preview |
| Two kinds of caller | **here** | A person holds a session token; a program holds a key. The owner may do everything; a key may only touch its own app |
| An application's own people | **here** | `POST /api/v1/auth/signup`, `/login`, `/me`, `/logout` — the identities live in the application's own database, or in the one its configuration names for them, in a collection the row routes refuse. The password is hashed with Argon2id and the hash never leaves |
| The application's own token | **here** | A separate token type: signed with the application's own secret, naming the application that issued it, with an audience and a type of its own. Another application refuses it, and so does the platform |
| A publishable key | **here** | `nbk_pub_…` — the credential a browser may hold. It is in the clear (it is not a secret), it names the application it is for, and it grants nothing by itself: it may read that application's rows, and what it may read is what the application's own rules say a `public` caller may read. It may not write, may not read the application's files, and may not reach the platform's own surfaces |
| An application's own user and the rules | **here** | The user is a `user` to that application's rules, with their own id: `{{user}}` in a rule is them, and the rules decide what they may do |
| Secrets in answers and exports | **here** | Redacted, with the list of the paths that hold one; the owner may ask for them with `?includeSecrets=true`, and a key may not |
| Secrets from the environment | **here** | `SECRET_DATA_DB_URL` and the rest fill a document in on import |
| CORS | **here** | A platform policy and a per-app policy: the origins, the credentials and the preflight's lifetime |
| A rate limit | **here** | Per client, per window |
| The console's security headers | **here** | A content policy, a frame policy and the rest of the browser's answers |
| More than one owner | **here** | The platform's people are accounts of their own: `GET/POST /api/v1/platform/accounts` and `GET/PATCH/DELETE /api/v1/platform/accounts/:id`. Each signs in with their own email and password and may manage the platform. The last one may not be removed — a platform with nobody in it cannot be signed into |
| A key that a person may use | **missing** | Every key is a program |
| Two-factor authentication | **missing** | |

### API keys

| feature | state | what it is |
| --- | --- | --- |
| A key belongs to an app | **here** | The key lives in the app's own database, and the platform keeps a directory that says which app it is for — without the secret |
| Scopes | **here** | `rows:read`, `rows:write`, `files:read`, `files:write`, `apps:read`, `apps:write`, `admin` |
| An expiry | **here** | `--expires-in 30d` |
| A key's own version | **here** | Changing what a key may do is one write; the set of keys is a separate version, and neither moves the other |
| A key's preview | **here** | The first few characters, so a key can be recognised in a list |
| Two keys with the same preview | **here** | Both work: every candidate is checked in its own app's database |
| Keys from an older platform | **here** | Read, cloned and bound; a migration that fails leaves the old keys where they were, and the work can be done again |
| A publishable key | **here** | `nbk_pub_…` — in the clear, naming its application, and read-only. It lives in the application's own rows beside the API keys, in a collection of its own that the row routes refuse. `nanobase/tests/pubkeys.rs`, and `nanobase pubkey` on the command line |
| The secret shown a second time | **missing** | It is shown once, at creation; the platform keeps a hash |
| Key rotation without a gap | **missing** | Two keys may live at once, but nothing schedules the swap |

### The console

| feature | state | what it is |
| --- | --- | --- |
| The app list | **here** | With a search, and paging |
| An app's tabs | **here** | Sixteen of them: overview, database, storage, auth, users, collections, rows, access, CORS, email, keys, publishable, methods, files, config and clone |
| The platform's own pages | **here** | Overview, apps, accounts, API keys, publishable keys and events |
| The platform's accounts | **here** | The people who may manage the platform, each with their own email and password: make one, change the address or the password, remove one — but not the last one |
| The database editor | **here** | The engine, the cloud, the URL and the token — and a connection test before anything is saved, which asks the database itself, so an unreachable cloud fails the test |
| Naming the cloud | **here** | A dropdown beside the engine: automatic, or turso, d1, neon, tidb or planetscale |
| Key management | **here** | Make a key, see its preview, change what it may do, remove it |
| Secrets | **partial** | The console never sees a secret; it says which fields hold one and leaves them alone unless they are typed |
| Editing the schema | **here** | The **Collections** tab: the collections the application declares, and the columns of each |
| Signing in as an app's user | **here** | The **Users** tab may try the application's own sign-in and sign-up, and shows the token they answer with |
| Uploading a file | **here** | The **Files** tab: one request, the bytes in the body, the key and the type in the query string |
| The console's own tests | **here** | `nanobase/ui/console.test.mjs`: the real page and the real scripts in a small document of their own. They sign in and walk every page and every tab; a page that throws throws there. `./verify.sh ui` runs them |
| The console in a real browser | **here** | `nanobase/ui/browser-review.mjs`: a real Chromium, the real page, every page and every tab walked, a screenshot of each, and every console error and failed request collected. It found what the document cannot see — the sign-in card stayed on the page after the sign-in, and the console was drawn behind it before one, because a rule that sets `display` beats the browser's own `[hidden] { display: none }`. The stylesheet keeps the attribute working now, and a test keeps it working |

### The command line

| feature | state | what it is |
| --- | --- | --- |
| Every app operation | **here** | The same code path as the API: one implementation, two front doors |
| The remote mode | **here** | `--url` and `--token` make the command a client of a running platform |
| The key commands | **here** | App-first: `nanobase key list <app>`, and the app is named the way a person would name it |
| The publishable-key commands | **here** | `nanobase pubkey list\|create\|show\|remove <app>` — the same shape as the key commands, and `create` prints the value and nothing else, so `KEY=$(nanobase pubkey create todos --name web)` is the whole of it |
| The account commands | **here** | `nanobase account list\|create\|show\|remove` — the people who may manage the platform. The password is asked for only when it is needed, and it is never printed back; `--password` and `NANOBASE_PASSWORD` keep it out of a shell history. The last one may not be removed |
| The platform's own state | **here** | A local file, or a serverless database — `--db-url`, `--db-token`, `--db-provider` |
| Two editions, one command line | **here** | The full binary and the serverless one; the split is enforced by Cargo features |
| A shell completion | **missing** | |
| An interactive shell | **missing** | |

### Storage, and files

| feature | state | what it is |
| --- | --- | --- |
| The storage configuration | **here** | Local and S3 are stored and checked — the bucket, the region, the keys, the path style — and the configuration makes a live storage service: `nanobase::storage::storage_service` builds it, the local disk or the bucket, and the platform hands it out per app |
| A signed URL for a file | **here** | The service signs them — a presigned PUT and a presigned GET, with SigV4 — and `/api/v1/storage` hands them out |
| The files route | **here** | `GET` and `POST /api/v1/storage`, `GET` and `DELETE /api/v1/storage/{key}` — the same shapes whichever backend is behind them, the disk and the bucket alike |
| The bytes of a file | **here** | `?raw=1` is the file: the platform reads it off the disk, and a bucket answers with a redirect to its signed URL, because the bytes are the bucket's to give. `?download=1` is the grant: the named `publicUrl` if the operator gave one, the platform's own route when they did not, and the bucket's signed URL when the files are in a bucket |

### Events, hooks and extensions

| feature | state | what it is |
| --- | --- | --- |
| Events | **here** | `created`, `updated`, `patched`, `removed` — the same whether the change came from the command line, the API or the console |
| Hooks | **here** | Before, after and on error |
| Custom methods | **here** | `POST /api/apps/{id}/methods/{name}` — the platform calls a function the host registers |
| A plugin system | **missing** | The hooks and the custom methods are the extension points |
| Outbound webhooks | **here** | The envelope, the signature, the guard against a URL the platform may not reach, the delivery log, the routes (`GET`/`PUT /api/v1/management/webhooks`, `…/endpoints`, `…/deliveries`, `…/test`) and the Worker's own delivery, where the host asks and the Worker carries — with the same dispatcher, the same events and the same bounded log as the server's |
| Inbound webhooks | **missing** | Six of the eight major sources need one HMAC verifier; the two that need a curve are the exceptions |

### Databases, and the drivers behind them

| feature | state | what it is |
| --- | --- | --- |
| The engines | **here** | `sqlite`, `memory`, `libsql`/Turso, `d1`, `postgres`, `mysql`, a service over `http://`, a socket over `tcp://` |
| Naming the cloud | **here** | `provider` in the document, `--provider` on the command line, a dropdown in the console: turso, d1, neon, tidb, planetscale |
| A credential beside the URL | **here** | A token on its own, folded into the URL where the provider expects it — the query for libSQL and D1, the password for the SQL engines |
| The platform's own state in a serverless database | **here** | `--db-url`, with `--db-provider` when the URL cannot say |
| The same app in every engine | **here** | One contract, one set of rows, and a test for each engine |
| A plain PostgreSQL or MySQL over TCP | **missing** | A socket speaks this platform's protocol, not PostgreSQL's wire protocol: the drivers speak the databases' own HTTP APIs |
| Connection pooling | **partial** | A handle is kept while an app's settings do not change; a serverless database still opens a connection per request |
| A replica or a failover | **missing** | The URL is one endpoint |
| A migration between engines | **missing** | The rows are copied by a clone; the schema and the data move together, and there is no engine-to-engine migration |

### The serverless drivers (`mosql-core`)

| feature | state | what it is |
| --- | --- | --- |
| The five clouds | **here** | Turso, Cloudflare D1, Neon, TiDB Cloud and PlanetScale |
| The three dialects | **here** | SQLite, PostgreSQL and MySQL, with the parameters written the way each dialect wants them |
| A named cloud | **here** | `?provider=` in the URL, or `DriverConfig::from_url_with_provider` when the caller knows |
| A refusal rather than a guess | **here** | A MySQL host that is neither TiDB nor PlanetScale is refused, with the message that says how to say which one it is |
| The transports | **here** | `curl` for a native build, the host's `fetch` for a Worker |
| No driver dependency | **here** | No `sqlx`, no Diesel, no HTTP client: the JSON comes from this repository's own `mosql` crate, and the crate builds for WebAssembly |
| A `ureq` transport | **out** | The feature exists and is off: it is the one dependency that needs a registry, and `transport-curl` covers the same ground |

### The authentication engine (`better-auth-core`)

| feature | state | what it is |
| --- | --- | --- |
| The plugins | **here** | Bearer JWT sessions, eight plugins, every social provider, OpenID Connect with verified ID tokens |
| The official client | **here** | `better-auth@1.7.27` drives the release binary over HTTP: 22/22 |
| Generic OAuth's transform callbacks, refresh parameters and discovery-derived logout | **out** | The README says why for each; the headers a provider asks for are there |
| A `reqwest` client | **out** | The same reason as the `ureq` transport: the one dependency that needs a registry |

### The Worker edition (`worker/`)

| feature | state | what it is |
| --- | --- | --- |
| The module | **here** | Two imports: the clock and the randomness, and the build fails if it asks for anything else |
| D1 as the source of truth | **here** | |
| KV and R2 | **here** | Optional adapters |
| The end-to-end run | **here** | Wrangler, the protocol, the schema |

### The native edition (`mosql-native/`)

The same engine, off the Worker and onto a socket: one common core, and
three variants that choose the database underneath.

| feature | state | what it is |
| --- | --- | --- |
| The core | **here** | The engine, the socket server, the blob store, the configuration, and the command line: `--check`, `--migrate`, `--url`, `--listen`, `--threads` |
| The three drivers | **here** | `rusqlite` with the SQLite engine bundled, `tokio-postgres` with Rustls, `mysql_async` with Rustls — and no driver's dependency ever reaches the core |
| The suites | **here** | The whole engine against a SQLite file, and against a PostgreSQL, a MySQL and a MariaDB in containers, reached over the wire by the very driver the binary uses |
| The mail | **here** | The Resend transport: one JSON document over HTTPS, no SDK |
| A Redis client | **out** | The Worker has one — `worker/src/redis.rs`, the RESP2 client — and a native server does not yet |

---

## 3. Speed — Rust against JavaScript and Go

### Before, after, and Node.js

The modernization replaced three things the platform had written for
itself. The table is all three implementations on the same machine, on
the same work: **before** is the tree as it stood before the change,
**after** is the tree as it stands now, and **Node.js** is what the
JavaScript implementation does on the same input. The medians are of
five runs; the machine is shared, so the spread is wide.

| | before | after | Node.js 22.22.3 |
|---|---:|---:|---:|
| **The SQL builder** — `find` | 1,131 ns | **1,027 ns** | 4,510 ns |
| `update` | 1,182 ns | **1,182 ns** | 6,096 ns |
| `aggregate` | 1,975 ns | **1,970 ns** | 7,717 ns |
| `insert50` | 2,285 ns | **2,291 ns** | 21,534 ns |
| **The in-memory engine** — `find` | 4,159,088 ns | **4,132,670 ns** | 10,714,753 ns |
| `find+sort` | 5,293,679 ns | 5,586,947 ns | 17,080,669 ns |
| `aggregate` | 4,848,173 ns | **4,223,489 ns** | 6,653,446 ns |
| `updateMany` | 3,906,749 ns | **3,051,296 ns** | 15,264,406 ns |
| `insert1` | 565 ns | 605 ns | **472 ns** — Node wins |
| **The JSON layer** — parse | 3,034 ns, 57 allocs | **2,097 ns, 44 allocs** | 3,024 ns |
| write | 1,628 ns, 13 allocs | **999 ns, 9 allocs** | 1,740 ns |
| **The primitives** — SHA-256, 1 MiB | 4,675,226 ns | **805,913 ns** | 851,880 ns |
| HMAC-SHA256, 4 KiB | 18,570 ns | **3,491 ns** | 7,541 ns |
| PBKDF2-SHA256, 600,000 rounds | 437,033,652 ns | **80,052,943 ns** | 113,714,447 ns |
| **The HTTP request head** | 4,566 ns p50 | **3,078 ns p50** | — |
| **Four concurrent connections** | 71,371 req/s | **116,101 req/s** | — |

The **SQL builder is unchanged**, and that is the point: the JSON layer
was replaced underneath it and the builder did not get slower. The
in-memory engine's `updateMany` is **1.28× faster** and `aggregate` 1.15×,
because both walk every document and so both read every value. The JSON
layer is **1.45× faster to parse and 1.63× faster to write**, and faster
than Node's own JSON on both. The primitives are **5.5× to 8.8× faster**
than the hand-written ones, and faster than OpenSSL's. The request head
is **1.48× faster**.

The whole thing costs 92,896 bytes in the release binary and 32,973 bytes
in the wasm module.

### The SQL builder

20,000 iterations, best of 3.

| case | Rust | JavaScript | Go | Rust vs JS | Rust vs Go |
| --- | --- | --- | --- | --- | --- |
| find | **1,048 ns** | 4,272 ns | 1,685 ns | **4.1× faster** | **1.6× faster** |
| update | **1,168 ns** | 5,417 ns | 2,056 ns | **4.6× faster** | **1.8× faster** |
| aggregate | **1,979 ns** | 7,825 ns | 2,354 ns | **4.0× faster** | **1.2× faster** |
| insert50 | **2,458 ns** | 19,563 ns | 11,518 ns | **8.0× faster** | **4.7× faster** |

### The in-memory engine

Ten thousand documents, best of 3.

| case | Rust | JavaScript | Go | Rust vs JS | Rust vs Go |
| --- | --- | --- | --- | --- | --- |
| find | **2,352,891 ns** | 9,554,465 ns | 3,169,767 ns | **4.1× faster** | **1.3× faster** |
| find+sort | **3,622,289 ns** | 16,169,308 ns | 7,728,377 ns | **4.5× faster** | **2.1× faster** |
| aggregate | **2,852,604 ns** | 5,754,169 ns | 3,165,584 ns | **2.0× faster** | **1.1× faster** |
| updateMany | **1,967,707 ns** | 13,942,502 ns | 3,593,877 ns | **7.1× faster** | **1.8× faster** |
| insert1 | 548 ns | **257 ns** | 623 ns | 0.5× — JS wins | **1.1× faster** |

### The command line

The floor under every other command: how long it takes to start, read
its arguments and print a line.

| command | best | median | peak RSS |
| --- | --- | --- | --- |
| `nanobase --version` | 1.3 ms | 1.4 ms | 10,260 KiB |
| Go equivalent | 1.0 ms | 1.1 ms | 10,292 KiB |
| `node --version` | 3.3 ms | 3.4 ms | 18,816 KiB |

**The goal — Rust faster than JavaScript and Go — is met for every
SQL-builder case (1.2× to 4.7× faster than Go, 4.0× to 8.0× faster
than JavaScript) and every meaningful multi-document in-memory case
(1.1× to 2.1× faster than Go, 2.0× to 7.1× faster than JavaScript).**
The one exception is `insert1`: a single small document inserted into
an in-memory collection is 257 ns in JavaScript and 548 ns in Rust.
That case is dominated by the hash map insertion and the fixed overhead
of the call, not by the query builder, and the gap is 291 ns.

---

## 4. Memory

The peak resident set size — the most the process held at once.

| what | peak RSS | | against Rust |
| --- | --- | --- | --- |
| **Rust** SQL builder | **10,384 KiB** | 10.1 MiB | — |
| **Rust** in-memory engine | **16,968 KiB** | 16.6 MiB | — |
| Go SQL builder | 10,436 KiB | 10.2 MiB | 52 KiB more |
| Go in-memory engine | 20,656 KiB | 20.2 MiB | 3,688 KiB more |
| Node SQL builder | 62,600 KiB | 61.1 MiB | 52,216 KiB more |
| Node in-memory engine | 98,356 KiB | 96.1 MiB | 81,388 KiB more |

**Rust uses the least memory of the three on every comparable
measurement**, and Node uses the most by a wide margin:

* against **JavaScript**: 6.0× less for the builder, 5.8× less for the
  in-memory engine.
* against **Go**: 52 KiB less for the builder (a tie), 1.2× less for the
  in-memory engine.

The two editions of the platform are the same story: the serverless
binary is **42 % of the size** of the full one and holds the same
memory at startup. The console and the security middleware are in the
full edition only, and they are what the full edition grew by.

---

## 5. Pending work

### The seams, and what is behind them

Four traits in this repository say "the host decides how the bytes
travel". They are the shape every optional provider would plug into, and
it is worth being exact about what is behind each one — because a config
field and a working implementation are very different things.

| seam | trait | what is behind it today |
| --- | --- | --- |
| the outbound call | `nanobase::httpclient::HttpClient` | `PlainHttpClient` (`http://` only) and `CurlHttpClient` (both, through the system `curl`) |
| the serverless database | `mosql_core::driver::Transport` | `CurlTransport` and `HostTransport` — five providers implemented over them: Turso, Neon, PlanetScale, TiDB, D1 |
| the object store | `uflite::storage::S3Client` | `nanobase::s3::S3Client` — SigV4 in Rust, over the platform's own HTTP seam, so there is no SDK and no TLS stack. Local disk is implemented in full, in `uflite` |
| the mail | `better_auth_core::auth::Mailer` | `ConsoleMailer` (stderr), `MemoryMailer` (a `Vec`, for tests) and the Resend transport (`better_auth_core::mail`, behind the `mail` feature) |
| the Worker's I/O | `worker::bus::Bus` | D1, KV and R2, all three optional, all three through one question-in-flight bus |

Two more shapes are here without anything behind them, and they are
listed below with the rest of the pending work: `config.auth.redis`
(a `{ enabled, url }` field and no client) and the `Event` enum that
fires in the process but is sent nowhere.

### The rest

| item | state | why |
| --- | --- | --- |
| **A clone's own signing secret** | **here** | Done, and the question it asked is answered: a clone is another application, so it signs its own tokens. The clone gets a signing secret of its own, and it does not carry the source's OAuth client's secret, its bucket keys, its mail provider's key, its identity database or its session cache; `--inherit-credentials` (or `inheritCredentials`) says otherwise, and the answer says which happened. The rows are the source's data, not its credentials: the API keys, the publishable keys and the accounts are not copied, and two applications that share a database each see only their own keys. A session token for the source has never worked on a clone — the token names the application that issued it — and now the secret behind it is the clone's own as well. `nanobase/tests/clone_isolation.rs`, `nanobase/tests/apps.rs` |
| **A clone that fails half way** | **here** | The rows are copied first and the clone is announced afterwards, so the platform never holds a clone whose rows are missing. A copy that fails takes its rows back out, and the clone was never announced, so the person who asked for it gets an error and no app. A *crash* in the middle leaves an application that was never announced, and on disk a directory that belongs to no application — which the platform names when it starts, so it can be removed by hand. The rollback is still not a transaction across the two stores: the copy itself is compensated row by row, and the destination is left as it was, but the platform store and the rows are two writes and not one |
| **The management surface, in full** | **next** | The surface is there — the application, its configuration, its collections, its keys, its methods — and it answers the platform's own questions about one app. The configuration's history is there too: the revisions, the change plan, the atomic apply and the rollback. The collection editor is there too — a collection is declared, changed and removed through the same document the file would have written. What is missing is the rest of the editing: the method editor, the export and the usage |
| **An app's own sign-in endpoint** | **partial** | `/api/v1/auth/signup`, `/login`, `/me` and `/logout` are mounted per app: the identities live in the app's own database, the token is signed with the app's own secret, and the app's rules judge the user. What is missing is the rest of the profile each app gets: its own providers, and the invitations, the reset and the verification that go with a sign-in of its own. |
| **A publishable key** | **here** | Done: `nbk_pub_…`, in the clear, naming its application, and read-only. What it may read is what the application's own rules say a `public` caller may read, so a rule may name that role: `{"permissions": ["public:products:list"]}`. It may not write, may not read the application's files, and may not reach the platform's own surfaces. The console has a **Publishable keys** page beside its **API keys** one, the management surface has `/api/v1/management/publishable-keys`, and the command line has `nanobase pubkey list|create|show|remove` — `create` prints the value and nothing else, so `KEY=$(nanobase pubkey create todos --name "the website")` is the whole of it. |
| **The result of a change, checked** | **here** | Closed, and it was closed before this was written down: a rule's `check` is judged against the row before the change and its `result` against the merged row after it, in `uflite/src/acl.rs` and enforced by `Policy::allows_write` in `nanobase/src/acl.rs`. `nanobase/tests/acl.rs` covers it. The item was left on this list by mistake. |
| **One service, not two** | **next** | `uflite` is the Feathers-style service layer — `find`, `get`, `create`, `update`, `patch`, `remove`, the `{total, limit, skip, data}` envelope, the `$limit`/`$skip`/`$sort`/`$select` modifiers — and the platform keeps a second copy of it in `service.rs`. One copy, so the two cannot drift, is what makes the versioned API's contract the same everywhere. |
| The JavaScript runtime adapters (`src/drivers.js`, `src/client.js`, `src/schemaless.js`) | not ported, **by decision** | I/O glue that would pull in async + TLS + socket crates; the crates here carry only what was measured to pay for itself. |
| `uflite`'s `auth.js` and `sql-adapter-factory.js` | not ported | The same I/O glue; the authentication engine is `better-auth-core` instead. |
| `schemaless`'s MongoDB backend | not ported | It is a driver, not a SQL dialect. |
| Better Auth's generic-OAuth *transform callbacks*, *refresh parameters* and *discovery-derived logout* | deliberately out | The README says why for each. The headers a provider asks for are there. |
| A `reqwest`-backed HTTP client in `better-auth-core` | reserved | It is the one dependency that needs a registry; the feature exists and is off. |
| A `ureq`-backed transport in `mosql-core` | reserved | The same reason. The `transport-curl` transport covers the same ground without a registry dependency of its own, and `transport-worker` covers a Worker. |
| A `LICENSE` file at the repository root | **here** | ISC, at the root, with the year and the holder the rest of the repository declares: `license = "ISC"` matches `package.json`, and `include = ["LICENSE*"]` is already in place for it. |
| **A Redis session cache** | **open** | `config.auth.redis` is a `{ enabled, url }` field and nothing else: there is no client, no RESP encoder and no cache behind it. The only cache in the tree is `worker/src/cache.rs`, over Cloudflare KV, and it is Worker-only. A shared session cache for more than one process is the thing this is for. |
| **The object store, reachable** | **here** | The client is here: `nanobase::s3::S3Client` implements the trait's four calls, with SigV4 written in Rust and checked against Amazon's own test vectors, over the platform's HTTP seam — no SDK, no TLS stack. `storage_service` turns an app's `config.storage` into a live service, and `/api/v1/storage` is the route that reaches it: the files are listed, one is read, one is uploaded and one is removed, with `files:read` and `files:write` to say who may. The bytes are served as well: `?raw=1` gives the file, and `?download=1` gives the grant that says where it is. |
| **A mail that leaves the process** | **partial** | `Mailer` has three implementations now: stderr, a `Vec` in a test, and the Resend transport — one JSON document over HTTPS, no SDK. It is behind the `mail` feature, and it wants a key and the address the mail comes from. SMTP is still not here. |
| **Scheduled jobs and cron** | **open** | `Event` (`Created`, `Updated`, `Patched`, `Removed`) fires in the process, and there is no queue, no worker, no retry and no scheduler. `STATUS.md` says it plainly: *nothing happens without a request*. |
| **Webhooks on a change** | **open** | The events fire and are not sent anywhere. The `hmac` and `sha2` primitives a signed webhook needs are already here — for the API keys — so the signing half is not the work; the dispatch and the retry policy are. |
| **Real-time** | **open** | No SSE and no WebSocket: `websocket`, `EventStream` and `text/event-stream` appear nowhere in the tree. `worker/src/bus.rs` is the shape one would take — the engine asks, the host answers — but it is deliberately one question at a time, and a streaming response wants a different primitive. |
| The crate names on crates.io | **partly taken** | The index was checked: `mosql`, `uflite`, `schemaless`, `nanobase` and `mosql-core` are free, but **`better-auth-core` and `worker` are already published by other people** — `better-auth-core` is at 1.0.0-alpha.5 and `worker` at 0.9.0. Two of them have been renamed already: `schemaless/` publishes as **`mosql-schemaless`** and `worker/` as **`mosql-worker`**, both of which are free. **`better-auth-core` is still its own name**, and it cannot be published until it is renamed — `mosql-auth` is free — which changes the package name and every `use better_auth_core::`, so the decision is left to be made rather than made here. |
| The crates.io publication itself | **one command away** | `scripts/publish-all.sh` publishes the crates in the order the dependencies allow, and waits for the registry to say each one is there before the next is sent. `--dry-run` asks cargo what it would do; `--skip-taken` publishes the five that do not depend on the taken name — `mosql`, `uflite`, `mosql-schemaless`, `mosql-core` and `nanobase`. The credential is the one cargo already has. It has not been run: the machine this was written on has no route to crates.io, so the gate that proves the manifests are publishable is CI's — `cargo publish --dry-run` against the live index for `mosql`, and the same for `nanobase` on all three platforms. |

---

## 6. How it is checked

| crate | gate |
| --- | --- |
| `mosql` | `rust/verify.sh` — fmt, clippy, the tests, **289 builder fixtures and 153 memory fixtures regenerated** against the JavaScript, a `no_std` build and a publish dry-run |
| `uflite` | `uflite/verify.sh` |
| `schemaless` | `schemaless/verify.sh` |
| `nanobase` | `nanobase/verify.sh` — fmt, clippy, the tests, **a `serverless` stage that compiles and tests the second edition**, a dependency check that writes the seven crates from a registry down and fails if the list changes, a publish dry-run, and a size budget that measures **both** binaries and fails if the serverless one is not smaller. **802 tests** and a **`ui` stage that runs the console's own 23 tests**: `nanobase/tests/accounts.rs` covers the two sets of people — the platform's accounts and an application's own — the sign-in each of them gets, the password that never leaves, the address that may not be taken twice, the last account that may not be removed, the application's own signing secret and the sign-in that proves it works, and the statuses a caller is told (404, 409, 422) rather than a 500; `nanobase/ui/console.test.mjs` loads the real page and the real scripts into a document of its own, signs in, and walks every page and every tab — the header's new-app button, the application's own sign-in and sign-up, a file that is uploaded in one request, and a rule that is added without taking the rules that are there away; `nanobase/tests/sigv4.rs` covers the signer against Amazon's own test suite, and `nanobase/tests/s3.rs` covers the client and the wiring — the URL it builds, the headers it signs, the XML it reads, and the service an app's configuration makes; `nanobase/tests/storage.rs` covers the files route — the listing, the one file, the bytes themselves, the download grant, the upload, the removal, the scopes, the name the platform keeps, and the two real backends behind it: the disk that takes the bytes and the bucket that signs them; `nanobase/tests/api_v1.rs` covers the versioned API — the app header, the list envelope, the error envelope, the named filters, the reserved names and the two ways a row is written — the patch that changes the fields it is given and the put that replaces the row whole; `nanobase/tests/surfaces.rs` covers the three surfaces — the platform's own globalness, the management one naming its application with the header, the configuration read, written and validated, the collections listed, a key stopped at the edge of its own app, and the old routes answering as the platform's aliases; `nanobase/tests/revisions.rs` covers the history — the apply that is recorded, the plan that writes nothing down, the configuration that is refused, the secrets that stay out of the revision, the rollback that keeps them, the app that cannot see another's history, and the write that fails and leaves the application as it was; `nanobase/tests/console.rs` covers the console, the security headers, the CORS rules, the rate limit, the search and paging, and the database connection test; `nanobase/tests/acl.rs` covers an app's own rules, and a row replaced whole judged by them; `nanobase/tests/apikeys.rs` covers the keys and the migration; `nanobase/tests/webhooks.rs` covers the outbound webhooks end to end — the envelope, the signature, the events a row change is carried as, the endpoint that is added beside the ones that are there, the guard, and the delivery log; `nanobase/tests/management.rs` covers who may ask the management surface for the webhooks, and the shape every refusal has; `nanobase/tests/redaction.rs` covers the app's secrets; `nanobase/tests/keydirectory.rs` covers the key directory, its versions and the preview collisions; `nanobase/tests/engines.rs` covers the same app in every engine, and a clone whose copy fails; `nanobase/tests/providers.rs` covers naming the cloud — in a document, in a clone, and in the engine that opens the database; `nanobase/tests/provider_config.rs` covers the typed provider rules — the provider that decides what its block may say, the refusal of a field that belongs to a provider that was not chosen, and the mail, storage and database blocks checked against the provider they name; `nanobase/tests/secrets.rs` covers the secret references — the resolution from an approved source, the refusal of a pointer with nothing behind it, the redaction that keeps the pointer, and the wiring of the source into the API; `nanobase/tests/config_cache.rs` covers the configuration cache — the miss that reads the platform again, the stale entry that is not served, the isolation between two applications, the apply that replaces it, the failed write that leaves it alone, and the key that carries the revision; `nanobase/tests/plans.rs` covers the change plan that is kept — the plan that changes nothing, the list of them, the isolation between two applications, the apply that records the plan and the revision together, the plan that has gone stale and is not applied, the refusal of a proposal that would change a secret, the plan that holds no secret even when the application already has one, the reference a plan keeps, the check that says whether the database answers, the check that says whether the storage answers, the check that keeps the password out of the driver's own message and the secret out of the bucket's, the plan that records what answered, and the change that reaches no service the platform can check |
| `better-auth-core` | `better-auth-core/verify.sh` — plus the official `better-auth@1.7.27` client driving the release binary over HTTP: 22/22 |
| `worker` | `worker/verify.sh` and `worker/test.sh` — fmt, clippy, the protocol tests, the schema test, the end-to-end Wrangler run, and a check on the module's import section |
| `mosql-core` | `mosql-core/verify.sh` — fmt, clippy, the tests, a dependency check that refuses a registry dependency, a **wasm32 build with the standard library switched off**, and a stage that compiles every optional transport |
| `mosql-native` | `mosql-native/verify.sh` — fmt, clippy, the tests, and a dependency check that writes the crates from a registry down and fails if the list changes. The suites are real: the SQLite one runs the whole engine against a file, and the PostgreSQL and MySQL ones run it against containers, over the wire, with the very driver the binary uses |
| every crate | `scripts/package-all.sh` — **all eleven, packaged and rebuilt from the tarball**. `cargo publish --dry-run` can only cover `mosql`, because the other ten name a path dependency by version and Cargo will not publish a crate whose dependency is not on crates.io yet. `cargo package` will: it resolves the same way, and the patch the script passes points the registry name back at the crate in this repository — where it will resolve once it is published. The tarball is then extracted and compiled there, so a file left out of `include`, a dependency the published manifest forgot, or a build script that needs something the tarball does not carry fails here rather than on the consumer's machine |

CI gives each stage its own step, so a red X says which stage broke. The
packaging is its own job (`packaged`), because it is the one check that
has to pass for every crate at once.

### The provider audit

A directory of fifty-odd providers across eight pillars — databases, KV,
object storage, email, identity, real-time, jobs and webhooks — was
checked against this tree, row by row. The result is in
[`docs/provider-audit.md`](docs/provider-audit.md), and what the cheapest
useful subset of it would be is in
[`docs/provider-brainstorm.md`](docs/provider-brainstorm.md).

The short version: the fifty providers are **five protocols wearing fifty
URL formats**, and four of the five are HTTP. The tree already has the
HTTP seam. The one primitive that was missing is not a provider — it was
**SigV4**, a signing function that the nine S3-compatible stores share
and that the `hmac` and `sha2` already in this tree can do. It is now
written in Rust as well (`nanobase/src/s3.rs`), against Amazon's own
test vectors, and the nine stores are one endpoint away.

The whole service family — email, SMS, push, realtime, background jobs
and cron, and webhooks — has a plan of its own in
[`docs/service-brainstorm.md`](docs/service-brainstorm.md): the
serverless edition first, every major provider named, and **no new
dependency**. The crypto it needs is mostly already here — HMAC-SHA256,
HMAC-SHA1, SigV4 — and the one asymmetric signature it cannot do yet,
RS256, is derivable from the big-integer arithmetic that already verifies
Google's tokens.

The way the six share one implementation is the **unified adapter**
(`nanobase/src/adapter.rs`): one request, one signature, one HTTP seam,
and a provider is a *configuration* — a URL, a credential, a signature —
rather than a client. The outbound half of the webhooks is the first
thing built on it, and the other five families are the same adapter with
a different URL.

### The architecture contract

The target shape of the platform, and the map from it to this tree, are
in [`nanobase/docs/architecture.md`](nanobase/docs/architecture.md):
three API surfaces — the platform's, the management one, and the flat
runtime one — with `X-Nanobase-App` choosing the application; ten
service areas with an explicit configuration contract each; the
validation and revision lifecycle; the single binary and the single
shared Worker; and the phases, with what is implemented and what is not
in one table.

The first phase of that plan is **done**: the three surfaces are mounted
(`/api/v1/platform`, `/api/v1/management`, `/api/v1`), the router
reserves `platform` and `management` so they may not be a collection's
name, the management surface resolves the header to the application's
own id and checks the credential against it, and the old `/api/...`
routes answer as the platform's aliases. The second phase is **done**:
the revisions, the change plan, the atomic apply and the rollback are
here — the revision is written with the application and read back with
it, a revision holds no secret, and a write that fails leaves the
application as it was — and so are the typed provider-specific
validation, the secret references and the revision-keyed configuration
cache. The connectivity check is a step of its own now: the check
endpoint answers "is it valid" and "do the services answer" apart, and
the kept plan holds what answered when it was made. What is not in it
yet is the shared cache of §8.5: there is one process, and the memory
cache is that process's own.

Ownership is decided there too, in
[`nanobase/docs/tenancy.md`](nanobase/docs/tenancy.md): Nanobase is a
language-independent backend service, organizations own the
applications, and teams come later.
