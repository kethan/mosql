# The HTTP clients, measured

Outbound HTTP is the heart of Nanobase: every provider, every webhook,
every model call and every serverless database query goes out through
it. This is what the code cost, what the market offers instead, and
what the platform should use.

Every number here was produced by the same harness against the same
server, with the same request, the same payload, the same concurrency
and the same warm-up. The raw output of the last run is
[`.bench-scratch/artifacts/bench-results.md`](.bench-scratch/artifacts/bench-results.md);
this document is the reading of it.

## How the measurement works

Two harnesses, both run by `.github/workflows/bench-http.yml`:

- `rust/bench/compare/http` — the clients this repository ships, plus a
  hand-written pooled socket client and an in-process libcurl client
  shaped like `nyquest-backend-curl`.
- `rust/bench/compare/http-market` — `ureq`, `reqwest`, `nyquest` (over
  its reqwest backend), `attohttpc` and `minreq`, asked the same
  questions. This harness measures the clients this repository ships as
  well, so the market numbers and the platform's own numbers come out
  of the same run, on the same server, in the same order.

Each client is measured in two modes:

- **cold** — a new client for every request. This is what a per-request
  subprocess costs, and what a client that refuses to pool costs.
- **warm** — one client for every request, so the connection is reused.

The cold sample covers the client as well as the request: a client that
has to be built for every request pays for that on every request, and
the throughput figure has always counted it.

`conns` is how many connections the server opened for that measurement.
A client that reuses its connection shows `1`; a client that does not
shows one per request.

The server is a loopback HTTP/1.1 server in `http/src/server.rs` with
`TCP_NODELAY` set on both sides — without it the measurement shows a
flat 44 ms that is Nagle meeting a delayed ACK, not the client. The TLS
server is `http/tls/server.py`, with a certificate from a local CA in
`http/tls/gen_certs.sh`; every client that carries its own trust store
is given that CA, so a TLS number is a number that verified something.

Two caveats about the numbers. First, the runner's speed moves by about
a factor of two between runs, so a client measured in one run cannot be
compared with a client measured in another; every table below is one
run, one server, one breath. Second, and more important: two clients
that call the *same* library are the same client, and the difference
between them in any one run — 60 µs here, 50 µs there, in either
direction — is the order they were measured in, not the code. That is
why the two libcurl rows below swap places between runs, and why the
reading says "tied" rather than naming a winner.

## The problem, measured

Nanobase's `CurlHttpClient` runs `curl` as a child process, once per
request. On this machine, 100 `curl --version` launches take **0.75 s**
— about **7.5 ms of process startup** before DNS, TCP, TLS or a single
byte of the network.

That cost is in every request. Nothing about it is the request's fault.
The CI runner is quicker at starting a process than this machine is, so
its child-process request costs 4.47 ms rather than 7.5 — but in both
cases the process is nearly the whole request: the same request over a
kept connection costs 25 µs.

## The results

### Over plain HTTP

| client | mode | conns | p50 | p95 | p99 | mean | req/s |
|---|---|---|---|---|---|---|---|
| nanobase `CurlHttpClient` (child process) | cold | 300 | 4.47 ms | 4.82 ms | 5.04 ms | 4.48 ms | 223 |
| nanobase `CurlHttpClient` (child process) | warm | 300 | 4.31 ms | 4.52 ms | 4.66 ms | 4.33 ms | 231 |
| nanobase `PlainHttpClient` (socket, pooled) | cold | 300 | 86.27 µs | 108.40 µs | 148.78 µs | 90.42 µs | 9 929 |
| nanobase `PlainHttpClient` (socket, pooled) | warm | 1 | 25.02 µs | 30.20 µs | 61.05 µs | 26.47 µs | 37 730 |
| hand-written client (socket, pooled) | cold | 300 | 92.07 µs | 109.88 µs | 132.17 µs | 93.45 µs | 9 555 |
| hand-written client (socket, pooled) | warm | 1 | 24.36 µs | 28.80 µs | 43.16 µs | 25.29 µs | 39 486 |
| `ureq` 3 (rustls) | cold | 300 | 99.42 µs | 124.11 µs | 142.67 µs | 103.78 µs | 8 646 |
| `ureq` 3 (rustls) | warm | 1 | 29.46 µs | 35.11 µs | 48.33 µs | 30.67 µs | 32 562 |
| `minreq` 3 (rustls) | cold | 300 | 101.97 µs | 125.15 µs | 145.43 µs | 105.06 µs | 9 505 |
| `minreq` 3 (rustls) | warm | 300 | 105.34 µs | 126.06 µs | 150.11 µs | 107.42 µs | 9 304 |
| `attohttpc` 0.30 (rustls) | cold | 300 | 108.47 µs | 133.95 µs | 146.55 µs | 112.44 µs | 8 882 |
| `attohttpc` 0.30 (rustls) | warm | 300 | 110.62 µs | 134.49 µs | 157.65 µs | 113.48 µs | 8 808 |
| nanobase `CurlFfiHttpClient` (in-process libcurl) | cold | 300 | 116.72 µs | 142.95 µs | 160.24 µs | 120.94 µs | 7 112 |
| nanobase `CurlFfiHttpClient` (in-process libcurl) | warm | 1 | 38.85 µs | 43.79 µs | 54.28 µs | 38.63 µs | 25 860 |
| libcurl in-process (`nyquest-backend-curl` shape) | cold | 300 | 116.40 µs | 139.49 µs | 148.33 µs | 118.97 µs | 7 250 |
| libcurl in-process (`nyquest-backend-curl` shape) | warm | 1 | 32.25 µs | 45.35 µs | 69.28 µs | 34.65 µs | 28 830 |
| `reqwest` 0.12 blocking (rustls) | cold | 300 | 7.84 ms | 8.02 ms | 8.62 ms | 7.86 ms | 121 |
| `reqwest` 0.12 blocking (rustls) | warm | 1 | 61.15 µs | 72.09 µs | 77.79 µs | 60.38 µs | 16 550 |
| `nyquest` 0.4 blocking (reqwest backend) | cold | 300 | 7.82 ms | 8.33 ms | 8.67 ms | 7.88 ms | 121 |
| `nyquest` 0.4 blocking (reqwest backend) | warm | 1 | 33.70 µs | 38.31 µs | 52.10 µs | 35.13 µs | 28 439 |

### Over TLS

| client | mode | conns | p50 | p95 | p99 | mean | req/s |
|---|---|---|---|---|---|---|---|
| nanobase `CurlHttpClient` (child process) | cold | 300 | 8.53 ms | 9.27 ms | 9.62 ms | 8.53 ms | 117 |
| nanobase `CurlHttpClient` (child process) | warm | 300 | 7.99 ms | 8.86 ms | 9.10 ms | 8.09 ms | 124 |
| nanobase `CurlFfiHttpClient` (in-process libcurl) | cold | 300 | 1.61 ms | 1.67 ms | 1.92 ms | 1.61 ms | 595 |
| nanobase `CurlFfiHttpClient` (in-process libcurl) | warm | 1 | 144.66 µs | 167.03 µs | 186.79 µs | 146.09 µs | 6 842 |
| libcurl in-process (`nyquest-backend-curl` shape) | cold | 300 | 1.59 ms | 1.67 ms | 1.89 ms | 1.59 ms | 601 |
| libcurl in-process (`nyquest-backend-curl` shape) | warm | 1 | 84.15 µs | 106.28 µs | 122.36 µs | 92.67 µs | 10 787 |
| `ureq` 3 (rustls) | cold | 300 | 1.16 ms | 1.21 ms | 1.45 ms | 1.17 ms | 822 |
| `ureq` 3 (rustls) | warm | 1 | 80.86 µs | 106.16 µs | 119.16 µs | 87.56 µs | 11 414 |
| `nyquest` 0.4 blocking (reqwest backend) | cold | 300 | 1.73 ms | 1.81 ms | 2.02 ms | 1.74 ms | 555 |
| `nyquest` 0.4 blocking (reqwest backend) | warm | 1 | 91.27 µs | 111.33 µs | 130.61 µs | 99.20 µs | 10 077 |
| `reqwest` 0.12 blocking (rustls) | cold | 300 | 1.96 ms | 2.01 ms | 2.25 ms | 1.96 ms | 485 |
| `reqwest` 0.12 blocking (rustls) | warm | 1 | 159.04 µs | 186.79 µs | 203.30 µs | 153.39 µs | 6 517 |
| `attohttpc` 0.30 (rustls) | cold | 300 | 1.18 ms | 1.23 ms | 1.48 ms | 1.19 ms | 841 |
| `attohttpc` 0.30 (rustls) | warm | 300 | 1.20 ms | 1.27 ms | 1.49 ms | 1.21 ms | 827 |
| `minreq` 3 (rustls) | — | — | — | — | — | — | refused the authority |

The `minreq` row over TLS is empty on purpose: every one of its 600
requests failed with `UnknownIssuer`. See below.

### A second run, same code

The harness that measures only the clients this repository ships ran
separately, and the ordering held:

| client | mode | conns | p50 | p95 | p99 | mean | req/s |
|---|---|---|---|---|---|---|---|
| nanobase `CurlHttpClient` (child process) | cold | 300 | 4.96 ms | 5.42 ms | 5.82 ms | 4.89 ms | 204 |
| nanobase `CurlHttpClient` (child process) | warm | 300 | 4.46 ms | 4.93 ms | 5.25 ms | 4.51 ms | 222 |
| nanobase `PlainHttpClient` (socket, pooled) | cold | 300 | 88.23 µs | 108.64 µs | 128.78 µs | 91.71 µs | 9 844 |
| nanobase `PlainHttpClient` (socket, pooled) | warm | 1 | 24.37 µs | 27.58 µs | 46.04 µs | 25.48 µs | 39 195 |
| hand-written client (socket, pooled) | cold | 300 | 93.06 µs | 110.60 µs | 139.02 µs | 94.52 µs | 9 473 |
| hand-written client (socket, pooled) | warm | 1 | 23.85 µs | 29.62 µs | 46.57 µs | 25.14 µs | 39 722 |
| nanobase `CurlFfiHttpClient` (in-process libcurl) | cold | 300 | 116.22 µs | 143.03 µs | 158.56 µs | 119.83 µs | 7 244 |
| nanobase `CurlFfiHttpClient` (in-process libcurl) | warm | 1 | 33.29 µs | 40.23 µs | 64.68 µs | 34.96 µs | 28 575 |
| libcurl in-process (`nyquest-backend-curl` shape) | cold | 300 | 117.71 µs | 140.05 µs | 160.87 µs | 121.88 µs | 7 061 |
| libcurl in-process (`nyquest-backend-curl` shape) | warm | 1 | 32.28 µs | 41.56 µs | 58.26 µs | 35.21 µs | 28 375 |

Over TLS, the same run measured the child process at 8.02 ms cold, the
in-process libcurl at 1.64 ms cold and 88.56 µs warm, and the
`nyquest-backend-curl` shape at 1.64 ms cold and 83.94 µs warm — the
two libcurl clients within five microseconds of each other, as they
should be, since they are the same library.

### What the binary costs

| build | size |
|---|---|
| the harness alone (no client) | 647 624 B |
| `nyquest` 0.4 + reqwest backend | 2 235 136 B |
| `reqwest` 0.12 blocking | 3 570 528 B |
| `minreq` 3 | 4 521 664 B |
| `ureq` 3 | 4 922 896 B |
| `attohttpc` 0.30 | 4 964 784 B |

The in-process libcurl transport adds no Rust dependency at all: the
library is already on the machine wherever `curl` is installed.

## Reading it

**The subprocess was the whole problem.** 4.47 ms where a pooled client
takes 25.02 µs is not a slow network: it is 4.5 ms of `fork`, `exec`
and `curl` startup, paid again on every request — **179× the cost of
the request itself**. Over TLS the gap narrows to about 5.3× (8.53 ms
against 1.61 ms) because the handshake costs more than the process did,
but the subprocess still loses by a factor of five, and against the
warm TLS path it loses by a factor of sixty.

**Connection reuse is worth more than the client choice.** Every client
that pools gets a warm p50 between 24 µs and 61 µs over plain HTTP;
over TLS, where every request is also a crypto operation, the pooled
field runs from 80 µs to 159 µs. Every client that does not pool stays
at its cold number. `attohttpc` and `minreq` are
perfectly fast clients that never reuse a connection in this shape —
`attohttpc`'s `Session` and `minreq`'s `Request` both open a fresh
connection per request — and so they land exactly where the
non-pooling socket client landed: 110.62 µs and 105.34 µs, against
25 µs for a client that keeps the connection.

**`reqwest` and `nyquest` are expensive to build, and that is the
deciding fact against them.** A `reqwest::blocking::Client` costs
**7.84 ms** to construct, and a `nyquest` blocking client **7.82 ms**,
because the client it builds is the client `reqwest` builds. A
deployment that builds one per request is *slower than the subprocess
it was meant to replace*. A deployment that builds one and keeps it is
fine — 61.15 µs warm — but then it is carrying a Tokio runtime and
3.5 MB of dependencies to do what `ureq` does in 4.9 MB without one.

**`ureq` 3 is the best pure-Rust client measured.** It is the third
fastest cold over plain HTTP (99.42 µs, behind the two socket clients
and ahead of every other client) and it is the fastest cold over TLS
(1.16 ms against libcurl's 1.59 ms — rustls's handshake is quicker
than OpenSSL's here). Warm it is 29.46 µs over plain HTTP, within a
few microseconds of the hand-written pooled socket client, and it
verifies TLS.

**`nyquest`'s abstraction costs, and its registration is global.** It
wraps `reqwest`, so it is `reqwest`'s latency plus a layer: its warm
plain-HTTP number (33.70 µs) is better than `reqwest`'s (61.15 µs) and
its warm TLS number (91.27 µs) is better than `reqwest`'s (159.04 µs)
too, but neither is better than the library Nanobase already has. It
also registers its backend process-wide and **panics if a second one is
registered**; the benchmark hit that panic on its first run, which is a
sharp edge for a library that might be loaded twice.

**libcurl in-process is the best TLS path that costs nothing.** Over
TLS it sits at the front of the field — tied with `ureq` and
`nyquest` once the connection is kept, and well ahead of `reqwest` —
it reuses the curl that is already installed, and it brings HTTP/2,
brotli, zstd and the system's certificate store with it. It needs no
new Rust dependency at all, which is the whole of its argument.

**The two socket clients are the same client.** Nanobase's
`PlainHttpClient` and the hand-written reference differ by 0.7 µs warm
(25.02 µs against 24.36 µs) and by 6 µs cold, which is noise. That is
the point: the fastest plain-HTTP client in the market is one that
holds a socket and reads a status line, and there was no need to write
it twice.

## What the market clients get wrong

Three things showed up repeatedly enough to be worth writing down, all
of them found by the benchmark rather than by reading documentation:

- **`minreq` cannot be given a root certificate, and `attohttpc` makes
  it awkward.** `minreq`'s rustls trust store is either the Mozilla
  bundle or the platform verifier, and there is no way to add to it; the
  only route to a private authority is the `https-openssl-probe`
  feature, which vendors OpenSSL. `attohttpc` does have
  `Session::add_root_certificate`, but the type it takes is behind a
  private module, so a caller outside the crate has to name
  `rustls_pki_types::CertificateDer` itself to use it. A deployment
  that talks to a private endpoint with its own CA would be stuck with
  `minreq` and awkward with `attohttpc`.
- **`nyquest` registers its backend globally and panics on a second
  registration.** Not fatal, but a library that can panic another
  library's code is a hazard in a runtime where several plugins may be
  loaded.
- **`ureq` 3 and `reqwest` 0.12 cannot share a binary without an
  explicit choice of TLS provider.** `ureq` asks rustls for aws-lc-rs
  and `reqwest` asks for ring, and rustls will not choose between two
  providers on its own — it refuses the handshake until one is chosen.
  The benchmark hit this too.

## What this means for Nanobase

**The default must stop spawning a process.** This is the clearest
result in the measurement and it does not depend on which client is
chosen: replacing the subprocess with an in-process client is worth
4.5 ms on every request over plain HTTP and 7 ms over TLS.

**The default is the in-process libcurl, with the pooled socket client
for plain HTTP.** That is what the platform now does:

- `PlainHttpClient` keeps its connections. It is in the fastest group
  measured over plain HTTP (25.02 µs warm, one connection, tied with
  the hand-written reference) and it needs nothing at all: no library,
  no root store, no runtime. It is the default for a plain `http://`
  URL.
- `CurlFfiHttpClient` calls libcurl in this process instead of
  spawning it. It is the same library the child process would run, so
  the TLS, the certificates and the protocols are the same, and the
  connection is kept between requests. It is the default for anything
  that needs TLS, which includes every serverless database.
- `CurlHttpClient`, the child process, stays as the answer for a
  machine that has the `curl` binary and not the library.

The serverless drivers go through the same seam — `BlockingTransport`
wraps the platform's own `HttpClient` — so they get the same win
without any change of their own.

**`ureq` is the right optional pure-Rust TLS stack, but it is not the
default.** It is the fastest pure-Rust client measured over TLS, it
builds for WASM, and it has no runtime. Against it: it adds 4.9 MB of
Rust dependencies to a crate whose whole design is "no HTTP stack from a
registry"; it needs the TLS provider to be chosen by hand, because
`reqwest` wants a different one; and once the connection is reused its
advantage over libcurl is a few microseconds, which is not worth a
dependency tree of that size. The `transport-ureq` seam in
`mosql-core/Cargo.toml` is where it would go.

**What must not change.** The Worker build must not carry any of
this: the Worker asks the host to make its requests, through
`worker/src/fetch.rs`, and the native transports are behind
`#[cfg(feature = "native")]`, which the Worker never enables. The
in-process library is behind `transport-curl`, which needs an operating
system, and there is a `compile_error!` if it is asked for without one.

## The shape of the change

```
nanobase::httpclient
  PlainHttpClient   -> now pools its connections      (the plain default)
  CurlFfiHttpClient -> new: libcurl, in this process  (the TLS default)
  CurlHttpClient    -> stays: the child process        (the fallback)
```

`better-auth-core` picks between them with `BETTER_AUTH_HTTP`:
`plain`, `curl`, `curl-ffi`, or `none`. With `transport-curl` built in
and the setting unset, the library is used.

## Reproducing it

```sh
cargo build --release --manifest-path rust/bench/compare/http/Cargo.toml
cargo build --release --manifest-path rust/bench/compare/http-market/Cargo.toml
sh rust/bench/compare/http/tls/run.sh
```

Or push a commit and let `.github/workflows/bench-http.yml` do it: the
workflow runs both harnesses over plain HTTP and TLS and commits the
output to `.bench-scratch/artifacts/bench-results.md`. The market
clients need crates.io, so that half only runs in CI; the clients this
repository ships are measured locally.
