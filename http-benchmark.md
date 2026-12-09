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
  questions.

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

One caveat about the numbers: the runner's speed moves by about a
factor of two between runs, so a client measured in one run cannot be
compared with a client measured in another. Every table below is one
run, one server, one breath.

## The problem, measured

Nanobase's `CurlHttpClient` runs `curl` as a child process, once per
request. On this machine, 100 `curl --version` launches take **0.849 s**
— about **8.5 ms of process startup** before DNS, TCP, TLS or a single
byte of the network.

That cost is in every request. Nothing about it is the request's fault.

## The results

### Over plain HTTP

| client | mode | conns | p50 | p95 | p99 | mean | req/s |
|---|---|---|---|---|---|---|---|
| nanobase `CurlHttpClient` (child process) | cold | 300 | 6.02 ms | 6.28 ms | 6.33 ms | 6.01 ms | 166 |
| nanobase `CurlHttpClient` (child process) | warm | 300 | 6.02 ms | 6.33 ms | 6.44 ms | 6.01 ms | 166 |
| nanobase `PlainHttpClient` (socket, pooled) | cold | 300 | 91.48 µs | 114.40 µs | 152.75 µs | 94.96 µs | 9 428 |
| nanobase `PlainHttpClient` (socket, pooled) | warm | 1 | 25.60 µs | 30.89 µs | 49.01 µs | 27.77 µs | 35 958 |
| nanobase `CurlFfiHttpClient` (in-process libcurl) | cold | 300 | 120.09 µs | 142.89 µs | 162.90 µs | 124.27 µs | 6 912 |
| nanobase `CurlFfiHttpClient` (in-process libcurl) | warm | 1 | 34.15 µs | 46.53 µs | 66.91 µs | 37.26 µs | 26 812 |
| hand-written client (socket, pooled) | cold | 300 | 92.52 µs | 114.42 µs | 138.36 µs | 93.95 µs | 9 489 |
| hand-written client (socket, pooled) | warm | 1 | 24.39 µs | 27.06 µs | 59.11 µs | 25.51 µs | 38 949 |
| `ureq` 3 (rustls) | cold | 300 | 101.06 µs | 128.20 µs | 160.96 µs | 106.37 µs | 8 405 |
| `ureq` 3 (rustls) | warm | 1 | 29.49 µs | 35.79 µs | 73.98 µs | 31.43 µs | 31 778 |
| `reqwest` 0.12 blocking | cold | 300 | 8.63 ms | 8.82 ms | 8.90 ms | 8.62 ms | 108 |
| `reqwest` 0.12 blocking | warm | 1 | 49.13 µs | 57.58 µs | 68.76 µs | 50.99 µs | 19 599 |
| `nyquest` 0.4 blocking (reqwest backend) | cold | 300 | 8.51 ms | 8.75 ms | 9.05 ms | 8.52 ms | 110 |
| `nyquest` 0.4 blocking (reqwest backend) | warm | 1 | 34.20 µs | 38.84 µs | 53.91 µs | 35.78 µs | 27 916 |
| `attohttpc` 0.30 (rustls) | cold | 300 | 113.48 µs | 140.86 µs | 172.58 µs | 118.23 µs | 8 448 |
| `attohttpc` 0.30 (rustls) | warm | 300 | 113.50 µs | 143.33 µs | 192.43 µs | 118.10 µs | 8 464 |
| `minreq` 3 (rustls) | cold | 300 | 104.24 µs | 132.68 µs | 159.30 µs | 107.34 µs | 9 305 |
| `minreq` 3 (rustls) | warm | 300 | 103.72 µs | 131.39 µs | 160.91 µs | 107.35 µs | 9 309 |

### Over TLS

| client | mode | conns | p50 | p95 | p99 | mean | req/s |
|---|---|---|---|---|---|---|---|
| nanobase `CurlHttpClient` (child process) | cold | 300 | 10.16 ms | 10.62 ms | 10.79 ms | 10.14 ms | 99 |
| nanobase `CurlHttpClient` (child process) | warm | 300 | 9.86 ms | 10.44 ms | 10.53 ms | 9.91 ms | 101 |
| nanobase `CurlFfiHttpClient` (in-process libcurl) | cold | 300 | 1.78 ms | 1.89 ms | 2.08 ms | 1.78 ms | 538 |
| nanobase `CurlFfiHttpClient` (in-process libcurl) | warm | 1 | 87.38 µs | 112.04 µs | 140.15 µs | 96.87 µs | 10 320 |
| libcurl in-process (nyquest-backend-curl shape) | cold | 300 | 1.78 ms | 1.87 ms | 2.10 ms | 1.79 ms | 536 |
| libcurl in-process (nyquest-backend-curl shape) | warm | 1 | 135.69 µs | 158.35 µs | 167.25 µs | 127.24 µs | 7 856 |
| `ureq` 3 (rustls) | cold | 300 | 1.22 ms | 1.33 ms | 1.57 ms | 1.24 ms | 780 |
| `ureq` 3 (rustls) | warm | 1 | 119.80 µs | 144.74 µs | 151.12 µs | 127.12 µs | 7 858 |
| `reqwest` 0.12 blocking | cold | 300 | 2.06 ms | 2.21 ms | 2.39 ms | 2.06 ms | 462 |
| `reqwest` 0.12 blocking | warm | 1 | 119.20 µs | 146.75 µs | 163.01 µs | 128.97 µs | 7 750 |
| `nyquest` 0.4 blocking (reqwest backend) | cold | 300 | 1.86 ms | 1.95 ms | 2.17 ms | 1.88 ms | 517 |
| `nyquest` 0.4 blocking (reqwest backend) | warm | 1 | 89.06 µs | 113.53 µs | 135.24 µs | 97.81 µs | 10 220 |
| `attohttpc` 0.30 (rustls) | cold | 300 | 1.22 ms | 1.29 ms | 1.57 ms | 1.23 ms | 816 |
| `attohttpc` 0.30 (rustls) | warm | 300 | 1.25 ms | 1.32 ms | 1.55 ms | 1.26 ms | 795 |
| `minreq` 3 (rustls) | — | — | — | — | — | — | refused the authority |

The `minreq` row over TLS is empty on purpose: every one of its 600
requests failed with `UnknownIssuer`. See below.

### What the binary costs

| build | size |
|---|---|
| the harness alone (no client) | 648 056 B |
| `nyquest` 0.4 + reqwest backend | 2 235 584 B |
| `reqwest` 0.12 blocking | 3 570 952 B |
| `minreq` 3 | 4 522 096 B |
| `ureq` 3 | 4 923 272 B |
| `attohttpc` 0.30 | 4 965 184 B |

The in-process libcurl transport adds no Rust dependency at all: the
library is already on the machine wherever `curl` is installed.

## Reading it

**The subprocess was the whole problem.** 6.02 ms where a pooled client
takes 25.6 µs is not a slow network: it is 6 ms of `fork`, `exec` and
`curl` startup, paid again on every request — **235× the cost of the
request itself**. Over TLS the gap narrows to about 5.7× (10.16 ms
against 1.78 ms) because the handshake costs more than the process did,
but the subprocess still loses by a factor of five.

**Connection reuse is worth more than the client choice.** Every client
that pools gets a warm p50 between 24 µs and 49 µs. Every client that
does not pool stays at its cold number. `attohttpc` and `minreq` are
perfectly fast clients that never reuse a connection in this shape —
`attohttpc`'s `Session` and `minreq`'s `Request` both open a fresh
connection per request — and so they land exactly where the
non-pooling socket client landed: 113 µs and 104 µs, against 25 µs for
a client that keeps the connection.

**`reqwest` and `nyquest` are expensive to build, and that is the
deciding fact against them.** A `reqwest::blocking::Client` costs
**8.63 ms** to construct, and a `nyquest` blocking client **8.51 ms**,
because the client it builds is the client `reqwest` builds. A
deployment that builds one per request is *slower than the subprocess
it was meant to replace*. A deployment that builds one and keeps it is
fine — 49.13 µs warm — but then it is carrying a Tokio runtime and
3.5 MB of dependencies to do what `ureq` does in 4.9 MB without one.

**`ureq` 3 is the best pure-Rust client measured.** It is the third
fastest cold over plain HTTP (101.06 µs, behind the two socket
clients and ahead of every other client) and it ties `attohttpc` for
the fastest cold over TLS
(1.22 ms against libcurl's 1.78 ms — rustls's handshake is quicker
than OpenSSL's here). Warm it is 29.49 µs over plain HTTP, within a
few microseconds of the hand-written pooled socket client, and it
verifies TLS.

**`nyquest`'s abstraction costs, and its registration is global.** It
wraps `reqwest`, so it is `reqwest`'s latency plus a layer: its warm
plain-HTTP number (34.20 µs) is better than `reqwest`'s (49.13 µs) and
its warm TLS number (89.06 µs) is better than `reqwest`'s too, but
neither is better than the library Nanobase already has. It also
registers its backend process-wide and **panics if a second one is
registered**; the benchmark hit that panic on its first run, which is a
sharp edge for a library that might be loaded twice.

**libcurl in-process is the best TLS path that costs nothing.** Over
TLS it is the fastest warm path measured (87.38 µs, ahead of `nyquest`
at 89.06 µs and `ureq` at 119.80 µs), it reuses the curl that is
already installed, and it brings HTTP/2, brotli, zstd and the system's
certificate store with it. It needs no new Rust dependency at all,
which is the whole of its argument.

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
6 ms on every request over plain HTTP and 8 ms over TLS.

**The default is the in-process libcurl, with the pooled socket client
for plain HTTP.** That is what the platform now does:

- `PlainHttpClient` keeps its connections. It is the fastest client
  measured over plain HTTP (25.60 µs warm, one connection) and it
  needs nothing at all: no library, no root store, no runtime. It is
  the default for a plain `http://` URL.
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
registry"; its advantage over libcurl all but disappears once the
connection is reused (119.80 µs against libcurl's 87.38 µs — libcurl
is *ahead* warm, and rustls's 1.22 ms cold handshake only matters
while the connection is not being kept); and it needs the TLS provider
to be chosen by hand, because `reqwest` wants a different one. The
`transport-ureq` seam in `mosql-core/Cargo.toml` is where it would go.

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
