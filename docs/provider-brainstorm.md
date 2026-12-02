# The provider brainstorm

The directory describes fifty-odd providers across eight pillars. The
tree has five seams. The interesting question is not "which providers
should we add" — it is "what is the smallest set of *shapes* that makes
the providers free".

The companion document is [the audit](provider-audit.md), which checks
each row of that directory against the code.

Because most of that directory is not fifty providers. It is about
**five protocols** wearing fifty different URL formats.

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
unlock?"** — and the answer turns out to be that we already have three of
the four, and the fourth is one function.

## 2. What we already have, counted properly

| shape | the trait | the implementations |
|---|---|---|
| HTTP request → JSON reply | `nanobase::httpclient::HttpClient` | `PlainHttpClient`, `CurlHttpClient` |
| HTTP request → JSON reply, async | `nanobase::httpclient::AsyncHttpClient` | the Worker path |
| HTTP request → rows | `mosql_core::driver::HttpTransport` | `CurlTransport`, `HostTransport` |
| HTTP request → signed request | — | **missing** |
| KV get/put/list | `worker::bus::Bus` (Worker only) | Cloudflare KV |
| object store | `uflite::storage::S3Client` | **none** (`NoS3Client` refuses) |
| mail | `better_auth_core::auth::Mailer` | `ConsoleMailer`, `MemoryMailer` |

Six traits. Four of them already say "the host decides". The tree is
already shaped like the answer.

**The single missing primitive is SigV4.** Not a provider — a signing
function. `hmac` and `sha2` are already dependencies of `nanobase` (they
arrived with the RustCrypto change), so the *crypto* is there; what is
missing is the ~120 lines that turn a request into a signed one. And it
unlocks **eight** storage providers at once: R2, B2, Tigris, Supabase
Storage, S3, DigitalOcean Spaces, Wasabi, MinIO, Garage. They are the
same protocol with different endpoints. That is the single
highest-leverage missing thing in the entire directory.

## 3. The four ideas, ranked by leverage per line of code

### Idea A — one `Signer` trait, eight providers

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

*Cost:* ~120 lines of signing, plus the `S3Client` implementation (~150),
plus tests against the AWS test vectors.
*Unlocks:* eight storage providers, and turns `config.storage.s3` from a
validated-and-ignored field into a working feature.

### Idea B — the `Bus` generalised out of the Worker

`worker/src/bus.rs` is a beautiful thing: the engine asks, the host
answers, and the engine does not know or care whether the answer came
from D1, KV or R2. It is one question in flight at a time, which is
exactly right for a Worker.

But it is Worker-only, and it is three hard-coded operations
(`query`, `cacheGet`/`cachePut`/`cacheDelete`/`cacheList`,
`blobGet`/`blobPut`/`blobDelete`/`blobList`).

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

- **webhooks** — HMAC-signed POST (the `hmac`/`sha2` are already there)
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

## 4. What the directory gets wrong, and why the tree is right

**"Core (reqwest / Fetch)".** `reqwest` is 80 crates and a TLS stack.
The tree reaches the network through `curl` (a binary every server has)
and through a host-supplied function. That is not a compromise — it is
the reason the platform builds for a Worker, where a TLS stack is a
liability. Every provider on the list is reachable through the
`HttpClient` trait without `reqwest`.

**"Plugin (tokio-postgres)" and "Plugin (mysql_async)".** The tree's
answer is better: *do not link a driver at all*. The SQL is generated;
the connection is the caller's problem. `STATUS.md` says it: *"For
Postgres and MySQL the pragmatic answer is: do not put them in mosql."*
A plugin that pulls in an async runtime to send one query is a bad
trade.

**The vendor list itself.** Fifty providers means fifty opinions about
fifty APIs, forever. The directory is asking the core to carry that.
The tree's answer — a trait, and let the host fill it — is the one that
survives.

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

## 6. What I would do, in order

1. **SigV4 + one `S3Client`.** ~270 lines, unlocks eight providers, and
   makes `config.storage.s3` real.
2. **The `Dispatcher` trait over `Event`.** ~150 lines plus the queue,
   unlocks webhooks, jobs and cron — and the retry policy, which is the
   part worth having.
3. **Redis over HTTP.** ~100 lines, unlocks three KV providers, makes
   `config.auth.redis` real.
4. **The shared `host` crate** with `Op` and a capability model — but
   only once 1–3 have shown what it should contain. Doing it first
   would be designing an abstraction from three examples instead of
   six.
5. **SSE**, because it is genuinely new and genuinely needs a new
   primitive — and it is the one thing on the list that no crate can
   provide for us.

Everything else on the list — the vendors, the TCP protocols, the
runtime bindings that are not Workers — is either a host's job or
somebody else's product.

## 7. The question I would ask before starting

Which of the five seams is the *host* actually going to fill?

Today: `worker` fills D1/KV/R2; `curl` fills HTTPS; `std::net` fills
plain HTTP. If the answer is "a host that runs on a normal server", then
ideas 1–3 are the work. If the answer is "a host that runs on many
different clouds", then idea 4 is the work, and it comes first — but
only after there are enough examples to know what `Op` should be.
