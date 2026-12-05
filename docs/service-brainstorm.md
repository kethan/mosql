# The four services: push, realtime, jobs and webhooks

The companion to [the audit](provider-audit.md) and [the brainstorm](provider-brainstorm.md).
The audit says what is missing; this says what to build, in what order, and
with which providers.

The short version:

- **Serverless first, always.** A Worker has no daemon, no thread, no
  long-lived process and no local disk. So none of these four is a
  service the platform *runs*. Each one is a service the platform
  *calls* — or, for realtime and for the queue's own delivery, a service
  the platform *is*, invoked by the provider. That is not a limitation to
  work around; it is the shape the whole tree already has.
- **One shape per category, many providers.** The audit's lesson holds:
  the providers are a handful of protocols wearing many URL formats.
  Each category below has two to four protocol shapes, not one per
  vendor.
- **Nothing new in the dependency list.** Every provider below is reached
  over HTTPS through the platform's own HTTP seam. There is no TLS
  stack, no vendor SDK and no broker client to add.

---

## Where Layerbase is

**In the documents, and nowhere in the code.** Layerbase appears twice in
this repository and in no `.rs` file:

| where | what it says |
|---|---|
| `docs/provider-audit.md:80` | one of the eleven KV providers, with Upstash and meowdis: *all but three of them are one HTTP request with a key* |
| `docs/provider-brainstorm.md:31` | the same three, in the table of providers that are *one HTTP request with a key* |
| `docs/provider-brainstorm.md:197` | Idea D: Upstash, Layerbase and meowdis speak HTTP, and their REST API is `GET`/`SET`/`DEL` over `https://` — the shape `HttpClient` already has |

So Layerbase is **Idea D, unbuilt**: a Redis-over-HTTP client would
unlock three of the eleven KV providers at once, for about a hundred
lines, with no TLS stack. That is still the cheapest thing on this list
that has no piece of it in the tree.

One word of care: Layerbase ships two products — a **KV/Redis over
HTTP** service and a **serverless Postgres**. In this repository it is
only ever the first one. If the Postgres side is wanted, it is a
`mosql-core` driver (a Neon-shaped one), not a KV provider.

This document does not build Idea D. It is four services that have
nothing in the tree at all, which is a worse place to start from.

---

## The rule that decides everything: serverless first

The two editions of the platform are not "the same thing with a file
attached". The **serverless edition** is the primary one:

| | full | **serverless** |
|---|---|---|
| listener | `nanobase serve` | **none** — no TCP code in the binary |
| local state | a SQLite file | a serverless database over HTTP |
| outbound HTTP | `curl`, blocking | the host's `fetch`, through the Bus |
| HTTP client trait | `HttpClient` | **`AsyncHttpClient`** |

So the rule for these four services is:

> **Write them against `AsyncHttpClient`.** The serverless edition gets
> them first, natively. The full edition gets them through
> `SyncHttpClient`, which already exists and wraps a blocking client in
> a future that is ready on the first poll.

`SyncHttpClient` is at `nanobase/src/httpclient.rs:120`. The Worker
edition's `FetchClient` is at `worker/src/fetch.rs:28`. Both implement
the same trait, so a provider written once works in both editions, and
the edition that can hold no socket at all is the one that shaped it.

**What "serverless first" rules out**, concretely:

| ruled out | why |
|---|---|
| a WebSocket server inside the platform | a Worker cannot hold one; a Durable Object can, and that is the host's job |
| a background thread that polls a queue | a Worker has no threads; the provider pushes to us instead |
| a cron daemon inside the platform | the scheduler belongs to the provider, or to the host's `scheduled` event |
| a queue in the platform's own SQLite file | the serverless edition has no file |
| Redis over TCP for the queue | a socket; the Worker already speaks RESP for the cache, but a queue over TCP is not serverless-first |
| `reqwest`, `tokio-tungstenite`, `redis`, a vendor SDK | the dependency list is a feature of this tree, not an accident |

**What it rules in:**

| allowed | how |
|---|---|
| HTTPS to a provider | `AsyncHttpClient` — `curl` on a server, `fetch` in a Worker |
| a host binding | the Bus: `{"kind":"fetch"}` today, `{"kind":"queue-consume"}` and `{"kind":"ws-accept"}` tomorrow |
| a provider calling us | an HTTP route the provider is given a URL and a secret for |
| the platform's own tables | for state that must be *ours* — delivery records, job records, device tokens — not for the queue itself |

---

## The shape every one of them takes

All four follow the pattern the tree already uses for mail, storage and
the database. There is nothing new here, which is the point.

```rust
// 1. A trait, in the crate that owns the rules.
pub trait Pusher: Send + Sync {
    fn send<'a>(&'a self, message: &'a PushMessage) -> BoxFuture<'a, ApiResult<PushResult>>;
}
```

```rust
// 2. A typed provider block, whose provider decides which fields it may say.
pub const PUSH_PROVIDERS: [&str; 6] = ["fcm", "apns", "onesignal", "expo", "sns", "webpush"];
pub fn push_provider_fields(provider: &str) -> &'static [&'static str] { … }
```

```rust
// 3. A client that speaks that provider, over the one HTTP seam.
pub struct FcmClient { http: Arc<dyn AsyncHttpClient>, … }
```

Three rules the existing code already teaches:

- **The vendor's API never reaches the core.** The provider clients live
  in their own module and behind their own feature, the way
  `nanobase/src/s3.rs` is one S3 client and not nine.
- **One signer, many providers.** `nanobase/src/s3.rs` signs with SigV4
  and serves every S3-compatible store. SNS and SQS speak the *same*
  signature, so one signer serves two more categories.
- **The provider's answer is normalized.** The platform returns one
  shape — `{ delivered: n, invalid: n, provider: "fcm" }` — so an app
  does not branch on the vendor.

The config blocks follow `config.email` exactly, and the architecture
contract already names them (§6.6 Push, §6.8 Realtime, §6.9 Jobs, §6.10
Webhooks in `nanobase/docs/architecture.md`):

```json
{
  "push":    { "enabled": true, "provider": "fcm",  … },
  "realtime":{ "enabled": true, "provider": "ably", … },
  "jobs":    { "enabled": true, "provider": "cloudflare-queues", … },
  "webhooks":{ "enabled": true, "outbound": { … }, "inbound": { … } }
}
```

---

## 1. Push

The hardest of the four, because the credentials and the payloads
differ per provider — and because two of the major ones need a
signature this tree does not have yet.

### The protocol shapes

| shape | providers | needs |
|---|---|---|
| **A. JSON over HTTPS with a bearer token** | FCM HTTP v1, OneSignal, Expo, HMS, WNS | OAuth2 or an API key |
| **B. JSON over HTTPS with SigV4** | Amazon SNS | the signer in `nanobase/src/s3.rs` — **already there** |
| **C. HTTP/2 with an ES256 JWT** | APNs | HTTP/2 and P-256 — **not in the tree** |
| **D. VAPID, ES256, encrypted payload** | Web Push | P-256 and a curve25519/aes-gcm hybrid — **not in the tree** |

Four shapes for a category, and two of them need an asymmetric curve.

### The providers

| provider | shape | credentials | here? |
|---|---|---|---|
| **FCM** (Google) | A | service-account JSON → OAuth2 access token | ✅ with a small addition — see below |
| **APNs** (Apple) | C | `.p8` key → ES256 JWT | ⚠️ needs HTTP/2 + P-256 |
| **OneSignal** | A | REST API key | ✅ one request |
| **Expo** | A | access token | ✅ one request |
| **Amazon SNS** | B | AWS keys | ✅ **the SigV4 signer is already written** |
| **Web Push** (VAPID) | D | VAPID key pair | ⚠️ needs P-256 |
| **Huawei HMS** | A | app id + secret | ✅ one request |
| **Windows WNS** | A | client id + secret | ✅ one request (XML) |
| **Telegram / WhatsApp** | A | bot token | ✅ — messaging, not push, but the same seam |

### The FCM problem, and the good news

FCM HTTP v1 wants an OAuth2 access token, and the token is minted from
a Google service account by signing an **RS256** JWT.

**RS256 signing needs no new dependency.** `better-auth-core/src/bigint.rs`
already has `BigUint` with `mod_exp`, `from_bytes_be` and
`to_bytes_be_padded` — it is what verifies the RS256 tokens from an
OIDC provider today (`better-auth-core/src/oidc.rs:437`, `verify_rs256`).
Signing is the same primitives the other way round: PKCS#1 v1.5 padding
around the SHA-256 digest, then `mod_exp` with the private exponent.
The key parsing (a PKCS#8 PEM, a modulus and a private exponent) is
the only new code.

That is worth saying plainly: **the tree can already do the hard half
of an asymmetric signature, and has never needed to.** FCM is the
provider that proves it.

### What shape is left for push

Push is the one category where **"all the major providers" cannot be
true on day one**, because APNs and Web Push need P-256 and the tree has
no curve. Three ways to be honest about it:

1. **Ship the two shapes that need nothing new** — shape A (FCM,
   OneSignal, Expo, HMS, WNS) and shape B (SNS). Six of the eight
   major providers, and the two exceptions are called out.
2. **Add one small crate for P-256** (`p256` with `no_std` + `alloc`,
   no TLS, no async runtime). It is the only curve the two missing
   providers need, and it is the smallest addition this tree would
   have made since it started.
3. **Ask the host to sign.** In a Worker, Web Crypto does ES256 in
   native code. The Bus already asks the host for a fetch; it could ask
   it for a signature. This keeps the dependency list at zero and makes
   the *server* edition need the same trick — so it is the worst of the
   two for the full edition, and the best for the Worker.

**Recommendation: (1) first, (2) as a separate, later decision.**
APNs is the one provider whose absence will be noticed; everything else
is covered by a shape the tree already speaks.

---

## 2. Realtime

Realtime is the category where serverless-first changes the answer
rather than just the order.

### The problem

A WebSocket is a long-lived connection. A Worker cannot hold one except
through a **Durable Object**, which is the host's business, not the
engine's. So "the platform is a WebSocket server" is not a serverless
design — it is a design that only works on a server.

### Three shapes, in increasing order of cost

| shape | what it is | providers | cost |
|---|---|---|---|
| **A. Publish over HTTPS to a broker** | the platform posts a message; the broker fans it out to the clients | **Ably, Pusher, PubNub, Centrifugo, Convex, Liveblocks, OneSignal, Supabase Realtime** | one HTTP request each, no connection to hold |
| **B. Durable Objects, through the host** | the platform asks the host to accept a socket and to fan out | **Cloudflare** | a Bus question (`{"kind":"ws-accept"}`) and a Durable Object on the host side |
| **C. A WebSocket client** | the platform subscribes *outward* | any broker that offers one | an upgrade, a read loop and a heartbeat — and the server edition's HTTP server has no upgrade support today |

**Recommendation: shape A first, shape B second, shape C never as the
first thing.** Shape A gives an app real-time delivery with one request
per publish, in every edition, with no connection to hold and no
protocol to speak. Shape B is the Cloudflare-native path and belongs to
the host. Shape C is the only one that needs a client the tree does not
have.

### The providers

| provider | shape | credentials | here? |
|---|---|---|---|
| **Ably** | A | app key → token (HMAC) | ✅ — the token is HMAC-SHA256, which the tree has |
| **Pusher** | A | key + secret, body signature | ✅ — HMAC-SHA256 over `method:path:body` |
| **PubNub** | A | publish key + secret | ✅ — HMAC-SHA256 with a timestamp, as PubNub specifies |
| **Centrifugo** | A | API key | ✅ — one JSON request |
| **Convex** | A | deploy key | ✅ — one JSON request |
| **Liveblocks** | A | secret key | ✅ — one JSON request |
| **OneSignal** | A | REST key | ✅ — and it is already in the push list |
| **Supabase Realtime** | A + WS | JWT + Postgres | ⚠️ the publish side is fine; the subscribe side is a WebSocket client |
| **Cloudflare Durable Objects** | B | host binding | ✅ — a Bus question |
| **Socket.IO / Centrifugo self-hosted** | TCP | — | ❌ a socket; not serverless-first |

Every one of the eight HTTPS providers is *one request with a key* —
exactly the shape the audit found for the KV providers, and exactly the
shape `HttpClient` already has.

---

## 3. Jobs and cron

The category with the most providers and the least ambiguity, because a
queue is a queue: **the provider holds it, the platform sends to it, and
the provider calls us back.**

### Two halves, and they are different work

| half | what it is | where it runs |
|---|---|---|
| **enqueue** | the platform hands a job to the provider | the request path — one HTTPS call |
| **deliver** | the provider hands a job back to the platform | an HTTP route the provider was given a URL for |

The deliver half is the important one for serverless-first: **the
provider is the scheduler.** Cloudflare Queues calls the Worker when a
message arrives; QStash calls a URL; SQS calls an endpoint. Nothing in
the platform ever waits.

### The queue providers

| provider | shape | credentials | here? |
|---|---|---|---|
| **Cloudflare Queues** | A — `POST …/queues/{id}/messages` | API token | ✅ one request; the consumer side is a host binding |
| **Upstash QStash** | A — `POST …/v2/publish/{url}` | bearer token | ✅ one request; it **calls back a URL**, which is the delivery half for free |
| **Amazon SQS** | B — SigV4 `SendMessage` | AWS keys | ✅ **the signer is already written** |
| **Amazon SNS → SQS** | B | AWS keys | ✅ fan-out, one publisher many queues |
| **Google Cloud Tasks** | A — OAuth2 + RS256 | service account | ✅ with the FCM signing work — the same JWT |
| **Azure Queue Storage** | A — SharedKey | account key | ✅ — SharedKey is base64(HMAC-SHA256), which the tree has |
| **Inngest** | A — `POST …/events/{key}` | event key | ✅ one request |
| **Trigger.dev** | A — `POST …/api/v2/schedule` | API key | ✅ one request |
| **Vercel / Netlify deploy hooks** | A | hook URL | ✅ one request |
| **Redis + BullMQ** | TCP | — | ❌ a socket |
| **Postgres (pg-boss, Graphile Worker)** | the platform's own table | — | ⚠️ a claim loop — not serverless-first; only as the *full* edition's option |
| **Beanstalkd** | TCP | — | ❌ |

### The cron providers

Cron is not a queue, but it is the same idea: **something outside the
platform decides when.**

| provider | shape | credentials | here? |
|---|---|---|---|
| **Cloudflare Cron Triggers** | host binding | — | ✅ the host's `scheduled` event |
| **Upstash QStash schedules** | A | bearer token | ✅ |
| **AWS EventBridge Scheduler** | B — SigV4 | AWS keys | ✅ |
| **Google Cloud Scheduler** | A — OAuth2 | service account | ✅ |
| **GitHub Actions `schedule:`** | A — the workflow calls a URL | a shared secret | ✅ and it is a webhook wearing a hat |
| **Vercel Cron** | A | — | ✅ |
| **The platform's own cron** | HTTP self-call | a secret | ✅ — a systemd timer or a crontab line calling the platform's own route. The full edition only |

### What a job *is*

The platform already has the thing a job should run: a **custom
method** (`nanobase/src/service.rs:213`, `CustomMethod`). A job is
therefore:

```json
{ "method": "sendReceipt", "payload": { "order": "123" }, "app": "todos" }
```

and the runner calls that method by name with the application's own
credentials — the same authorisation a request would have had. A job is
never an arbitrary command, and a job is never a shell.

---

## 4. Webhooks

The cheapest of the four, and the one that pays for the other three.

### Outbound: one shape for every receiver

An outbound webhook is an HTTPS POST with a signature. The receiver is
the customer's endpoint, so **there is one provider per receiver and no
provider work at all** — the platform signs, sends, retries and records.

The signature is the Stripe shape, and it is the shape almost every
receiver already accepts:

```
X-Nanobase-Signature: t=1750000000,v1=<hex HMAC-SHA256(secret, "{t}.{body}")>
```

- HMAC-SHA256: **the tree has it** (`nanobase/src/crypto.rs:78`).
- constant-time comparison: **the tree has it** (`ct_eq`, line 289).
- a timestamp and an id, so a replay can be refused: **the tree has
  them** (`random_id`, line 463).
- the replay window: a comparison of two numbers.

So the outbound side needs **no new dependency and no new protocol**.

The retries are the part that is not free, and they are where the jobs
queue comes in: a delivery that fails is a job. Which means **webhooks
are the first thing that makes the queue worth building.**

### The SSRF guard, which is not optional

An outbound webhook URL is untrusted input, and the architecture
contract already says what must happen (§6.10). The rules:

- the scheme is HTTPS by default (HTTP only where the app asks for it
  explicitly, and never to a private address);
- loopback, link-local, private and cloud-metadata addresses are
  refused — **before the request**, by reading the address out of the
  URL;
- the address is re-checked at connection time, so a DNS answer that
  changed after the check does not get through;
- a redirect to a blocked destination is refused;
- the platform's own internal addresses are unreachable from a webhook.

The tree has the pieces: the HTTP client takes a URL, and `curl` can be
told not to follow redirects (`--max-redirs 0`) — one flag on a command
that already exists.

### Inbound: one shape per source, and they differ

Here the *source* is a provider, and each has its own signature scheme.
This is the only place in these four categories where "all the major
providers" means writing several small verifiers.

| source | scheme | here? |
|---|---|---|
| **Stripe** | `t=…,v1=HMAC-SHA256(secret, "{t}.{body}")` | ✅ the same verifier as outbound |
| **Slack** | `v0=HMAC-SHA256(secret, "v0:{ts}:{body}")` | ✅ one more string |
| **GitHub** | `sha256=HMAC-SHA256(secret, body)` | ✅ |
| **Shopify** | `base64(HMAC-SHA256(secret, body))` | ✅ — the same HMAC, a different encoding |
| **Twilio** | `base64(HMAC-SHA1(token, url+body))` | ✅ — **the tree has SHA-1 and HMAC-SHA1** (`better-auth-core/src/crypto.rs:524,530`) |
| **SendGrid** | ECDSA (P-256) over the body | ⚠️ a curve |
| **Discord** | Ed25519 | ⚠️ a curve |
| **Square** | `sha256=HMAC-SHA256(secret, url+body)` | ✅ |

Six of the eight major inbound sources need **no curve** — and Twilio,
the awkward one, needs SHA-1, which is in the tree.

So the inbound table is: **one verifier for HMAC-SHA256** (five sources
differ only in the string that is signed), **one for HMAC-SHA1**, and a
deferral for the two curve-based ones.

---

## The crypto ledger

What each of these needs, against what the tree has.

| primitive | in the tree | needed by |
|---|---|---|
| HMAC-SHA256 | ✅ `nanobase/src/crypto.rs:78` | webhooks (out and in), Pusher, PubNub, Ably, Azure Queue, Slack, Stripe, GitHub, Shopify, Square |
| SHA-256 | ✅ line 71 | everything signed |
| HMAC-SHA1 | ✅ `better-auth-core/src/crypto.rs:530` | Twilio |
| RSA sign (RS256) | ⚠️ **derivable** — `BigUint::mod_exp` is there, only the PKCS#1 padding and the key parsing are missing | FCM, Google Cloud Tasks, Google Cloud Scheduler |
| SigV4 | ✅ `nanobase/src/s3.rs` | SNS (push), SQS, EventBridge Scheduler |
| base64 | ✅ | Azure SharedKey, Shopify, PubNub |
| constant-time compare | ✅ `ct_eq` | every signature check |
| **P-256 / ES256** | ❌ | APNs, Web Push, SendGrid inbound |
| **Ed25519** | ❌ | Discord inbound |

Two additions would cover everything: **RSA signing** (no new
dependency — the arithmetic is already in the tree) and **P-256** (one
small crate). Ed25519 can wait.

---

## The order to build them in

Each step is useful on its own, and each one makes the next cheaper.

| # | what | why here | cost |
|---|---|---|---|
| **1** | **Webhooks, outbound** | no new dependency, no new protocol, and the events are already there (`Event` in `nanobase/src/service.rs:60`, and the hooks around every write). It is also the smallest thing that proves the whole pattern | ~400 lines: the signer, the sender, the SSRF guard, the delivery table |
| **2** | **Jobs: enqueue + deliver** | the retry queue for (1), and the machinery every scheduled job needs. Cloudflare Queues and QStash first (both one request and a callback), then SQS (the signer is there) | ~600 lines, and the two Worker triggers (`queue` consumer, `scheduled` event) |
| **3** | **Push** | shape A (six providers) and shape B (SNS) — plus the RSA signing work, which FCM and Google Cloud Tasks both need | ~700 lines |
| **4** | **Realtime, publish only** | eight providers, one request each, no connection to hold | ~400 lines |
| **5** | **Realtime, Durable Objects** | the Cloudflare-native path; a Bus question and the host's side | ~300 lines, half of it in the host |
| **6** | **Webhooks, inbound** | one HMAC-SHA256 verifier and one HMAC-SHA1 verifier cover six of the eight major sources | ~400 lines |
| **7** | **P-256** | APNs, Web Push, SendGrid inbound — a decision, not an accident | one crate |
| **8** | **KV over HTTP (Idea D)** | Layerbase, Upstash, meowdis — the cheapest thing on the whole list that has nothing in the tree | ~100 lines |

Steps 1–4 need **no new dependency at all**. Step 7 is the first one
that asks for one.

---

## The routes

The platform's own reserved names, in the versioned surface
(`/api/v1`), with the application selected by the `X-Nanobase-App`
header as everywhere else:

| route | what |
|---|---|
| `POST /api/v1/jobs` | enqueue a job: a method name and a payload |
| `GET /api/v1/jobs/{id}` | the job's state: queued, running, done, failed |
| `POST /api/v1/push/send` | send to a device, a group, or a topic |
| `POST /api/v1/push/devices` | register a device token |
| `DELETE /api/v1/push/devices/{token}` | take one away |
| `POST /api/v1/realtime/publish` | publish to a channel |
| `POST /api/v1/webhooks` | register an endpoint to deliver to |
| `GET /api/v1/webhooks/deliveries` | what was delivered, and what was not |
| `POST /api/v1/webhooks/inbound/{source}` | where a source delivers to us |

And the two the **provider** calls, which are not the application's to
use — so they carry their own secret and are not on the app's header:

| route | who calls it |
|---|---|
| `POST /_nanobase/queue` | the queue provider, delivering a message |
| `POST /_nanobase/cron` | the scheduler, firing a schedule |
| `GET /_nanobase/realtime` | a browser, opening a socket |

---

## What is deliberately left out

| not doing | why |
|---|---|
| a WebSocket server in the platform | a Worker cannot hold one; Durable Objects are the host's |
| a queue in the platform's own database | the serverless edition has no database of its own, and the provider's queue is the queue |
| running jobs in the background | there is no background; the provider calls, and the call is the job |
| a per-vendor SDK | one SDK is a hundred crates and a TLS stack |
| `reqwest` | it would be the first dependency that brings a TLS stack into the core |
| arbitrary code as a job | a job runs a named method, with the app's own authorisation |
| a webhook to an arbitrary URL without the guard | the URL is untrusted input; the guard is not optional |

---

## The summary

| category | shapes | providers | new dependencies | new crypto |
|---|---|---|---|---|
| **Push** | 4 | 8 major | none (P-256 later, as a decision) | RS256 signing (derivable from `BigUint`) |
| **Realtime** | 3 | 8 major + Durable Objects | none | none |
| **Jobs and cron** | 2 (HTTPS, SigV4) | 8 queues + 6 schedulers | none | none — the SigV4 signer is already written |
| **Webhooks** | 1 out, 3 in | every receiver out; 8 sources in | none | HMAC-SHA256 and HMAC-SHA1, both present |

The four services are, in the end, **five protocol shapes and no new
dependencies** — which is the same finding the audit made about the
fifty providers, and the reason the tree can have them at all.
