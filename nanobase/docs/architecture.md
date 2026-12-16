# Nanobase — target architecture and implementation specification

**Status:** the contract this repository is being built towards. It is a
specification, not a description of what the tree does today: §2 says
what the tree does, and §21 says what is implemented, what is planned
and what is not supported at all.

**Repository:** [kethan/mosql](https://github.com/kethan/mosql)
**Branch:** `arena/18598231-mosql`
**Audited commit:** `f767c833a4183f0019058d3ee87efe5fa17ed8e3`
**Tenancy and ownership:** [tenancy.md](tenancy.md)

**How to read it.** §1 is the aim, §2 is the ground truth, §3 to §20 are
the target, and §21 is the map from one to the other. A requirement that
is not in §21 is not yet built. A configuration block that parses is not
a feature: the adapter, the API, the authorization, the error handling
and the tests are the feature.

---

## 1. Project objectives

Nanobase is a configuration-driven backend platform. It provides a
platform control plane and a set of application-scoped backend services
through one unified REST API.

An application should be configurable through a manifest rather than
requiring a separate backend implementation. Its configuration
determines its database, authentication, storage, access control,
messaging providers and the other services.

The implementation follows these principles:

1. **One native binary.** The native Nanobase executable provides both
   the HTTP server and the CLI.
2. **One shared Cloudflare Worker.** The Worker serves all applications
   dynamically. There is no Worker deployment per application.
3. **Separate platform and application data.** Platform configuration and
   ownership data are never stored in an application's database.
4. **Application isolation.** Every application has its own
   configuration, database context, API keys, authorization rules and
   service configuration.
5. **Flat REST APIs.** Resource-oriented endpoints, without a repeated
   resource name and without an application id in every path.
6. **App selection through a header.** App-scoped requests carry
   `X-Nanobase-App`. The application id is not in the path.
7. **HTTP/HTTPS-first integrations.** The first external service
   adapters speak HTTP/HTTPS. TCP-based integrations come later.
8. **Stateless platform JWT authentication.** No cookie authentication
   and no server-side login sessions.
9. **Strict configuration validation.** Unknown keys, invalid types,
   invalid provider combinations and malformed secrets are refused.
10. **Incremental implementation.** The working implementation is
    preserved. It is extended and refactored only where it must be.

The aim is not to rewrite Nanobase. The aim is to evolve this
repository into the architecture described here.

---

## 2. The existing implementation, audited

This is the baseline the target is built on: observations of the code as
it stands, not proposed functionality. The audit was taken at commit
`f767c83`; §2.9 records what has changed since, and §2.10 records the
places where the original audit was imprecise.

### 2.1 The platform API

The unversioned `/api` prefix is the platform's own API. It manages the
installation, not any one application.

| Endpoint | Purpose | In the tree |
|---|---|---|
| `GET /api/health` | Platform health | `nanobase/src/api.rs` |
| `POST /api/auth/login` | Platform owner login | `api.rs` |
| `GET /api/auth/me` | The authenticated platform identity | `api.rs` |
| `POST /api/auth/logout` | Client-side logout; revokes nothing | `api.rs` |
| `GET /api/apps` | List applications | `api.rs` |
| `POST /api/apps` | Create an application | `api.rs` |
| `GET /api/apps/:id` | Read an application | `api.rs` |
| `PUT /api/apps/:id` | Replace an application's data | `api.rs` |
| `PATCH /api/apps/:id` | Update an application's data | `api.rs` |
| `DELETE /api/apps/:id` | Delete an application | `api.rs` |
| `GET, POST /api/apps/:id/keys` | Application API keys | `api.rs` |
| `GET, PATCH, DELETE /api/apps/:id/keys/:keyid` | One key | `api.rs` |
| `POST /api/apps/:id/clone` | Clone an application | `api.rs` |
| `GET /api/apps/:id/db` | The collections an application has | `api.rs` |
| `GET /api/apps/:id/db/:collection` | One collection's rows | `api.rs` |
| `POST /api/apps/:id/db/test` | Test a database configuration | `api.rs` |
| `GET, POST /api/apps/:id/methods` | Custom methods | `api.rs` |
| `GET, PATCH, DELETE /api/apps/:id/methods/:name` | One method | `api.rs` |
| `GET /api/events` | Platform events | `api.rs` |

`POST /api/auth/logout` exists and is honest about what it does: the
platform's JWT is stateless, so the answer is a client-side disposal,
not a revocation.

### 2.2 The application runtime API

The runtime API is already flat, and the application is chosen by the
`x-nanobase-app` header.

| Endpoint | Purpose | In the tree |
|---|---|---|
| `GET /api/v1/health` | Runtime health | `nanobase/src/api/v1.rs` |
| `GET /api/v1/:collection` | List records | `api/v1.rs` |
| `POST /api/v1/:collection` | Create a record | `api/v1.rs` |
| `GET /api/v1/:collection/:id` | Read a record | `api/v1.rs` |
| `PUT /api/v1/:collection/:id` | Replace a record | `api/v1.rs` |
| `PATCH /api/v1/:collection/:id` | Update a record | `api/v1.rs` |
| `DELETE /api/v1/:collection/:id` | Delete a record | `api/v1.rs` |
| `GET /api/v1/storage` | List objects | `api/v1.rs` |
| `POST /api/v1/storage` | Upload or create an object | `api/v1.rs` |
| `GET /api/v1/storage/:key` | One object's metadata | `api/v1.rs` |
| `DELETE /api/v1/storage/:key` | Delete an object | `api/v1.rs` |

The record routes answer `GET`, `PUT`, `PATCH` and `DELETE`. A `PUT` is
a replacement and not a change: the body is the row, the fields the
body does not name are gone, and the row keeps its id.

A list is `{ "total": 42, "limit": 20, "skip": 0, "data": [] }`. A page
is cut by `$limit` and `$skip`, and a named filter uses the ten
operators every engine understands: `$eq`, `$ne`, `$gt`, `$gte`, `$lt`,
`$lte`, `$in`, `$nin`, `$like`, `$exists`. There is no `$sort` and no
`$select`; an operator the API does not offer is a `400` and not a
filter that quietly matches nothing.

The runtime API mounts no application-user authentication routes. It
authenticates the platform principal — the owner's token or an API key
— and checks that the principal may use the selected application.
`auth`, `health` and `storage` are the platform's names and are not
collection names; a collection may not be *called* `storage` either, and
the document refuses that name.

The files route serves the bytes as well as the metadata:
`GET /api/v1/storage/:key?raw=1` is the file itself — the platform
reads it off the disk, and a bucket answers with a redirect to its
signed URL — and `GET /api/v1/storage/:key?download=1` is the grant,
with the URL the bytes are fetched from.

### 2.3 The application manifest

The root is `meta`, `app`, `config`, `schema`, `data`.

| Section | What it holds | In the tree |
|---|---|---|
| `meta` | Version metadata, `includesData`, `includesSecrets` | `config.rs` |
| `app` | Name, type, description | `config.rs` |
| `config.auth` | Features, providers, the app's own signing secret | `config.rs` |
| `config.database` | Type, provider, URL, token | `config.rs` |
| `config.storage` | `local` and `s3` blocks | `config.rs` |
| `config.email` | A free-form object | `config.rs` |
| `config.acl` | The application's own rules | `config.rs` |
| `config.cors` | The application's own origins | `config.rs` |
| `schema` | Collections and columns | `config.rs` |
| `data` | Seed rows | `config.rs` |

The validator is strict: unknown keys are refused, and so are unknown
types, malformed secrets, invalid provider combinations and seed rows
that do not match the schema. `config.api` is the one exception, and it
is an exception by design — see §2.10.

`config.email` is stored and returned and is **not** an operational mail
service in this crate. The Resend transport in the tree belongs to
`better-auth-core/src/mail.rs`, the authentication engine's own mailer.

### 2.4 Databases

The code distinguishes the database *type* (how Nanobase reaches it)
from the *provider* (whose service it is), and the two must stay
separate.

| Piece | What it is | In the tree |
|---|---|---|
| `AppDb` | The abstraction an application talks to | `nanobase/src/db.rs` |
| The factory | Picks the adapter for a configuration | `db/factory.rs` |
| Memory | Ephemeral, per process | `db/memory.rs` |
| SQLite | A file, beside the application | `db/sqlite.rs` |
| HTTP | libSQL/Turso, Cloudflare D1, Neon, TiDB, PlanetScale | `db/http.rs` |
| Provider naming | Which cloud a URL names | `db/provider.rs` |
| `tcp://` | Nanobase's own application-database JSON protocol | `db/tcp.rs` |

The `tcp://` implementation is Nanobase's own protocol and is **not** a
native PostgreSQL or MySQL driver. The native drivers live in their own
crates — `mosql-native-postgres`, `mosql-native-mysql` — and are
separate from the platform's application-database abstraction.

The platform store is separate again: `FileStore` and `MemoryStore` in
`platform.rs`, `SqliteStore` in `store.rs`, `ServerlessStore` in
`store_serverless.rs`.

A memory database is ephemeral: its contents do not survive a restart
and are not shared between instances.

### 2.5 Authentication and security

| Thing | What it is | In the tree |
|---|---|---|
| The platform owner | One owner in the current model — the store keeps a `users` list, but `create_owner_with` refuses a second | `platform.rs` |
| The platform JWT | HS256, `iss`, `exp`, `sub`, `email`, `role` | `jwt.rs` |
| The session lifetime | 24 hours by default | `platform.rs` (`SESSION_TTL_SECS`) |
| API keys | `nbk_` prefixed, SHA-256 hashed, scoped, expiring, revocable | `apikey.rs` |
| Scopes | `apps:read`, `apps:write`, `rows:read`, `rows:write`, `files:read`, `files:write`, `admin` | `apikey.rs` |
| How a key is sent | `Authorization: Bearer …` or `X-Nanobase-Key: …` | `api.rs` |
| CORS, headers, rate limit | Per-origin CORS, the security headers, a sliding-window IP limit | `middleware.rs` |

The platform JWT and the API key are not an application-user
authentication system, and the runtime API must not be described as
having independent app-user login until one exists.

### 2.6 Storage and the other services

Local disk and S3-compatible storage are implemented, and the storage
route reaches them. The service layer also has application management,
database access, API keys, custom methods, hooks and events.

These are not complete operational application services today:

- SMS
- Push notifications
- Operational email delivery in `nanobase`
- General-purpose KV
- Realtime
- Jobs and scheduling
- A complete webhook delivery system
- Independent application-user authentication

### 2.7 The Worker

`worker/` is the **authentication engine** as a Cloudflare Worker: the
same engine the native binary runs, compiled to WebAssembly, asking the
host for D1, KV and R2 through six exported functions. It is not the
Nanobase application runtime and it is not the shared
application-serving Worker.

### 2.8 Compatibility

Nothing is removed to make the architecture look cleaner. Before an
existing API or manifest structure changes:

1. Inspect the implementation and its callers.
2. Identify the compatibility impact.
3. Preserve the behavior, or provide a documented migration.
4. Update the tests and the documentation.
5. Do not call a feature complete until the runtime implementation and
   the tests exist.

### 2.9 What changed after the audit

The audit was taken at `f767c83`. The tree has moved since, and the
route contract in §2.2 is the current one:

- `GET /api/v1/storage/:key?raw=1` serves the bytes, and redirects to a
  bucket's signed URL when the files are in a bucket.
- `GET /api/v1/storage/:key?download=1` returns the grant, whose URL is
  the operator's named `publicUrl`, the platform's own route, or the
  bucket's signed URL.
- `local.publicUrl` is optional: empty is allowed, and an empty value is
  left out of the normalized document.

### 2.10 Where the original audit was imprecise

Three claims in the first pass of this document needed correcting
against the tree, and they are recorded here so that the correction is
not lost the next time the document is read.

| Claim | What the tree says |
|---|---|
| "`config.api` is documented as planned/partial." | It is documented in `nanobase/docs/app-config.md` §4.7, and the validator **refuses** it: `config.api` is not one of the keys `read_config` knows, so a document carrying one is rejected as an unknown key. The gap is already recorded in `nanobase/docs/app-config-review.md` §4 and §6. |
| The storage configuration is shown as a flat `{ type, endpoint, bucket, … }`. | It is nested: `{ "type": "local" \| "s3", "local": { "basePath", "publicUrl" }, "s3": { "endpoint", "bucket", "region", "accessKey", "secretKey", "forcePathStyle" } }`. The provider's own fields live under their own block, and a block that is not the selected provider's is refused. |
| "`nanobase/Cargo.toml` includes `uflite`, which conflicts with the no-UFlite constraint." | The conflict is real and the answer is §19: `uflite` is used by twenty-two modules of this crate — the ACL evaluator, the storage traits and their request parameters, the shared error type, and the boxed-future `block_on`. It is not a stray import, and removing it is not a small change. It stays until a replacement for each use exists. |

---

## 3. The target architecture

Nanobase has three separated API surfaces, served by the same runtime.
They do not need separate binaries and they do not need separate
servers.

| API surface | Base path | Responsibility |
|---|---|---|
| Platform API | `/api/v1/platform` | Global platform administration |
| Management API | `/api/v1/management` | Manage the selected application |
| Application runtime API | `/api/v1` | Application-facing runtime services |

### 3.1 The platform API

It manages the installation as a whole:

- Platform owner authentication.
- Application creation and deletion, and the application list.
- Platform configuration.
- Platform health and operational information.
- Global events and usage.
- Platform-level user and membership management, when multi-user
  platform administration is introduced.

Platform requests are global. They do not carry `X-Nanobase-App`.

### 3.2 The management API

It manages one selected application:

- Read and update the application's configuration.
- Validate it, preview a change, apply it, and roll it back.
- Test the application's database and service integrations.
- Manage collection schemas and custom methods.
- Manage the application's API keys.
- Inspect the application's health, usage and operational status.
- Export the application.

Every management request identifies the application with the header:

```http
X-Nanobase-App: app_001
```

The application id is an identifier, not a credential.

### 3.3 The application runtime API

It is consumed by front ends, application users and backend
integrations:

- CRUD on the application's collections.
- Application-user authentication.
- Application storage.
- KV operations.
- Email, SMS and push operations.
- Realtime connections.
- Job submission and status.
- Webhook operations, where applicable.

Every request carries the same selector:

```http
X-Nanobase-App: app_001
```

It never exposes platform-management capabilities.

### 3.4 App selection and isolation

- `X-Nanobase-App` resolves to an immutable internal application id.
- The immutable id is preferred for production integrations.
- Name resolution may be retained, but it may never resolve
  ambiguously or across applications.
- The authenticated principal is authorized against the resolved
  application.
- The header is never proof of access.
- The resolved application id is in every application-scoped database,
  cache, storage, job, webhook, event and rate-limit key.
- A request never reuses another application's configuration or
  credentials.

The header is mandatory for app-scoped endpoints. The application id
does not go into every URL.

The runtime router treats any first segment as a collection name, and
reserves `auth`, `health` and `storage` for the platform.
`/api/v1/platform` and `/api/v1/management` are two more reserved
names, and the router checks them before it looks for a collection —
so a document may not declare a collection called `platform` or
`management` either.

---

## 4. The REST API

Endpoints marked **planned** are not implemented. Standard methods,
status codes, content types, pagination and error envelopes are used
throughout, and no resource segment is repeated.

### 4.1 Platform API — `/api/v1/platform`

**Authentication**

| Method | Endpoint | Purpose | |
|---|---|---|---|
| `POST` | `/auth/login` | Authenticate the platform owner | implemented |
| `GET` | `/auth/me` | The authenticated platform identity | implemented |
| `POST` | `/auth/logout` | Client-side logout | implemented |

The platform JWT is stateless, so logout cannot revoke a token that has
already been issued. The client discards it. No revocation is claimed
unless a revocation mechanism is deliberately introduced.

**Applications**

| Method | Endpoint | Purpose | |
|---|---|---|---|
| `GET` | `/apps` | List applications | implemented |
| `POST` | `/apps` | Create an application | implemented |
| `GET` | `/apps/:id` | Application metadata | implemented |
| `PATCH` | `/apps/:id` | Update application metadata | implemented |
| `DELETE` | `/apps/:id` | Delete an application | implemented |

Application *configuration* is managed through the management API, not
mixed into platform metadata.

**Cloning**

`POST /api/apps/:id/clone` makes another application out of one. The
body names the clone and says what happens to the rows: `omit` (the
default), `copy` or `share`. The command line is the same thing:
`nanobase app clone <id|name> <new-name> [--data omit|copy|share]
[--database URL] [--inherit-credentials]`.

A clone carries the source's *shape* — its schema, its rules, its
configuration — and not the source's *credentials*. The source's
signing secret, its bucket keys, its OAuth client's secret, its mail
provider's key, its API keys, its publishable keys and its people are
the source's own, and a clone is very often the application that is
deployed where anybody can reach it. So the clone is given a signing
secret of its own, it is given no keys and no accounts, and the
operator who means the clone to speak as the source says so with
`inheritCredentials` — and the answer says which of the two happened.

Two applications that share a database — which is what `share` means —
keep their credentials apart even so: a key belongs to an application,
and each application is shown only its own keys and may change or
remove only its own.

The rows are copied *before* the clone is announced. A copy that fails
takes its rows back out, and the clone was never in the platform, so a
failure leaves no app behind; and a process that stops in the middle
leaves an application that was never announced rather than one whose
rows are missing. What such a crash leaves on disk is a directory that
belongs to no application, and the platform says so when it starts.

**Other platform resources**

| Method | Endpoint | Purpose | |
|---|---|---|---|
| `GET` | `/health` | Platform health | implemented |
| `GET` | `/events` | Platform events | implemented |
| `GET` | `/settings` | Read platform settings | planned |
| `PATCH` | `/settings` | Update platform settings | planned |
| `GET` | `/usage` | Platform-wide usage | planned |

Platform user and membership endpoints arrive with multi-owner
administration. The single-owner model is not presented as a multi-user
system until it is one.

### 4.2 Management API — `/api/v1/management`

Every request needs an authorized management principal and
`X-Nanobase-App`.

**The application**

| Method | Endpoint | Purpose | |
|---|---|---|---|
| `GET` | `/app` | Read the selected application | implemented |
| `PATCH` | `/app` | Update the selected application | implemented |
| `GET` | `/config` | The effective configuration | implemented |
| `PUT` | `/config` | Apply a configuration | implemented |
| `POST` | `/config/validate` | Validate without applying | implemented |
| `POST` | `/config/plan` | Produce a change plan | implemented |
| `POST` | `/config/apply` | Apply a validated configuration | implemented |
| `POST` | `/config/rollback` | Roll back to a revision | implemented |
| `GET` | `/config-versions` | List revisions | implemented |
| `GET` | `/config-versions/:revision` | Read a revision | implemented |
| `POST` | `/config-plans` | Keep a change plan | implemented |
| `GET` | `/config-plans` | List the kept change plans | implemented |
| `GET` | `/config-plans/:plan` | Read a kept change plan | implemented |
| `POST` | `/config-plans/:plan/apply` | Apply a kept change plan | implemented |
| `GET` | `/health` | The application's service health | implemented |
| `GET` | `/status` | Operational status | implemented |
| `GET` | `/usage` | The application's usage | planned |
| `GET` | `/logs` | The application's logs | planned |
| `POST` | `/export` | Export the application manifest | planned |

Configuration operations are transactional: a failed validation or a
failed apply never leaves an application running with half a
configuration.

The apply lays the caller's configuration over the application's own: the
sections the caller names are theirs, and the sections they do not name
stay — the database, the rules, the auth providers. Within a section they
name, the secrets the platform holds stay too, because the world never
sees them and a caller cannot send back what it was not shown. A caller
that sends a value of its own is taken at its word, and that value is the
new one; a caller that sends `null` takes the secret away.

**The plan, the apply and the rollback.** `POST /config/plan` answers
what an apply would change — the paths, the values as the world sees
them, and the services it would touch — and writes nothing down.
`POST /config/apply` (and `PUT /config`, which is the same apply) makes
the change and records it: the application and the revision that
describes it are written together, so the history and the application
never disagree about what is in force. `POST /config/rollback` applies
an earlier revision again — it is a revision of its own, so the history
is never erased — and `GET /config-versions` reads the history back.

**The plan that is kept.** A plan may also be an artefact of its own:
`POST /config-plans` writes one down, `GET /config-plans` lists them
and `GET /config-plans/:plan` reads one back, and
`POST /config-plans/:plan/apply` applies it. The plan holds the
configuration as the world sees it and the paths that hold a secret,
never a secret value, and it holds the checksum of the configuration it
was made against: a plan whose configuration has moved on is stale, and
a stale plan is not applied. The application, the revision and the
plan are written down together.

**A revision holds no secret.** It holds the configuration as the world
sees it, the collections the application declared, and the *paths* that
held a secret, so a rollback can say what the application no longer
holds and the caller has to give again. The secrets themselves stay in
the application's own document, and a rollback keeps the ones the
application still has. The checksum of a revision covers what it holds
— the configuration and the collections — so two revisions that hold
the same thing have the same checksum, and a revision that changed the
schema does not carry the checksum of a change to the configuration
alone.

A long operation answers `202 Accepted` with an operation id and a
resource to poll. It never blocks indefinitely.

**The database**

| Method | Endpoint | Purpose | |
|---|---|---|---|
| `POST` | `/database/test` | Test the configured database | implemented |
| `GET` | `/collections` | List the collections | implemented |
| `GET` | `/collections/:name` | One collection's schema | implemented |
| `POST` | `/collections` | Create a collection | implemented |
| `PUT` | `/collections/:name` | Replace a collection's columns | implemented |
| `PATCH` | `/collections/:name` | Change some of a collection's columns | implemented |
| `DELETE` | `/collections/:name` | Delete a collection, and its rows | implemented |

Schema changes use the same validation and migration safeguards as
manifest changes: the document's own rules decide whether the change is
any good — a name the platform keeps, a column that is a field the
platform writes, a type that is not a type — and the refusal names the
field. A change is recorded as a revision, the way a change to the
configuration is, and the revision holds the collections as well as the
configuration, so a change to the schema can be read back. A collection
that is removed takes its rows with it and says how many rows went.

**The order of a removal is the safe one.** The declaration is written
down first and the rows go after it: a store that refuses the write
then leaves the rows where they were, where removing the rows first
would have taken them away and left the collection behind. A removal
whose rows cannot go puts the declaration back, so the application is
as it was — and the answer says what happened rather than leaving a
half-made state to be found later.

**API keys**

| Method | Endpoint | Purpose | |
|---|---|---|---|
| `GET` | `/keys` | List the application's keys | implemented |
| `POST` | `/keys` | Create a key | implemented |
| `GET` | `/keys/:id` | Key metadata | implemented |
| `PATCH` | `/keys/:id` | Update the allowed metadata or scopes | implemented |
| `DELETE` | `/keys/:id` | Revoke a key | implemented |

The plaintext key is shown once, at creation. The stored hash is never
returned as if it were the key.

**Publishable keys**

| Method | Endpoint | Purpose | |
|---|---|---|---|
| `GET` | `/publishable-keys` | List the application's publishable keys | implemented |
| `POST` | `/publishable-keys` | Create a publishable key | implemented |
| `GET` | `/publishable-keys/:id` | One publishable key | implemented |
| `PATCH` | `/publishable-keys/:id` | Change its name, its expiry or its revocation | implemented |
| `DELETE` | `/publishable-keys/:id` | Remove a publishable key | implemented |

A publishable key is the credential a browser may hold. It is in the
clear — `nbk_pub_<application id>.<random>` — so it may be shown again,
and it names the application it is for, so the platform knows which
application to ask before it reads anything. It may read that
application's rows and nothing else: the application's own rules decide
what a `public` caller may read, and it may not write, may not read the
application's files, and may not reach the platform's own surfaces. The
key lives in the application's own rows, in a collection of its own that
the row routes refuse.

The command line has the same thing: `nanobase pubkey
list|create|show|remove <app>`. `create` prints the value and nothing
else — no "shown only once", and nothing to read around it — because
the value is in the clear and a script takes it as it is.

The three callers are kept apart, because the three are not the same
thing:

| caller | credential | role in the rules | may |
|---|---|---|---|
| the owner | a session token | `owner` | everything, and is above the rules |
| a program | an API key | `admin` or `user` | what its scopes say, in its own app |
| a person | an application's own token | `user` | that application's rows and files |
| a browser | a publishable key | `public` | that application's rows, and only the ones the rules name |

**Custom methods**

| Method | Endpoint | Purpose | |
|---|---|---|---|
| `GET` | `/methods` | List the methods | implemented |
| `POST` | `/methods` | Create a method | planned |
| `GET` | `/methods/:name` | Read a method | planned |
| `PATCH` | `/methods/:name` | Update a method | planned |
| `DELETE` | `/methods/:name` | Delete a method | planned |
| `POST` | `/methods/:name` | Call a method | implemented |

### 4.3 Application runtime API — `/api/v1`

Every request carries `X-Nanobase-App`.

**Collection records**

| Method | Endpoint | Purpose | |
|---|---|---|---|
| `GET` | `/:collection` | List records | implemented |
| `POST` | `/:collection` | Create a record | implemented |
| `GET` | `/:collection/:id` | Read a record | implemented |
| `PUT` | `/:collection/:id` | Replace a record | implemented |
| `PATCH` | `/:collection/:id` | Partially update a record | implemented |
| `DELETE` | `/:collection/:id` | Delete a record | implemented |

Neither `/api/v1/:collection/:collection` nor
`/api/v1/apps/:appid/:collection` is used.

**Application authentication** — `/auth` is reserved for it

| Method | Endpoint | Purpose | |
|---|---|---|---|
| `POST` | `/auth/register` | Register an application user | planned |
| `POST` | `/auth/login` | Authenticate an application user | planned |
| `POST` | `/auth/token` | Exchange or refresh a token | planned |
| `GET` | `/auth/me` | The current application user | planned |
| `PATCH` | `/auth/me` | Update the permitted profile fields | planned |
| `POST` | `/auth/logout` | Client-side token disposal | planned |

These stay planned until an independent application-user identity and
token implementation exists. The platform owner's JWT is never an
application user's JWT.

**Storage** — the existing route, extended only where needed

| Method | Endpoint | Purpose | |
|---|---|---|---|
| `GET` | `/storage` | List the objects | implemented |
| `POST` | `/storage` | Upload or create an object | implemented |
| `GET` | `/storage/:key` | Read or download an object | implemented |
| `DELETE` | `/storage/:key` | Delete an object | implemented |

**Service operations** — reserved names, implemented only when the
adapter and its security checks are ready

| Method | Endpoint | Purpose | |
|---|---|---|---|
| `GET` | `/kv/:key` | Read a KV value | planned |
| `PUT` | `/kv/:key` | Set a KV value | planned |
| `DELETE` | `/kv/:key` | Delete a KV value | planned |
| `POST` | `/email` | Send mail | planned |
| `POST` | `/sms` | Send an SMS | planned |
| `POST` | `/push` | Send a push notification | planned |
| `GET` | `/realtime` | A realtime connection or stream | planned |
| `POST` | `/jobs` | Submit a job | planned |
| `GET` | `/jobs/:id` | A job's status | planned |
| `POST` | `/webhooks` | Create a webhook | planned |
| `GET` | `/webhooks` | List the webhooks | planned |
| `DELETE` | `/webhooks/:id` | Remove a webhook | planned |

Inbound webhook delivery uses a configured endpoint path and is
authenticated by its own secret or signature. A webhook URL and an
endpoint id are not authentication.

---

## 5. The application manifest

The manifest is the central definition of an application: portable,
versioned, and the same shape it has today.

```json
{
  "meta": {},
  "app": {},
  "config": {},
  "schema": {},
  "data": {}
}
```

The root shape is not replaced with a new format.

### 5.1 Metadata

```json
{
  "meta": {
    "nanobaseVersion": "1",
    "configVersion": 1,
    "includesData": true,
    "includesSecrets": false
  }
}
```

- `nanobaseVersion` names the compatibility target.
- `configVersion` names the manifest schema version.
- `includesData` says whether seed data is included.
- `includesSecrets` says whether actual secret values are included.
- A future `configVersion` is refused, not reinterpreted.
- A version change comes with an explicit migration.
- An old manifest is never read with new field meanings.

The exact version value follows the conventions the repository already
uses.

### 5.2 Application metadata

```json
{
  "app": {
    "name": "Example App",
    "type": "local",
    "description": "Example application"
  }
}
```

The platform assigns the immutable application id. An import or an
update may not overwrite it.

### 5.3 The target configuration

```json
{
  "config": {
    "auth": {},
    "database": {},
    "storage": {},
    "email": {},
    "sms": {},
    "push": {},
    "kv": {},
    "realtime": {},
    "jobs": {},
    "webhooks": {},
    "acl": {},
    "cors": {},
    "api": {}
  }
}
```

This is the target, not a statement that every block exists. The
validator is extended deliberately, one block at a time, and each block
follows the same design:

- An explicit enabled or disabled state where one is meaningful.
- A provider discriminator.
- A transport discriminator where one is meaningful.
- Provider-specific settings.
- Secret references, not plaintext credentials, in ordinary manifests.
- Strict validation of the provider's own fields.
- A documented capability set.
- A runtime adapter that actually implements the configured capability.

Free-form service configuration is never accepted and then presented as
operational.

---

## 6. The service configuration contracts

What the implementation should support, and how it is structured. None
of this is a claim that a provider is connected.

### 6.1 Database

The distinction between type, provider and transport is retained.

```json
{
  "database": {
    "type": "http",
    "provider": "turso",
    "url": "${SECRET_DATABASE_URL}",
    "token": "${SECRET_DATABASE_TOKEN}"
  }
}
```

- **Type** — how Nanobase reaches the database: `memory`, `sqlite`,
  `http`, or Nanobase's own `tcp` protocol.
- **Provider** — whose service it is: `turso`, `d1`, `neon`, `tidb`,
  `planetscale`, and the others the adapters know.
- **URL** — the endpoint, or the path for a file.
- **Token** — the credential, where one is needed.
- **Options** — only the options the adapter documents.

Type and provider are never confused. New adapters arrive through the
existing abstraction and factory, not as provider-shaped code in the
API handlers. The first external integrations speak HTTP/HTTPS; native
PostgreSQL and MySQL drivers are a later phase, and the `tcp://`
Nanobase protocol is never renamed to look like one.

A memory database is documented as ephemeral and instance-local. It
promises neither durability nor cross-instance consistency.

Every application gets its own database instance, or a correctly
namespaced context. Connections are not shared across applications
unless the adapter guarantees safe isolation.

### 6.2 Authentication

Two domains, never interchangeable: platform authentication, which
grants administration, and application authentication, which
authenticates an application's users.

`config.auth` is extended without breaking its current fields. The
target shape, aligned with the structs that exist before it is
implemented:

```json
{
  "auth": {
    "enabled": true,
    "features": {
      "emailPassword": true,
      "anonymous": false,
      "phoneOtp": false
    },
    "secret": "${SECRET_AUTH_SECRET}",
    "identityProviders": {
      "google": { "enabled": false, "clientId": "${SECRET_GOOGLE_CLIENT_ID}", "clientSecret": "${SECRET_GOOGLE_CLIENT_SECRET}" },
      "github": { "enabled": false, "clientId": "${SECRET_GITHUB_CLIENT_ID}", "clientSecret": "${SECRET_GITHUB_CLIENT_SECRET}" },
      "apple": { "enabled": false, "clientId": "${SECRET_APPLE_CLIENT_ID}", "clientSecret": "${SECRET_APPLE_CLIENT_SECRET}" }
    },
    "token": { "accessTtlSeconds": 3600, "issuer": "nanobase", "audience": "example-app" },
    "password": { "minLength": 8 },
    "otp": { "enabled": false, "length": 6, "ttlSeconds": 300, "maxAttempts": 5, "resendCooldownSeconds": 60 }
  }
}
```

The application-user store is separate from the platform owner identity.
It lives in the application's configured database, or in an explicitly
configured authentication store.

**JWT rules**

- Platform JWTs are never application access tokens.
- Platform and application tokens carry distinct issuers and audiences.
- Signature, issuer, audience, expiry and token type are all checked.
- The application id is in the app-user token's context.
- Signing keys stay out of API responses, logs and exports.
- Key rotation, if introduced, carries key ids and a controlled overlap.

The existing platform implementation signs with HS256 and nothing else.
No other algorithm is claimed until the implementation and its
validation tests exist.

**The stateless trade-off.** A stateless access token cannot be revoked
instantly without server-side state. That trade-off is respected. When
immediate revocation is required, a revocation mechanism is designed
deliberately — no hidden session storage behind the word "stateless".

### 6.3 Storage

`config.storage` and its local and S3-compatible behavior are preserved.

```json
{
  "storage": {
    "type": "s3",
    "s3": {
      "endpoint": "${SECRET_STORAGE_ENDPOINT}",
      "bucket": "example-app",
      "region": "auto",
      "accessKey": "${SECRET_STORAGE_ACCESS_KEY}",
      "secretKey": "${SECRET_STORAGE_SECRET_KEY}",
      "forcePathStyle": true
    }
  }
}
```

- The local and S3-compatible adapters are preserved.
- Cloudflare R2 works through the S3-compatible adapter with its own
  endpoint and credentials.
- Object keys are application-scoped.
- One application cannot read, overwrite or delete another
  application's objects.
- Upload size and content-type policies are enforced.
- Bucket credentials and secret URLs are never exposed.
- Direct client access uses short-lived signed URLs.
- A private object is not exposed because its URL is known.

Provider selection and transport remain separate concepts.

### 6.4 Email

Email becomes an operational service, not a stored blob of JSON.

```json
{
  "email": {
    "enabled": true,
    "provider": "resend",
    "transport": "https",
    "from": { "name": "Example App", "email": "no-reply@example.com" },
    "replyTo": "support@example.com",
    "apiKey": "${SECRET_EMAIL_API_KEY}",
    "defaults": { "timeoutMs": 10000 }
  }
}
```

Provider candidates: Resend, Postmark, SendGrid, Mailgun, Amazon SES,
Brevo. Support is explicit — no provider string is accepted and
forwarded to a generic URL.

The adapter sends a single message, several recipients where the
provider allows it, a subject, a text body, an HTML body, a reply-to
address, and attachments only where they can be handled safely. It
returns the provider's message id and a normalized error, and it
applies a timeout and the rate limit.

Recipients and senders are validated. Arbitrary sender spoofing outside
the configured identities is refused. Message bodies, API keys and
sensitive attachments are never logged. Transient failures are retried;
permanent rejections are not. Where the provider supports it, an
idempotency key prevents a duplicate delivery after an uncertain
network failure.

SMTP is not the first transport unless the HTTP/HTTPS-only constraint is
deliberately changed.

### 6.5 SMS

SMS is an application service, configured independently of
authentication. Authentication may use it for OTP; the adapter itself
stays reusable.

```json
{
  "sms": {
    "enabled": true,
    "provider": "twilio",
    "transport": "https",
    "from": "+10000000000",
    "accountSid": "${SECRET_SMS_ACCOUNT_SID}",
    "authToken": "${SECRET_SMS_AUTH_TOKEN}",
    "defaults": { "timeoutMs": 10000 },
    "otp": { "enabled": true, "length": 6, "ttlSeconds": 300, "maxAttempts": 5, "resendCooldownSeconds": 60 }
  }
}
```

The fields are provider-specific. A Twilio configuration does not
accept MSG91-only fields, and the other way round.

International candidates: Twilio, Telnyx, Vonage, Plivo, Bird, Infobip,
Sinch. India-focused candidates: MSG91, Gupshup, Exotel, Kaleyra. The
first providers are chosen by concrete integration requirements, not by
claiming all of them.

The adapter normalizes one operation:

```text
send(to, message) -> provider result
```

The result carries the provider, the provider's message id where there
is one, and the delivery-submission status. A successful API response
is not a delivery.

Where a provider and a country need them, the configuration carries a
sender id, a DLT entity id, a DLT template id, or a route or message
category. Those fields are validated only for the providers and the
countries that use them.

**OTP** is Nanobase's own, not the provider's:

- Generated with a cryptographically secure source.
- Stored only in a protected representation.
- Expiring strictly, with a maximum attempt count and a resend
  cooldown.
- Not replayable after a successful verification.
- Rate-limited by app, destination, IP and identity.
- Answered with generic errors that disclose neither an account nor a
  number.
- Never logged, and never in an API error.
- Verified so that two concurrent verifications cannot both succeed.

### 6.6 Push

```json
{
  "push": {
    "enabled": true,
    "provider": "fcm",
    "transport": "https",
    "projectId": "example-project",
    "clientEmail": "${SECRET_FCM_CLIENT_EMAIL}",
    "privateKey": "${SECRET_FCM_PRIVATE_KEY}",
    "defaults": { "timeoutMs": 10000 }
  }
}
```

Candidates: FCM, APNs, OneSignal, Expo Push, Amazon SNS. Their
credentials and payloads differ, so the configuration and the adapter
are provider-specific.

The service registers and removes device tokens, sends to one device and
to a controlled group, carries platform-specific notification data,
supports data-only messages where the provider does, normalizes the
provider's answer, handles invalid tokens, and applies request limits.
Device tokens are sensitive: they never cross an application boundary
and never appear in routine logs.

### 6.7 KV

Application-scoped key-value operations. Not a replacement for the
application's own database.

```json
{
  "kv": {
    "enabled": true,
    "provider": "cloudflare-kv",
    "transport": "https",
    "namespace": "${SECRET_KV_NAMESPACE}",
    "accountId": "${SECRET_KV_ACCOUNT_ID}",
    "apiToken": "${SECRET_KV_API_TOKEN}",
    "defaults": { "ttlSeconds": 3600 }
  }
}
```

Candidates: Cloudflare Workers KV, Upstash Redis REST and other
explicitly supported HTTP providers. The first implementation does not
require a TCP Redis connection.

The operations are get, set and delete, with listing, expiry and
metadata where the provider and the security model allow them. Every
key is namespaced by the application id, even inside a shared provider
namespace. The maximum key size, the maximum value size, the default
TTL and the maximum TTL are all defined. Strong consistency is not
promised unless the provider guarantees it, and an eventually
consistent store is never used for authorization revocation or another
strict-consistency decision. Provider credentials never reach a client.

### 6.8 Realtime

Application clients receive application-scoped updates.

```json
{
  "realtime": {
    "enabled": true,
    "provider": "cloudflare",
    "transport": "websocket",
    "options": { "maxConnections": 1000, "heartbeatSeconds": 30 }
  }
}
```

Implementations: a shared Cloudflare Worker with Durable Objects for
connection coordination, Ably, Pusher, or another explicit managed
provider.

Connections are authenticated with application credentials, and the
application context is resolved before any channel is joined. Channels
and rooms are namespaced by the application id. Subscribing and
publishing are authorized separately. Per-application connection and
message limits are enforced, and message sizes are bounded. Disconnects
and heartbeat timeouts are handled. A client-supplied channel name is
never proof of authorization.

The HTTP-first constraint still holds: a WebSocket is an HTTP upgrade, a
persistent connection, not permission to introduce arbitrary TCP
database dependencies. Realtime is its own capability — ordinary REST
events are not realtime delivery.

### 6.9 Jobs and scheduling

```json
{
  "jobs": {
    "enabled": true,
    "provider": "cloudflare-queues",
    "transport": "https",
    "defaults": {
      "maxAttempts": 5,
      "timeoutMs": 30000,
      "backoff": { "initialMs": 1000, "maxMs": 60000, "multiplier": 2 }
    },
    "scheduler": { "enabled": false, "timezone": "UTC" }
  }
}
```

Providers: Cloudflare Queues and scheduled Worker triggers, Upstash
QStash, other managed queue and scheduler providers with HTTP APIs.

Queues are application-scoped, or job identities are namespaced. Jobs
have ids, status, retry policies, a bounded execution time, idempotency
support, and dead-letter handling where the provider has it. A schedule
has an explicit timezone. Client-submitted jobs are permission-checked,
and a user-submitted job is never the same thing as a trusted internal
scheduled one.

Arbitrary user-provided shell commands and unrestricted code are never
executed as a job. A queued job is not a synchronous custom method, and
the two keep separate runtime and failure semantics.

### 6.10 Webhooks

Outbound delivery and inbound reception.

```json
{
  "webhooks": {
    "enabled": true,
    "outbound": {
      "timeoutMs": 10000,
      "maxAttempts": 5,
      "signingSecret": "${SECRET_WEBHOOK_SIGNING_SECRET}",
      "events": ["record.created", "record.updated", "record.patched", "record.deleted"]
    },
    "inbound": {
      "enabled": false,
      "signingSecret": "${SECRET_INBOUND_WEBHOOK_SECRET}"
    }
  }
}
```

**Outbound.** The four events are `record.created`, `record.updated`,
`record.patched` and `record.deleted`: a row that is replaced is an
update, a row that is changed in part is a patch, and the two are told
apart so a receiver may hear about one and not the other. An
application's own document is not a row and is never carried out.

The permitted event types are configured. Payloads are
signed with an HMAC signature, and carry a timestamp and an event id
for replay protection. Timeouts are bounded, transient failures are
retried with backoff, permanent failures are not retried forever, and
the delivery status and attempt count are tracked. Idempotency is
supported at the event level. One application cannot read another
application's webhook history.

**Inbound.** Signatures are validated in constant time, expired
timestamps are refused, event ids prevent replay, request sizes are
bounded, requests are rate-limited, and authentication failures are
answered generically. The delivery metadata is stored without keeping
sensitive payloads longer than it has to be kept.

**SSRF.** An outbound webhook URL is untrusted input. Loopback,
link-local and private targets are refused by default; DNS results are
re-checked at connection time; redirects to a blocked destination are
prevented; the scheme is HTTPS by default; platform-internal services
and cloud metadata endpoints are unreachable; and egress controls are
applied where the runtime supports them. Arbitrary URL fetching is
never an unrestricted platform capability.

**What is built today.** The outbound half is in the tree; the inbound
half is not.

| part | where | state |
|---|---|---|
| the unified outbound adapter | `nanobase/src/adapter.rs` | ✅ bearer, basic and header credentials; the standard, hex and base64 signatures; the caller's own headers |
| the webhook service | `nanobase/src/webhooks.rs` | ✅ the events, the envelope, the delivery, the delivery log, the guard — the scheme, the host, the address written down, and the addresses the host resolves to |
| the configuration | `nanobase/src/config.rs` (`config.webhooks`) | ✅ the endpoints, the events, the credential, the secret reference, the redaction |
| the routes | `/api/v1/management/webhooks`, `…/endpoints`, `…/deliveries`, `…/test` | ✅ |
| the console | the **Webhooks** tab of an application | ✅ an endpoint is added beside the ones that are there |
| the Worker delivery | `worker/src/webhooks.rs`, `POST /_nanobase/webhooks/deliver` | ✅ the host asks, the Worker carries; the same dispatcher, the same events and the same bounded log as the server's |
| the retries and the queue | — | ❌ a failed delivery is recorded as failed, and the queue is the next piece |
| inbound | — | ❌ |

The configuration an application holds is a list of endpoints rather than
a single block, because the platform is a host for more than one
receiver:

```json
{ "webhooks": {
    "enabled": true,
    "events": [],
    "endpoints": [{
      "id": "primary",
      "url": "https://example.com/hook",
      "secret": "${SECRET_HOOK}",
      "events": ["record.created", "record.updated"],
      "signature": "standard",
      "signatureHeader": "X-Example-Signature",
      "auth": { "kind": "bearer", "token": "${SECRET_HOOK_TOKEN}" },
      "headers": { "X-Tenant": "acme" }
    }]
  } }
```

The endpoint's own block is the same shape the unified adapter uses, so a
receiver that wants another signature style or another credential is a
different value and not a different client.

The guard is applied before the request is made, and the host is looked
up first: a name that resolves to a loopback, private, link-local or
unique-local address is refused the same way an address written down is.
The lookup is the server edition's — a Worker has no resolver of its own,
and the host's `fetch` is the sandbox the request is made in — so there
the name and the written-down address are what is checked.

---

## 7. Cross-cutting configuration

### 7.1 ACL

The existing `config.acl` model and its semantics are preserved,
including the difference between the pre-image check and the post-image
check, the field-level permissions, the deny rules, the restrictive
fields, the row-level checks and the built-in integration.

ACL enforcement is not weakened while the new services arrive. Every new
service operation defines its own authorization requirements: reading a
record, sending an SMS, publishing a realtime message and submitting a
job are four different permissions.

A disabled ACL, or an application with no restrictive rules, is open
today. That is documented accurately, and a secure default is considered
for newly created applications — without silently changing the access
semantics of the applications that already exist.

### 7.2 CORS

The existing configuration and validation are preserved: explicit
allowed origins, explicit allowed methods and headers, credentials only
where they are needed and only with compatible origin rules, correct
preflight handling, per-application selection, and never a wildcard
origin with credentialed requests.

### 7.3 API limits

`config.api` is documented as partial and is refused by the validator
today. It becomes a validated operational configuration, bounded by
platform-level hard limits:

```json
{
  "api": {
    "pageSize": 25,
    "maxLimit": 100,
    "maxBodyBytes": 1048576,
    "requestTimeoutMs": 30000,
    "rateLimit": { "enabled": true, "requests": 100, "windowSeconds": 60 }
  }
}
```

An application configures no unlimited request bodies, no unlimited
pagination and no unlimited execution time.

### 7.4 Secrets

The existing secret-reference mechanism is used and extended
consistently:

```json
{ "apiKey": "${SECRET_EMAIL_API_KEY}" }
```

- References resolve only from approved secret sources.
- Values never come back in a normal configuration read.
- Values never appear in logs, errors, diagnostics or routine exports.
- A redacted read says that a secret is configured without disclosing
  it.
- A partial update that omits a secret preserves the existing one.
- Replacing a secret is explicit.
- References are validated before a configuration is applied.
- Credentials are never stored in application source code or in a
  public manifest.

`meta.includesSecrets` keeps its meaning, and is validated against the
actual secret paths. An export that excludes secrets carries valid
references or redacted placeholders — never an empty credential that
looks operational.

---

## 8. Validation and lifecycle

Configuration is a versioned contract, not an arbitrary JSON document.

### 8.1 The stages

1. Parse the JSON.
2. Validate the root structure.
3. Validate the manifest version.
4. Validate each known configuration block.
5. Refuse unknown keys.
6. Validate the provider discriminators.
7. Validate the provider-specific keys.
8. Validate the required fields and their types.
9. Validate URLs, ranges, limits and enumerations.
10. Resolve and validate the secret references.
11. Validate the schema and the seed data.
12. Validate the relationships between settings.
13. Produce structured validation errors.

A configuration is valid for the selected Nanobase version and the
selected provider combination.

### 8.2 Provider-specific validation

Each provider has its own configuration type and its own validator. A
Resend configuration takes Resend credentials and fields; a Twilio
configuration takes Twilio's; an FCM configuration takes FCM's; an
S3-compatible configuration takes its supported endpoint and credential
fields. A provider's keys are refused when the selected provider does
not support them. There is no giant permissive object with arbitrary
keys.

### 8.3 Applying a configuration

1. Read and authorize the selected application.
2. Parse and validate the proposed manifest.
3. Generate the change plan.
4. Identify the affected resources and adapters.
5. Confirm the change is safe to apply.
6. Persist the new revision.
7. Construct or update the service instances.
8. Publish the new effective configuration.
9. Invalidate the stale configuration and adapter caches.
10. Report the final status.

A failure never leaves a half-updated running application. Where a
provider can only be checked by a live request, syntax validation and
connectivity testing are reported separately.

**The change plan is an artefact of its own.** Step 3 writes a plan
down, not just an answer: the plan holds the configuration as the world
sees it, the paths that hold a secret, and the checksum of the
configuration it was made against. Step 5 is answered by that checksum:
a plan whose configuration is no longer in force is stale, and a stale
plan is refused rather than applied to a configuration nobody looked
at. The plan, the revision and the application are persisted together,
so the three never disagree about what happened.

**The connectivity check is a step of its own.** Where a provider can
only be checked by a live request, syntax validation and connectivity
testing are reported separately: a document that does not pass is
refused with the reason, and a service that did not answer is
*reported* — a configuration can be perfectly valid and still point at
a database that is not there. The check is made once and written into
the plan beside the change, so the plan says what answered when it was
made; the plan's own guard is still its checksum. The check covers the
database and the storage today, and the mail and the rest follow their
adapters. Each service is asked through a host seam — the platform
does not know where an app's files live, so the host opens the
configuration and says whether it answered — and a build with no seam
says that it cannot say rather than saying the service is fine. What a
service says is scrubbed of the secrets the configuration holds before
it is shown.

### 8.4 Revisions

A revision records the application id, the revision id, the
configuration version, the creation time, the author or source, the
manifest checksum, a non-secret summary of the change, and the apply
status. Plaintext secrets are never stored in the history. A rollback
creates a new revision that restores an earlier effective
configuration; it does not erase the history.

### 8.5 Caching

The platform store stays the source of truth. A cache — in process
memory, in a shared cache, or in Cloudflare KV — is a cache:

- The key carries the application id and the revision or checksum.
- An apply invalidates or replaces the effective cache.
- A per-instance memory cache is never treated as shared state.
- An eventually consistent KV is never the authority for a
  security-sensitive revocation.
- A cache miss loads the right configuration from the source of truth.

This is what the platform has today: a per-instance memory cache,
keyed by the application id and the revision, in
`nanobase/src/cache.rs`. A miss reads the platform, an apply replaces
the entry under the revision that applied it, and a document that
changes is read again. The shared cache is not built: there is one
process, and the memory cache is that process's own.

---

## 9. The platform database and the application database

Two responsibilities, kept apart.

**The platform store** holds the control plane: the platform owner
identity, the application registry, the application ids and metadata,
the application configurations and revisions, the platform settings, the
API-key directory metadata, the operational metadata and the events,
and — later — the platform memberships. It is never replaced by an
application's database. `FileStore`, `MemoryStore`, `SqliteStore` and
`ServerlessStore` are the implementations.

**The application database** holds the application's own data, and any
app-level authentication data that is explicitly assigned to it. No
request reaches it before the application is resolved and authorized.

**Identifiers.** Application ids are immutable; application names are
editable metadata. A mutable name is never the sole isolation key. The
application id is in every database, storage, cache, event, job and key
namespace. An application id in a request body never substitutes for
the resolved context of the authenticated request.

---

## 10. Authentication, authorization and API keys

**The platform JWT** keeps its current behavior until a deliberately
versioned migration. It authenticates platform administration, and its
claims stay distinct from the app-user claims.

**The application-user JWT** is a separate token type. It validates the
signature, the issuer, the audience, the subject, the issued-at time,
the expiry, the application identity and the token type. A token
issued for one application is refused by another.

**API keys** keep the `nbk_` prefix, the secure random source, the
one-time display, the hashed storage, the safe comparison, the
application binding, the scopes, the expiry, the revocation and the
last-used metadata. They never appear in a log or in a normal response.
New service scopes are added deliberately; a key is never granted
everything by accident.

**Principals are separate.** The platform owner, a future platform
member, an application user, an application API key and a trusted
internal operation are five identities. Every request carries an
explicit principal type, an application context where one applies, and
an authorization decision.

---

## 11. The single binary

The native distribution is one executable with two modes: an HTTP
server mode and a CLI command mode. It owns the platform configuration,
the application management, the service initialization and the runtime
startup. There is no separately installed management server for the CLI
to need.

The CLI's existing commands are the vocabulary:
`serve`, `db`, `init`, `login`, `me`, `status`, `app`, `key`, `new`,
`validate`, `redact` — with `app` carrying `new`, `import`, `list`,
`show`, `export`, `rename`, `clone`, `remove`, `rows`, `insert`,
`update` and `delete-rows`, and `key` carrying `list`, `create`,
`show`, `remove` and `bind`. The new commands — validating a manifest,
applying a configuration, testing a service connection, exporting and
importing — follow these conventions rather than introducing a second
hierarchy.

**Native-only capabilities** — local SQLite, and future TCP database
drivers — are behind build features. The provider-independent service
interfaces are shared, so the native and Worker runtimes agree on
validation and on application semantics. The Worker runtime is never
forced to compile a native-only driver.

**The serverless edition** is a serverless-store, CLI-oriented
implementation. It is not a complete HTTP serverless runtime and is
not described as one. The shared Worker runtime is a separate
deployment target, with its own entry point and its own adapter
coverage.

---

## 12. One shared Cloudflare Worker for every application

**There is one shared Nanobase Worker that serves every application
dynamically. There is never a Worker deployment per application.**

### 12.1 Handling a request

1. Read `X-Nanobase-App`.
2. Resolve the immutable application id.
3. Load the application's effective configuration.
4. Authenticate the request.
5. Authorize the principal against the selected application.
6. Select the service adapters.
7. Execute the operation in the application's namespace.
8. Return the normalized answer.

### 12.2 Cloudflare resources

Bindings are defined when the Worker is deployed; they cannot be
created at run time for an unlimited number of application
configurations. So:

- Shared infrastructure uses shared bindings.
- Shared resources are partitioned by application id.
- Per-application external services use dynamic HTTP/HTTPS provider
  endpoints.
- Per-application provider credentials live in an approved protected
  store.
- A newly created application never assumes it can create a new
  binding.

One shared D1 database may hold the platform metadata or the
application registry. If it holds several applications' records, every
access path enforces the partitioning strictly: a shared binding is not
an isolation boundary.

### 12.3 Durable Objects and realtime

Durable Objects are created or addressed through the shared Worker, with
a deterministic application-scoped identity. Realtime never becomes a
reason to deploy a Worker per application.

### 12.4 What the Worker can use

HTTP-based database integrations, the shared Cloudflare bindings,
HTTP-based external providers, and the Worker-compatible storage and
realtime primitives. No native filesystem, no SQLite file access, no
TCP sockets, no native Rust drivers.

### 12.5 Shared logic

Configuration validation, data contracts, authorization semantics and
service interfaces are shared where it is practical, and the
platform-specific I/O stays behind adapters. The implementation is not
duplicated wholesale inside `worker/`, and native-only dependencies are
not dragged into a Worker target to share code.

---

## 13. The runtime service adapter design

Every new service follows one pattern:

1. The configuration model.
2. The strict validator.
3. The provider's capability definition.
4. The provider adapter.
5. The application-scoped service instance.
6. The authorization rules.
7. The normalized result and error types.
8. The API handler.
9. The tests, against a fake or a deterministic adapter.

The API handlers never build a provider-specific HTTP request. The SMS
route calls the SMS service interface; the Twilio or MSG91 adapter
builds the provider's request and reads its answer. An abstraction that
merely wraps one function without separating a responsibility is not
added — the implementation stays small and consistent with the rest of
the tree.

---

## 14. Errors and response conventions

The Feathers-like error envelope and the list shape are preserved:

```json
{ "name": "NotFound", "message": "…", "code": 404, "className": "not-found", "errors": {} }
```

- A successful resource operation returns the resource or the result.
- A collection listing returns `total`, `limit`, `skip` and `data`.
- A validation error names the failing path and the reason.
- An authentication error discloses no identity details.
- A provider error is normalized, and carries no credential and no
  secret-bearing request data.
- An internal error shows no stack trace and no sensitive detail.

The statuses are the usual ones: `200`, `201`, `202`, `204`, `400`,
`401`, `403`, `404`, `409`, `422` for valid JSON that fails a semantic
check, `429`, and `502` or `503` for an upstream failure. A provider's
response body is never leaked unfiltered.

---

## 15. Rate limits, request safety and resource controls

Every application has bounded resource use: a maximum request body
size, a maximum pagination limit, a request timeout, a rate limit, a
storage upload size, realtime connection and message limits, email and
SMS send limits, OTP request and verification limits, job submission
limits, webhook delivery limits, and provider-specific retry bounds.

A rate-limit key is the right combination of application, principal,
destination and IP. IP-only throttling is not enough for an OTP or an
outbound SMS. Where the Worker and the native runtime enforce different
limits, the difference is documented and tested rather than papered
over.

---

## 16. Compatibility and migration

There is no unversioned manifest redesign. Each configuration change:

1. Says whether it is backward compatible.
2. Adds a migration when the meaning or the required fields change.
3. Updates the strict validator.
4. Updates the redaction and the export.
5. Updates the configuration tests.
6. Updates the API documentation.
7. Preserves the working applications.

Existing routes stay as compatibility aliases while
`/api/v1/platform` and `/api/v1/management` are introduced. No client
of the current `/api` endpoints is broken silently, and a deprecated
route names its replacement and stays for a defined period.

The runtime collection API stays flat, and keeps `X-Nanobase-App`.

---

## 17. The phases

A phase is not complete because a manifest accepts its fields.

### Phase 0 — Baseline preservation

Recheck the branch and the commit. Run the suite and record the
failures before changing anything. Record the route map, the manifest
examples, the validation behavior, the database adapters, the API-key
behavior and the ACL behavior.

**Done.** The audit in §2 is the record; the suite runs green in CI on
every push to the branch, and `nanobase/verify.sh` is the gate.

### Phase 1 — API surface separation

Add the platform and the management namespaces, keep the flat runtime
routes, use the header for both, keep the platform global, add the
compatibility aliases, and apply the authorization consistently at the
router and the service boundary.

**Acceptance.** Three separated surfaces, header-based app routing, and
no duplicated application id in a management or runtime path.

**Done.** The three surfaces are mounted, and the router checks
`platform` and `management` before it looks for a collection:

| Surface | Base path | What it answers |
|---|---|---|
| the platform's | `/api/v1/platform` | the owner, the applications, the platform's health and events |
| the management one | `/api/v1/management` | one application: its document, its configuration, its collections, its keys, its methods |
| the runtime one | `/api/v1` | the application's own rows and files |

The platform's requests carry no app header. The management one names
the application with `x-nanobase-app`, resolves it to its immutable id,
and checks the credential against that app — so a key made for one
application cannot reach another. The unversioned `/api/...` routes are
the platform surface under their old names, and both answer the same
way; the old routes are the compatibility aliases, and a client that
knows them is not broken.

What is **not** in it yet: the configuration revisions, the change
plan, the atomic apply and the rollback are Phase 2, and the
collection editor, the method editor, the export and the usage are
still to come.

### Phase 2 — Manifest and configuration foundation

Keep the root manifest, define the complete configuration schema,
extend the strict validation, add typed provider-specific validation,
extend the secret resolution and the redaction, add the revisions and
the change planning, make the apply atomic, and add the cache
invalidation.

**Acceptance.** A full manifest validates and applies safely; an
invalid provider configuration and an unknown key are both refused.

**Done.** The revisions, the change planning, the atomic apply, the
rollback, the typed provider-specific validation, the secret
references and the revision-keyed cache are here:

| What | Where |
|---|---|
| the revision itself | `nanobase/src/platform.rs` — the id, the app, the time, the author, the version, the checksum, the summary, the status, the configuration and the secret paths |
| the history in the store | `nanobase/src/store.rs` — a `revisions` table, written with the platform and read back with it |
| the atomic apply | `nanobase/src/service.rs` — the application and the revision are written together, and a store that refuses the write leaves the application as it was |
| the plan, the apply, the rollback and the history | `nanobase/src/api/v1/management.rs` |
| the change plan as an artefact | `nanobase/src/platform.rs`, `nanobase/src/store.rs`, `nanobase/src/service.rs`, `nanobase/src/api/v1/management.rs` — the plan is written down, it holds no secret, it holds the checksum of the configuration it was made against, and a stale plan is refused |
| the connectivity check as a step of its own | `nanobase/src/api/v1/management.rs`, `nanobase/src/platform.rs` — `POST /api/v1/management/config/check` answers "is it valid" and "do the services answer" apart, and the kept plan holds what answered when it was made |
| the typed provider validation | `nanobase/src/config.rs` — an unknown provider is refused, a field of a provider that was not chosen is refused, and the storage, database and mail blocks are checked against the provider they name |
| the secret references | `nanobase/src/config.rs`, `nanobase/src/api.rs` — a document may point at a secret with `${SECRET_NAME}`; the pointer is resolved from an approved source, a pointer with no value behind it is refused before the apply, and the redaction keeps the pointer |
| the revision-keyed cache | `nanobase/src/cache.rs`, `nanobase/src/service.rs` — one entry per application and revision; a miss reads the platform, and an apply replaces what was kept |

What is **not** in it yet: nothing the phase names. The connectivity
check is a step of its own, and the database is the service it can
reach today; the storage, the mail and the rest are checked when their
adapters land.

### Phase 3 — Application-user authentication

Separate the identities, implement the app-user store, the
email/password flows, the independent app JWT, and the app-user routes;
keep the tokens stateless; add the provider logins and the OTP in
separate increments.

**Acceptance.** A token issued for one application cannot authenticate
against another application or against the platform API.

### Phase 4 — The core service adapters

One at a time: the database, the storage, the email, the SMS, the push,
the KV. Each provider brings its own validator, its own adapter, its
own error mapping and its own tests.

**Acceptance.** Only a provider with a working, tested adapter is
accepted as an enabled configuration.

### Phase 5 — Realtime, jobs and webhooks

Realtime with explicit app-scoped authorization; job submission and
status; scheduling with a defined timezone; signed outbound webhooks;
authenticated inbound webhooks; the retries, the idempotency and the
SSRF safeguards.

**Acceptance.** Each enforces app isolation and bounded resource use.

### Phase 6 — The shared Cloudflare Worker

One entry point. Every application resolved dynamically. Configuration
loaded and cached safely. The shared bindings reused and the shared data
partitioned. HTTP/HTTPS provider adapters. Worker-compatible
authentication and authorization. Worker-specific integration tests.

**Acceptance.** Several applications are served by one deployment with
no cross-application configuration, credential or data leak.

### Phase 7 — CLI and operational readiness

Finish the native server and CLI workflows; add the manifest
validate, apply, export and import commands; add the service
connectivity checks; add the health and status reporting; write the
deployment and migration documentation; verify the failure recovery and
the rollback.

**Acceptance.** One binary creates, configures, validates, applies,
inspects and runs an application.

---

## 18. The testing matrix

Every phase carries the tests that apply to it.

| Area | Required tests |
|---|---|
| Routing | The namespace, the method, the app selection, the compatibility aliases |
| App isolation | App A cannot reach App B's data, config, keys, storage, cache or events |
| Platform auth | Invalid, expired and wrong-audience tokens are refused |
| App auth | An app token is not a platform token, and does not work against another app |
| API keys | Hashing, one-time display, scopes, expiry, revocation, app binding |
| Configuration | Unknown keys, missing fields, invalid types, version migration |
| Secrets | Reference resolution, redaction, export, the missing-secret error |
| Database | Adapter selection, isolation, the connection failure, query validation |
| Schema | Column validation, seed validation, unique constraints |
| ACL | The read and write checks, the pre-image and post-image checks, the field restrictions |
| Storage | The upload limits, the authorization, the app-scoped object access |
| Email, SMS, push | Provider validation, the timeout, the provider error, the rate limit, the secret redaction |
| OTP | The expiry, the attempts, the cooldown, the replay, the concurrent verification |
| KV | The namespacing, the TTL, the provider error, the key and value limits |
| Realtime | The connection authentication, the subscription authorization, the app isolation |
| Jobs | The idempotency, the retry limit, the timeout, the app isolation |
| Webhooks | The signature, the replay protection, the retries, the SSRF protection |
| Worker | The shared deployment, the multi-app isolation, the Worker-compatible adapters |
| CLI | The manifest validation, the import and export, the server startup, the error reporting |

Deterministic fake providers carry the routine tests. Live provider
tests are opt-in, and never need production credentials in the normal
suite.

---

## 19. Where to look before changing anything

| Path | What it holds |
|---|---|
| `nanobase/Cargo.toml` | The crate's features and its dependencies |
| `nanobase/README.md` | The platform's own documentation |
| `nanobase/docs/app-config.md` | The application document specification |
| `nanobase/docs/app-config-review.md` | The review of that specification |
| `nanobase/src/api.rs` | The platform router and the authentication |
| `nanobase/src/api/v1.rs` | The versioned runtime router |
| `nanobase/src/platform.rs` | The platform store, the owner, the tokens |
| `nanobase/src/service.rs` | The service layer |
| `nanobase/src/config.rs` | The document, the validation, the redaction |
| `nanobase/src/db.rs`, `nanobase/src/db/factory.rs` | The application database |
| `nanobase/src/apikey.rs` | The keys and the scopes |
| `nanobase/src/jwt.rs` | The tokens |
| `nanobase/src/middleware.rs` | CORS, the security headers, the rate limit |
| `nanobase/src/crypto.rs` | The primitives |
| `nanobase/src/cli.rs` | The command line |
| `nanobase/src/storage.rs`, `nanobase/src/s3.rs` | The storage route, and the S3 client |
| `nanobase/tests` | The suites |
| `worker/` | The authentication engine as a Worker |

**The `uflite` dependency.** `nanobase/Cargo.toml` depends on `uflite`,
which conflicts with an earlier no-UFlite constraint. The conflict is
real and the decision is recorded rather than deferred:

1. **Which modules depend on it.** Twenty-two: `acl.rs`, `api.rs`,
   `api/v1.rs`, `cli.rs`, `clone.rs`, `config.rs`, `db.rs`,
   `db/factory.rs`, `db/http.rs`, `db/memory.rs`, `db/provider.rs`,
   `db/sqlite.rs`, `db/tcp.rs`, `http.rs`, `jwt.rs`, `platform.rs`,
   `s3.rs`, `service.rs`, `sqlite.rs`, `storage.rs`, `store.rs`,
   `store_serverless.rs`.
2. **What the uses are.** Five things, and no more:
   - **the ACL evaluator** — `acl.rs` re-exports `uflite::acl::{Acl,
     Direction}`, and `config.rs` reads the rule keys from
     `uflite::acl::RULE_KEYS`, so the validator and the evaluator
     cannot disagree about a rule's shape;
   - **the storage contracts** — `storage.rs` and `s3.rs` implement
     `uflite::storage::{Storage, S3Client}`, and the route's request
     parameters (`uflite::Params`, `StorageQuery`, `FileBody`,
     `ObjectInfo`, `StoragePage`) are the same ones the local disk and
     the bucket answer;
   - **the shared error type** — `uflite::error::{Error, Result}` is
     the crate's error in twenty modules, and the API's error envelope
     is built from it;
   - **the boxed-future driver** — `uflite::db::block_on` is how the
     engine's futures are run without a runtime, in `cli.rs`,
     `service.rs` and `http.rs`;
   - **nothing else.** The JWT and the API key take their hashing from
     `crate::crypto`, this crate's own module, and the HTTP layer has
     its own request and response types.
3. **Whether they can be replaced.** Each one has a replacement cost
   measured in the primitives the crate already has, but none is free,
   and three of the five — the ACL evaluator, the storage contracts and
   the error type — are the shared contracts with `uflite` rather than
   incidental imports. The ACL one in particular is the validator's
   source of truth: the rule keys it refuses are `uflite`'s.
4. **Whether removal changes the build or the runtime.** It changes
   both: `uflite` is a path dependency with its own feature set, and
   the two crates answer to the same traits. The Worker is in the graph
   too — it depends on `nanobase`, so `uflite` reaches the WebAssembly
   module through it.
5. **Whether it is still needed.** It is. It is the service layer this
   platform is built on.

**The decision.** `uflite` stays. It is a workspace-local crate with no
registry dependency, so the constraint it conflicts with — no registry
dependencies in the core — is not violated by keeping it. The smallest
justified change is none.

---

## 20. The decisions this architecture preserves

1. **One native Nanobase binary** provides the native server and the
   CLI.
2. **One shared Cloudflare Worker** serves every application. There is
   never a Worker deployment per application.
3. **Three API surfaces:** platform, management, and the application
   runtime.
4. **Flat runtime routes:** `/api/v1/:collection`, never
   `/api/v1/apps/:appid/:collection`, and never a repeated collection
   segment.
5. **`X-Nanobase-App`** selects the application for the management and
   the runtime APIs.
6. **Platform data and application data stay separate.**
7. **Every application has its own database configuration and its own
   isolated execution context.**
8. **The platform JWT and the application-user JWT are different
   identities.**
9. **Access tokens stay stateless**, unless a revocation design is
   explicitly introduced.
10. **The first external integrations speak HTTP/HTTPS.** Native TCP
    database drivers come later.
11. **The manifest stays versioned and strictly validated.**
12. **All ten service areas have an explicit configuration contract:**
    database, authentication, storage, email, SMS, push, KV, realtime,
    jobs and webhooks.
13. **A configuration block is not a feature.** The adapter, the API,
    the authorization, the error handling and the tests are the feature.
14. **The current implementation is preserved and extended.** It is not
    rewritten to match a folder structure or a naming preference.

---

## 21. The implementation map

Where each decision stands in the tree today.

| Decision | State | Where it lives | What is missing |
|---|---|---|---|
| One native binary, server and CLI | implemented | `nanobase/src/cli.rs`, `nanobase/src/main.rs`, `nanobase/src/bin/serverless.rs` | — |
| Two editions, one command line | implemented | the `native` and `serverless` features | — |
| One shared Worker for every app | not started | `worker/` is the authentication engine | the application-serving entry point, the dynamic app resolution, the shared-binding partitioning |
| Three API surfaces | implemented | `/api/v1/platform`, `/api/v1/management`, `/api/v1` | the rest of the management surface — the collection editor, the method editor, the export and the usage |
| Flat runtime routes | implemented | `nanobase/src/api/v1.rs` | — |
| The compatibility aliases | implemented | `nanobase/src/api.rs` | — |
| `X-Nanobase-App` selection | implemented | `api/v1.rs` (`APP_HEADER`) | — |
| Platform data separate from app data | implemented | `platform.rs`, `store.rs`, `store_serverless.rs` | — |
| An isolated context per app | implemented | `db/factory.rs`, the per-app `AppDb` | the storage, cache, job and webhook namespaces of §3.4, once those services exist |
| Platform JWT and app JWT distinct | implemented | `jwt.rs` (HS256, two token types), `appauth.rs`, `api/v1/auth.rs` | the one-time password half and the provider logins |
| Stateless access tokens | implemented | `jwt.rs` | — |
| HTTP/HTTPS first | implemented | `db/http.rs`, `s3.rs`, `httpclient.rs` | — |
| The manifest versioned and strictly validated | implemented | `config.rs` | `configVersion` migrations |
| The database configuration | implemented | `config.rs`, `db/factory.rs` | — |
| The authentication configuration | implemented | `config.rs` | the OTP half and the token block |
| The storage configuration | implemented | `config.rs`, `storage.rs`, `s3.rs` | the upload size and content-type policies |
| The email configuration | stored only | `config.rs` (`Option<Value>`) | a validated block, an adapter, an API route, the tests |
| The SMS configuration | absent | — | everything |
| The push configuration | absent | — | everything |
| The KV configuration | absent | — | everything |
| The realtime configuration | absent | — | everything |
| The jobs configuration | absent | — | everything |
| The webhooks configuration | absent | — | everything |
| The ACL model | implemented | `nanobase/src/acl.rs`, `uflite/src/acl.rs` | the authorization rules for the services that do not exist yet |
| The CORS configuration | implemented | `config.rs`, `middleware.rs` | — |
| The API limits configuration | refused | `config.rs` (`read_config` refuses the key) | the block, its validation, its enforcement |
| The secret handling | implemented | `config.rs` | — |
| Configuration revisions | implemented | `nanobase/src/platform.rs`, `nanobase/src/store.rs` | — |
| The atomic apply | implemented | `nanobase/src/service.rs` | — |
| The change plan | implemented | `nanobase/src/api/v1/management.rs` | — |
| The connectivity check | implemented | `nanobase/src/api/v1/management.rs`, `nanobase/src/api.rs`, `nanobase/src/cli.rs` | the services that have no host seam yet |
| The change plan as an artefact | implemented | `nanobase/src/platform.rs`, `nanobase/src/store.rs`, `nanobase/src/service.rs` | — |
| The configuration cache | implemented | `nanobase/src/cache.rs`, `nanobase/src/service.rs` | the shared cache of §8.5, once there is a second process to share it with |
| The typed provider validation | implemented | `nanobase/src/config.rs` | the providers that have no adapter yet |
| The secret references | implemented | `nanobase/src/config.rs`, `nanobase/src/api.rs` | the sources beyond the environment |
| The API-key model | implemented | `apikey.rs`, `keys.rs` | the new service scopes |
| The error envelope | implemented | `api.rs`, `http.rs` | the provider-error normalization |
| The rate limits | partial | `middleware.rs` (an IP limit) | the per-application and per-destination limits |
| The storage route | implemented | `api/v1.rs`, `storage.rs` | — |
| The bytes of a file | implemented | `?raw=1` and `?download=1` | — |
| The file scopes | implemented | `files:read`, `files:write` | — |
| The `uflite` dependency | decided | §19 | nothing; it stays |
| The deployment | implemented | `nanobase/Dockerfile`, `docker-compose.prod.yml`, `.github/workflows/release.yml`, `nanobase/docs/deployment.md` | the signing of the image, and a registry other than the one it is published to |

---

## 22. The final instruction

This document is the target architecture and the implementation contract.
It is not permission to replace the codebase.

Map each requirement to the existing code and its tests first. Then
implement incrementally, preserving the existing behavior. Report what
is already implemented, what was extended, what is new, and what
remains unsupported.

Do not call a service or a provider supported because its configuration
parses. A service is supported when its configuration, its runtime
adapter, its API behavior, its security, its error handling and its
tests are complete.
