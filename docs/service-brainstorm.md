# The service family: email, SMS, push, realtime, jobs and webhooks

The companion to [the audit](provider-audit.md) and [the brainstorm](provider-brainstorm.md).
The audit says what is missing. This says what the platform should be able
to do, in what order, and how much of it there is.

## The short version

- **Six families.** Email (already built), SMS, push notifications, real-time
  updates, background jobs and cron, and webhooks.
- **One adapter, not one client per provider.** Every one of these services
  is the same thing: an HTTPS request to a URL, with a body, and a way of
  proving who sent it. So the platform has **one** outbound adapter, and a
  new provider is a **configuration** — a URL, a credential, a signature —
  rather than a new piece of code. That is the whole idea, and it is the
  same idea the S3 client already follows: one signer, one HTTP seam, and
  every store that speaks the protocol.
- **Serverless first.** A Worker has no daemon, no thread and no local disk.
  So none of these is a service the platform *runs*. Each one is a service
  the platform *calls*, or — for real-time and for a queue's own delivery —
  a service the platform *is*, called by the provider.
- **No new dependencies.** Every provider is reached over HTTPS through the
  platform's own HTTP seam. No TLS stack, no vendor SDK, no broker client.

## What "all the major providers" means here

The provider tables below are a **menu and a ceiling**: they say how many
providers there are and what shape each one has, so the work can be
estimated. They do **not** say that every row ships in the first release.
Each family is built in *shapes*, and a shape covers many providers at once.

So the honest reading of "all the major providers" is: **every major
provider is reachable by the end, and the first release covers the ones
that share a shape with the others.** Where a provider needs something the
tree does not have — a curve, say — that is called out rather than hidden.

---

## Where Layerbase is

**In the documents, and nowhere in the code.** Layerbase appears twice in
this repository and in no `.rs` file:

| where | what it says |
|---|---|
| `docs/provider-audit.md:80` | one of the eleven KV providers, with Upstash and meowdis: *all but three of them are one HTTP request with a key* |
| `docs/provider-brainstorm.md:31` | the same three, in the table of providers that are *one HTTP request with a key* |
| `docs/provider-brainstorm.md:197` | Idea D: Upstash, Layerbase and meowdis speak HTTP, and their REST API is `GET`/`SET`/`DEL` over `https://` — the shape the HTTP client already has |

So Layerbase is **Idea D, unbuilt**: a Redis-over-HTTP client would unlock
three of the eleven KV providers at once, for about a hundred lines, with no
TLS stack. It is not one of the six families above — it is a *store*, and
the audit puts it with the cache and the key-value work.

One word of care: Layerbase ships two products — a **KV/Redis over HTTP**
service and a **serverless Postgres**. In this repository it is only ever
the first one. If the Postgres side is wanted, it is a `mosql-core` driver
(a Neon-shaped one), not a KV provider.

---

## The unified adapter

This is the part that decides how much code the other five families cost.

Every provider in this document is reached the same way:

```json
{ "url": "https://api.example.com/v1/send",
  "auth": { "kind": "bearer", "token": "${SECRET_TOKEN}" },
  "signature": { "kind": "standard", "header": "X-Example-Signature" } }
```

That block is **the provider**. Changing from one provider to another is
changing a URL and a credential. The code that carries it — one HTTP
request, one signature, one timeout — is written once and never again.

What the adapter already does:

| what | how |
|---|---|
| authenticates | bearer token, basic user and password, or a header of the caller's own |
| signs the body | the standard `t=…,v1=…` shape, the hex shape, the base64 shape, or none |
| adds headers | the caller's own: a tenant id, a trace, a version |
| sends it | `curl` on a server, the host's `fetch` in a Worker — one seam, two hosts |

That is `nanobase/src/adapter.rs`, and it is in the tree.

---

## The six families

| family | what it does | shape | where it is |
|---|---|---|---|
| **Email** | sends a message to a mailbox | one request with a key, per provider | ✅ **built** — the mail block and its providers |
| **SMS** | sends a text message to a phone | one request with a key, per provider | ❌ not built — §6.5 of the architecture names it |
| **Push** | puts a notification on a phone | one request with a key, per provider | ❌ not built |
| **Realtime** | tells a browser something changed, now | one request to a broker | ❌ not built |
| **Jobs and cron** | runs something later, or on a schedule | one request to a queue | ❌ not built |
| **Webhooks** | tells another server something changed | one signed request to a URL | ✅ **outbound built** — §6.10 |

### 1. SMS

A text message is a phone number and a message, and every provider takes
the same two things and answers with the same three: sent, failed, and a
provider id. So SMS is `send(to, message) -> result` with no opinion of
its own.

| provider | shape | here? |
|---|---|---|
| **Twilio** | one request with a key | ✅ one request |
| **Vonage / Nexmo** | one request with a key | ✅ one request |
| **AWS SNS** | one request, signed | ✅ the SigV4 signer is already written |
| **MessageBird** | one request with a key | ✅ one request |
| **Textmagic** | one request with a key | ✅ one request |
| **Infobip** | one request with a key | ✅ one request |
| **Africa's Talking** | one request with a key | ✅ one request |
| **Telnyx** | one request with a key | ✅ one request |
| **Sinch** | one request with a key | ✅ one request |

Every one of them is a POST with a credential. **The adapter is already the
client** — the SMS work is a configuration per provider and a small route,
not a new transport. It is also independent of authentication: a text
message is not a session, and it does not need one.

### 2. Push

The hardest of the six, because the payloads and the credentials differ per
provider — and because two of the major ones need a signature the tree does
not have yet.

| provider | shape | here? |
|---|---|---|
| **FCM** (Google) | one request with a token | ⚠️ the token is a signed JWT the tree can make, but the signing is new work |
| **APNs** (Apple) | HTTP/2 with a signed JWT | ⚠️ needs a curve the tree does not have |
| **OneSignal** | one request with a key | ✅ one request |
| **Expo** | one request with a token | ✅ one request |
| **Amazon SNS** | one request, signed | ✅ the SigV4 signer is already written |
| **Web Push** | a signed, encrypted payload | ⚠️ needs a curve the tree does not have |
| **Huawei HMS** | one request with a key | ✅ one request |
| **Windows WNS** | one request with a key | ✅ one request |

Six of the eight major providers are one request with a key. The two
exceptions are called out because they are the two that need a curve, and
adding a curve is a **decision**, not an accident. The recommendation is to
ship the six and decide about the curve separately.

### 3. Realtime

Real-time is the family where serverless-first changes the answer rather
than just the order. A WebSocket is a long-lived connection, and a Worker
cannot hold one except through a Durable Object, which is the host's
business.

So the platform **publishes** over HTTPS and lets the broker fan it out.
One request per message, in every edition, with no connection to hold.

| provider | shape | here? |
|---|---|---|
| **Ably** | one request with a key | ✅ one request |
| **Pusher** | one request with a key | ✅ one request |
| **PubNub** | one request with a key | ✅ one request |
| **Centrifugo** | one request with a key | ✅ one request |
| **Convex** | one request with a key | ✅ one request |
| **Liveblocks** | one request with a key | ✅ one request |
| **OneSignal** | one request with a key | ✅ and it is already in the push list |
| **Supabase Realtime** | one request, plus a socket to listen on | ⚠️ the publishing side is fine |
| **Cloudflare Durable Objects** | the host holds the socket | ✅ the host's side, not the platform's |

### 4. Jobs and cron

The family with the most providers and the least ambiguity, because a queue
is a queue: **the provider holds it, the platform sends to it, and the
provider calls us back.** Nothing in the platform ever waits.

| provider | shape | here? |
|---|---|---|
| **Cloudflare Queues** | one request with a key | ✅ one request |
| **Upstash QStash** | one request with a key | ✅ one request, and it calls back a URL |
| **Amazon SQS** | one request, signed | ✅ the SigV4 signer is already written |
| **Amazon SNS → SQS** | one request, signed | ✅ fan-out |
| **Google Cloud Tasks** | one request with a token | ⚠️ the same JWT signing as FCM |
| **Azure Queue Storage** | one request with a key | ✅ one request |
| **Inngest** | one request with a key | ✅ one request |
| **Trigger.dev** | one request with a key | ✅ one request |
| **Vercel / Netlify deploy hooks** | one request with a key | ✅ one request |
| **Cloudflare Cron Triggers** | the host's scheduled event | ✅ the host's side |
| **The platform's own cron** | the platform calls itself | ✅ the full edition only |

A job is never an arbitrary command and never a shell: it is a **named
method of the application**, with the application's own authorisation. The
platform already has that — a custom method — so a job is
`{ "method": "sendReceipt", "payload": { "order": "123" }, "app": "todos" }`.

### 5. Webhooks

**Outbound is built.** The platform signs the body, sends it, and records
what happened.

```
X-Nanobase-Signature: t=1750000000,v1=<hex HMAC-SHA256(secret, "{t}.{body}")>
```

An endpoint is a configuration:

```json
{ "id": "primary",
  "url": "https://example.com/hook",
  "secret": "${SECRET_HOOK}",
  "events": ["record.created", "record.updated"],
  "signature": "standard" }
```

A receiver that expects another signature style is a different `signature`
value, not different code. The three styles that matter — the standard one,
the hex one and the base64 one — are the same HMAC written down differently.

**Inbound is not built.** There the *source* is a provider and each has its
own scheme. Six of the eight major sources need no new cryptography at all:
Stripe, Slack, GitHub, Shopify, Square and Twilio. SendGrid and Discord
need a curve and are the two exceptions.

The **guard** is not optional and is already in place. An outbound URL is
untrusted input, so before the request is made the platform refuses a URL
that is not HTTPS, a host that means "this machine" or the cloud's own
metadata, and an address that is loopback, private, link-local or
unique-local. The host is looked up as well, so a name that resolves to a
forbidden address is refused too.

---

## The order to build them in

Each step is useful on its own, and each one makes the next cheaper.

| # | what | why here | state |
|---|---|---|---|
| **1** | **Webhooks, outbound** | no new dependency, no new protocol, and the changes are already events | ✅ **built** |
| **2** | **Jobs: enqueue and deliver** | the retry queue for (1), and the machinery every scheduled job needs | ❌ |
| **3** | **Push** | six providers are one request each | ❌ |
| **4** | **Realtime, publishing only** | eight providers, one request each | ❌ |
| **5** | **SMS** | eight providers, one request each, and the adapter is already the client | ❌ |
| **6** | **Webhooks, inbound** | six of the eight major sources are one HMAC | ❌ |
| **7** | **A curve (P-256)** | APNs, Web Push, SendGrid inbound — a decision | ❌ |
| **8** | **KV over HTTP (Idea D)** | Layerbase, Upstash, meowdis | ❌ |

Steps 1 to 6 need **no new dependency at all**. Step 7 is the first one that
asks for one.

---

## The routes

The platform's own reserved names, in the versioned surface (`/api/v1`),
with the application selected by the `X-Nanobase-App` header as everywhere
else:

| route | what |
|---|---|
| `GET /api/v1/management/webhooks` | where the news goes |
| `PUT /api/v1/management/webhooks` | change where the news goes |
| `POST /api/v1/management/webhooks/endpoints` | add an endpoint, and leave the others be |
| `GET /api/v1/management/webhooks/deliveries` | what was delivered, and what was not |
| `POST /api/v1/management/webhooks/test` | ask the endpoint whether it answers |
| `POST /api/v1/sms` | send a text message |
| `POST /api/v1/jobs` | enqueue a job: a method name and a payload |
| `GET /api/v1/jobs/{id}` | the job's state: queued, running, done, failed |
| `POST /api/v1/push/send` | send to a device, a group, or a topic |
| `POST /api/v1/push/devices` | register a device token |
| `DELETE /api/v1/push/devices/{token}` | take one away |
| `POST /api/v1/realtime/publish` | publish to a channel |
| `POST /api/v1/webhooks/inbound/{source}` | where a source delivers to us |

And the ones the **provider** calls, which are not the application's to use
— so they carry their own secret and are not on the app's header:

| route | who calls it |
|---|---|
| `POST /_nanobase/queue` | the queue provider, delivering a message |
| `POST /_nanobase/cron` | the scheduler, firing a schedule |
| `POST /_nanobase/webhooks/deliver` | the Worker host, asking for a delivery to be carried |
| `GET /_nanobase/webhooks/deliveries` | what the Worker carried, and what the receiver said |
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

| family | shapes | providers | new dependencies |
|---|---|---|---|
| **Email** | 1 | built, with its providers | none |
| **SMS** | 1 | 8 major | none |
| **Push** | 4 | 8 major | none (a curve later, as a decision) |
| **Realtime** | 3 | 8 major, plus Durable Objects | none |
| **Jobs and cron** | 2 | 8 queues, 6 schedulers | none |
| **Webhooks** | 1 out, 3 in | every receiver out; 8 sources in | none |

Six families, five protocol shapes, no new dependencies — which is the same
finding the audit made about the fifty providers, and the reason the tree can
have them at all.
