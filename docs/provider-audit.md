# The provider audit

Every row of a directory of fifty-odd providers across eight pillars was
checked against the code. The short version: **the directory describes a
product, not this repository.** Some of it is here. Some of it is here in
*shape* — the trait, the config, the validation — but with no
implementation behind it. And a lot of it is nowhere near.

The companion document is [the brainstorm](provider-brainstorm.md), which
asks what the cheapest useful subset of this would be, and where each of
its five ideas now stands.

This is the **second pass**. The first one was written before the native
stack, before the Resend mailer and before the Worker grew a Redis
client. Four of its statements were true then and are false now; they
are marked below as *since changed*, and the rest is what the code still
says. Where something new has appeared since — the S3 signing, which
the first pass had simply said was missing — it is called out as
changed too.

The word "Core" in that document is doing a lot of work. It is used
twice, for two different things:

- **"Core (0 deps)"** — a claim about the dependency count.
- **"Core (reqwest / Fetch)"** — a claim about *which library* makes the
  call.

Both are wrong for this repository, and the second is wrong in a way
that matters: `reqwest` is not a dependency, and cannot be one without
giving up the property the whole platform is built on. The repository
reaches the network four ways, none of which is `reqwest`:

| how | what | where |
|---|---|---|
| `curl` | the system `curl` binary, on `std::process::Command` | `nanobase/src/httpclient.rs`, `mosql-core`'s `transport-curl` |
| plain `std::net` | `http://` only, no TLS | `nanobase/src/httpclient.rs` |
| host-provided | a function the caller supplies | `worker/src/fetch.rs`, `mosql-core`'s `transport-worker` |
| Rustls | a TLS stack, in the native variants only | `mosql-native-postgres`, `mosql-native-mysql` |

And where the host signs the request itself — SigV4 for S3, in
`worker/js/index.js`, with Web Crypto for the HMAC, and now in Rust too
in `nanobase/src/s3.rs` — the credentials never reach the engine at all.

So the honest column heading is **"Core (curl / host)"**, not "Core
(reqwest / Fetch)". The word "Plugin" in that document mostly means
"a crate that pulls a TLS stack in", which is the right instinct — the
document draws the line in the right place — but it names the wrong
crates for this tree.

## The honest state of each pillar

### 1. Databases — **all eight, over two transports**

| what the document lists | what is actually here |
|---|---|
| Turso, Neon, PlanetScale, TiDB, D1 | **all five, implemented** — `mosql-core/src/driver/{turso,neon,planetscale,tidb,d1}.rs`, over HTTP |
| SQLite (local) | **here** — the vendored amalgamation, compiled by `nanobase/build.rs`, and, in the native stack, `rusqlite` in `mosql-native-sqlite` |
| PostgreSQL over TCP | **here** — *since changed* — `mosql-native-postgres`, on `tokio-postgres` with a `deadpool` pool and Rustls |
| MySQL over TCP | **here** — *since changed* — `mosql-native-mysql`, on `mysql_async` with Rustls |

The first pass said the wire protocol for a plain `postgres://` URL did
not exist in this tree. It does now, and deliberately: the drivers are
in the *variants*, not in the core, so `mosql-native` still has no
database dependency and `mosql-core` still has none either. The
statement it quoted from `STATUS.md` — *"A socket speaks this platform's
protocol, not PostgreSQL's wire protocol"* — is about `mosql-core`, and
is still true of it.

The document marks PostgreSQL and MySQL as "Plugin (tokio-postgres)" and
"Plugin (mysql_async)". That instinct was right — a TLS stack, a pool
and a wire protocol are exactly what they are — and the answer was to
put them **in a crate of their own** rather than in the core.

### 2. KV, cache & in-memory — **two of the eleven, and both Worker-side**

| what | here? |
|---|---|
| Cloudflare KV | **yes** — `worker/src/cache.rs`, through the host |
| Redis | **yes** — *since changed* — `worker/src/redis.rs`, a RESP2 client the engine speaks itself, over a socket the host opens |
| Upstash, Layerbase, meowdis, Fastly KV, Deno KV, Vercel Edge Config, and the rest | **no** — but all but three of them are one HTTP request with a key, and `HttpClient` already has that shape |

`nanobase/src/config.rs` still has `config.auth.redis` as `{ enabled,
url }` — validated, and **still nothing behind it**. There is no Redis
client in `nanobase`, and none in the native stack either: the RESP2
client is the Worker's, and it is written against the Worker's bus.

### 3. Object & file storage — **the Rust client and the route are here**

`uflite/src/storage/s3.rs` defines `S3Client` — four calls
(`head_object`, `delete_object`, `list_objects`, `presign`) — and
`uflite/src/storage/local.rs` implements local disk fully, including
presigned uploads and downloads.

**The Rust client now exists.** `nanobase/src/s3.rs` implements the
trait, with **SigV4** — `AWS4-HMAC-SHA256`, with the date, the scope and
the signed headers — written against the `hmac` and `sha2` the crate
already depended on, and checked against Amazon's own test suite
(`nanobase/tests/sigv4.rs`, twenty-one cases from the AWS vectors). It
sends its requests through the platform's own HTTP seam, so there is no
SDK and no TLS stack: `curl` brings the TLS, on a server, and the host
brings it in a Worker.

`nanobase/src/s3.rs` also has the **wiring**: `storage_service` turns an
app's `config.storage` into a live `uflite::storage::Storage` — the local
disk for a local configuration, and the bucket for an S3 one, with the
keys the environment supplied. So `config.storage.s3` is no longer a
validated-and-ignored field.

The **route** is there too: `/api/v1/storage` lists the app's files,
reads one, takes an upload and removes one, and the shapes are the same
whichever backend is behind them — the disk, or a bucket with every
request signed. The bytes of a file are served as well: `?raw=1` is the
file itself, and `?download=1` is the grant that says where it is.

The JavaScript signer is still here, and it still has a job:
`worker/js/index.js` signs the Worker's own S3 requests, and the Worker
engine never sees a credential — it asks the host for a blob, and the
host decides whether that means an R2 binding or an S3 request it signs
itself (`worker/src/config.rs`, the `Blobs::S3` variant). The two
signers are the same scheme; only the language differs.

### 4. Transactional email — **a trait, and three of the document's rows**

`better-auth-core/src/auth.rs` has `pub trait Mailer`, and **three**
implementations:

- `ConsoleMailer` — writes to stderr;
- `MemoryMailer` — records in a `Vec`, for tests;
- `ResendMailer` — *since changed* — `better-auth-core/src/mail.rs`, behind
  the `mail` feature: one JSON document over HTTPS, no SDK.

So the document's first row — "Console / Stdout Dev Mailer — Core (0
deps)" — is here, and it is now joined by a real one. There is still no
SMTP client and no other HTTP email client: no `lettre`, no Brevo, no
Postmark, none of the remaining eleven.

**This is the one place the rule below was bent**, and it is worth being
exact about why. The audit's rule is that a vendor's API must not end
up in the core. The rule was kept: `Mailer` is still the seam, the
Resend code is in the *engine* crate rather than in a vendor crate, and
it is behind a feature that a Worker build does not turn on
(`better-auth-core`'s `worker` feature does not carry `mail`). But a
mailer that cannot send mail is not a mailer, and the alternative was a
`Mailer` that always refused. One vendor, one HTTP request, one
feature — that is the price of being able to send a verification mail
at all.

### 5. Authentication & identity — **the strongest pillar, and the one that matters**

| what | here? |
|---|---|
| built-in email/password, username, JWT, API keys, magic links, email OTP, TOTP 2FA, guest | **yes** — `better-auth-core` |
| OAuth2/OIDC social login | **yes** — **36 presets**, `better-auth-core/src/oauth_presets.rs` |
| Clerk, WorkOS, Supabase Auth, Auth0, Firebase, Keycloak | **no dedicated preset** — but every one of them is a generic OIDC client, and the tree has a generic OIDC client and a JWKS verifier (`better-auth-core/src/oidc.rs`) |

The document's "Built-In Auth Engine" row is the one it gets most right.
The `argon2, hmac, sha2` in that row is now literally true — and true
for a *measured* reason, which the document does not give.

### 6. Real-time messaging — **nothing**

No SSE, no WebSocket, no pub/sub, no `ntex`, no `tokio::sync::broadcast`.
`grep` for `websocket`, `EventSource`, `text/event-stream` across the
whole tree returns **zero hits**.

The document lists "Built-In SSE & WebSockets — Core (ntex / worker)".
**ntex is not used, and will not be** — it was measured (216 crates) and
rejected, and that decision is recorded. The Worker binding it names
(`worker`) does not offer a WebSocket either.

What *is* here is the mechanism that would carry one: `worker/src/bus.rs`
is a single-question bus between the engine and the host, and the engine
suspends on `Bus::call` until the host answers. A WebSocket is exactly
that shape — a host that answers slowly instead of never.

### 7. Background jobs & cron — **nothing**

There *is* an `Event` enum in `nanobase/src/service.rs` (`Created`,
`Updated`, `Patched`, `Removed`) and a hook mechanism. That is the
seam — but there is no queue, no worker, no retry, no scheduler, no
`/_jobs` collection, no `/_crons`. `grep` for `jobs` and `crons` across
`nanobase/src` returns **zero hits**.

### 8. Webhooks — **the primitives exist, the dispatcher does not**

Webhooks are mentioned only in prose — in the module docs of
`nanobase/src/apikey.rs` and `nanobase/src/httpclient.rs`, both of
which describe a platform that other things could call. There is no
webhook code in the tree.

The primitives a signed webhook needs *are* here: `nanobase/src/crypto.rs`
has HMAC-SHA256 and SHA-256, and they sign the JWTs today. But there is
no webhook signature function and nothing that *sends* one: no
dispatcher, no retry policy, no queue behind it.

---

## The three lessons in the document, and whether they apply here

The document's structural idea is sound and worth stealing:

1. **Split by transport, not by vendor.** "HTTP/REST · Runtime Binding ·
   TCP/TLS · Built-In" is a better axis than a list of fifty vendors.
   Two vendors on the same transport differ in a URL and a header.
2. **Name the seam, not the SDK.** "Core (hmac + sha2)" is the right
   level of abstraction — it names *what the core does*, not which
   library does it.
3. **The core/plugin line is a dependency line, not a quality line.**
   The document gets this right: TCP/TLS is "plugin" because it needs a
   TLS stack.

What does not apply:

- **The vendor list is a different product.** Resend and Clerk and
  Temporal and Svix are not things this platform is trying to be.
- **"Core (reqwest / Fetch)" contradicts the architecture.** The
  repository's whole reason for existing in this shape is that it has no
  registry access in the core. `reqwest` would add ~80 crates and a TLS
  stack. (The native variants do carry Rustls — and they are variants,
  with their own manifests, not the core.)
- **The rows that are "here" are often here only as a config field.**
  Redis in `nanobase` is still a *shape*. The S3 storage in `nanobase`
  is out of it: the client, the wiring and the route are here, and the
  files are served.

## What is worth building, in order

If the document is a wish list, the tree says what is cheap and what is
not. What has moved since the first pass is marked.

**Cheap — the seam is already there, and it is the same shape four
times.** `S3Client`, `Mailer` and `HttpTransport` are traits that say
"the host decides", and `worker::bus::Bus` is the fourth seam — a
channel to the host rather than a trait, but the same shape. Every
provider in the document that says "Core (reqwest / Fetch)" is really "a
trait the host implements". That is *already* how `worker/src/bus.rs`
does D1, KV, R2, S3 and Redis: the engine asks, the host answers.

Note what `Bus` is: a **single question in flight at a time**, with a
ticket, and a `Wait` future the engine suspends on. That is a
deliberately small thing, and it is the right size for "run this
statement" and for "read this blob" — but it is not a concurrency
primitive, and a WebSocket or a streaming response would want a
different one.

So the highest-leverage move is not to add fifty providers. It is to
**generalise the four existing seams into one**, so that a host
implementing one trait gets every provider at once. That is exactly the
shape `worker/src/bus.rs` already has, and exactly the shape
`mosql-core`'s `HttpTransport` already has.

**Cheap — the cron/webhook seam, because `Event` already exists.**
`Event::Created | Updated | Patched | Removed` fires in the process
today. A dispatcher over it is one trait and one trait implementation
away, and it unlocks four of the document's rows at once (webhooks,
Inngest, Trigger.dev, QStash) because they are all "POST this JSON
somewhere with a retry policy". **Still the cheapest thing left, and
still not built.**

**Done — the Rust side of the object store.** SigV4 was in the Worker's
JavaScript host; it is now in Rust too (`nanobase/src/s3.rs`), with the
`S3Client` implementation on top of it, checked against Amazon's own
test vectors. `config.storage.s3` is real for `nanobase`: the
configuration makes a service, the service signs every request it makes,
and `/api/v1/storage` is the route that reaches it — the files are
listed, one is read, one is uploaded and one is removed, with
`files:read` and `files:write` to say who may.

**Expensive — TCP/TLS.** Every "Plugin (tokio-postgres)" row is a
TLS stack, a connection pool, an async runtime, and a wire protocol.
That is 1,000+ crates of dependency for a row the document itself marks
as a plugin. The answer here is not *do not link a driver at all* — that
was right while there was no native server, and the native variants have
since shown that a driver is fine **in its own crate**: `mosql-native`
has no driver dependency, and the three variants each carry exactly one.

**Not worth it — the vendor list itself.** Clerk, WorkOS, Svix, Ably,
LiveKit and the rest are each a small amount of HTTP against a service
that has its own SDK. Supporting them means supporting nobody's opinion
of their API, forever.

## The one thing that would be a mistake

The document's shape invites adding providers to the core. Every row
marked "Core" that is actually a *vendor* (Resend, Clerk, Svix, Ably)
would put a vendor's API shape into the core, and the core would grow a
dependency and a breaking-change surface for each one. The repository
has been careful about this: the S3 client is a trait, the mailer is a
trait, the transport is a trait, and the Worker host is a trait.

The one exception is deliberate and is written down above: **Resend**,
behind the `mail` feature, in the engine crate, speaking one HTTP
request. One vendor, one feature, no new dependency, and the trait it
fills is unchanged — a deployment that wants SMTP implements `Mailer`
itself and never turns the feature on.

That is the whole design. The document agrees with it — it just draws
the line at the wrong place, and calls the vendor list the core.
