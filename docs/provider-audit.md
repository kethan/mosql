# The provider audit

Every row of a directory of fifty-odd providers across eight pillars was
checked against the code. The short version: **the directory describes a
product, not this repository.** Some of it is here. Some of it is here in
*shape* — the trait, the config, the validation — but with no
implementation behind it. And a lot of it is nowhere near.

The companion document is [the brainstorm](provider-brainstorm.md), which
asks what the cheapest useful subset of this would be.

The word "Core" in that document is doing a lot of work. It is used
twice, for two different things:

- **"Core (0 deps)"** — a claim about the dependency count.
- **"Core (reqwest / Fetch)"** — a claim about *which library* makes the
  call.

Both are wrong for this repository, and the second is wrong in a way
that matters: `reqwest` is not a dependency, and cannot be one without
giving up the property the whole platform is built on. The repository
reaches the network three ways, none of which is `reqwest`:

| how | what | where |
|---|---|---|
| `curl` | the system `curl` binary, on `std::process::Command` | `nanobase/src/httpclient.rs`, `mosql-core`'s `transport-curl` |
| plain `std::net` | `http://` only, no TLS | `nanobase/src/httpclient.rs` |
| host-provided | a function the caller supplies | `worker/src/fetch.rs`, `mosql-core`'s `transport-worker` |

So the honest column heading is **"Core (curl / host)"**, not "Core
(reqwest / Fetch)". The word "Plugin" in that document mostly means
"a crate that pulls a TLS stack in", which is the right instinct — the
document draws the line in the right place — but it names the wrong
crates for this tree.

## The honest state of each pillar

### 1. Databases — **mostly here, and better than the document says**

| what the document lists | what is actually here |
|---|---|
| Turso, Neon, PlanetScale, TiDB, D1 | **all five, implemented** — `mosql-core/src/driver/{turso,neon,planetscale,tidb,d1}.rs` |
| SQLite (local) | **here** — the vendored amalgamation, compiled by `build.rs` |
| PostgreSQL over TCP | **not here** — the driver speaks SQL over HTTP |
| MySQL over TCP | **not here** — same |

The document lists PostgreSQL and MySQL as "Plugin (tokio-postgres)" and
"Plugin (mysql_async)". Here they are **not plugins at all** — they are
the *serverless* PostgreSQL and MySQL, reached over HTTP. The wire
protocol for a plain `postgres://` URL does not exist in this tree, and
`STATUS.md` says so plainly: *"A socket speaks this platform's protocol,
not PostgreSQL's wire protocol."*

### 2. KV, cache & in-memory — **a config field and nothing else**

`config.auth.redis` exists in `nanobase/src/config.rs`: `{ enabled, url }`.
That is the whole implementation. There is no Redis client, no RESP
encoder, no session cache in `nanobase`. The only cache in the tree is
`worker/src/cache.rs`, over Cloudflare KV, and it is optional and
Worker-only.

The document lists eleven KV providers. **One** is here, and it is the
Worker binding.

### 3. Object & file storage — **the trait is here, the client is not**

`uflite/src/storage/s3.rs` defines `S3Client` — four calls
(`HeadObject`, `DeleteObject`, `ListObjectsV2`, `getSignedUrl`) — and
`uflite/src/storage/local.rs` implements local disk fully, including
presigned uploads and downloads.

But **no `S3Client` is implemented anywhere**. The only implementation is
`NoS3Client` (`uflite/src/storage/mod.rs:434`), which refuses. SigV4
signing does not exist in this tree — `uflite/src/storage/mod.rs` says so
outright: *"No SigV4 or TLS lives in this crate; a real client brings
its own."*

`nanobase` validates `config.storage.s3` (endpoint, bucket) and then
**never uses it**: no route reaches the storage service. So the document's
column — "Core (hmac + sha2)" — describes a SigV4 signer that does not
exist. `hmac` and `sha2` are here, for the API-key hashes and the
webhook signatures, not for S3.

### 4. Transactional email — **a trait, and two of the document's rows**

`better-auth-core/src/auth.rs` has `pub trait Mailer`, and **two**
implementations: `ConsoleMailer` (writes to stderr) and `MemoryMailer`
(records in a `Vec`, for tests).

So the document's first row — "Console / Stdout Dev Mailer — Core (0
deps)" — **is here**, and it is the only one of the twelve. There is no
SMTP client and no HTTP email client: no `lettre`, no Resend, no Brevo,
none of the eleven. The trait is the seam, and the only things that fill
it write to a terminal or a `Vec`.

### 5. Authentication & identity — **the strongest pillar, and the one that matters**

| what | here? |
|---|---|
| built-in email/password, username, JWT, API keys, magic links, email OTP, TOTP 2FA, guest | **yes** — `better-auth-core` |
| OAuth2/OIDC social login | **yes** — **36 presets**, `better-auth-core/src/oauth_presets.rs` |
| Clerk, WorkOS, Supabase Auth, Auth0, Firebase, Keycloak | **no** — but every one of them is a generic OIDC client, and the tree already has a generic OIDC client and a JWKS verifier |

The document's "Built-In Auth Engine" row is the one it gets most right.
The `argon2, hmac, sha2` in that row is now literally true — and true for
a *measured* reason, which the document does not give.

### 6. Real-time messaging — **nothing**

No SSE, no WebSocket, no pub/sub, no `ntex`, no `tokio::sync::broadcast`.
`grep` for `websocket`, `EventStream`, `text/event-stream` across the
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

`STATUS.md:576` says it: *"Scheduled jobs — **missing** — Nothing happens
without a request."*
`STATUS.md:577`: *"Webhooks on a change — **missing** — The events fire in
the process; they are not sent anywhere."*

There *is* a `Event` enum in `nanobase/src/service.rs` (`Created`,
`Updated`, `Patched`, `Removed`) and a hook mechanism. That is the
seam — but there is no queue, no worker, no retry, no scheduler, no
`/_jobs` collection, no `/_crons`.

### 8. Webhooks — **the signature exists, the dispatcher does not**

`nanobase/src/apikey.rs` and `nanobase/src/httpclient.rs` mention
webhooks. The `hmac`/`sha2` primitives are here and are exactly what a
signed webhook needs. But nothing *sends* one: `STATUS.md:577` again.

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
  registry access. `reqwest` would add ~80 crates and a TLS stack.
- **The rows that are "here" are often here only as a config field.**
  Redis, S3 storage, and the mailer are all *shapes*. The directory
  reads as though they were implemented.

## What is worth building, in order

If the document is a wish list, the tree says what is cheap and what is
not:

**Cheap — the seam is already there, and it is the same shape four times.**
`S3Client`, `Mailer`, `Bus`, and `Transport` are four traits that say
"the host decides". Every provider in the document that says "Core (reqwest
/ Fetch)" is really "a trait the host implements". That is *already* how
`worker/src/bus.rs` does D1, KV and R2: the engine asks, the host
answers.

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
`mosql-core`'s `Transport` already has.

**Cheap — the cron/webhook seam, because `Event` already exists.**
`Event::Created | Updated | Patched | Removed` fires in the process
today. A dispatcher over it is one trait and one trait implementation
away, and it unlocks four of the document's rows at once (webhooks,
Inngest, Trigger.dev, QStash) because they are all "POST this JSON
somewhere with a retry policy".

**Expensive — TCP/TLS.** Every "Plugin (tokio-postgres)" row is a
TLS stack, a connection pool, an async runtime, and a wire protocol.
That is 1,000+ crates of dependency for a row the document itself marks
as a plugin. The repository's answer — *do not link a driver at all* —
is better, and is what `STATUS.md` already says: *"For Postgres and
MySQL the pragmatic answer is: do not put them in mosql."*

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
trait, the transport is a trait, and the Worker host is a trait. Four
providers would be "Core (reqwest / Fetch)" and the other forty-six would
be host implementations of the same four traits.

That is the whole design. The document agrees with it — it just draws the
line at the wrong place, and calls the vendor list the core.
