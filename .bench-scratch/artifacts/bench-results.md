## The clients this repository ships, over plain HTTP

```
nanobase — the HTTP clients, measured
target      http://127.0.0.1:34943/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     5.19 ms     5.56 ms     5.79 ms     5.23 ms         191
nanobase CurlHttpClient (child process)  warm      300     5.16 ms     5.49 ms     5.89 ms     5.20 ms         192
nanobase PlainHttpClient (socket, close) cold      300   150.94 us   181.07 us   208.84 us   156.17 us        6395
nanobase PlainHttpClient (socket, close) warm      300   149.49 us   179.55 us   187.31 us   154.41 us        6471
hand-written client (socket, pooled)     cold      300   128.72 us   168.94 us   181.63 us   136.44 us        6483
hand-written client (socket, pooled)     warm        1    40.82 us    63.85 us    98.38 us    43.31 us       23046
libcurl in-process (nyquest-backend-curl shape) cold      300   158.12 us   188.22 us   198.84 us   161.93 us        5237
libcurl in-process (nyquest-backend-curl shape) warm        1    64.68 us    81.08 us    88.79 us    64.01 us       15606

conns is how many connections the server opened for that measurement.
```

## The clients this repository ships, over TLS

```
listening
nanobase — the HTTP clients, measured
target      https://127.0.0.1:45611/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

nanobase PlainHttpClient (socket, close): no TLS in this client, skipped
hand-written client (socket, pooled): no TLS in this client, skipped
client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     9.33 ms    10.10 ms    10.54 ms     9.39 ms         106
nanobase CurlHttpClient (child process)  warm      300     9.20 ms     9.96 ms    10.55 ms     9.27 ms         108
libcurl in-process (nyquest-backend-curl shape) cold      300     2.30 ms     2.58 ms     2.75 ms     2.35 ms         409
libcurl in-process (nyquest-backend-curl shape) warm        1   147.52 us   178.00 us   187.71 us   159.23 us        6277

conns is how many connections the server opened for that measurement.
```

## ureq

[1m[92m    Updating[0m crates.io index
[1m[92m     Locking[0m 236 packages to highest compatible versions
[1m[92m      Adding[0m attohttpc v0.30.1 [1m[33m(available: v0.32.0)[0m
[1m[92m      Adding[0m nyquest v0.4.0 [1m[33m(available: v0.5.0)[0m
[1m[92m      Adding[0m nyquest-backend-reqwest v0.2.1 [1m[33m(available: v0.3.0)[0m
[1m[92m      Adding[0m reqwest v0.12.28 [1m[33m(available: v0.13.5)[0m
[1m[92m Downloading[0m crates ...
[1m[92m  Downloaded[0m adler2 v2.0.1
[1m[92m  Downloaded[0m bytes v1.12.2
[1m[92m  Downloaded[0m log v0.4.35
[1m[92m  Downloaded[0m untrusted v0.9.0
[1m[92m  Downloaded[0m subtle v2.6.1
[1m[92m  Downloaded[0m percent-encoding v2.3.2
[1m[92m  Downloaded[0m utf8-zero v0.8.1
[1m[92m  Downloaded[0m dunce v1.0.5
[1m[92m  Downloaded[0m jobserver v0.1.35
[1m[92m  Downloaded[0m pkg-config v0.3.34
[1m[92m  Downloaded[0m shlex v2.0.1
[1m[92m  Downloaded[0m simd-adler32 v0.3.10
[1m[92m  Downloaded[0m zeroize v1.9.2
[1m[92m  Downloaded[0m cmake v0.1.58
[1m[92m  Downloaded[0m fs_extra v1.3.0
[1m[92m  Downloaded[0m base64 v0.23.1
[1m[92m  Downloaded[0m find-msvc-tools v0.1.17
[1m[92m  Downloaded[0m getrandom v0.2.17
[1m[92m  Downloaded[0m rustls-pki-types v1.16.0
[1m[92m  Downloaded[0m once_cell v1.21.4
[1m[92m  Downloaded[0m crc32fast v1.5.6
[1m[92m  Downloaded[0m miniz_oxide v0.9.1
[1m[92m  Downloaded[0m ureq-proto v0.7.2
[1m[92m  Downloaded[0m flate2 v1.1.11
[1m[92m  Downloaded[0m rustls-webpki v0.103.17
[1m[92m  Downloaded[0m http v1.6.0
[1m[92m  Downloaded[0m aws-lc-rs v1.19.0
[1m[92m  Downloaded[0m cc v1.13.0
[1m[92m  Downloaded[0m ureq v3.6.0
[1m[92m  Downloaded[0m webpki-roots v1.0.12
[1m[92m  Downloaded[0m zlib-rs v0.6.9
[1m[92m  Downloaded[0m rustls v0.23.48
[1m[92m  Downloaded[0m libc v0.2.191
[1m[92m  Downloaded[0m ring v0.17.14
[1m[92m  Downloaded[0m aws-lc-sys v0.47.0
[1m[92m   Compiling[0m typenum v1.20.1
[1m[92m   Compiling[0m libc v0.2.191
[1m[92m   Compiling[0m cmov v0.5.4
[1m[92m   Compiling[0m shlex v2.0.1
[1m[92m   Compiling[0m find-msvc-tools v0.1.17
[1m[92m   Compiling[0m ctutils v0.4.9
[1m[92m   Compiling[0m cpufeatures v0.3.1
[1m[92m   Compiling[0m serde_core v1.0.230
[1m[92m   Compiling[0m pkg-config v0.3.34
[1m[92m   Compiling[0m dunce v1.0.5
[1m[92m   Compiling[0m fs_extra v1.3.0
[1m[92m   Compiling[0m cfg-if v1.0.5
[1m[92m   Compiling[0m itoa v1.0.19
[1m[92m   Compiling[0m zmij v1.0.23
[1m[92m   Compiling[0m hybrid-array v0.4.15
[1m[92m   Compiling[0m serde_json v1.0.157
[1m[92m   Compiling[0m equivalent v1.0.3
[1m[92m   Compiling[0m serde v1.0.230
[1m[92m   Compiling[0m hashbrown v0.17.2
[1m[92m   Compiling[0m crypto-common v0.2.2
[1m[92m   Compiling[0m block-buffer v0.12.2
[1m[92m   Compiling[0m jobserver v0.1.35
[1m[92m   Compiling[0m cc v1.13.0
[1m[92m   Compiling[0m inout v0.2.6
[1m[92m   Compiling[0m digest v0.11.3
[1m[92m   Compiling[0m cipher v0.5.2
[1m[92m   Compiling[0m indexmap v2.14.2
[1m[92m   Compiling[0m memchr v2.8.4
[1m[92m   Compiling[0m cmake v0.1.58
[1m[92m   Compiling[0m foldhash v0.2.0
[1m[92m   Compiling[0m zeroize v1.9.2
[1m[92m   Compiling[0m cpubits v0.1.1
[1m[92m   Compiling[0m aws-lc-rs v1.19.0
[1m[92m   Compiling[0m httparse v1.10.1
[1m[92m   Compiling[0m aws-lc-sys v0.47.0
[1m[92m   Compiling[0m universal-hash v0.6.1
[1m[92m   Compiling[0m polyval v0.7.3
[1m[92m   Compiling[0m rustls-pki-types v1.16.0
[1m[92m   Compiling[0m hmac v0.13.0
[1m[92m   Compiling[0m sha2 v0.11.3
[1m[92m   Compiling[0m crc32fast v1.5.6
[1m[92m   Compiling[0m pbkdf2 v0.13.0
[1m[92m   Compiling[0m ghash v0.6.0
[1m[92m   Compiling[0m aes v0.9.4
[1m[92m   Compiling[0m salsa20 v0.11.0
[1m[92m   Compiling[0m ctr v0.10.1
[1m[92m   Compiling[0m blake2 v0.11.0
[1m[92m   Compiling[0m aead v0.6.1
[1m[92m   Compiling[0m nanobase v0.1.0 (/home/runner/work/mosql/mosql/nanobase)
[1m[92m   Compiling[0m bytes v1.12.2
[1m[92m   Compiling[0m rustls v0.23.48
[1m[92m   Compiling[0m base64ct v1.8.3
[1m[92m   Compiling[0m mosql v0.1.0 (/home/runner/work/mosql/mosql/rust)
[1m[92m   Compiling[0m simd-adler32 v0.3.10
[1m[92m   Compiling[0m untrusted v0.9.0
[1m[92m   Compiling[0m log v0.4.35
[1m[92m   Compiling[0m adler2 v2.0.1
[1m[92m   Compiling[0m miniz_oxide v0.9.1
[1m[92m   Compiling[0m http v1.6.0
[1m[92m   Compiling[0m argon2 v0.6.0
[1m[92m   Compiling[0m aes-gcm v0.11.1
[1m[92m   Compiling[0m scrypt v0.12.0
[1m[92m   Compiling[0m http-compare v0.0.0 (/home/runner/work/mosql/mosql/rust/bench/compare/http)
[1m[92m   Compiling[0m subtle v2.6.1
[1m[92m   Compiling[0m once_cell v1.21.4
[1m[92m   Compiling[0m base64 v0.23.1
[1m[92m   Compiling[0m flate2 v1.1.11
[1m[92m   Compiling[0m ureq-proto v0.7.2
[1m[92m   Compiling[0m webpki-roots v1.0.12
[1m[92m   Compiling[0m percent-encoding v2.3.2
[1m[92m   Compiling[0m utf8-zero v0.8.1
[1m[92m   Compiling[0m uflite v0.1.0 (/home/runner/work/mosql/mosql/uflite)
[1m[92m   Compiling[0m mosql-core v0.1.0 (/home/runner/work/mosql/mosql/mosql-core)
[1m[92m   Compiling[0m rustls-webpki v0.103.17
[1m[92m   Compiling[0m ureq v3.6.0
[1m[92m   Compiling[0m http-market v0.0.0 (/home/runner/work/mosql/mosql/rust/bench/compare/http-market)
[1m[33mwarning[0m[1m: type alias `Answer` is never used[0m
  [1m[94m--> [0msrc/main.rs:22:6
   [1m[94m|[0m
[1m[94m22[0m [1m[94m|[0m type Answer = Result<(u16, Vec<u8>), String>;
   [1m[94m|[0m      [1m[33m^^^^^^[0m
   [1m[94m|[0m
   [1m[94m= [0m[1mnote[0m: `#[warn(dead_code)]` (part of `#[warn(unused)]`) on by default

[1m[33mwarning[0m: `http-market` (bin "http-market") generated 1 warning
[1m[92m    Finished[0m `release` profile [optimized] target(s) in 1m 03s

binary: 4899152 bytes
base: 623200 bytes

```
nanobase — the HTTP clients, measured
target      http://127.0.0.1:36737/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     5.19 ms     5.54 ms     5.75 ms     5.23 ms         191
nanobase CurlHttpClient (child process)  warm      300     5.19 ms     5.51 ms     5.81 ms     5.23 ms         191
nanobase PlainHttpClient (socket, close) cold      300   147.16 us   177.56 us   216.12 us   153.15 us        6521
nanobase PlainHttpClient (socket, close) warm      300   145.98 us   176.78 us   184.34 us   151.50 us        6595
hand-written client (socket, pooled)     cold      300   127.03 us   154.91 us   172.85 us   130.42 us        6770
hand-written client (socket, pooled)     warm        1    32.94 us    43.45 us    71.90 us    35.77 us       27911
libcurl in-process (nyquest-backend-curl shape) cold      300   157.39 us   187.44 us   208.03 us   162.63 us        5216
libcurl in-process (nyquest-backend-curl shape) warm        1    63.87 us    78.02 us    91.11 us    60.26 us       16573
ureq 3 (rustls)                          cold      300   138.76 us   163.44 us   175.36 us   143.00 us        6154
ureq 3 (rustls)                          warm        1    43.02 us    55.80 us    72.64 us    47.03 us       21217

conns is how many connections the server opened for that measurement.
```

```
listening
nanobase — the HTTP clients, measured
target      https://127.0.0.1:35347/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

nanobase PlainHttpClient (socket, close): no TLS in this client, skipped
hand-written client (socket, pooled): no TLS in this client, skipped
client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     9.23 ms    10.14 ms    10.75 ms     9.32 ms         107
nanobase CurlHttpClient (child process)  warm      300     9.41 ms    10.32 ms    10.88 ms     9.51 ms         105
libcurl in-process (nyquest-backend-curl shape) cold      300     2.40 ms     2.49 ms     2.76 ms     2.37 ms         405
libcurl in-process (nyquest-backend-curl shape) warm        1   196.51 us   225.83 us   234.89 us   208.95 us        4783
ureq 3 (rustls)                          cold      300     1.74 ms     1.85 ms     2.15 ms     1.76 ms         540
ureq 3 (rustls)                          warm        1   187.15 us   210.62 us   227.37 us   193.98 us        5151

conns is how many connections the server opened for that measurement.
```

## reqwest

[1m[92m Downloading[0m crates ...
[1m[92m  Downloaded[0m cfg_aliases v0.2.2
[1m[92m  Downloaded[0m atomic-waker v1.1.2
[1m[92m  Downloaded[0m bitflags v2.13.2
[1m[92m  Downloaded[0m chacha20 v0.10.2
[1m[92m  Downloaded[0m form_urlencoded v1.2.3
[1m[92m  Downloaded[0m potential_utf v0.1.6
[1m[92m  Downloaded[0m try-lock v0.2.5
[1m[92m  Downloaded[0m base64 v0.22.1
[1m[92m  Downloaded[0m ipnet v2.12.3
[1m[92m  Downloaded[0m rand v0.10.4
[1m[92m  Downloaded[0m futures-task v0.3.34
[1m[92m  Downloaded[0m http-body v1.1.0
[1m[92m  Downloaded[0m serde_urlencoded v0.7.1
[1m[92m  Downloaded[0m zerofrom-derive v0.1.8
[1m[92m  Downloaded[0m hyper v1.13.1
[1m[92m  Downloaded[0m futures-core v0.3.34
[1m[92m  Downloaded[0m http-body-util v0.1.5
[1m[92m  Downloaded[0m idna v1.1.0
[1m[92m  Downloaded[0m lru-slab v0.1.3
[1m[92m  Downloaded[0m tokio-rustls v0.26.6
[1m[92m  Downloaded[0m thiserror v2.0.21
[1m[92m  Downloaded[0m tower-service v0.3.3
[1m[92m  Downloaded[0m rustc-hash v2.1.4
[1m[92m  Downloaded[0m quote v1.0.47
[1m[92m  Downloaded[0m icu_provider v2.4.0
[1m[92m  Downloaded[0m smallvec v1.16.6
[1m[92m  Downloaded[0m tracing v0.1.44
[1m[92m  Downloaded[0m rand_core v0.10.1
[1m[92m  Downloaded[0m pin-project-lite v0.2.19
[1m[92m  Downloaded[0m icu_collections v2.4.0
[1m[92m  Downloaded[0m mio v1.2.5
[1m[92m  Downloaded[0m socket2 v0.6.5
[1m[92m  Downloaded[0m tower-layer v0.3.3
[1m[92m  Downloaded[0m getrandom v0.4.4
[1m[92m  Downloaded[0m hyper-rustls v0.27.10
[1m[92m  Downloaded[0m icu_properties_data v2.4.0
[1m[92m  Downloaded[0m stable_deref_trait v1.2.1
[1m[92m  Downloaded[0m utf8_iter v1.1.0
[1m[92m  Downloaded[0m zerovec v0.11.9
[1m[92m  Downloaded[0m quinn-udp v0.5.16
[1m[92m  Downloaded[0m writeable v0.6.4
[1m[92m  Downloaded[0m yoke v0.8.4
[1m[92m  Downloaded[0m futures-sink v0.3.34
[1m[92m  Downloaded[0m futures-util v0.3.34
[1m[92m  Downloaded[0m idna_adapter v1.2.2
[1m[92m  Downloaded[0m proc-macro2 v1.0.107
[1m[92m  Downloaded[0m quinn-proto v0.11.19
[1m[92m  Downloaded[0m tower-http v0.6.11
[1m[92m  Downloaded[0m unicode-ident v1.0.27
[1m[92m  Downloaded[0m slab v0.4.12
[1m[92m  Downloaded[0m sync_wrapper v1.0.3
[1m[92m  Downloaded[0m thiserror-impl v2.0.21
[1m[92m  Downloaded[0m utf_types v1.0.0
[1m[92m  Downloaded[0m zerofrom v0.1.8
[1m[92m  Downloaded[0m zerovec-derive v0.11.7
[1m[92m  Downloaded[0m displaydoc v0.2.7
[1m[92m  Downloaded[0m futures-channel v0.3.34
[1m[92m  Downloaded[0m rand_pcg v0.10.3
[1m[92m  Downloaded[0m want v0.3.2
[1m[92m  Downloaded[0m yoke-derive v0.8.4
[1m[92m  Downloaded[0m futures-io v0.3.34
[1m[92m  Downloaded[0m synstructure v0.14.0
[1m[92m  Downloaded[0m tinyvec v1.13.3
[1m[92m  Downloaded[0m icu_normalizer_data v2.4.0
[1m[92m  Downloaded[0m litemap v0.8.3
[1m[92m  Downloaded[0m tinystr v0.8.5
[1m[92m  Downloaded[0m icu_locale_core v2.4.0
[1m[92m  Downloaded[0m icu_properties v2.4.0
[1m[92m  Downloaded[0m ryu v1.0.23
[1m[92m  Downloaded[0m tracing-core v0.1.36
[1m[92m  Downloaded[0m quinn v0.11.12
[1m[92m  Downloaded[0m url v2.5.9
[1m[92m  Downloaded[0m tower v0.5.3
[1m[92m  Downloaded[0m zerotrie v0.2.5
[1m[92m  Downloaded[0m hyper-util v0.1.21
[1m[92m  Downloaded[0m reqwest v0.12.28
[1m[92m  Downloaded[0m syn v3.0.10
[1m[92m  Downloaded[0m icu_normalizer v2.4.0
[1m[92m  Downloaded[0m tokio v1.54.1
[1m[92m   Compiling[0m proc-macro2 v1.0.107
[1m[92m   Compiling[0m unicode-ident v1.0.27
[1m[92m   Compiling[0m quote v1.0.47
[1m[92m   Compiling[0m libc v0.2.191
[1m[92m   Compiling[0m stable_deref_trait v1.2.1
[1m[92m   Compiling[0m memchr v2.8.4
[1m[92m   Compiling[0m pin-project-lite v0.2.19
[1m[92m   Compiling[0m futures-core v0.3.34
[1m[92m   Compiling[0m cc v1.13.0
[1m[92m   Compiling[0m smallvec v1.16.6
[1m[92m   Compiling[0m utf_types v1.0.0
[1m[92m   Compiling[0m syn v3.0.10
[1m[92m   Compiling[0m litemap v0.8.3
[1m[92m   Compiling[0m serde v1.0.230
[1m[92m   Compiling[0m writeable v0.6.4
[1m[92m   Compiling[0m utf8_iter v1.1.0
[1m[92m   Compiling[0m ring v0.17.14
[1m[92m   Compiling[0m mio v1.2.5
[1m[92m   Compiling[0m socket2 v0.6.5
[1m[92m   Compiling[0m icu_normalizer_data v2.4.0
[1m[92m   Compiling[0m icu_properties_data v2.4.0
[1m[92m   Compiling[0m httparse v1.10.1
[1m[92m   Compiling[0m tokio v1.54.1
[1m[92m   Compiling[0m http v1.6.0
[1m[92m   Compiling[0m synstructure v0.14.0
[1m[92m   Compiling[0m zerovec-derive v0.11.7
[1m[92m   Compiling[0m zerofrom-derive v0.1.8
[1m[92m   Compiling[0m zerofrom v0.1.8
[1m[92m   Compiling[0m yoke-derive v0.8.4
[1m[92m   Compiling[0m displaydoc v0.2.7
[1m[92m   Compiling[0m futures-sink v0.3.34
[1m[92m   Compiling[0m yoke v0.8.4
[1m[92m   Compiling[0m once_cell v1.21.4
[1m[92m   Compiling[0m zerovec v0.11.9
[1m[92m   Compiling[0m zerotrie v0.2.5
[1m[92m   Compiling[0m http-body v1.1.0
[1m[92m   Compiling[0m tinystr v0.8.5
[1m[92m   Compiling[0m icu_locale_core v2.4.0
[1m[92m   Compiling[0m potential_utf v0.1.6
[1m[92m   Compiling[0m icu_collections v2.4.0
[1m[92m   Compiling[0m getrandom v0.2.17
[1m[92m   Compiling[0m futures-io v0.3.34
[1m[92m   Compiling[0m icu_provider v2.4.0
[1m[92m   Compiling[0m futures-task v0.3.34
[1m[92m   Compiling[0m slab v0.4.12
[1m[92m   Compiling[0m serde_json v1.0.157
[1m[92m   Compiling[0m futures-util v0.3.34
[1m[92m   Compiling[0m icu_properties v2.4.0
[1m[92m   Compiling[0m icu_normalizer v2.4.0
[1m[92m   Compiling[0m tower-service v0.3.3
[1m[92m   Compiling[0m rustls v0.23.48
[1m[92m   Compiling[0m try-lock v0.2.5
[1m[92m   Compiling[0m want v0.3.2
[1m[92m   Compiling[0m mosql v0.1.0 (/home/runner/work/mosql/mosql/rust)
[1m[92m   Compiling[0m idna_adapter v1.2.2
[1m[92m   Compiling[0m tracing-core v0.1.36
[1m[92m   Compiling[0m form_urlencoded v1.2.3
[1m[92m   Compiling[0m atomic-waker v1.1.2
[1m[92m   Compiling[0m hyper v1.13.1
[1m[92m   Compiling[0m tracing v0.1.44
[1m[92m   Compiling[0m idna v1.1.0
[1m[92m   Compiling[0m rustls-webpki v0.103.17
[1m[92m   Compiling[0m futures-channel v0.3.34
[1m[92m   Compiling[0m sync_wrapper v1.0.3
[1m[92m   Compiling[0m base64 v0.23.1
[1m[92m   Compiling[0m tower-layer v0.3.3
[1m[92m   Compiling[0m ipnet v2.12.3
[1m[92m   Compiling[0m hyper-util v0.1.21
[1m[92m   Compiling[0m tower v0.5.3
[1m[92m   Compiling[0m url v2.5.9
[1m[92m   Compiling[0m bitflags v2.13.2
[1m[92m   Compiling[0m ryu v1.0.23
[1m[92m   Compiling[0m serde_urlencoded v0.7.1
[1m[92m   Compiling[0m tower-http v0.6.11
[1m[92m   Compiling[0m http-body-util v0.1.5
[1m[92m   Compiling[0m base64 v0.22.1
[1m[92m   Compiling[0m tokio-rustls v0.26.6
[1m[92m   Compiling[0m hyper-rustls v0.27.10
[1m[92m   Compiling[0m reqwest v0.12.28
[1m[92m   Compiling[0m uflite v0.1.0 (/home/runner/work/mosql/mosql/uflite)
[1m[92m   Compiling[0m mosql-core v0.1.0 (/home/runner/work/mosql/mosql/mosql-core)
[1m[92m   Compiling[0m nanobase v0.1.0 (/home/runner/work/mosql/mosql/nanobase)
[1m[92m   Compiling[0m http-compare v0.0.0 (/home/runner/work/mosql/mosql/rust/bench/compare/http)
[1m[92m   Compiling[0m http-market v0.0.0 (/home/runner/work/mosql/mosql/rust/bench/compare/http-market)
[1m[33mwarning[0m[1m: variable does not need to be mutable[0m
  [1m[94m--> [0msrc/main.rs:72:21
   [1m[94m|[0m
[1m[94m72[0m [1m[94m|[0m                 let mut response = client.get(url).send().map_err(|e| e.to_string())?;
   [1m[94m|[0m                     [1m[94m----[0m[1m[33m^^^^^^^^[0m
   [1m[94m|[0m                     [1m[94m|[0m
   [1m[94m|[0m                     [1m[94mhelp: remove this `mut`[0m
   [1m[94m|[0m
   [1m[94m= [0m[1mnote[0m: `#[warn(unused_mut)]` (part of `#[warn(unused)]`) on by default

[1m[33mwarning[0m[1m: type alias `Answer` is never used[0m
  [1m[94m--> [0msrc/main.rs:22:6
   [1m[94m|[0m
[1m[94m22[0m [1m[94m|[0m type Answer = Result<(u16, Vec<u8>), String>;
   [1m[94m|[0m      [1m[33m^^^^^^[0m
   [1m[94m|[0m
   [1m[94m= [0m[1mnote[0m: `#[warn(dead_code)]` (part of `#[warn(unused)]`) on by default

[1m[33mwarning[0m: `http-market` (bin "http-market") generated 2 warnings (run `cargo fix --bin "http-market" -p http-market` to apply 1 suggestion)
[1m[92m    Finished[0m `release` profile [optimized] target(s) in 51.39s

binary: 3547032 bytes
base: 623200 bytes

```
nanobase — the HTTP clients, measured
target      http://127.0.0.1:32935/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     5.19 ms     5.50 ms     5.91 ms     5.23 ms         191
nanobase CurlHttpClient (child process)  warm      300     5.20 ms     5.52 ms     5.83 ms     5.23 ms         191
nanobase PlainHttpClient (socket, close) cold      300   149.58 us   183.13 us   192.92 us   155.49 us        6422
nanobase PlainHttpClient (socket, close) warm      300   149.19 us   184.09 us   216.85 us   155.78 us        6411
hand-written client (socket, pooled)     cold      300   128.81 us   159.98 us   170.74 us   132.65 us        6658
hand-written client (socket, pooled)     warm        1    33.07 us    41.03 us    63.25 us    34.96 us       28568
libcurl in-process (nyquest-backend-curl shape) cold      300   155.18 us   185.60 us   198.64 us   157.71 us        5363
libcurl in-process (nyquest-backend-curl shape) warm        1    51.95 us    75.77 us    91.41 us    56.58 us       17652
reqwest 0.12 blocking (rustls)           cold      300   200.99 us   242.56 us   255.06 us   207.97 us        2687
reqwest 0.12 blocking (rustls)           warm        1    78.65 us   104.33 us   120.30 us    82.68 us       12086

conns is how many connections the server opened for that measurement.
```

```
listening
nanobase — the HTTP clients, measured
target      https://127.0.0.1:34989/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

nanobase PlainHttpClient (socket, close): no TLS in this client, skipped
hand-written client (socket, pooled): no TLS in this client, skipped
client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     9.18 ms    10.02 ms    10.39 ms     9.26 ms         108
nanobase CurlHttpClient (child process)  warm      300     9.19 ms     9.57 ms     9.85 ms     9.21 ms         109
libcurl in-process (nyquest-backend-curl shape) cold      300     2.42 ms     2.51 ms     2.79 ms     2.44 ms         397
libcurl in-process (nyquest-backend-curl shape) warm        1   150.47 us   182.25 us   200.84 us   162.49 us        6151
reqwest 0.12 blocking (rustls)           cold      300     2.41 ms     2.82 ms     2.94 ms     2.49 ms         369
reqwest 0.12 blocking (rustls)           warm        1   229.89 us   261.93 us   272.73 us   248.73 us        4019

conns is how many connections the server opened for that measurement.
```

## nyquest

[1m[92m Downloading[0m crates ...
[1m[92m  Downloaded[0m document-features v0.2.12
[1m[92m  Downloaded[0m foreign-types v0.3.2
[1m[92m  Downloaded[0m deranged v0.5.9
[1m[92m  Downloaded[0m cookie v0.18.3
[1m[92m  Downloaded[0m cookie_store v0.22.1
[1m[92m  Downloaded[0m hyper-tls v0.6.0
[1m[92m  Downloaded[0m futures-macro v0.3.34
[1m[92m  Downloaded[0m native-tls v0.2.18
[1m[92m  Downloaded[0m num-conv v0.2.2
[1m[92m  Downloaded[0m powerfmt v0.2.1
[1m[92m  Downloaded[0m psl-types v2.0.11
[1m[92m  Downloaded[0m openssl-macros v0.1.1
[1m[92m  Downloaded[0m time-macros v0.2.32
[1m[92m  Downloaded[0m nyquest v0.4.0
[1m[92m  Downloaded[0m openssl-probe v0.2.2
[1m[92m  Downloaded[0m version_check v0.9.5
[1m[92m  Downloaded[0m foreign-types-shared v0.1.1
[1m[92m  Downloaded[0m litrs v1.1.0
[1m[92m  Downloaded[0m syn v2.0.119
[1m[92m  Downloaded[0m time-core v0.1.9
[1m[92m  Downloaded[0m tokio-native-tls v0.3.1
[1m[92m  Downloaded[0m futures-executor v0.3.34
[1m[92m  Downloaded[0m nyquest-backend-reqwest v0.2.1
[1m[92m  Downloaded[0m nyquest-interface v0.4.0
[1m[92m  Downloaded[0m openssl-sys v0.9.118
[1m[92m  Downloaded[0m futures v0.3.34
[1m[92m  Downloaded[0m serde_derive v1.0.230
[1m[92m  Downloaded[0m tokio-util v0.7.20
[1m[92m  Downloaded[0m publicsuffix v2.3.0
[1m[92m  Downloaded[0m vcpkg v0.2.15
[1m[92m  Downloaded[0m time v0.3.55
[1m[92m  Downloaded[0m openssl v0.10.82
[1m[92m   Compiling[0m syn v3.0.10
[1m[92m   Compiling[0m vcpkg v0.2.15
[1m[92m   Compiling[0m futures-sink v0.3.34
[1m[92m   Compiling[0m serde_json v1.0.157
[1m[92m   Compiling[0m futures-channel v0.3.34
[1m[92m   Compiling[0m tokio v1.54.1
[1m[92m   Compiling[0m openssl-sys v0.9.118
[1m[92m   Compiling[0m syn v2.0.119
[1m[92m   Compiling[0m foreign-types-shared v0.1.1
[1m[92m   Compiling[0m openssl v0.10.82
[1m[92m   Compiling[0m foreign-types v0.3.2
[1m[92m   Compiling[0m synstructure v0.14.0
[1m[92m   Compiling[0m num-conv v0.2.2
[1m[92m   Compiling[0m native-tls v0.2.18
[1m[92m   Compiling[0m version_check v0.9.5
[1m[92m   Compiling[0m openssl-macros v0.1.1
[1m[92m   Compiling[0m time-core v0.1.9
[1m[92m   Compiling[0m time-macros v0.2.32
[1m[92m   Compiling[0m zerofrom-derive v0.1.8
[1m[92m   Compiling[0m yoke-derive v0.8.4
[1m[92m   Compiling[0m zerofrom v0.1.8
[1m[92m   Compiling[0m zerovec-derive v0.11.7
[1m[92m   Compiling[0m yoke v0.8.4
[1m[92m   Compiling[0m displaydoc v0.2.7
[1m[92m   Compiling[0m zerovec v0.11.9
[1m[92m   Compiling[0m zerotrie v0.2.5
[1m[92m   Compiling[0m tinystr v0.8.5
[1m[92m   Compiling[0m potential_utf v0.1.6
[1m[92m   Compiling[0m futures-macro v0.3.34
[1m[92m   Compiling[0m icu_locale_core v2.4.0
[1m[92m   Compiling[0m icu_collections v2.4.0
[1m[92m   Compiling[0m cookie v0.18.3
[1m[92m   Compiling[0m futures-util v0.3.34
[1m[92m   Compiling[0m openssl-probe v0.2.2
[1m[92m   Compiling[0m powerfmt v0.2.1
[1m[92m   Compiling[0m icu_provider v2.4.0
[1m[92m   Compiling[0m icu_properties v2.4.0
[1m[92m   Compiling[0m icu_normalizer v2.4.0
[1m[92m   Compiling[0m deranged v0.5.9
[1m[92m   Compiling[0m idna_adapter v1.2.2
[1m[92m   Compiling[0m idna v1.1.0
[1m[92m   Compiling[0m thiserror v2.0.21
[1m[92m   Compiling[0m hyper v1.13.1
[1m[92m   Compiling[0m time v0.3.55
[1m[92m   Compiling[0m url v2.5.9
[1m[92m   Compiling[0m thiserror-impl v2.0.21
[1m[92m   Compiling[0m mosql v0.1.0 (/home/runner/work/mosql/mosql/rust)
[1m[92m   Compiling[0m litrs v1.1.0
[1m[92m   Compiling[0m psl-types v2.0.11
[1m[92m   Compiling[0m publicsuffix v2.3.0
[1m[92m   Compiling[0m document-features v0.2.12
[1m[92m   Compiling[0m hyper-util v0.1.21
[1m[92m   Compiling[0m tower v0.5.3
[1m[92m   Compiling[0m tokio-native-tls v0.3.1
[1m[92m   Compiling[0m serde_derive v1.0.230
[1m[92m   Compiling[0m hyper-tls v0.6.0
[1m[92m   Compiling[0m nyquest-interface v0.4.0
[1m[92m   Compiling[0m tower-http v0.6.11
[1m[92m   Compiling[0m futures-executor v0.3.34
[1m[92m   Compiling[0m futures v0.3.34
[1m[92m   Compiling[0m nyquest v0.4.0
[1m[92m   Compiling[0m cookie_store v0.22.1
[1m[92m   Compiling[0m reqwest v0.12.28
[1m[92m   Compiling[0m nyquest-backend-reqwest v0.2.1
[1m[92m   Compiling[0m mosql-core v0.1.0 (/home/runner/work/mosql/mosql/mosql-core)
[1m[92m   Compiling[0m uflite v0.1.0 (/home/runner/work/mosql/mosql/uflite)
[1m[92m   Compiling[0m nanobase v0.1.0 (/home/runner/work/mosql/mosql/nanobase)
[1m[92m   Compiling[0m http-compare v0.0.0 (/home/runner/work/mosql/mosql/rust/bench/compare/http)
[1m[92m   Compiling[0m http-market v0.0.0 (/home/runner/work/mosql/mosql/rust/bench/compare/http-market)
[1m[33mwarning[0m[1m: function `authority` is never used[0m
  [1m[94m--> [0msrc/main.rs:16:4
   [1m[94m|[0m
[1m[94m16[0m [1m[94m|[0m fn authority() -> Option<Vec<u8>> {
   [1m[94m|[0m    [1m[33m^^^^^^^^^[0m
   [1m[94m|[0m
   [1m[94m= [0m[1mnote[0m: `#[warn(dead_code)]` (part of `#[warn(unused)]`) on by default

[1m[33mwarning[0m: `http-market` (bin "http-market") generated 1 warning
[1m[92m    Finished[0m `release` profile [optimized] target(s) in 45.91s

binary: 2211288 bytes
base: 623200 bytes

```
nanobase — the HTTP clients, measured
target      http://127.0.0.1:39333/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     5.20 ms     5.37 ms     5.57 ms     5.21 ms         192
nanobase CurlHttpClient (child process)  warm      300     5.15 ms     5.33 ms     5.43 ms     5.14 ms         194
nanobase PlainHttpClient (socket, close) cold      300   146.56 us   178.14 us   184.41 us   151.41 us        6596
nanobase PlainHttpClient (socket, close) warm      300   147.68 us   178.94 us   208.70 us   152.63 us        6547
hand-written client (socket, pooled)     cold      300   123.83 us   150.99 us   190.24 us   128.47 us        6877
hand-written client (socket, pooled)     warm        1    40.29 us    51.84 us    61.85 us    40.36 us       24738
libcurl in-process (nyquest-backend-curl shape) cold      300   157.82 us   184.18 us   203.77 us   161.40 us        5249
libcurl in-process (nyquest-backend-curl shape) warm        1    64.94 us    79.87 us    87.13 us    63.51 us       15732
nyquest 0.4 blocking (reqwest backend)   cold      300   197.51 us   220.56 us   244.46 us   198.41 us          91
nyquest 0.4 blocking (reqwest backend)   warm        1    56.81 us    70.45 us    80.58 us    59.08 us       16910

conns is how many connections the server opened for that measurement.
```

```
listening
nanobase — the HTTP clients, measured
target      https://127.0.0.1:41959/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

nanobase PlainHttpClient (socket, close): no TLS in this client, skipped
hand-written client (socket, pooled): no TLS in this client, skipped
client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     9.29 ms     9.76 ms    10.13 ms     9.26 ms         108
nanobase CurlHttpClient (child process)  warm      300     9.13 ms     9.55 ms     9.93 ms     9.18 ms         109
libcurl in-process (nyquest-backend-curl shape) cold      300     2.28 ms     2.46 ms     2.70 ms     2.33 ms         412
libcurl in-process (nyquest-backend-curl shape) warm        1   195.72 us   221.00 us   225.92 us   207.29 us        4821
nyquest 0.4 blocking (reqwest backend)   cold      300     2.29 ms     2.77 ms     3.22 ms     2.42 ms         352
nyquest 0.4 blocking (reqwest backend)   warm        1   205.75 us   237.21 us   255.61 us   213.92 us        4673

conns is how many connections the server opened for that measurement.
```

## attohttpc

[1m[92m Downloading[0m crates ...
[1m[92m  Downloaded[0m attohttpc v0.30.1
[1m[92m   Compiling[0m smallvec v1.16.6
[1m[92m   Compiling[0m rustls v0.23.48
[1m[92m   Compiling[0m percent-encoding v2.3.2
[1m[92m   Compiling[0m form_urlencoded v1.2.3
[1m[92m   Compiling[0m icu_normalizer v2.4.0
[1m[92m   Compiling[0m idna_adapter v1.2.2
[1m[92m   Compiling[0m idna v1.1.0
[1m[92m   Compiling[0m url v2.5.9
[1m[92m   Compiling[0m attohttpc v0.30.1
[1m[92m   Compiling[0m http-market v0.0.0 (/home/runner/work/mosql/mosql/rust/bench/compare/http-market)
[1m[33mwarning[0m[1m: function `authority` is never used[0m
  [1m[94m--> [0msrc/main.rs:16:4
   [1m[94m|[0m
[1m[94m16[0m [1m[94m|[0m fn authority() -> Option<Vec<u8>> {
   [1m[94m|[0m    [1m[33m^^^^^^^^^[0m
   [1m[94m|[0m
   [1m[94m= [0m[1mnote[0m: `#[warn(dead_code)]` (part of `#[warn(unused)]`) on by default

[1m[33mwarning[0m[1m: type alias `Answer` is never used[0m
  [1m[94m--> [0msrc/main.rs:22:6
   [1m[94m|[0m
[1m[94m22[0m [1m[94m|[0m type Answer = Result<(u16, Vec<u8>), String>;
   [1m[94m|[0m      [1m[33m^^^^^^[0m

[1m[33mwarning[0m: `http-market` (bin "http-market") generated 2 warnings
[1m[92m    Finished[0m `release` profile [optimized] target(s) in 20.66s

binary: 4927016 bytes
base: 623200 bytes

```
nanobase — the HTTP clients, measured
target      http://127.0.0.1:38165/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     5.09 ms     5.27 ms     5.38 ms     5.11 ms         196
nanobase CurlHttpClient (child process)  warm      300     5.14 ms     5.28 ms     5.43 ms     5.14 ms         194
nanobase PlainHttpClient (socket, close) cold      300   148.14 us   181.08 us   200.15 us   153.41 us        6510
nanobase PlainHttpClient (socket, close) warm      300   146.82 us   174.77 us   187.42 us   151.48 us        6597
hand-written client (socket, pooled)     cold      300   124.07 us   152.48 us   188.91 us   129.64 us        6837
hand-written client (socket, pooled)     warm        1    33.84 us    44.71 us    74.10 us    36.77 us       27153
libcurl in-process (nyquest-backend-curl shape) cold      300   156.14 us   187.52 us   205.88 us   160.50 us        5276
libcurl in-process (nyquest-backend-curl shape) warm        1    64.71 us    83.72 us    91.55 us    66.69 us       14983
attohttpc 0.30 (rustls)                  cold      300   153.86 us   183.26 us   202.13 us   158.90 us        6216
attohttpc 0.30 (rustls)                  warm      300   154.26 us   184.56 us   197.60 us   159.41 us        6270

conns is how many connections the server opened for that measurement.
```

```
listening
nanobase — the HTTP clients, measured
target      https://127.0.0.1:33057/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

nanobase PlainHttpClient (socket, close): no TLS in this client, skipped
hand-written client (socket, pooled): no TLS in this client, skipped
warning: attohttpc 0.30 (rustls) failed 600 of 600 requests; first: Io Error: invalid peer certificate: UnknownIssuer
client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     9.20 ms     9.66 ms     9.95 ms     9.19 ms         109
nanobase CurlHttpClient (child process)  warm      300     9.20 ms     9.53 ms     9.86 ms     9.17 ms         109
libcurl in-process (nyquest-backend-curl shape) cold      300     2.42 ms     2.57 ms     2.77 ms     2.42 ms         399
libcurl in-process (nyquest-backend-curl shape) warm        1   148.57 us   208.68 us   222.95 us   169.13 us        5910
attohttpc 0.30 (rustls)                  cold        0        0 ns        0 ns        0 ns        0 ns         841
attohttpc 0.30 (rustls)                  warm        0        0 ns        0 ns        0 ns        0 ns         844

conns is how many connections the server opened for that measurement.
```

## minreq

[1m[92m Downloading[0m crates ...
[1m[92m  Downloaded[0m minreq v3.0.0
[1m[92m   Compiling[0m rustls-webpki v0.103.17
[1m[92m   Compiling[0m rustls v0.23.48
[1m[92m   Compiling[0m minreq v3.0.0
[1m[92m   Compiling[0m http-market v0.0.0 (/home/runner/work/mosql/mosql/rust/bench/compare/http-market)
[1m[33mwarning[0m[1m: function `authority` is never used[0m
  [1m[94m--> [0msrc/main.rs:16:4
   [1m[94m|[0m
[1m[94m16[0m [1m[94m|[0m fn authority() -> Option<Vec<u8>> {
   [1m[94m|[0m    [1m[33m^^^^^^^^^[0m
   [1m[94m|[0m
   [1m[94m= [0m[1mnote[0m: `#[warn(dead_code)]` (part of `#[warn(unused)]`) on by default

[1m[33mwarning[0m[1m: type alias `Answer` is never used[0m
  [1m[94m--> [0msrc/main.rs:22:6
   [1m[94m|[0m
[1m[94m22[0m [1m[94m|[0m type Answer = Result<(u16, Vec<u8>), String>;
   [1m[94m|[0m      [1m[33m^^^^^^[0m

[1m[33mwarning[0m: `http-market` (bin "http-market") generated 2 warnings
[1m[92m    Finished[0m `release` profile [optimized] target(s) in 17.34s

binary: 4498728 bytes
base: 623200 bytes

```
nanobase — the HTTP clients, measured
target      http://127.0.0.1:40235/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     5.17 ms     5.36 ms     5.51 ms     5.19 ms         193
nanobase CurlHttpClient (child process)  warm      300     5.15 ms     5.34 ms     5.51 ms     5.15 ms         194
nanobase PlainHttpClient (socket, close) cold      300   153.12 us   183.22 us   199.57 us   155.30 us        6430
nanobase PlainHttpClient (socket, close) warm      300   147.94 us   182.79 us   197.17 us   153.61 us        6505
hand-written client (socket, pooled)     cold      300   126.38 us   153.17 us   168.15 us   130.87 us        6757
hand-written client (socket, pooled)     warm        1    33.65 us    47.42 us    70.13 us    35.91 us       27810
libcurl in-process (nyquest-backend-curl shape) cold      300   158.18 us   188.48 us   204.41 us   161.27 us        5266
libcurl in-process (nyquest-backend-curl shape) warm        1    52.49 us    73.30 us    93.61 us    58.64 us       17039
minreq 3 (rustls)                        cold      300   150.03 us   175.69 us   196.65 us   151.54 us        6592
minreq 3 (rustls)                        warm      300   145.22 us   178.72 us   209.75 us   151.03 us        6617

conns is how many connections the server opened for that measurement.
```

```
listening
nanobase — the HTTP clients, measured
target      https://127.0.0.1:37349/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

nanobase PlainHttpClient (socket, close): no TLS in this client, skipped
hand-written client (socket, pooled): no TLS in this client, skipped
warning: minreq 3 (rustls) failed 600 of 600 requests; first: invalid peer certificate: UnknownIssuer
client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     9.26 ms     9.56 ms     9.78 ms     9.22 ms         108
nanobase CurlHttpClient (child process)  warm      300     9.03 ms     9.54 ms    10.19 ms     9.11 ms         110
libcurl in-process (nyquest-backend-curl shape) cold      300     2.30 ms     2.49 ms     2.76 ms     2.36 ms         408
libcurl in-process (nyquest-backend-curl shape) warm        1   195.53 us   225.03 us   235.67 us   193.63 us        5162
minreq 3 (rustls)                        cold        0        0 ns        0 ns        0 ns        0 ns         803
minreq 3 (rustls)                        warm        0        0 ns        0 ns        0 ns        0 ns         777

conns is how many connections the server opened for that measurement.
```
