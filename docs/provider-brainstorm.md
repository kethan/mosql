# The provider brainstorm

The directory describes fifty-odd providers across eight pillars. The
tree has five shapes. The interesting question is not "which providers
should we add" — it is "what is the smallest set of *shapes* that makes
the providers free".

The companion document is [the audit](provider-audit.md), which checks
each row of that directory against the code. The four pillars that have
**nothing** in the tree — push, realtime, jobs and webhooks — are
planned separately, in [the service brainstorm](service-brainstorm.md).

Because most of that directory is not fifty providers. It is about
**five protocols** wearing fifty different URL formats.

This is the **second pass**. It was written before the native stack,
before the Resend mailer, and before the Worker grew a Redis client and
an S3 path. Section 6 says where each of the five ideas stands now: the
first one — SigV4 and the `S3Client` — is finished, two of the others
are half built, and the one that used to be the cheapest is still the
cheapest.

---

## 1. The observation that changes the framing

Look at what the fifty rows actually need:

| the rows | what they really are |
|---|---|
| Turso, Neon, PlanetScale, TiDB, D1, Upstash, Resend, Brevo, Postmark, Mailgun, SendGrid, Mailtrap, Ably, Pusher, Svix, Hookdeck, Hook0, Convoy, QStash, Inngest, Trigger.dev, Clerk, WorkOS, Supabase Auth, Auth0, Firebase, Keycloak | **one HTTP request and a JSON reply** |
| R2, B2, Tigris, Supabase Storage, S3, DigitalOcean Spaces, Wasabi, MinIO, Garage | **one HTTP request with a SigV4 header** |
| Cloudflare KV, Fastly KV, Deno KV, Vercel Edge Config, Upstash KV, Layerbase, meowdis | **one HTTP request with a key** |
| the mail providers | **one HTTP request with a key** |
| the OAuth providers | **one HTTP request, twice, plus a signature check** |

That is the whole list. There are **four HTTP shapes** and **one TCP
shape**, and the TCP shape is the expensive one.

So the useful question is not "which of the fifty do we build". It is
**"which of the four HTTP shapes are we missing, and what would each one
unlock?"** — and the answer turns out to be that we have all four, and
the fourth took a signing function rather than a provider.

## 2. What we already have, counted properly

| shape | the trait | the implementations |
|---|---|---|
| HTTP request → JSON reply | `nanobase::httpclient::HttpClient` | `PlainHttpClient`, `CurlHttpClient` |
| HTTP request → JSON reply, async | `nanobase::httpclient::AsyncHttpClient` | the Worker path |
| HTTP request → rows | `mosql_core::driver::HttpTransport` | `CurlTransport`, `HostTransport` |
| HTTP request → signed request | `nanobase::s3::SigV4` | in Rust (`nanobase/src/s3.rs`) and in the Worker's host (`worker/js/index.js`) |
| KV get/put/list | `worker::bus::Bus` (Worker only) | Cloudflare KV |
| object store | `uflite::storage::S3Client` | `nanobase::s3::S3Client` — SigV4, over the platform's HTTP seam |
| mail | `better_auth_core::auth::Mailer` | `ConsoleMailer`, `MemoryMailer`, `ResendMailer` |
| a socket the engine speaks to itself | — (`worker/src/redis.rs`) | Redis, over RESP2, on a socket the host opens |

Five traits, a bus, a socket client and a signer. Three of the traits
say "the host decides" outright — `AsyncHttpClient`, `S3Client` and
`Mailer` — and `HttpTransport` has a host variant beside its curl one.
The tree is already shaped like the answer.

**SigV4 in Rust was the missing primitive, and it is here now.** The
first pass said SigV4 was missing entirely. It was not, for long:
`worker/js/index.js` signs S3 requests with `AWS4-HMAC-SHA256`, and the
Worker engine never sees a credential — the host signs and the host
holds the key. The same ~270 lines are now in Rust as well
(`nanobase/src/s3.rs`), where `uflite` and `nanobase` use them, with
the *crypto* they already had: `hmac` and `sha2` are dependencies of
`nanobase`. The signer is checked against Amazon's own test suite, so
the two implementations agree with each other and with AWS.

And the signing unlocks **nine** storage providers at once: R2, B2,
Tigris, Supabase Storage, S3, DigitalOcean Spaces, Wasabi, MinIO,
Garage. They are the same protocol with different endpoints.

The route is there too: `/api/v1/storage` lists the app's files, reads
one, takes an upload and removes one, and the shapes are the same
whichever backend is behind them — the disk, or a bucket with every
request signed. The bytes are served too: `?raw=1` is the file itself,
and `?download=1` is the grant that says where the bytes are. Reading and writing files are two scopes of their own,
`files:read` and `files:write`, because a file may be a person's
document and the rows may not be.

## 3. The five ideas, ranked by leverage per line of code

### Idea A — one `Signer` trait, nine providers

```rust
/// Signs one request. The caller supplies the parts; the signer supplies
/// the header.
pub trait Signer: Send + Sync {
    fn sign(&self, request: &SignableRequest) -> Result<Vec<(String, String)>, SignError>;
}
```

SigV4 is the only S3-compatible scheme, so one implementation covers
every row. The trait is there so a different scheme is a different
implementation, not a different codebase.

*What was built instead:* not a `Signer` trait, but a concrete `SigV4`
behind the `S3Client` seam that was already there. A second scheme
would need a second `S3Client`, not a second signer — and the trait that
matters is the one the storage service already asks for.

*Cost:* ~120 lines of signing, plus the `S3Client` implementation (~150),
plus tests against the AWS test vectors.
*Unlocks:* nine storage providers, and turns `config.storage.s3` from a
validated-and-ignored field into a working feature.

*Where it stands:* **done, in Rust.** `nanobase/src/s3.rs` signs in
Rust — SigV4, against Amazon's own test vectors — and implements the
`S3Client` the storage service asks for. `storage_service` turns an
app's `config.storage` into a live service, so `config.storage.s3` is a
working feature and not a validated-and-ignored field. The route is
there too: `/api/v1/storage` reaches the storage service, so a file is
served and an upload is received, and `?raw=1` gives the bytes while
`?download=1` gives the grant. The JavaScript signer stays, for the
Worker's own requests.

### Idea B — the `Bus` generalised out of the Worker

`worker/src/bus.rs` is a beautiful thing: the engine asks, the host
answers, and the engine does not know or care whether the answer came
from D1, KV or R2. It is one question in flight at a time, which is
exactly right for a Worker.

But it is Worker-only, and it is a fixed set of hard-coded operations
(`query`, `cacheGet`/`cachePut`/`cacheDelete`/`cacheList`,
`blobGet`/`blobPut`/`blobDelete`/`blobList`, and the socket operations
`socketConnect`/`socketWrite`/`socketRead` that the Redis client rides
on).

Generalise it into a shared `host` crate with a **capability** model:

```rust
pub enum Op {
    Query { sql: String, params: Vec<Value> },
    KvGet { key: String }, KvPut { key: String, value: String },
    BlobGet { key: String }, BlobPut { key: String, body: Vec<u8> },
    Http { method: String, url: String, headers: Vec<(String,String)>, body: Vec<u8> },
    Sign { .. }, Mail { .. },
}
```

Then **one** host implementation serves every provider on every pillar
that speaks HTTP, and the Worker host and the native host differ only in
how they execute an `Op`.

*Cost:* a new crate, one `Bus` generalised, and a `native` host.
*Unlocks:* every HTTP provider on the list, at once, without touching
the core.

*Where it stands:* not done, and the reason has changed. The native
stack is now a *host* of its own — `mosql-native` asks a `Database` for
one operation and gets rows back — but it is a different shape from the
Worker's bus: it is a trait with one method, not a message bus with a
capability model. The two have not been unified, and the bus has grown
capabilities (S3, Redis) faster than it has been generalised.

### Idea C — `Event` → a dispatcher, and the retry queue that follows

`nanobase/src/service.rs` has `Event { Created, Updated, Patched, Removed }`
and fires it in the process. `STATUS.md` says the events "are not sent
anywhere".

The missing piece is one trait:

```rust
pub trait Dispatcher: Send + Sync {
    fn dispatch(&self, event: &Event, record: &Record) -> Result<(), DispatchError>;
}
```

with a queue behind it that retries. Then:

- **webhooks** — HMAC-signed POST (the `hmac`/`sha2` are already there —
  they sign the JWTs today)
- **jobs** — the same dispatcher, called by a scheduler instead of by a change
- **cron** — the same queue, with a different trigger
- **QStash / Inngest / Trigger.dev** — *the same dispatcher*, with a different URL

That is four rows of the directory from one trait, and the retry policy —
which is the part that is genuinely hard and genuinely worth having — is
written once.

*Cost:* a queue (a table, a claim query, a backoff), one trait, one
HMAC signer. `SELECT … FOR UPDATE SKIP LOCKED` is the right claim
primitive and SQLite does not have it, so the queue would need a
SQLite-safe fallback — atomic `UPDATE … WHERE state = 'ready'` — which
is worth doing once, carefully.

*Where it stands:* not built. This is now the cheapest thing left on the
list, and the only one of the five ideas with no piece of it in the tree.

### Idea D — Redis, but as an HTTP provider first

The directory lists eleven KV providers and marks the TCP ones as
"Plugin (redis-rs TLS)". But **Upstash, Layerbase and meowdis speak
HTTP**, and their REST API is `GET`/`SET`/`DEL` over `https://` — the
exact shape `HttpClient` already has.

So a Redis-over-HTTP client is *one more HTTP shape*, and it unlocks
three of the eleven KV providers without a TLS stack. The `redis://` URL
form can keep working by mapping it to the REST API when the host is one
of those three.

And the seam for the general case is already implied by
`config.auth.redis` — a `{ enabled, url }` field that wants a client
behind it.

*Cost:* ~100 lines. *Unlocks:* three KV providers, and makes an existing
config field real.

*Where it stands:* half of it, in the other direction. The Worker has a
**Redis client** — `worker/src/redis.rs` — but it is the TCP shape, not
the HTTP one: the engine speaks RESP itself over a socket the host
opens. That is a fourth protocol shape rather than a third HTTP one, and
it does not touch `config.auth.redis`, which is still a validated field
with nothing behind it.

## 4. What the directory gets wrong, and why the tree is right

**"Core (reqwest / Fetch)".** `reqwest` is 80 crates and a TLS stack.
The tree reaches the network through `curl` (a binary every server has),
through a host-supplied function, and — in the native variants only —
through Rustls. That is not a compromise; in a Worker, a TLS stack is a
liability. Every provider on the list is reachable through the
`HttpClient` trait without `reqwest`.

**"Plugin (tokio-postgres)" and "Plugin (mysql_async)".** The first pass
said the answer was *do not link a driver at all*. That was right while
there was no native server, and it was right for the **core**: the core
still has no driver dependency. The native stack changed the answer for
the *variants*: a driver in a crate of its own, with its own manifest,
its own lock file and its own tests, is not a dependency of the core —
it is a dependency of the thing that exists to hold a driver. So
PostgreSQL and MySQL are here, and `mosql-native` still knows nothing
about databases.

**The vendor list itself.** Fifty providers means fifty opinions about
fifty APIs, forever. The directory is asking the core to carry that.
The tree's answer — a trait, and let the host fill it — is the one that
survives. The one exception, Resend, is written down in the audit: one
vendor, one feature, one HTTP request, and the `Mailer` trait it fills
is unchanged.

## 5. The one that is not about providers at all

The directory's real-time row says "Built-In SSE & WebSockets — Core
(ntex / worker)".

**ntex was measured and rejected** — 216 crates for a framework whose
parts this platform uses are a small fraction of what it carries. And
`httparse` (the parser ntex uses) is already in the tree.

But the deeper point: **SSE does not need a framework.** It is a
response header and a stream of `data:` lines, and the tree already has
an HTTP server that writes bytes. `nanobase/src/http.rs` could serve
`text/event-stream` from the same buffer it already has, with no new
dependency at all — and the same code would work in a Worker, where a
streaming response is what the host provides.

The `Bus` is one question in flight at a time, which is right for "run
this statement" and wrong for "keep this connection open". A stream
wants the other shape. That is a design problem, not a dependency
problem, and it is the one genuinely *new* thing in the directory.

*Where it stands:* still nothing. `grep` for `text/event-stream`,
`EventSource` and `websocket` across the tree returns zero hits.

## 6. What I would do, in order — and where each one stands

| # | idea | state |
|---|---|---|
| 1 | **SigV4 + one `S3Client`.** ~270 lines, unlocks nine providers, and makes `config.storage.s3` real. | **done** — the Rust signer, the `S3Client`, the wiring and the route (`/api/v1/storage`) are written and tested against the AWS vectors |
| 2 | **The `Dispatcher` trait over `Event`.** ~150 lines plus the queue, unlocks webhooks, jobs and cron — and the retry policy, which is the part worth having. | **not started** — the cheapest thing left |
| 3 | **Redis over HTTP.** ~100 lines, unlocks three KV providers, makes `config.auth.redis` real. | **not started** — the Worker has a TCP Redis client instead |
| 4 | **The shared `host` crate** with `Op` and a capability model — but only once 1–3 have shown what it should contain. Doing it first would be designing an abstraction from three examples instead of the whole tree's worth. | **not started** — and the Worker bus has grown capabilities faster than it has been generalised |
| 5 | **SSE**, because it is genuinely new and genuinely needs a new primitive — and it is the one thing on the list that no crate can provide for us. | **not started** |

Everything else on the list — the vendors, the TCP protocols, the
runtime bindings that are not Workers — is either a host's job or
somebody else's product.

## 7. The question I would ask before starting

Which of the five ideas is the *host* actually going to fill?

Today: `worker` fills D1, KV, R2, S3 and a Redis socket; `curl` fills
HTTPS; `std::net` fills plain HTTP; the native variants fill their own
database directly, with the driver in the variant. If the answer is "a
host that runs on a normal server", then ideas 1–3 are the work. If the
answer is "a host that runs on many different clouds", then idea 4 is
the work, and it comes first — but only after there are enough
examples to know what `Op` should be.
