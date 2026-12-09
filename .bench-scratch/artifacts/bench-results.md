## The clients this repository ships, over plain HTTP

```
nanobase — the HTTP clients, measured
target      http://127.0.0.1:35119/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     4.01 ms     4.17 ms     4.46 ms     4.02 ms         248
nanobase CurlHttpClient (child process)  warm      300     4.03 ms     4.23 ms     4.53 ms     4.05 ms         247
nanobase PlainHttpClient (socket, close) cold      300    79.64 us   106.25 us   128.85 us    83.88 us       11904
nanobase PlainHttpClient (socket, close) warm      300    79.89 us   105.55 us   130.17 us    84.57 us       11817
hand-written client (socket, pooled)     cold      300    73.65 us    97.39 us   135.19 us    77.08 us       11412
hand-written client (socket, pooled)     warm        1    29.59 us    32.94 us    64.93 us    30.19 us       33074
libcurl in-process (nyquest-backend-curl shape) cold      300    95.29 us   130.45 us   162.73 us   100.89 us        8605
libcurl in-process (nyquest-backend-curl shape) warm        1    41.67 us    50.79 us    56.87 us    40.95 us       24386

conns is how many connections the server opened for that measurement.
```

## The clients this repository ships, over TLS

```
listening
nanobase — the HTTP clients, measured
target      https://127.0.0.1:37579/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

nanobase PlainHttpClient (socket, close): no TLS in this client, skipped
hand-written client (socket, pooled): no TLS in this client, skipped
client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     7.96 ms     8.28 ms     8.49 ms     7.95 ms         126
nanobase CurlHttpClient (child process)  warm      300     7.74 ms     8.19 ms     8.27 ms     7.79 ms         128
libcurl in-process (nyquest-backend-curl shape) cold      300     1.93 ms     2.03 ms     2.26 ms     1.94 ms         494
libcurl in-process (nyquest-backend-curl shape) warm        1    90.05 us   142.66 us   177.67 us   109.80 us        9103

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
[1m[92m  Downloaded[0m untrusted v0.9.0
[1m[92m  Downloaded[0m cmake v0.1.58
[1m[92m  Downloaded[0m subtle v2.6.1
[1m[92m  Downloaded[0m bytes v1.12.2
[1m[92m  Downloaded[0m cc v1.13.0
[1m[92m  Downloaded[0m dunce v1.0.5
[1m[92m  Downloaded[0m adler2 v2.0.1
[1m[92m  Downloaded[0m percent-encoding v2.3.2
[1m[92m  Downloaded[0m utf8-zero v0.8.1
[1m[92m  Downloaded[0m jobserver v0.1.35
[1m[92m  Downloaded[0m pkg-config v0.3.34
[1m[92m  Downloaded[0m rustls-pki-types v1.16.0
[1m[92m  Downloaded[0m shlex v2.0.1
[1m[92m  Downloaded[0m fs_extra v1.3.0
[1m[92m  Downloaded[0m getrandom v0.2.17
[1m[92m  Downloaded[0m simd-adler32 v0.3.10
[1m[92m  Downloaded[0m zeroize v1.9.2
[1m[92m  Downloaded[0m crc32fast v1.5.6
[1m[92m  Downloaded[0m find-msvc-tools v0.1.17
[1m[92m  Downloaded[0m once_cell v1.21.4
[1m[92m  Downloaded[0m base64 v0.23.1
[1m[92m  Downloaded[0m log v0.4.35
[1m[92m  Downloaded[0m miniz_oxide v0.9.1
[1m[92m  Downloaded[0m rustls-webpki v0.103.17
[1m[92m  Downloaded[0m ureq-proto v0.7.2
[1m[92m  Downloaded[0m flate2 v1.1.11
[1m[92m  Downloaded[0m http v1.6.0
[1m[92m  Downloaded[0m ureq v3.6.0
[1m[92m  Downloaded[0m webpki-roots v1.0.12
[1m[92m  Downloaded[0m zlib-rs v0.6.9
[1m[92m  Downloaded[0m aws-lc-rs v1.19.0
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
[1m[92m   Compiling[0m itoa v1.0.19
[1m[92m   Compiling[0m cfg-if v1.0.5
[1m[92m   Compiling[0m dunce v1.0.5
[1m[92m   Compiling[0m fs_extra v1.3.0
[1m[92m   Compiling[0m pkg-config v0.3.34
[1m[92m   Compiling[0m serde_core v1.0.230
[1m[92m   Compiling[0m hybrid-array v0.4.15
[1m[92m   Compiling[0m zmij v1.0.23
[1m[92m   Compiling[0m equivalent v1.0.3
[1m[92m   Compiling[0m serde v1.0.230
[1m[92m   Compiling[0m serde_json v1.0.157
[1m[92m   Compiling[0m hashbrown v0.17.2
[1m[92m   Compiling[0m crypto-common v0.2.2
[1m[92m   Compiling[0m block-buffer v0.12.2
[1m[92m   Compiling[0m jobserver v0.1.35
[1m[92m   Compiling[0m cc v1.13.0
[1m[92m   Compiling[0m inout v0.2.6
[1m[92m   Compiling[0m digest v0.11.3
[1m[92m   Compiling[0m cipher v0.5.2
[1m[92m   Compiling[0m indexmap v2.14.2
[1m[92m   Compiling[0m zeroize v1.9.2
[1m[92m   Compiling[0m foldhash v0.2.0
[1m[92m   Compiling[0m cmake v0.1.58
[1m[92m   Compiling[0m aws-lc-rs v1.19.0
[1m[92m   Compiling[0m cpubits v0.1.1
[1m[92m   Compiling[0m httparse v1.10.1
[1m[92m   Compiling[0m memchr v2.8.4
[1m[92m   Compiling[0m universal-hash v0.6.1
[1m[92m   Compiling[0m polyval v0.7.3
[1m[92m   Compiling[0m aws-lc-sys v0.47.0
[1m[92m   Compiling[0m rustls-pki-types v1.16.0
[1m[92m   Compiling[0m sha2 v0.11.3
[1m[92m   Compiling[0m hmac v0.13.0
[1m[92m   Compiling[0m crc32fast v1.5.6
[1m[92m   Compiling[0m pbkdf2 v0.13.0
[1m[92m   Compiling[0m ghash v0.6.0
[1m[92m   Compiling[0m aes v0.9.4
[1m[92m   Compiling[0m ctr v0.10.1
[1m[92m   Compiling[0m salsa20 v0.11.0
[1m[92m   Compiling[0m blake2 v0.11.0
[1m[92m   Compiling[0m aead v0.6.1
[1m[92m   Compiling[0m simd-adler32 v0.3.10
[1m[92m   Compiling[0m base64ct v1.8.3
[1m[92m   Compiling[0m untrusted v0.9.0
[1m[92m   Compiling[0m log v0.4.35
[1m[92m   Compiling[0m adler2 v2.0.1
[1m[92m   Compiling[0m nanobase v0.1.0 (/home/runner/work/mosql/mosql/nanobase)
[1m[92m   Compiling[0m rustls v0.23.48
[1m[92m   Compiling[0m bytes v1.12.2
[1m[92m   Compiling[0m miniz_oxide v0.9.1
[1m[92m   Compiling[0m mosql v0.1.0 (/home/runner/work/mosql/mosql/rust)
[1m[92m   Compiling[0m http v1.6.0
[1m[92m   Compiling[0m argon2 v0.6.0
[1m[92m   Compiling[0m aes-gcm v0.11.1
[1m[92m   Compiling[0m scrypt v0.12.0
[1m[92m   Compiling[0m subtle v2.6.1
[1m[92m   Compiling[0m once_cell v1.21.4
[1m[92m   Compiling[0m http-compare v0.0.0 (/home/runner/work/mosql/mosql/rust/bench/compare/http)
[1m[92m   Compiling[0m base64 v0.23.1
[1m[92m   Compiling[0m flate2 v1.1.11
[1m[92m   Compiling[0m ureq-proto v0.7.2
[1m[92m   Compiling[0m webpki-roots v1.0.12
[1m[92m   Compiling[0m percent-encoding v2.3.2
[1m[92m   Compiling[0m utf8-zero v0.8.1
[1m[92m   Compiling[0m mosql-core v0.1.0 (/home/runner/work/mosql/mosql/mosql-core)
[1m[92m   Compiling[0m uflite v0.1.0 (/home/runner/work/mosql/mosql/uflite)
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

```
nanobase — the HTTP clients, measured
target      http://127.0.0.1:33409/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     4.03 ms     4.40 ms     4.71 ms     4.08 ms         245
nanobase CurlHttpClient (child process)  warm      300     4.06 ms     4.27 ms     4.57 ms     4.08 ms         245
nanobase PlainHttpClient (socket, close) cold      300    88.36 us   111.68 us   150.52 us    90.74 us       11007
nanobase PlainHttpClient (socket, close) warm      300    87.51 us   113.98 us   129.97 us    88.78 us       11255
hand-written client (socket, pooled)     cold      300    74.74 us   102.45 us   123.86 us    77.51 us       11532
hand-written client (socket, pooled)     warm        1    30.65 us    37.77 us    65.34 us    31.57 us       31631
libcurl in-process (nyquest-backend-curl shape) cold      300    85.29 us   117.77 us   135.82 us    89.72 us        9583
libcurl in-process (nyquest-backend-curl shape) warm        1    42.57 us    60.09 us    73.01 us    43.81 us       22805
ureq 3 (rustls)                          cold      300    74.01 us    99.93 us   144.41 us    78.50 us       11325
ureq 3 (rustls)                          warm        1    32.38 us    44.15 us    54.22 us    33.68 us       29631

conns is how many connections the server opened for that measurement.
```

```
listening
nanobase — the HTTP clients, measured
target      https://127.0.0.1:39077/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

nanobase PlainHttpClient (socket, close): no TLS in this client, skipped
hand-written client (socket, pooled): no TLS in this client, skipped
client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     7.62 ms     8.00 ms     8.39 ms     7.65 ms         131
nanobase CurlHttpClient (child process)  warm      300     7.71 ms     8.15 ms     8.38 ms     7.77 ms         129
libcurl in-process (nyquest-backend-curl shape) cold      300     1.93 ms     2.06 ms     2.23 ms     1.94 ms         493
libcurl in-process (nyquest-backend-curl shape) warm        1    86.89 us   102.07 us   128.14 us    95.07 us       10513
ureq 3 (rustls)                          cold      300     1.44 ms     1.55 ms     1.74 ms     1.45 ms         662
ureq 3 (rustls)                          warm        1    92.90 us   112.74 us   122.62 us    98.42 us       10153

conns is how many connections the server opened for that measurement.
```

## reqwest

[1m[92m Downloading[0m crates ...
[1m[92m  Downloaded[0m atomic-waker v1.1.2
[1m[92m  Downloaded[0m cfg_aliases v0.2.2
[1m[92m  Downloaded[0m lru-slab v0.1.3
[1m[92m  Downloaded[0m chacha20 v0.10.2
[1m[92m  Downloaded[0m bitflags v2.13.2
[1m[92m  Downloaded[0m idna_adapter v1.2.2
[1m[92m  Downloaded[0m ipnet v2.12.3
[1m[92m  Downloaded[0m litemap v0.8.3
[1m[92m  Downloaded[0m thiserror v2.0.21
[1m[92m  Downloaded[0m base64 v0.22.1
[1m[92m  Downloaded[0m displaydoc v0.2.7
[1m[92m  Downloaded[0m idna v1.1.0
[1m[92m  Downloaded[0m potential_utf v0.1.6
[1m[92m  Downloaded[0m pin-project-lite v0.2.19
[1m[92m  Downloaded[0m socket2 v0.6.5
[1m[92m  Downloaded[0m rand_pcg v0.10.3
[1m[92m  Downloaded[0m synstructure v0.14.0
[1m[92m  Downloaded[0m proc-macro2 v1.0.107
[1m[92m  Downloaded[0m slab v0.4.12
[1m[92m  Downloaded[0m thiserror-impl v2.0.21
[1m[92m  Downloaded[0m futures-sink v0.3.34
[1m[92m  Downloaded[0m rustc-hash v2.1.4
[1m[92m  Downloaded[0m stable_deref_trait v1.2.1
[1m[92m  Downloaded[0m utf8_iter v1.1.0
[1m[92m  Downloaded[0m zerofrom v0.1.8
[1m[92m  Downloaded[0m tinystr v0.8.5
[1m[92m  Downloaded[0m tower-service v0.3.3
[1m[92m  Downloaded[0m want v0.3.2
[1m[92m  Downloaded[0m futures-io v0.3.34
[1m[92m  Downloaded[0m http-body v1.1.0
[1m[92m  Downloaded[0m futures-task v0.3.34
[1m[92m  Downloaded[0m serde_urlencoded v0.7.1
[1m[92m  Downloaded[0m form_urlencoded v1.2.3
[1m[92m  Downloaded[0m sync_wrapper v1.0.3
[1m[92m  Downloaded[0m try-lock v0.2.5
[1m[92m  Downloaded[0m yoke-derive v0.8.4
[1m[92m  Downloaded[0m tower-layer v0.3.3
[1m[92m  Downloaded[0m zerofrom-derive v0.1.8
[1m[92m  Downloaded[0m futures-core v0.3.34
[1m[92m  Downloaded[0m http-body-util v0.1.5
[1m[92m  Downloaded[0m utf_types v1.0.0
[1m[92m  Downloaded[0m quinn-udp v0.5.16
[1m[92m  Downloaded[0m quote v1.0.47
[1m[92m  Downloaded[0m tokio-rustls v0.26.6
[1m[92m  Downloaded[0m writeable v0.6.4
[1m[92m  Downloaded[0m zerovec-derive v0.11.7
[1m[92m  Downloaded[0m hyper-rustls v0.27.10
[1m[92m  Downloaded[0m mio v1.2.5
[1m[92m  Downloaded[0m rand_core v0.10.1
[1m[92m  Downloaded[0m smallvec v1.16.6
[1m[92m  Downloaded[0m tinyvec v1.13.3
[1m[92m  Downloaded[0m tracing-core v0.1.36
[1m[92m  Downloaded[0m unicode-ident v1.0.27
[1m[92m  Downloaded[0m yoke v0.8.4
[1m[92m  Downloaded[0m icu_provider v2.4.0
[1m[92m  Downloaded[0m quinn-proto v0.11.19
[1m[92m  Downloaded[0m ryu v1.0.23
[1m[92m  Downloaded[0m futures-channel v0.3.34
[1m[92m  Downloaded[0m getrandom v0.4.4
[1m[92m  Downloaded[0m icu_normalizer_data v2.4.0
[1m[92m  Downloaded[0m rand v0.10.4
[1m[92m  Downloaded[0m zerotrie v0.2.5
[1m[92m  Downloaded[0m icu_collections v2.4.0
[1m[92m  Downloaded[0m icu_locale_core v2.4.0
[1m[92m  Downloaded[0m quinn v0.11.12
[1m[92m  Downloaded[0m tower v0.5.3
[1m[92m  Downloaded[0m url v2.5.9
[1m[92m  Downloaded[0m tower-http v0.6.11
[1m[92m  Downloaded[0m hyper-util v0.1.21
[1m[92m  Downloaded[0m zerovec v0.11.9
[1m[92m  Downloaded[0m icu_properties v2.4.0
[1m[92m  Downloaded[0m reqwest v0.12.28
[1m[92m  Downloaded[0m hyper v1.13.1
[1m[92m  Downloaded[0m icu_properties_data v2.4.0
[1m[92m  Downloaded[0m futures-util v0.3.34
[1m[92m  Downloaded[0m syn v3.0.10
[1m[92m  Downloaded[0m tracing v0.1.44
[1m[92m  Downloaded[0m icu_normalizer v2.4.0
[1m[92m  Downloaded[0m tokio v1.54.1
[1m[92m   Compiling[0m proc-macro2 v1.0.107
[1m[92m   Compiling[0m quote v1.0.47
[1m[92m   Compiling[0m unicode-ident v1.0.27
[1m[92m   Compiling[0m libc v0.2.191
[1m[92m   Compiling[0m stable_deref_trait v1.2.1
[1m[92m   Compiling[0m memchr v2.8.4
[1m[92m   Compiling[0m pin-project-lite v0.2.19
[1m[92m   Compiling[0m futures-core v0.3.34
[1m[92m   Compiling[0m cc v1.13.0
[1m[92m   Compiling[0m syn v3.0.10
[1m[92m   Compiling[0m smallvec v1.16.6
[1m[92m   Compiling[0m utf_types v1.0.0
[1m[92m   Compiling[0m litemap v0.8.3
[1m[92m   Compiling[0m serde v1.0.230
[1m[92m   Compiling[0m writeable v0.6.4
[1m[92m   Compiling[0m utf8_iter v1.1.0
[1m[92m   Compiling[0m mio v1.2.5
[1m[92m   Compiling[0m socket2 v0.6.5
[1m[92m   Compiling[0m ring v0.17.14
[1m[92m   Compiling[0m icu_normalizer_data v2.4.0
[1m[92m   Compiling[0m icu_properties_data v2.4.0
[1m[92m   Compiling[0m httparse v1.10.1
[1m[92m   Compiling[0m tokio v1.54.1
[1m[92m   Compiling[0m http v1.6.0
[1m[92m   Compiling[0m synstructure v0.14.0
[1m[92m   Compiling[0m zerofrom-derive v0.1.8
[1m[92m   Compiling[0m yoke-derive v0.8.4
[1m[92m   Compiling[0m zerofrom v0.1.8
[1m[92m   Compiling[0m zerovec-derive v0.11.7
[1m[92m   Compiling[0m yoke v0.8.4
[1m[92m   Compiling[0m displaydoc v0.2.7
[1m[92m   Compiling[0m zerotrie v0.2.5
[1m[92m   Compiling[0m zerovec v0.11.9
[1m[92m   Compiling[0m futures-sink v0.3.34
[1m[92m   Compiling[0m once_cell v1.21.4
[1m[92m   Compiling[0m http-body v1.1.0
[1m[92m   Compiling[0m tinystr v0.8.5
[1m[92m   Compiling[0m potential_utf v0.1.6
[1m[92m   Compiling[0m icu_collections v2.4.0
[1m[92m   Compiling[0m icu_locale_core v2.4.0
[1m[92m   Compiling[0m getrandom v0.2.17
[1m[92m   Compiling[0m futures-task v0.3.34
[1m[92m   Compiling[0m slab v0.4.12
[1m[92m   Compiling[0m icu_provider v2.4.0
[1m[92m   Compiling[0m futures-io v0.3.34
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
[1m[92m   Compiling[0m ipnet v2.12.3
[1m[92m   Compiling[0m base64 v0.23.1
[1m[92m   Compiling[0m tower-layer v0.3.3
[1m[92m   Compiling[0m tower v0.5.3
[1m[92m   Compiling[0m hyper-util v0.1.21
[1m[92m   Compiling[0m url v2.5.9
[1m[92m   Compiling[0m ryu v1.0.23
[1m[92m   Compiling[0m bitflags v2.13.2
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
[1m[92m    Finished[0m `release` profile [optimized] target(s) in 51.90s

binary: 3547032 bytes

```
nanobase — the HTTP clients, measured
target      http://127.0.0.1:38385/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     4.07 ms     4.51 ms     4.88 ms     4.14 ms         242
nanobase CurlHttpClient (child process)  warm      300     4.01 ms     4.26 ms     4.54 ms     4.05 ms         247
nanobase PlainHttpClient (socket, close) cold      300    86.98 us   114.50 us   145.38 us    88.64 us       11266
nanobase PlainHttpClient (socket, close) warm      300    87.81 us   114.73 us   149.92 us    89.34 us       11186
hand-written client (socket, pooled)     cold      300    74.16 us   102.12 us   125.99 us    77.48 us       11360
hand-written client (socket, pooled)     warm        1    31.73 us    61.45 us    67.99 us    36.08 us       27652
libcurl in-process (nyquest-backend-curl shape) cold      300    92.27 us   118.14 us   152.04 us    93.72 us        9246
libcurl in-process (nyquest-backend-curl shape) warm        1    41.87 us    59.47 us    68.96 us    42.52 us       23495
reqwest 0.12 blocking (rustls)           cold      300   138.41 us   210.34 us   271.80 us   148.52 us        3626
reqwest 0.12 blocking (rustls)           warm        1    64.46 us    81.94 us   111.87 us    67.06 us       14902

conns is how many connections the server opened for that measurement.
```

```
listening
nanobase — the HTTP clients, measured
target      https://127.0.0.1:46405/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

nanobase PlainHttpClient (socket, close): no TLS in this client, skipped
hand-written client (socket, pooled): no TLS in this client, skipped
client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     7.63 ms     7.99 ms     8.31 ms     7.64 ms         131
nanobase CurlHttpClient (child process)  warm      300     7.62 ms     7.96 ms     8.12 ms     7.63 ms         131
libcurl in-process (nyquest-backend-curl shape) cold      300     1.94 ms     2.09 ms     2.26 ms     1.96 ms         489
libcurl in-process (nyquest-backend-curl shape) warm        1    85.85 us   111.61 us   125.01 us    94.31 us       10599
reqwest 0.12 blocking (rustls)           cold      300     1.85 ms     1.95 ms     2.13 ms     1.85 ms         486
reqwest 0.12 blocking (rustls)           warm        1   147.08 us   175.65 us   194.04 us   152.00 us        6577

conns is how many connections the server opened for that measurement.
```

## nyquest

[1m[92m Downloading[0m crates ...
[1m[92m  Downloaded[0m version_check v0.9.5
[1m[92m  Downloaded[0m time-core v0.1.9
[1m[92m  Downloaded[0m foreign-types v0.3.2
[1m[92m  Downloaded[0m document-features v0.2.12
[1m[92m  Downloaded[0m cookie v0.18.3
[1m[92m  Downloaded[0m hyper-tls v0.6.0
[1m[92m  Downloaded[0m openssl-macros v0.1.1
[1m[92m  Downloaded[0m openssl-probe v0.2.2
[1m[92m  Downloaded[0m powerfmt v0.2.1
[1m[92m  Downloaded[0m foreign-types-shared v0.1.1
[1m[92m  Downloaded[0m futures-macro v0.3.34
[1m[92m  Downloaded[0m deranged v0.5.9
[1m[92m  Downloaded[0m num-conv v0.2.2
[1m[92m  Downloaded[0m nyquest-interface v0.4.0
[1m[92m  Downloaded[0m psl-types v2.0.11
[1m[92m  Downloaded[0m futures-executor v0.3.34
[1m[92m  Downloaded[0m native-tls v0.2.18
[1m[92m  Downloaded[0m nyquest v0.4.0
[1m[92m  Downloaded[0m nyquest-backend-reqwest v0.2.1
[1m[92m  Downloaded[0m serde_derive v1.0.230
[1m[92m  Downloaded[0m tokio-native-tls v0.3.1
[1m[92m  Downloaded[0m cookie_store v0.22.1
[1m[92m  Downloaded[0m time-macros v0.2.32
[1m[92m  Downloaded[0m litrs v1.1.0
[1m[92m  Downloaded[0m futures v0.3.34
[1m[92m  Downloaded[0m openssl-sys v0.9.118
[1m[92m  Downloaded[0m publicsuffix v2.3.0
[1m[92m  Downloaded[0m tokio-util v0.7.20
[1m[92m  Downloaded[0m vcpkg v0.2.15
[1m[92m  Downloaded[0m time v0.3.55
[1m[92m  Downloaded[0m syn v2.0.119
[1m[92m  Downloaded[0m openssl v0.10.82
[1m[92m   Compiling[0m syn v3.0.10
[1m[92m   Compiling[0m vcpkg v0.2.15
[1m[92m   Compiling[0m serde_json v1.0.157
[1m[92m   Compiling[0m futures-sink v0.3.34
[1m[92m   Compiling[0m futures-channel v0.3.34
[1m[92m   Compiling[0m tokio v1.54.1
[1m[92m   Compiling[0m openssl-sys v0.9.118
[1m[92m   Compiling[0m syn v2.0.119
[1m[92m   Compiling[0m foreign-types-shared v0.1.1
[1m[92m   Compiling[0m openssl v0.10.82
[1m[92m   Compiling[0m foreign-types v0.3.2
[1m[92m   Compiling[0m synstructure v0.14.0
[1m[92m   Compiling[0m time-core v0.1.9
[1m[92m   Compiling[0m num-conv v0.2.2
[1m[92m   Compiling[0m native-tls v0.2.18
[1m[92m   Compiling[0m version_check v0.9.5
[1m[92m   Compiling[0m openssl-macros v0.1.1
[1m[92m   Compiling[0m cookie v0.18.3
[1m[92m   Compiling[0m time-macros v0.2.32
[1m[92m   Compiling[0m zerofrom-derive v0.1.8
[1m[92m   Compiling[0m zerofrom v0.1.8
[1m[92m   Compiling[0m yoke-derive v0.8.4
[1m[92m   Compiling[0m zerovec-derive v0.11.7
[1m[92m   Compiling[0m yoke v0.8.4
[1m[92m   Compiling[0m displaydoc v0.2.7
[1m[92m   Compiling[0m zerovec v0.11.9
[1m[92m   Compiling[0m zerotrie v0.2.5
[1m[92m   Compiling[0m tinystr v0.8.5
[1m[92m   Compiling[0m potential_utf v0.1.6
[1m[92m   Compiling[0m icu_locale_core v2.4.0
[1m[92m   Compiling[0m icu_collections v2.4.0
[1m[92m   Compiling[0m futures-macro v0.3.34
[1m[92m   Compiling[0m openssl-probe v0.2.2
[1m[92m   Compiling[0m powerfmt v0.2.1
[1m[92m   Compiling[0m deranged v0.5.9
[1m[92m   Compiling[0m futures-util v0.3.34
[1m[92m   Compiling[0m icu_provider v2.4.0
[1m[92m   Compiling[0m thiserror v2.0.21
[1m[92m   Compiling[0m icu_normalizer v2.4.0
[1m[92m   Compiling[0m icu_properties v2.4.0
[1m[92m   Compiling[0m time v0.3.55
[1m[92m   Compiling[0m hyper v1.13.1
[1m[92m   Compiling[0m idna_adapter v1.2.2
[1m[92m   Compiling[0m idna v1.1.0
[1m[92m   Compiling[0m url v2.5.9
[1m[92m   Compiling[0m thiserror-impl v2.0.21
[1m[92m   Compiling[0m mosql v0.1.0 (/home/runner/work/mosql/mosql/rust)
[1m[92m   Compiling[0m psl-types v2.0.11
[1m[92m   Compiling[0m litrs v1.1.0
[1m[92m   Compiling[0m tower v0.5.3
[1m[92m   Compiling[0m document-features v0.2.12
[1m[92m   Compiling[0m hyper-util v0.1.21
[1m[92m   Compiling[0m publicsuffix v2.3.0
[1m[92m   Compiling[0m tokio-native-tls v0.3.1
[1m[92m   Compiling[0m serde_derive v1.0.230
[1m[92m   Compiling[0m hyper-tls v0.6.0
[1m[92m   Compiling[0m tower-http v0.6.11
[1m[92m   Compiling[0m nyquest-interface v0.4.0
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
[1m[91merror[E0599][0m[1m: no method named `as_u16` found for struct `StatusCode` in the current scope[0m
   [1m[94m--> [0msrc/main.rs:145:44
    [1m[94m|[0m
[1m[94m145[0m [1m[94m|[0m             let status = response.status().as_u16();
    [1m[94m|[0m                                            [1m[91m^^^^^^[0m [1m[91mmethod not found in `StatusCode`[0m

[1mFor more information about this error, try `rustc --explain E0599`.[0m
[1m[91merror[0m: could not compile `http-market` (bin "http-market") due to 1 previous error
the build failed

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
[1m[92m    Finished[0m `release` profile [optimized] target(s) in 21.91s

binary: 4927016 bytes

```
nanobase — the HTTP clients, measured
target      http://127.0.0.1:37787/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     4.01 ms     4.26 ms     4.62 ms     4.04 ms         248
nanobase CurlHttpClient (child process)  warm      300     3.98 ms     4.26 ms     4.60 ms     4.02 ms         248
nanobase PlainHttpClient (socket, close) cold      300    91.07 us   121.46 us   155.15 us    92.87 us       10752
nanobase PlainHttpClient (socket, close) warm      300    88.52 us   115.43 us   145.76 us    90.33 us       11061
hand-written client (socket, pooled)     cold      300    77.61 us   101.89 us   137.22 us    79.01 us       11271
hand-written client (socket, pooled)     warm        1    30.99 us    49.83 us    61.83 us    32.50 us       30732
libcurl in-process (nyquest-backend-curl shape) cold      300    94.09 us   131.85 us   144.82 us    98.80 us        8784
libcurl in-process (nyquest-backend-curl shape) warm        1    47.18 us    61.12 us    84.19 us    49.26 us       20267
attohttpc 0.30 (rustls)                  cold      300    82.61 us   126.80 us   161.40 us    88.45 us       11130
attohttpc 0.30 (rustls)                  warm      300    78.00 us   107.32 us   138.29 us    82.05 us       12181

conns is how many connections the server opened for that measurement.
```

```
listening
nanobase — the HTTP clients, measured
target      https://127.0.0.1:41205/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

nanobase PlainHttpClient (socket, close): no TLS in this client, skipped
hand-written client (socket, pooled): no TLS in this client, skipped
warning: attohttpc 0.30 (rustls) failed 600 of 600 requests; first: Io Error: invalid peer certificate: UnknownIssuer
client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     7.76 ms     8.26 ms     8.47 ms     7.81 ms         128
nanobase CurlHttpClient (child process)  warm      300     7.76 ms     8.17 ms     8.38 ms     7.81 ms         128
libcurl in-process (nyquest-backend-curl shape) cold      300     1.95 ms     2.08 ms     2.27 ms     1.96 ms         488
libcurl in-process (nyquest-backend-curl shape) warm        1   114.84 us   147.56 us   166.12 us   120.18 us        8292
attohttpc 0.30 (rustls)                  cold        0        0 ns        0 ns        0 ns        0 ns        1280
attohttpc 0.30 (rustls)                  warm        0        0 ns        0 ns        0 ns        0 ns        1385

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
[1m[92m    Finished[0m `release` profile [optimized] target(s) in 18.44s

binary: 4498728 bytes

```
nanobase — the HTTP clients, measured
target      http://127.0.0.1:39273/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     4.03 ms     4.27 ms     4.50 ms     4.06 ms         246
nanobase CurlHttpClient (child process)  warm      300     4.03 ms     4.22 ms     4.59 ms     4.05 ms         247
nanobase PlainHttpClient (socket, close) cold      300    84.35 us   106.32 us   138.52 us    87.16 us       11457
nanobase PlainHttpClient (socket, close) warm      300    83.81 us   110.02 us   130.95 us    86.92 us       11496
hand-written client (socket, pooled)     cold      300    74.09 us    96.86 us   129.44 us    77.19 us       11117
hand-written client (socket, pooled)     warm        1    38.78 us    58.77 us    78.39 us    40.71 us       24507
libcurl in-process (nyquest-backend-curl shape) cold      300    88.67 us   119.00 us   150.63 us    92.90 us        9316
libcurl in-process (nyquest-backend-curl shape) warm        1    42.72 us    60.69 us    81.99 us    43.94 us       22738
minreq 3 (rustls)                        cold      300    86.92 us   114.99 us   144.96 us    89.65 us       11142
minreq 3 (rustls)                        warm      300    83.12 us   114.19 us   129.43 us    86.49 us       11556

conns is how many connections the server opened for that measurement.
```

```
listening
nanobase — the HTTP clients, measured
target      https://127.0.0.1:41831/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

nanobase PlainHttpClient (socket, close): no TLS in this client, skipped
hand-written client (socket, pooled): no TLS in this client, skipped
warning: minreq 3 (rustls) failed 600 of 600 requests; first: invalid peer certificate: UnknownIssuer
client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     7.80 ms     8.28 ms     8.84 ms     7.84 ms         127
nanobase CurlHttpClient (child process)  warm      300     7.92 ms     8.42 ms     8.70 ms     7.95 ms         126
libcurl in-process (nyquest-backend-curl shape) cold      300     1.90 ms     2.05 ms     2.22 ms     1.91 ms         499
libcurl in-process (nyquest-backend-curl shape) warm        1    86.49 us    98.37 us   107.96 us    93.87 us       10647
minreq 3 (rustls)                        cold        0        0 ns        0 ns        0 ns        0 ns        1099
minreq 3 (rustls)                        warm        0        0 ns        0 ns        0 ns        0 ns        1096

conns is how many connections the server opened for that measurement.
```
