## The clients this repository ships, over plain HTTP

```
nanobase — the HTTP clients, measured
target      http://127.0.0.1:46083/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     5.63 ms     5.91 ms     6.27 ms     5.66 ms         177
nanobase CurlHttpClient (child process)  warm      300     5.65 ms     6.05 ms     6.38 ms     5.68 ms         176
nanobase PlainHttpClient (socket, close) cold      300   129.56 us   161.57 us   173.61 us   134.16 us        7446
nanobase PlainHttpClient (socket, close) warm      300   127.25 us   160.22 us   177.46 us   132.95 us        7516
hand-written client (socket, pooled)     cold      300   107.45 us   135.29 us   183.69 us   112.64 us        7889
hand-written client (socket, pooled)     warm        1    29.86 us    38.02 us    50.97 us    31.20 us       32007
libcurl in-process (nyquest-backend-curl shape) cold      300   136.01 us   166.36 us   197.22 us   141.85 us        6019
libcurl in-process (nyquest-backend-curl shape) warm        1    40.49 us    48.77 us    65.96 us    42.05 us       23758

conns is how many connections the server opened for that measurement.
```

## The clients this repository ships, over TLS

```
listening
nanobase — the HTTP clients, measured
target      https://127.0.0.1:36403/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

nanobase PlainHttpClient (socket, close): no TLS in this client, skipped
hand-written client (socket, pooled): no TLS in this client, skipped
client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300    10.35 ms    11.00 ms    11.54 ms    10.40 ms          96
nanobase CurlHttpClient (child process)  warm      300    10.32 ms    11.19 ms    11.58 ms    10.44 ms          96
libcurl in-process (nyquest-backend-curl shape) cold      300     2.52 ms     2.58 ms     2.93 ms     2.51 ms         383
libcurl in-process (nyquest-backend-curl shape) warm        1   174.28 us   201.09 us   208.88 us   185.99 us        5374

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
[1m[92m  Downloaded[0m dunce v1.0.5
[1m[92m  Downloaded[0m percent-encoding v2.3.2
[1m[92m  Downloaded[0m subtle v2.6.1
[1m[92m  Downloaded[0m adler2 v2.0.1
[1m[92m  Downloaded[0m untrusted v0.9.0
[1m[92m  Downloaded[0m cmake v0.1.58
[1m[92m  Downloaded[0m fs_extra v1.3.0
[1m[92m  Downloaded[0m pkg-config v0.3.34
[1m[92m  Downloaded[0m simd-adler32 v0.3.10
[1m[92m  Downloaded[0m find-msvc-tools v0.1.17
[1m[92m  Downloaded[0m jobserver v0.1.35
[1m[92m  Downloaded[0m once_cell v1.21.4
[1m[92m  Downloaded[0m shlex v2.0.1
[1m[92m  Downloaded[0m getrandom v0.2.17
[1m[92m  Downloaded[0m log v0.4.35
[1m[92m  Downloaded[0m rustls-pki-types v1.16.0
[1m[92m  Downloaded[0m utf8-zero v0.8.1
[1m[92m  Downloaded[0m zeroize v1.9.2
[1m[92m  Downloaded[0m crc32fast v1.5.6
[1m[92m  Downloaded[0m miniz_oxide v0.9.1
[1m[92m  Downloaded[0m base64 v0.23.1
[1m[92m  Downloaded[0m rustls-webpki v0.103.17
[1m[92m  Downloaded[0m ureq-proto v0.7.2
[1m[92m  Downloaded[0m bytes v1.12.2
[1m[92m  Downloaded[0m flate2 v1.1.11
[1m[92m  Downloaded[0m http v1.6.0
[1m[92m  Downloaded[0m cc v1.13.0
[1m[92m  Downloaded[0m ureq v3.6.0
[1m[92m  Downloaded[0m webpki-roots v1.0.12
[1m[92m  Downloaded[0m zlib-rs v0.6.9
[1m[92m  Downloaded[0m aws-lc-rs v1.19.0
[1m[92m  Downloaded[0m rustls v0.23.48
[1m[92m  Downloaded[0m libc v0.2.191
[1m[92m  Downloaded[0m ring v0.17.14
[1m[92m  Downloaded[0m aws-lc-sys v0.47.0
[1m[92m   Compiling[0m typenum v1.20.1
[1m[92m   Compiling[0m cmov v0.5.4
[1m[92m   Compiling[0m libc v0.2.191
[1m[92m   Compiling[0m shlex v2.0.1
[1m[92m   Compiling[0m find-msvc-tools v0.1.17
[1m[92m   Compiling[0m ctutils v0.4.9
[1m[92m   Compiling[0m cpufeatures v0.3.1
[1m[92m   Compiling[0m pkg-config v0.3.34
[1m[92m   Compiling[0m serde_core v1.0.230
[1m[92m   Compiling[0m dunce v1.0.5
[1m[92m   Compiling[0m fs_extra v1.3.0
[1m[92m   Compiling[0m itoa v1.0.19
[1m[92m   Compiling[0m cfg-if v1.0.5
[1m[92m   Compiling[0m zmij v1.0.23
[1m[92m   Compiling[0m hybrid-array v0.4.15
[1m[92m   Compiling[0m serde v1.0.230
[1m[92m   Compiling[0m serde_json v1.0.157
[1m[92m   Compiling[0m equivalent v1.0.3
[1m[92m   Compiling[0m hashbrown v0.17.2
[1m[92m   Compiling[0m jobserver v0.1.35
[1m[92m   Compiling[0m crypto-common v0.2.2
[1m[92m   Compiling[0m block-buffer v0.12.2
[1m[92m   Compiling[0m cc v1.13.0
[1m[92m   Compiling[0m inout v0.2.6
[1m[92m   Compiling[0m indexmap v2.14.2
[1m[92m   Compiling[0m digest v0.11.3
[1m[92m   Compiling[0m cipher v0.5.2
[1m[92m   Compiling[0m cmake v0.1.58
[1m[92m   Compiling[0m cpubits v0.1.1
[1m[92m   Compiling[0m foldhash v0.2.0
[1m[92m   Compiling[0m httparse v1.10.1
[1m[92m   Compiling[0m memchr v2.8.4
[1m[92m   Compiling[0m zeroize v1.9.2
[1m[92m   Compiling[0m aws-lc-rs v1.19.0
[1m[92m   Compiling[0m aws-lc-sys v0.47.0
[1m[92m   Compiling[0m universal-hash v0.6.1
[1m[92m   Compiling[0m polyval v0.7.3
[1m[92m   Compiling[0m rustls-pki-types v1.16.0
[1m[92m   Compiling[0m sha2 v0.11.3
[1m[92m   Compiling[0m hmac v0.13.0
[1m[92m   Compiling[0m crc32fast v1.5.6
[1m[92m   Compiling[0m pbkdf2 v0.13.0
[1m[92m   Compiling[0m ghash v0.6.0
[1m[92m   Compiling[0m aes v0.9.4
[1m[92m   Compiling[0m salsa20 v0.11.0
[1m[92m   Compiling[0m ctr v0.10.1
[1m[92m   Compiling[0m blake2 v0.11.0
[1m[92m   Compiling[0m aead v0.6.1
[1m[92m   Compiling[0m simd-adler32 v0.3.10
[1m[92m   Compiling[0m nanobase v0.1.0 (/home/runner/work/mosql/mosql/nanobase)
[1m[92m   Compiling[0m bytes v1.12.2
[1m[92m   Compiling[0m rustls v0.23.48
[1m[92m   Compiling[0m mosql v0.1.0 (/home/runner/work/mosql/mosql/rust)
[1m[92m   Compiling[0m log v0.4.35
[1m[92m   Compiling[0m untrusted v0.9.0
[1m[92m   Compiling[0m base64ct v1.8.3
[1m[92m   Compiling[0m adler2 v2.0.1
[1m[92m   Compiling[0m miniz_oxide v0.9.1
[1m[92m   Compiling[0m argon2 v0.6.0
[1m[92m   Compiling[0m http v1.6.0
[1m[92m   Compiling[0m aes-gcm v0.11.1
[1m[92m   Compiling[0m scrypt v0.12.0
[1m[92m   Compiling[0m http-compare v0.0.0 (/home/runner/work/mosql/mosql/rust/bench/compare/http)
[1m[92m   Compiling[0m base64 v0.23.1
[1m[92m   Compiling[0m once_cell v1.21.4
[1m[92m   Compiling[0m subtle v2.6.1
[1m[92m   Compiling[0m ureq-proto v0.7.2
[1m[92m   Compiling[0m flate2 v1.1.11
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
[1m[92m    Finished[0m `release` profile [optimized] target(s) in 1m 01s

binary: 4899152 bytes

```
nanobase — the HTTP clients, measured
target      http://127.0.0.1:34189/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     5.61 ms     5.78 ms     6.08 ms     5.62 ms         178
nanobase CurlHttpClient (child process)  warm      300     5.65 ms     5.98 ms     6.13 ms     5.68 ms         176
nanobase PlainHttpClient (socket, close) cold      300   138.61 us   165.16 us   187.45 us   140.43 us        7113
nanobase PlainHttpClient (socket, close) warm      300   129.50 us   157.95 us   191.03 us   134.73 us        7417
hand-written client (socket, pooled)     cold      300   105.48 us   136.63 us   157.48 us   111.20 us        8009
hand-written client (socket, pooled)     warm        1    30.71 us    35.97 us    57.22 us    31.90 us       31308
libcurl in-process (nyquest-backend-curl shape) cold      300   144.64 us   179.72 us   197.85 us   148.40 us        5727
libcurl in-process (nyquest-backend-curl shape) warm        1    46.57 us    54.45 us    71.40 us    46.05 us       21694
ureq 3 (rustls)                          cold      300   120.77 us   152.44 us   167.86 us   126.03 us        7016
ureq 3 (rustls)                          warm        1    41.30 us    44.97 us    65.06 us    41.14 us       24273

conns is how many connections the server opened for that measurement.
```

```
listening
nanobase — the HTTP clients, measured
target      https://127.0.0.1:38671/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

nanobase PlainHttpClient (socket, close): no TLS in this client, skipped
hand-written client (socket, pooled): no TLS in this client, skipped
client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300    10.46 ms    11.20 ms    11.64 ms    10.53 ms          95
nanobase CurlHttpClient (child process)  warm      300    10.32 ms    10.88 ms    11.15 ms    10.33 ms          97
libcurl in-process (nyquest-backend-curl shape) cold      300     2.51 ms     2.59 ms     2.89 ms     2.49 ms         385
libcurl in-process (nyquest-backend-curl shape) warm        1   119.20 us   196.83 us   212.30 us   146.95 us        6801
ureq 3 (rustls)                          cold      300     1.92 ms     1.96 ms     2.26 ms     1.93 ms         499
ureq 3 (rustls)                          warm        1   146.12 us   176.40 us   183.95 us   154.54 us        6465

conns is how many connections the server opened for that measurement.
```

## reqwest

[1m[92m Downloading[0m crates ...
[1m[92m  Downloaded[0m cfg_aliases v0.2.2
[1m[92m  Downloaded[0m atomic-waker v1.1.2
[1m[92m  Downloaded[0m futures-channel v0.3.34
[1m[92m  Downloaded[0m bitflags v2.13.2
[1m[92m  Downloaded[0m idna_adapter v1.2.2
[1m[92m  Downloaded[0m chacha20 v0.10.2
[1m[92m  Downloaded[0m url v2.5.9
[1m[92m  Downloaded[0m base64 v0.22.1
[1m[92m  Downloaded[0m futures-sink v0.3.34
[1m[92m  Downloaded[0m icu_locale_core v2.4.0
[1m[92m  Downloaded[0m hyper v1.13.1
[1m[92m  Downloaded[0m hyper-rustls v0.27.10
[1m[92m  Downloaded[0m idna v1.1.0
[1m[92m  Downloaded[0m litemap v0.8.3
[1m[92m  Downloaded[0m displaydoc v0.2.7
[1m[92m  Downloaded[0m http-body v1.1.0
[1m[92m  Downloaded[0m icu_provider v2.4.0
[1m[92m  Downloaded[0m futures-io v0.3.34
[1m[92m  Downloaded[0m ipnet v2.12.3
[1m[92m  Downloaded[0m stable_deref_trait v1.2.1
[1m[92m  Downloaded[0m tower-layer v0.3.3
[1m[92m  Downloaded[0m getrandom v0.4.4
[1m[92m  Downloaded[0m hyper-util v0.1.21
[1m[92m  Downloaded[0m icu_properties v2.4.0
[1m[92m  Downloaded[0m tower-service v0.3.3
[1m[92m  Downloaded[0m utf8_iter v1.1.0
[1m[92m  Downloaded[0m utf_types v1.0.0
[1m[92m  Downloaded[0m futures-core v0.3.34
[1m[92m  Downloaded[0m rustc-hash v2.1.4
[1m[92m  Downloaded[0m http-body-util v0.1.5
[1m[92m  Downloaded[0m rand_pcg v0.10.3
[1m[92m  Downloaded[0m form_urlencoded v1.2.3
[1m[92m  Downloaded[0m try-lock v0.2.5
[1m[92m  Downloaded[0m zerofrom v0.1.8
[1m[92m  Downloaded[0m futures-task v0.3.34
[1m[92m  Downloaded[0m lru-slab v0.1.3
[1m[92m  Downloaded[0m slab v0.4.12
[1m[92m  Downloaded[0m sync_wrapper v1.0.3
[1m[92m  Downloaded[0m tinystr v0.8.5
[1m[92m  Downloaded[0m tokio-rustls v0.26.6
[1m[92m  Downloaded[0m want v0.3.2
[1m[92m  Downloaded[0m writeable v0.6.4
[1m[92m  Downloaded[0m yoke-derive v0.8.4
[1m[92m  Downloaded[0m zerofrom-derive v0.1.8
[1m[92m  Downloaded[0m zerovec-derive v0.11.7
[1m[92m  Downloaded[0m potential_utf v0.1.6
[1m[92m  Downloaded[0m quote v1.0.47
[1m[92m  Downloaded[0m rand_core v0.10.1
[1m[92m  Downloaded[0m serde_urlencoded v0.7.1
[1m[92m  Downloaded[0m smallvec v1.16.6
[1m[92m  Downloaded[0m synstructure v0.14.0
[1m[92m  Downloaded[0m thiserror v2.0.21
[1m[92m  Downloaded[0m thiserror-impl v2.0.21
[1m[92m  Downloaded[0m unicode-ident v1.0.27
[1m[92m  Downloaded[0m yoke v0.8.4
[1m[92m  Downloaded[0m pin-project-lite v0.2.19
[1m[92m  Downloaded[0m proc-macro2 v1.0.107
[1m[92m  Downloaded[0m quinn-udp v0.5.16
[1m[92m  Downloaded[0m ryu v1.0.23
[1m[92m  Downloaded[0m tinyvec v1.13.3
[1m[92m  Downloaded[0m tracing-core v0.1.36
[1m[92m  Downloaded[0m zerotrie v0.2.5
[1m[92m  Downloaded[0m futures-util v0.3.34
[1m[92m  Downloaded[0m icu_collections v2.4.0
[1m[92m  Downloaded[0m icu_normalizer_data v2.4.0
[1m[92m  Downloaded[0m socket2 v0.6.5
[1m[92m  Downloaded[0m quinn v0.11.12
[1m[92m  Downloaded[0m tower v0.5.3
[1m[92m  Downloaded[0m rand v0.10.4
[1m[92m  Downloaded[0m zerovec v0.11.9
[1m[92m  Downloaded[0m mio v1.2.5
[1m[92m  Downloaded[0m tower-http v0.6.11
[1m[92m  Downloaded[0m icu_properties_data v2.4.0
[1m[92m  Downloaded[0m reqwest v0.12.28
[1m[92m  Downloaded[0m quinn-proto v0.11.19
[1m[92m  Downloaded[0m syn v3.0.10
[1m[92m  Downloaded[0m tracing v0.1.44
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
[1m[92m   Compiling[0m syn v3.0.10
[1m[92m   Compiling[0m smallvec v1.16.6
[1m[92m   Compiling[0m utf_types v1.0.0
[1m[92m   Compiling[0m serde v1.0.230
[1m[92m   Compiling[0m litemap v0.8.3
[1m[92m   Compiling[0m writeable v0.6.4
[1m[92m   Compiling[0m utf8_iter v1.1.0
[1m[92m   Compiling[0m mio v1.2.5
[1m[92m   Compiling[0m socket2 v0.6.5
[1m[92m   Compiling[0m ring v0.17.14
[1m[92m   Compiling[0m httparse v1.10.1
[1m[92m   Compiling[0m icu_properties_data v2.4.0
[1m[92m   Compiling[0m icu_normalizer_data v2.4.0
[1m[92m   Compiling[0m tokio v1.54.1
[1m[92m   Compiling[0m http v1.6.0
[1m[92m   Compiling[0m synstructure v0.14.0
[1m[92m   Compiling[0m zerovec-derive v0.11.7
[1m[92m   Compiling[0m zerofrom-derive v0.1.8
[1m[92m   Compiling[0m zerofrom v0.1.8
[1m[92m   Compiling[0m yoke-derive v0.8.4
[1m[92m   Compiling[0m displaydoc v0.2.7
[1m[92m   Compiling[0m yoke v0.8.4
[1m[92m   Compiling[0m futures-sink v0.3.34
[1m[92m   Compiling[0m once_cell v1.21.4
[1m[92m   Compiling[0m zerovec v0.11.9
[1m[92m   Compiling[0m zerotrie v0.2.5
[1m[92m   Compiling[0m http-body v1.1.0
[1m[92m   Compiling[0m tinystr v0.8.5
[1m[92m   Compiling[0m potential_utf v0.1.6
[1m[92m   Compiling[0m icu_collections v2.4.0
[1m[92m   Compiling[0m icu_locale_core v2.4.0
[1m[92m   Compiling[0m getrandom v0.2.17
[1m[92m   Compiling[0m futures-io v0.3.34
[1m[92m   Compiling[0m icu_provider v2.4.0
[1m[92m   Compiling[0m futures-task v0.3.34
[1m[92m   Compiling[0m slab v0.4.12
[1m[92m   Compiling[0m futures-util v0.3.34
[1m[92m   Compiling[0m serde_json v1.0.157
[1m[92m   Compiling[0m icu_properties v2.4.0
[1m[92m   Compiling[0m icu_normalizer v2.4.0
[1m[92m   Compiling[0m tower-service v0.3.3
[1m[92m   Compiling[0m rustls v0.23.48
[1m[92m   Compiling[0m try-lock v0.2.5
[1m[92m   Compiling[0m want v0.3.2
[1m[92m   Compiling[0m idna_adapter v1.2.2
[1m[92m   Compiling[0m mosql v0.1.0 (/home/runner/work/mosql/mosql/rust)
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
[1m[92m   Compiling[0m tower-http v0.6.11
[1m[92m   Compiling[0m serde_urlencoded v0.7.1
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
[1m[92m    Finished[0m `release` profile [optimized] target(s) in 51.81s

binary: 3547032 bytes

```
nanobase — the HTTP clients, measured
target      http://127.0.0.1:46659/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     5.66 ms     6.08 ms     6.31 ms     5.70 ms         175
nanobase CurlHttpClient (child process)  warm      300     5.72 ms     5.99 ms     6.39 ms     5.76 ms         174
nanobase PlainHttpClient (socket, close) cold      300   136.00 us   162.12 us   183.70 us   139.04 us        7184
nanobase PlainHttpClient (socket, close) warm      300   127.56 us   154.03 us   186.98 us   133.18 us        7505
hand-written client (socket, pooled)     cold      300   108.34 us   138.52 us   162.15 us   113.51 us        7836
hand-written client (socket, pooled)     warm        1    30.95 us    39.89 us    83.08 us    33.98 us       29389
libcurl in-process (nyquest-backend-curl shape) cold      300   147.74 us   182.75 us   193.57 us   153.75 us        5528
libcurl in-process (nyquest-backend-curl shape) warm        1    40.82 us    59.21 us    64.86 us    43.05 us       23206
reqwest 0.12 blocking (rustls)           cold      300   200.72 us   241.78 us   259.70 us   206.50 us        2709
reqwest 0.12 blocking (rustls)           warm        1    60.80 us    78.54 us    92.97 us    63.34 us       15777

conns is how many connections the server opened for that measurement.
```

```
listening
nanobase — the HTTP clients, measured
target      https://127.0.0.1:40929/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

nanobase PlainHttpClient (socket, close): no TLS in this client, skipped
hand-written client (socket, pooled): no TLS in this client, skipped
client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300    10.29 ms    10.66 ms    10.83 ms    10.32 ms          97
nanobase CurlHttpClient (child process)  warm      300    10.38 ms    11.07 ms    11.42 ms    10.41 ms          96
libcurl in-process (nyquest-backend-curl shape) cold      300     2.52 ms     2.57 ms     2.89 ms     2.53 ms         381
libcurl in-process (nyquest-backend-curl shape) warm        1   107.39 us   139.67 us   194.94 us   120.19 us        8317
reqwest 0.12 blocking (rustls)           cold      300     2.49 ms     2.56 ms     2.85 ms     2.50 ms         369
reqwest 0.12 blocking (rustls)           warm        1   138.66 us   176.48 us   196.54 us   152.48 us        6556

conns is how many connections the server opened for that measurement.
```

## nyquest

[1m[92m Downloading[0m crates ...
[1m[92m  Downloaded[0m cookie_store v0.22.1
[1m[92m  Downloaded[0m foreign-types v0.3.2
[1m[92m  Downloaded[0m document-features v0.2.12
[1m[92m  Downloaded[0m deranged v0.5.9
[1m[92m  Downloaded[0m cookie v0.18.3
[1m[92m  Downloaded[0m openssl-macros v0.1.1
[1m[92m  Downloaded[0m openssl-sys v0.9.118
[1m[92m  Downloaded[0m hyper-tls v0.6.0
[1m[92m  Downloaded[0m futures v0.3.34
[1m[92m  Downloaded[0m futures-macro v0.3.34
[1m[92m  Downloaded[0m foreign-types-shared v0.1.1
[1m[92m  Downloaded[0m num-conv v0.2.2
[1m[92m  Downloaded[0m openssl-probe v0.2.2
[1m[92m  Downloaded[0m powerfmt v0.2.1
[1m[92m  Downloaded[0m version_check v0.9.5
[1m[92m  Downloaded[0m psl-types v2.0.11
[1m[92m  Downloaded[0m tokio-native-tls v0.3.1
[1m[92m  Downloaded[0m nyquest-interface v0.4.0
[1m[92m  Downloaded[0m time-core v0.1.9
[1m[92m  Downloaded[0m time-macros v0.2.32
[1m[92m  Downloaded[0m futures-executor v0.3.34
[1m[92m  Downloaded[0m nyquest v0.4.0
[1m[92m  Downloaded[0m native-tls v0.2.18
[1m[92m  Downloaded[0m serde_derive v1.0.230
[1m[92m  Downloaded[0m litrs v1.1.0
[1m[92m  Downloaded[0m nyquest-backend-reqwest v0.2.1
[1m[92m  Downloaded[0m publicsuffix v2.3.0
[1m[92m  Downloaded[0m tokio-util v0.7.20
[1m[92m  Downloaded[0m vcpkg v0.2.15
[1m[92m  Downloaded[0m time v0.3.55
[1m[92m  Downloaded[0m openssl v0.10.82
[1m[92m  Downloaded[0m syn v2.0.119
[1m[92m   Compiling[0m syn v3.0.10
[1m[92m   Compiling[0m vcpkg v0.2.15
[1m[92m   Compiling[0m serde_json v1.0.157
[1m[92m   Compiling[0m futures-sink v0.3.34
[1m[92m   Compiling[0m futures-channel v0.3.34
[1m[92m   Compiling[0m tokio v1.54.1
[1m[92m   Compiling[0m openssl-sys v0.9.118
[1m[92m   Compiling[0m syn v2.0.119
[1m[92m   Compiling[0m openssl v0.10.82
[1m[92m   Compiling[0m foreign-types-shared v0.1.1
[1m[92m   Compiling[0m foreign-types v0.3.2
[1m[92m   Compiling[0m synstructure v0.14.0
[1m[92m   Compiling[0m time-core v0.1.9
[1m[92m   Compiling[0m num-conv v0.2.2
[1m[92m   Compiling[0m openssl-macros v0.1.1
[1m[92m   Compiling[0m native-tls v0.2.18
[1m[92m   Compiling[0m version_check v0.9.5
[1m[92m   Compiling[0m cookie v0.18.3
[1m[92m   Compiling[0m zerofrom-derive v0.1.8
[1m[92m   Compiling[0m yoke-derive v0.8.4
[1m[92m   Compiling[0m zerovec-derive v0.11.7
[1m[92m   Compiling[0m zerofrom v0.1.8
[1m[92m   Compiling[0m yoke v0.8.4
[1m[92m   Compiling[0m displaydoc v0.2.7
[1m[92m   Compiling[0m zerotrie v0.2.5
[1m[92m   Compiling[0m zerovec v0.11.9
[1m[92m   Compiling[0m futures-macro v0.3.34
[1m[92m   Compiling[0m tinystr v0.8.5
[1m[92m   Compiling[0m icu_locale_core v2.4.0
[1m[92m   Compiling[0m potential_utf v0.1.6
[1m[92m   Compiling[0m icu_collections v2.4.0
[1m[92m   Compiling[0m futures-util v0.3.34
[1m[92m   Compiling[0m time-macros v0.2.32
[1m[92m   Compiling[0m icu_provider v2.4.0
[1m[92m   Compiling[0m icu_properties v2.4.0
[1m[92m   Compiling[0m icu_normalizer v2.4.0
[1m[92m   Compiling[0m openssl-probe v0.2.2
[1m[92m   Compiling[0m powerfmt v0.2.1
[1m[92m   Compiling[0m deranged v0.5.9
[1m[92m   Compiling[0m thiserror v2.0.21
[1m[92m   Compiling[0m hyper v1.13.1
[1m[92m   Compiling[0m idna_adapter v1.2.2
[1m[92m   Compiling[0m thiserror-impl v2.0.21
[1m[92m   Compiling[0m idna v1.1.0
[1m[92m   Compiling[0m time v0.3.55
[1m[92m   Compiling[0m url v2.5.9
[1m[92m   Compiling[0m mosql v0.1.0 (/home/runner/work/mosql/mosql/rust)
[1m[92m   Compiling[0m litrs v1.1.0
[1m[92m   Compiling[0m psl-types v2.0.11
[1m[92m   Compiling[0m publicsuffix v2.3.0
[1m[92m   Compiling[0m hyper-util v0.1.21
[1m[92m   Compiling[0m tower v0.5.3
[1m[92m   Compiling[0m document-features v0.2.12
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
[1m[92m    Finished[0m `release` profile [optimized] target(s) in 46.38s

binary: 2211288 bytes

```
nanobase — the HTTP clients, measured
target      http://127.0.0.1:33929/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     5.64 ms     5.82 ms     5.99 ms     5.65 ms         177
nanobase CurlHttpClient (child process)  warm      300     5.67 ms     5.91 ms     6.03 ms     5.69 ms         176
nanobase PlainHttpClient (socket, close) cold      300   125.22 us   157.78 us   180.05 us   130.58 us        7649
nanobase PlainHttpClient (socket, close) warm      300   130.33 us   160.07 us   184.35 us   134.46 us        7433
hand-written client (socket, pooled)     cold      300   112.18 us   136.19 us   168.55 us   114.53 us        7778
hand-written client (socket, pooled)     warm        1    34.08 us    38.43 us    75.61 us    33.99 us       29377
libcurl in-process (nyquest-backend-curl shape) cold      300   145.25 us   174.83 us   184.65 us   148.03 us        5732
libcurl in-process (nyquest-backend-curl shape) warm        1    39.92 us    60.58 us    72.57 us    43.00 us       23234
nyquest 0.4 blocking (reqwest backend)   cold      300   235.47 us   273.60 us   320.36 us   238.79 us          94
nyquest 0.4 blocking (reqwest backend)   warm        1    49.48 us    59.43 us    78.49 us    49.47 us       20197

conns is how many connections the server opened for that measurement.
```

```
listening
nanobase — the HTTP clients, measured
target      https://127.0.0.1:42425/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

nanobase PlainHttpClient (socket, close): no TLS in this client, skipped
hand-written client (socket, pooled): no TLS in this client, skipped
client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300    10.45 ms    11.10 ms    11.67 ms    10.50 ms          95
nanobase CurlHttpClient (child process)  warm      300    10.60 ms    11.26 ms    11.54 ms    10.64 ms          94
libcurl in-process (nyquest-backend-curl shape) cold      300     2.52 ms     2.60 ms     2.89 ms     2.53 ms         381
libcurl in-process (nyquest-backend-curl shape) warm        1   105.85 us   126.73 us   144.75 us   117.13 us        8534
nyquest 0.4 blocking (reqwest backend)   cold      300     2.39 ms     2.73 ms     2.86 ms     2.44 ms         352
nyquest 0.4 blocking (reqwest backend)   warm        1   185.90 us   217.52 us   229.42 us   183.28 us        5454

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
[1m[92m    Finished[0m `release` profile [optimized] target(s) in 21.67s

binary: 4927016 bytes

```
nanobase — the HTTP clients, measured
target      http://127.0.0.1:40891/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     5.63 ms     5.84 ms     5.97 ms     5.66 ms         177
nanobase CurlHttpClient (child process)  warm      300     5.62 ms     5.87 ms     6.04 ms     5.63 ms         178
nanobase PlainHttpClient (socket, close) cold      300   124.99 us   156.25 us   172.17 us   129.92 us        7682
nanobase PlainHttpClient (socket, close) warm      300   126.68 us   157.14 us   168.36 us   131.90 us        7577
hand-written client (socket, pooled)     cold      300   103.03 us   128.78 us   143.30 us   107.77 us        8259
hand-written client (socket, pooled)     warm        1    32.36 us    34.24 us    51.94 us    32.56 us       30487
libcurl in-process (nyquest-backend-curl shape) cold      300   135.38 us   166.58 us   189.65 us   141.21 us        6045
libcurl in-process (nyquest-backend-curl shape) warm        1    39.62 us    47.91 us    67.76 us    41.27 us       24207
attohttpc 0.30 (rustls)                  cold      300   137.18 us   171.00 us   182.85 us   141.64 us        6966
attohttpc 0.30 (rustls)                  warm      300   134.99 us   166.60 us   184.73 us   139.15 us        7183

conns is how many connections the server opened for that measurement.
```

```
listening
nanobase — the HTTP clients, measured
target      https://127.0.0.1:37617/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

nanobase PlainHttpClient (socket, close): no TLS in this client, skipped
hand-written client (socket, pooled): no TLS in this client, skipped
warning: attohttpc 0.30 (rustls) failed 600 of 600 requests; first: Io Error: invalid peer certificate: UnknownIssuer
client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300    10.02 ms    10.37 ms    10.70 ms    10.03 ms         100
nanobase CurlHttpClient (child process)  warm      300    10.36 ms    11.24 ms    11.58 ms    10.49 ms          95
libcurl in-process (nyquest-backend-curl shape) cold      300     2.51 ms     2.64 ms     2.89 ms     2.50 ms         385
libcurl in-process (nyquest-backend-curl shape) warm        1   106.33 us   136.19 us   149.51 us   118.73 us        8419
attohttpc 0.30 (rustls)                  cold        0        0 ns        0 ns        0 ns        0 ns         730
attohttpc 0.30 (rustls)                  warm        0        0 ns        0 ns        0 ns        0 ns         732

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
[1m[92m    Finished[0m `release` profile [optimized] target(s) in 18.30s

binary: 4498728 bytes

```
nanobase — the HTTP clients, measured
target      http://127.0.0.1:37923/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     5.67 ms     5.87 ms     6.05 ms     5.69 ms         176
nanobase CurlHttpClient (child process)  warm      300     5.74 ms     6.07 ms     6.22 ms     5.77 ms         173
nanobase PlainHttpClient (socket, close) cold      300   129.94 us   161.35 us   180.24 us   135.90 us        7350
nanobase PlainHttpClient (socket, close) warm      300   129.31 us   164.79 us   190.79 us   135.80 us        7360
hand-written client (socket, pooled)     cold      300   107.37 us   136.62 us   156.38 us   112.80 us        7899
hand-written client (socket, pooled)     warm        1    34.47 us    37.05 us    52.36 us    35.34 us       28252
libcurl in-process (nyquest-backend-curl shape) cold      300   145.49 us   173.56 us   190.62 us   150.30 us        5634
libcurl in-process (nyquest-backend-curl shape) warm        1    46.93 us    56.23 us    73.45 us    48.14 us       20753
minreq 3 (rustls)                        cold      300   121.26 us   154.98 us   192.44 us   127.34 us        7847
minreq 3 (rustls)                        warm      300   129.88 us   159.93 us   186.17 us   132.95 us        7518

conns is how many connections the server opened for that measurement.
```

```
listening
nanobase — the HTTP clients, measured
target      https://127.0.0.1:40683/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

nanobase PlainHttpClient (socket, close): no TLS in this client, skipped
hand-written client (socket, pooled): no TLS in this client, skipped
warning: minreq 3 (rustls) failed 600 of 600 requests; first: invalid peer certificate: UnknownIssuer
client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300    10.32 ms    10.77 ms    11.06 ms    10.34 ms          97
nanobase CurlHttpClient (child process)  warm      300    10.24 ms    11.29 ms    11.85 ms    10.36 ms          97
libcurl in-process (nyquest-backend-curl shape) cold      300     2.52 ms     2.59 ms     2.90 ms     2.52 ms         382
libcurl in-process (nyquest-backend-curl shape) warm        1   107.44 us   142.97 us   158.88 us   120.03 us        8328
minreq 3 (rustls)                        cold        0        0 ns        0 ns        0 ns        0 ns         734
minreq 3 (rustls)                        warm        0        0 ns        0 ns        0 ns        0 ns         720

conns is how many connections the server opened for that measurement.
```
