## The clients this repository ships, over plain HTTP

```
nanobase — the HTTP clients, measured
target      http://127.0.0.1:35685/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     4.13 ms     4.39 ms     4.73 ms     4.16 ms         241
nanobase CurlHttpClient (child process)  warm      300     4.18 ms     4.52 ms     4.70 ms     4.22 ms         237
nanobase PlainHttpClient (socket, close) cold      300    85.49 us   112.35 us   153.25 us    88.64 us       11265
nanobase PlainHttpClient (socket, close) warm      300    89.68 us   124.65 us   169.77 us    92.32 us       10824
hand-written client (socket, pooled)     cold      300    78.36 us   101.32 us   132.73 us    80.97 us       11042
hand-written client (socket, pooled)     warm        1    33.49 us    56.65 us    66.22 us    36.76 us       27171
libcurl in-process (nyquest-backend-curl shape) cold      300    88.95 us   128.58 us   165.70 us    94.74 us        9105
libcurl in-process (nyquest-backend-curl shape) warm        1    38.32 us    49.59 us    54.06 us    39.76 us       25123

conns is how many connections the server opened for that measurement.
```

## The clients this repository ships, over TLS

```
listening
nanobase — the HTTP clients, measured
target      https://127.0.0.1:36907/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

nanobase PlainHttpClient (socket, close): no TLS in this client, skipped
hand-written client (socket, pooled): no TLS in this client, skipped
client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     8.64 ms     9.11 ms     9.34 ms     8.67 ms         115
nanobase CurlHttpClient (child process)  warm      300     8.43 ms     8.80 ms     9.03 ms     8.46 ms         118
libcurl in-process (nyquest-backend-curl shape) cold      300     1.95 ms     2.19 ms     2.29 ms     1.97 ms         487
libcurl in-process (nyquest-backend-curl shape) warm        1    88.32 us   114.30 us   126.57 us    97.05 us       10300

conns is how many connections the server opened for that measurement.
```

## ureq

[1m[92m    Updating[0m crates.io index
[1m[92m     Locking[0m 240 packages to highest compatible versions
[1m[92m      Adding[0m attohttpc v0.30.1 [1m[33m(available: v0.32.0)[0m
[1m[92m      Adding[0m minreq v2.14.1 [1m[33m(available: v3.0.0)[0m
[1m[92m      Adding[0m nyquest v0.4.0 [1m[33m(available: v0.5.0)[0m
[1m[92m      Adding[0m nyquest-backend-reqwest v0.2.1 [1m[33m(available: v0.3.0)[0m
[1m[92m      Adding[0m reqwest v0.12.28 [1m[33m(available: v0.13.5)[0m
[1m[92m Downloading[0m crates ...
[1m[92m  Downloaded[0m adler2 v2.0.1
[1m[92m  Downloaded[0m base64 v0.23.1
[1m[92m  Downloaded[0m dunce v1.0.5
[1m[92m  Downloaded[0m aws-lc-rs v1.19.0
[1m[92m  Downloaded[0m untrusted v0.9.0
[1m[92m  Downloaded[0m utf8-zero v0.8.1
[1m[92m  Downloaded[0m percent-encoding v2.3.2
[1m[92m  Downloaded[0m subtle v2.6.1
[1m[92m  Downloaded[0m cmake v0.1.58
[1m[92m  Downloaded[0m pkg-config v0.3.34
[1m[92m  Downloaded[0m shlex v2.0.1
[1m[92m  Downloaded[0m simd-adler32 v0.3.10
[1m[92m  Downloaded[0m find-msvc-tools v0.1.17
[1m[92m  Downloaded[0m fs_extra v1.3.0
[1m[92m  Downloaded[0m jobserver v0.1.35
[1m[92m  Downloaded[0m getrandom v0.2.17
[1m[92m  Downloaded[0m once_cell v1.21.4
[1m[92m  Downloaded[0m rustls-pki-types v1.16.0
[1m[92m  Downloaded[0m zeroize v1.9.2
[1m[92m  Downloaded[0m crc32fast v1.5.6
[1m[92m  Downloaded[0m log v0.4.35
[1m[92m  Downloaded[0m miniz_oxide v0.9.1
[1m[92m  Downloaded[0m rustls-webpki v0.103.17
[1m[92m  Downloaded[0m bytes v1.12.2
[1m[92m  Downloaded[0m ureq-proto v0.7.2
[1m[92m  Downloaded[0m flate2 v1.1.11
[1m[92m  Downloaded[0m http v1.6.0
[1m[92m  Downloaded[0m cc v1.13.0
[1m[92m  Downloaded[0m ureq v3.6.0
[1m[92m  Downloaded[0m webpki-roots v1.0.12
[1m[92m  Downloaded[0m zlib-rs v0.6.9
[1m[92m  Downloaded[0m rustls v0.23.48
[1m[92m  Downloaded[0m libc v0.2.191
[1m[92m  Downloaded[0m ring v0.17.14
[1m[92m  Downloaded[0m aws-lc-sys v0.47.0
[1m[92m   Compiling[0m typenum v1.20.1
[1m[92m   Compiling[0m cmov v0.5.4
[1m[92m   Compiling[0m libc v0.2.191
[1m[92m   Compiling[0m find-msvc-tools v0.1.17
[1m[92m   Compiling[0m shlex v2.0.1
[1m[92m   Compiling[0m ctutils v0.4.9
[1m[92m   Compiling[0m cpufeatures v0.3.1
[1m[92m   Compiling[0m cfg-if v1.0.5
[1m[92m   Compiling[0m pkg-config v0.3.34
[1m[92m   Compiling[0m fs_extra v1.3.0
[1m[92m   Compiling[0m dunce v1.0.5
[1m[92m   Compiling[0m serde_core v1.0.230
[1m[92m   Compiling[0m itoa v1.0.19
[1m[92m   Compiling[0m hybrid-array v0.4.15
[1m[92m   Compiling[0m zmij v1.0.23
[1m[92m   Compiling[0m equivalent v1.0.3
[1m[92m   Compiling[0m serde_json v1.0.157
[1m[92m   Compiling[0m serde v1.0.230
[1m[92m   Compiling[0m hashbrown v0.17.2
[1m[92m   Compiling[0m crypto-common v0.2.2
[1m[92m   Compiling[0m block-buffer v0.12.2
[1m[92m   Compiling[0m jobserver v0.1.35
[1m[92m   Compiling[0m cc v1.13.0
[1m[92m   Compiling[0m inout v0.2.6
[1m[92m   Compiling[0m indexmap v2.14.2
[1m[92m   Compiling[0m digest v0.11.3
[1m[92m   Compiling[0m cipher v0.5.2
[1m[92m   Compiling[0m foldhash v0.2.0
[1m[92m   Compiling[0m cmake v0.1.58
[1m[92m   Compiling[0m aws-lc-rs v1.19.0
[1m[92m   Compiling[0m memchr v2.8.4
[1m[92m   Compiling[0m cpubits v0.1.1
[1m[92m   Compiling[0m httparse v1.10.1
[1m[92m   Compiling[0m zeroize v1.9.2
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
[1m[92m   Compiling[0m log v0.4.35
[1m[92m   Compiling[0m bytes v1.12.2
[1m[92m   Compiling[0m rustls v0.23.48
[1m[92m   Compiling[0m adler2 v2.0.1
[1m[92m   Compiling[0m nanobase v0.1.0 (/home/runner/work/mosql/mosql/nanobase)
[1m[92m   Compiling[0m mosql v0.1.0 (/home/runner/work/mosql/mosql/rust)
[1m[92m   Compiling[0m untrusted v0.9.0
[1m[92m   Compiling[0m http v1.6.0
[1m[92m   Compiling[0m miniz_oxide v0.9.1
[1m[92m   Compiling[0m argon2 v0.6.0
[1m[92m   Compiling[0m aes-gcm v0.11.1
[1m[92m   Compiling[0m scrypt v0.12.0
[1m[92m   Compiling[0m once_cell v1.21.4
[1m[92m   Compiling[0m http-compare v0.0.0 (/home/runner/work/mosql/mosql/rust/bench/compare/http)
[1m[92m   Compiling[0m base64 v0.23.1
[1m[92m   Compiling[0m subtle v2.6.1
[1m[92m   Compiling[0m flate2 v1.1.11
[1m[92m   Compiling[0m ureq-proto v0.7.2
[1m[92m   Compiling[0m webpki-roots v1.0.12
[1m[92m   Compiling[0m utf8-zero v0.8.1
[1m[92m   Compiling[0m percent-encoding v2.3.2
[1m[92m   Compiling[0m mosql-core v0.1.0 (/home/runner/work/mosql/mosql/mosql-core)
[1m[92m   Compiling[0m uflite v0.1.0 (/home/runner/work/mosql/mosql/uflite)
[1m[92m   Compiling[0m rustls-webpki v0.103.17
[1m[92m   Compiling[0m ureq v3.6.0
[1m[92m   Compiling[0m http-market v0.0.0 (/home/runner/work/mosql/mosql/rust/bench/compare/http-market)
[1m[33mwarning[0m[1m: unused import: `std::io::Read`[0m
 [1m[94m--> [0msrc/main.rs:9:5
  [1m[94m|[0m
[1m[94m9[0m [1m[94m|[0m use std::io::Read;
  [1m[94m|[0m     [1m[33m^^^^^^^^^^^^^[0m
  [1m[94m|[0m
  [1m[94m= [0m[1mnote[0m: `#[warn(unused_imports)]` (part of `#[warn(unused)]`) on by default

[1m[33mwarning[0m[1m: function `authority` is never used[0m
  [1m[94m--> [0msrc/main.rs:18:4
   [1m[94m|[0m
[1m[94m18[0m [1m[94m|[0m fn authority() -> Option<Vec<u8>> {
   [1m[94m|[0m    [1m[33m^^^^^^^^^[0m
   [1m[94m|[0m
   [1m[94m= [0m[1mnote[0m: `#[warn(dead_code)]` (part of `#[warn(unused)]`) on by default

[1m[33mwarning[0m: `http-market` (bin "http-market") generated 2 warnings (run `cargo fix --bin "http-market" -p http-market` to apply 1 suggestion)
[1m[92m    Finished[0m `release` profile [optimized] target(s) in 1m 05s

binary: 4888896 bytes

```
nanobase — the HTTP clients, measured
target      http://127.0.0.1:43793/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     4.21 ms     4.53 ms     4.81 ms     4.25 ms         235
nanobase CurlHttpClient (child process)  warm      300     4.14 ms     4.38 ms     4.65 ms     4.17 ms         240
nanobase PlainHttpClient (socket, close) cold      300    84.72 us   114.69 us   149.10 us    89.53 us       11151
nanobase PlainHttpClient (socket, close) warm      300    89.87 us   122.45 us   156.32 us    91.78 us       10886
hand-written client (socket, pooled)     cold      300    81.61 us   104.93 us   121.91 us    82.70 us       10847
hand-written client (socket, pooled)     warm        1    31.65 us    38.20 us    65.23 us    32.47 us       30754
libcurl in-process (nyquest-backend-curl shape) cold      300    96.33 us   132.93 us   144.52 us   101.84 us        8551
libcurl in-process (nyquest-backend-curl shape) warm        1    45.38 us    60.15 us    64.81 us    46.30 us       21578
ureq 3 (rustls)                          cold      300    86.62 us   113.38 us   140.01 us    89.50 us       10011
ureq 3 (rustls)                          warm        1    33.31 us    43.84 us    60.57 us    35.09 us       28433

conns is how many connections the server opened for that measurement.
```

```
listening
nanobase — the HTTP clients, measured
target      https://127.0.0.1:44651/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

nanobase PlainHttpClient (socket, close): no TLS in this client, skipped
hand-written client (socket, pooled): no TLS in this client, skipped
warning: ureq 3 (rustls) failed 600 of 600 requests; first: io: invalid peer certificate: UnknownIssuer
client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     8.29 ms     9.22 ms     9.40 ms     8.41 ms         119
nanobase CurlHttpClient (child process)  warm      300     8.11 ms     8.49 ms     8.67 ms     8.11 ms         123
libcurl in-process (nyquest-backend-curl shape) cold      300     1.93 ms     2.20 ms     2.38 ms     1.96 ms         490
libcurl in-process (nyquest-backend-curl shape) warm        1    87.69 us   114.24 us   196.72 us    98.69 us       10128
ureq 3 (rustls)                          cold        0        0 ns        0 ns        0 ns        0 ns        1399
ureq 3 (rustls)                          warm        0        0 ns        0 ns        0 ns        0 ns        1402

conns is how many connections the server opened for that measurement.
```

## reqwest

[1m[92m Downloading[0m crates ...
[1m[92m  Downloaded[0m cfg_aliases v0.2.2
[1m[92m  Downloaded[0m atomic-waker v1.1.2
[1m[92m  Downloaded[0m stable_deref_trait v1.2.1
[1m[92m  Downloaded[0m hyper-rustls v0.27.10
[1m[92m  Downloaded[0m bitflags v2.13.2
[1m[92m  Downloaded[0m chacha20 v0.10.2
[1m[92m  Downloaded[0m idna v1.1.0
[1m[92m  Downloaded[0m base64 v0.22.1
[1m[92m  Downloaded[0m slab v0.4.12
[1m[92m  Downloaded[0m icu_normalizer_data v2.4.0
[1m[92m  Downloaded[0m futures-task v0.3.34
[1m[92m  Downloaded[0m mio v1.2.5
[1m[92m  Downloaded[0m socket2 v0.6.5
[1m[92m  Downloaded[0m rand_pcg v0.10.3
[1m[92m  Downloaded[0m lru-slab v0.1.3
[1m[92m  Downloaded[0m yoke-derive v0.8.4
[1m[92m  Downloaded[0m sync_wrapper v1.0.3
[1m[92m  Downloaded[0m utf8_iter v1.1.0
[1m[92m  Downloaded[0m zerofrom v0.1.8
[1m[92m  Downloaded[0m http-body v1.1.0
[1m[92m  Downloaded[0m futures-sink v0.3.34
[1m[92m  Downloaded[0m tower-layer v0.3.3
[1m[92m  Downloaded[0m try-lock v0.2.5
[1m[92m  Downloaded[0m rand_core v0.10.1
[1m[92m  Downloaded[0m synstructure v0.14.0
[1m[92m  Downloaded[0m form_urlencoded v1.2.3
[1m[92m  Downloaded[0m want v0.3.2
[1m[92m  Downloaded[0m futures-io v0.3.34
[1m[92m  Downloaded[0m tower-service v0.3.3
[1m[92m  Downloaded[0m zerofrom-derive v0.1.8
[1m[92m  Downloaded[0m futures-core v0.3.34
[1m[92m  Downloaded[0m idna_adapter v1.2.2
[1m[92m  Downloaded[0m potential_utf v0.1.6
[1m[92m  Downloaded[0m serde_urlencoded v0.7.1
[1m[92m  Downloaded[0m utf_types v1.0.0
[1m[92m  Downloaded[0m zerovec-derive v0.11.7
[1m[92m  Downloaded[0m http-body-util v0.1.5
[1m[92m  Downloaded[0m rustc-hash v2.1.4
[1m[92m  Downloaded[0m thiserror v2.0.21
[1m[92m  Downloaded[0m thiserror-impl v2.0.21
[1m[92m  Downloaded[0m tinystr v0.8.5
[1m[92m  Downloaded[0m tokio-rustls v0.26.6
[1m[92m  Downloaded[0m unicode-ident v1.0.27
[1m[92m  Downloaded[0m writeable v0.6.4
[1m[92m  Downloaded[0m displaydoc v0.2.7
[1m[92m  Downloaded[0m futures-channel v0.3.34
[1m[92m  Downloaded[0m icu_provider v2.4.0
[1m[92m  Downloaded[0m litemap v0.8.3
[1m[92m  Downloaded[0m proc-macro2 v1.0.107
[1m[92m  Downloaded[0m quinn-udp v0.5.16
[1m[92m  Downloaded[0m quote v1.0.47
[1m[92m  Downloaded[0m ryu v1.0.23
[1m[92m  Downloaded[0m tinyvec v1.13.3
[1m[92m  Downloaded[0m tracing-core v0.1.36
[1m[92m  Downloaded[0m yoke v0.8.4
[1m[92m  Downloaded[0m icu_locale_core v2.4.0
[1m[92m  Downloaded[0m ipnet v2.12.3
[1m[92m  Downloaded[0m pin-project-lite v0.2.19
[1m[92m  Downloaded[0m smallvec v1.16.6
[1m[92m  Downloaded[0m getrandom v0.4.4
[1m[92m  Downloaded[0m url v2.5.9
[1m[92m  Downloaded[0m zerotrie v0.2.5
[1m[92m  Downloaded[0m quinn v0.11.12
[1m[92m  Downloaded[0m rand v0.10.4
[1m[92m  Downloaded[0m icu_collections v2.4.0
[1m[92m  Downloaded[0m tower v0.5.3
[1m[92m  Downloaded[0m zerovec v0.11.9
[1m[92m  Downloaded[0m hyper-util v0.1.21
[1m[92m  Downloaded[0m icu_properties v2.4.0
[1m[92m  Downloaded[0m reqwest v0.12.28
[1m[92m  Downloaded[0m tower-http v0.6.11
[1m[92m  Downloaded[0m futures-util v0.3.34
[1m[92m  Downloaded[0m hyper v1.13.1
[1m[92m  Downloaded[0m icu_properties_data v2.4.0
[1m[92m  Downloaded[0m quinn-proto v0.11.19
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
[1m[92m   Compiling[0m writeable v0.6.4
[1m[92m   Compiling[0m smallvec v1.16.6
[1m[92m   Compiling[0m utf_types v1.0.0
[1m[92m   Compiling[0m serde v1.0.230
[1m[92m   Compiling[0m litemap v0.8.3
[1m[92m   Compiling[0m utf8_iter v1.1.0
[1m[92m   Compiling[0m mio v1.2.5
[1m[92m   Compiling[0m socket2 v0.6.5
[1m[92m   Compiling[0m ring v0.17.14
[1m[92m   Compiling[0m icu_normalizer_data v2.4.0
[1m[92m   Compiling[0m httparse v1.10.1
[1m[92m   Compiling[0m icu_properties_data v2.4.0
[1m[92m   Compiling[0m tokio v1.54.1
[1m[92m   Compiling[0m synstructure v0.14.0
[1m[92m   Compiling[0m http v1.6.0
[1m[92m   Compiling[0m zerofrom-derive v0.1.8
[1m[92m   Compiling[0m zerofrom v0.1.8
[1m[92m   Compiling[0m yoke-derive v0.8.4
[1m[92m   Compiling[0m zerovec-derive v0.11.7
[1m[92m   Compiling[0m yoke v0.8.4
[1m[92m   Compiling[0m displaydoc v0.2.7
[1m[92m   Compiling[0m zerovec v0.11.9
[1m[92m   Compiling[0m zerotrie v0.2.5
[1m[92m   Compiling[0m once_cell v1.21.4
[1m[92m   Compiling[0m futures-sink v0.3.34
[1m[92m   Compiling[0m http-body v1.1.0
[1m[92m   Compiling[0m tinystr v0.8.5
[1m[92m   Compiling[0m icu_locale_core v2.4.0
[1m[92m   Compiling[0m potential_utf v0.1.6
[1m[92m   Compiling[0m icu_collections v2.4.0
[1m[92m   Compiling[0m getrandom v0.2.17
[1m[92m   Compiling[0m icu_provider v2.4.0
[1m[92m   Compiling[0m slab v0.4.12
[1m[92m   Compiling[0m futures-task v0.3.34
[1m[92m   Compiling[0m futures-io v0.3.34
[1m[92m   Compiling[0m serde_json v1.0.157
[1m[92m   Compiling[0m futures-util v0.3.34
[1m[92m   Compiling[0m icu_normalizer v2.4.0
[1m[92m   Compiling[0m icu_properties v2.4.0
[1m[92m   Compiling[0m tower-service v0.3.3
[1m[92m   Compiling[0m rustls v0.23.48
[1m[92m   Compiling[0m try-lock v0.2.5
[1m[92m   Compiling[0m mosql v0.1.0 (/home/runner/work/mosql/mosql/rust)
[1m[92m   Compiling[0m want v0.3.2
[1m[92m   Compiling[0m idna_adapter v1.2.2
[1m[92m   Compiling[0m form_urlencoded v1.2.3
[1m[92m   Compiling[0m tracing-core v0.1.36
[1m[92m   Compiling[0m atomic-waker v1.1.2
[1m[92m   Compiling[0m hyper v1.13.1
[1m[92m   Compiling[0m tracing v0.1.44
[1m[92m   Compiling[0m idna v1.1.0
[1m[92m   Compiling[0m rustls-webpki v0.103.17
[1m[92m   Compiling[0m futures-channel v0.3.34
[1m[92m   Compiling[0m sync_wrapper v1.0.3
[1m[92m   Compiling[0m tower-layer v0.3.3
[1m[92m   Compiling[0m base64 v0.23.1
[1m[92m   Compiling[0m ipnet v2.12.3
[1m[92m   Compiling[0m hyper-util v0.1.21
[1m[92m   Compiling[0m tower v0.5.3
[1m[92m   Compiling[0m url v2.5.9
[1m[92m   Compiling[0m ryu v1.0.23
[1m[92m   Compiling[0m bitflags v2.13.2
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
[1m[33mwarning[0m[1m: unused import: `std::io::Read`[0m
 [1m[94m--> [0msrc/main.rs:9:5
  [1m[94m|[0m
[1m[94m9[0m [1m[94m|[0m use std::io::Read;
  [1m[94m|[0m     [1m[33m^^^^^^^^^^^^^[0m
  [1m[94m|[0m
  [1m[94m= [0m[1mnote[0m: `#[warn(unused_imports)]` (part of `#[warn(unused)]`) on by default

[1m[33mwarning[0m[1m: variable does not need to be mutable[0m
  [1m[94m--> [0msrc/main.rs:66:21
   [1m[94m|[0m
[1m[94m66[0m [1m[94m|[0m                 let mut response = client.get(url).send().map_err(|e| e.to_string())?;
   [1m[94m|[0m                     [1m[94m----[0m[1m[33m^^^^^^^^[0m
   [1m[94m|[0m                     [1m[94m|[0m
   [1m[94m|[0m                     [1m[94mhelp: remove this `mut`[0m
   [1m[94m|[0m
   [1m[94m= [0m[1mnote[0m: `#[warn(unused_mut)]` (part of `#[warn(unused)]`) on by default

[1m[33mwarning[0m: `http-market` (bin "http-market") generated 2 warnings (run `cargo fix --bin "http-market" -p http-market` to apply 1 suggestion)
[1m[92m    Finished[0m `release` profile [optimized] target(s) in 52.58s

binary: 3547032 bytes

```
nanobase — the HTTP clients, measured
target      http://127.0.0.1:39871/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     4.12 ms     4.38 ms     4.68 ms     4.16 ms         241
nanobase CurlHttpClient (child process)  warm      300     4.15 ms     4.52 ms     4.73 ms     4.18 ms         239
nanobase PlainHttpClient (socket, close) cold      300    93.75 us   126.88 us   144.96 us    95.43 us       10465
nanobase PlainHttpClient (socket, close) warm      300    92.96 us   121.69 us   157.93 us    94.98 us       10521
hand-written client (socket, pooled)     cold      300    81.51 us   116.63 us   156.42 us    85.44 us       10272
hand-written client (socket, pooled)     warm        1    31.81 us    34.90 us    66.01 us    32.53 us       30703
libcurl in-process (nyquest-backend-curl shape) cold      300    99.51 us   144.39 us   161.72 us   106.59 us        8171
libcurl in-process (nyquest-backend-curl shape) warm        1    47.05 us    62.22 us    86.91 us    49.68 us       20110
reqwest 0.12 blocking (rustls)           cold      300   146.63 us   191.32 us   207.10 us   152.22 us        3577
reqwest 0.12 blocking (rustls)           warm        1    67.46 us    81.40 us    96.90 us    68.72 us       14544

conns is how many connections the server opened for that measurement.
```

```
listening
nanobase — the HTTP clients, measured
target      https://127.0.0.1:35183/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

nanobase PlainHttpClient (socket, close): no TLS in this client, skipped
hand-written client (socket, pooled): no TLS in this client, skipped
client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     8.04 ms     8.32 ms     8.45 ms     8.04 ms         124
nanobase CurlHttpClient (child process)  warm      300     8.04 ms     8.49 ms     8.89 ms     8.07 ms         124
libcurl in-process (nyquest-backend-curl shape) cold      300     1.89 ms     2.03 ms     2.22 ms     1.91 ms         502
libcurl in-process (nyquest-backend-curl shape) warm        1    87.12 us   102.27 us   118.74 us    94.97 us       10524
reqwest 0.12 blocking (rustls)           cold      300     1.85 ms     1.93 ms     2.15 ms     1.86 ms         483
reqwest 0.12 blocking (rustls)           warm        1   153.21 us   185.81 us   206.08 us   159.22 us        6279

conns is how many connections the server opened for that measurement.
```

## nyquest

[1m[92m Downloading[0m crates ...
[1m[92m  Downloaded[0m cookie_store v0.22.1
[1m[92m  Downloaded[0m document-features v0.2.12
[1m[92m  Downloaded[0m foreign-types v0.3.2
[1m[92m  Downloaded[0m deranged v0.5.9
[1m[92m  Downloaded[0m syn v2.0.119
[1m[92m  Downloaded[0m cookie v0.18.3
[1m[92m  Downloaded[0m openssl-probe v0.2.2
[1m[92m  Downloaded[0m psl-types v2.0.11
[1m[92m  Downloaded[0m foreign-types-shared v0.1.1
[1m[92m  Downloaded[0m openssl-macros v0.1.1
[1m[92m  Downloaded[0m time-core v0.1.9
[1m[92m  Downloaded[0m hyper-tls v0.6.0
[1m[92m  Downloaded[0m num-conv v0.2.2
[1m[92m  Downloaded[0m powerfmt v0.2.1
[1m[92m  Downloaded[0m futures-executor v0.3.34
[1m[92m  Downloaded[0m tokio-native-tls v0.3.1
[1m[92m  Downloaded[0m native-tls v0.2.18
[1m[92m  Downloaded[0m version_check v0.9.5
[1m[92m  Downloaded[0m time-macros v0.2.32
[1m[92m  Downloaded[0m futures v0.3.34
[1m[92m  Downloaded[0m futures-macro v0.3.34
[1m[92m  Downloaded[0m litrs v1.1.0
[1m[92m  Downloaded[0m openssl-sys v0.9.118
[1m[92m  Downloaded[0m serde_derive v1.0.230
[1m[92m  Downloaded[0m publicsuffix v2.3.0
[1m[92m  Downloaded[0m tokio-util v0.7.20
[1m[92m  Downloaded[0m vcpkg v0.2.15
[1m[92m  Downloaded[0m openssl v0.10.82
[1m[92m  Downloaded[0m time v0.3.55
[1m[92m  Downloaded[0m nyquest v0.4.0
[1m[92m  Downloaded[0m nyquest-interface v0.4.0
[1m[92m  Downloaded[0m nyquest-backend-reqwest v0.2.1
[1m[92m   Compiling[0m syn v3.0.10
[1m[92m   Compiling[0m vcpkg v0.2.15
[1m[92m   Compiling[0m futures-sink v0.3.34
[1m[92m   Compiling[0m serde_json v1.0.157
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
[1m[92m   Compiling[0m native-tls v0.2.18
[1m[92m   Compiling[0m openssl-macros v0.1.1
[1m[92m   Compiling[0m version_check v0.9.5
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
[1m[92m   Compiling[0m thiserror v2.0.21
[1m[92m   Compiling[0m futures-util v0.3.34
[1m[92m   Compiling[0m icu_provider v2.4.0
[1m[92m   Compiling[0m icu_properties v2.4.0
[1m[92m   Compiling[0m icu_normalizer v2.4.0
[1m[92m   Compiling[0m openssl-probe v0.2.2
[1m[92m   Compiling[0m powerfmt v0.2.1
[1m[92m   Compiling[0m idna_adapter v1.2.2
[1m[92m   Compiling[0m idna v1.1.0
[1m[92m   Compiling[0m deranged v0.5.9
[1m[92m   Compiling[0m url v2.5.9
[1m[92m   Compiling[0m hyper v1.13.1
[1m[92m   Compiling[0m time v0.3.55
[1m[92m   Compiling[0m thiserror-impl v2.0.21
[1m[92m   Compiling[0m mosql v0.1.0 (/home/runner/work/mosql/mosql/rust)
[1m[92m   Compiling[0m litrs v1.1.0
[1m[92m   Compiling[0m psl-types v2.0.11
[1m[92m   Compiling[0m publicsuffix v2.3.0
[1m[92m   Compiling[0m hyper-util v0.1.21
[1m[92m   Compiling[0m document-features v0.2.12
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
[1m[91merror[E0277][0m[1m: the trait bound `ReqwestBackend: nyquest_interface::register::__priv::RegisterBackend` is not satisfied[0m
  [1m[94m--> [0m/home/runner/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/nyquest-backend-reqwest-0.2.1/src/lib.rs:42:41
   [1m[94m|[0m
[1m[94m42[0m [1m[94m|[0m     nyquest_interface::register_backend(ReqwestBackend);
   [1m[94m|[0m     [1m[94m-----------------------------------[0m [1m[91m^^^^^^^^^^^^^^[0m [1m[91munsatisfied trait bound[0m
   [1m[94m|[0m     [1m[94m|[0m
   [1m[94m|[0m     [1m[94mrequired by a bound introduced by this call[0m
   [1m[94m|[0m
[1m[96mhelp[0m: the trait `BlockingBackend` is not implemented for `ReqwestBackend`
  [1m[94m--> [0m/home/runner/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/nyquest-backend-reqwest-0.2.1/src/lib.rs:38:1
   [1m[94m|[0m
[1m[94m38[0m [1m[94m|[0m pub struct ReqwestBackend;
   [1m[94m|[0m [1m[96m^^^^^^^^^^^^^^^^^^^^^^^^^[0m
   [1m[94m= [0m[1mnote[0m: required for `ReqwestBackend` to implement `AnyBlockingBackend`
   [1m[94m= [0m[1mnote[0m: required for `ReqwestBackend` to implement `nyquest_interface::register::__priv::MaybeBlocking`
   [1m[94m= [0m[1mnote[0m: required for `ReqwestBackend` to implement `nyquest_interface::register::__priv::RegisterBackend`
[1m[92mnote[0m: required by a bound in `register_backend`
  [1m[94m--> [0m/home/runner/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/nyquest-interface-0.4.0/src/register.rs:73:39
   [1m[94m|[0m
[1m[94m73[0m [1m[94m|[0m pub fn register_backend(backend: impl RegisterBackend + Send + Sync + 'static) {
   [1m[94m|[0m                                       [1m[92m^^^^^^^^^^^^^^^[0m [1m[92mrequired by this bound in `register_backend`[0m

[1mFor more information about this error, try `rustc --explain E0277`.[0m
[1m[91merror[0m: could not compile `nyquest-backend-reqwest` (lib) due to 1 previous error
[1m[33mwarning[0m: build failed, waiting for other jobs to finish...
the build failed

## attohttpc

[1m[92m Downloading[0m crates ...
[1m[92m  Downloaded[0m attohttpc v0.30.1
[1m[92m   Compiling[0m smallvec v1.16.6
[1m[92m   Compiling[0m percent-encoding v2.3.2
[1m[92m   Compiling[0m rustls v0.23.48
[1m[92m   Compiling[0m form_urlencoded v1.2.3
[1m[92m   Compiling[0m icu_normalizer v2.4.0
[1m[92m   Compiling[0m idna_adapter v1.2.2
[1m[92m   Compiling[0m idna v1.1.0
[1m[92m   Compiling[0m url v2.5.9
[1m[92m   Compiling[0m attohttpc v0.30.1
[1m[92m   Compiling[0m http-market v0.0.0 (/home/runner/work/mosql/mosql/rust/bench/compare/http-market)
[1m[91merror[E0599][0m[1m: no method named `into_reader` found for struct `Response` in the current scope[0m
  [1m[94m--> [0msrc/main.rs:86:22
   [1m[94m|[0m
[1m[94m85[0m [1m[94m|[0m                 response
[1m[94m86[0m [1m[94m|[0m                     .into_reader()
   [1m[94m|[0m                      [1m[91m^^^^^^^^^^^[0m
   [1m[94m|[0m
[1m[96mhelp[0m: there is a method `into_raw` with a similar name
   [1m[94m|[0m
[1m[94m86[0m [91m- [0m                    .[91minto_reader[0m()
[1m[94m86[0m [92m+ [0m                    .[92minto_raw[0m()
   [1m[94m|[0m

[1mFor more information about this error, try `rustc --explain E0599`.[0m
[1m[91merror[0m: could not compile `http-market` (bin "http-market") due to 1 previous error
the build failed

## minreq

[1m[92m Downloading[0m crates ...
[1m[92m  Downloaded[0m sct v0.7.1
[1m[92m  Downloaded[0m minreq v2.14.1
[1m[92m  Downloaded[0m rustls-webpki v0.101.7
[1m[92m  Downloaded[0m webpki-roots v0.25.4
[1m[92m  Downloaded[0m rustls v0.21.12
[1m[92m   Compiling[0m libc v0.2.191
[1m[92m   Compiling[0m rustls v0.21.12
[1m[92m   Compiling[0m webpki-roots v0.25.4
[1m[92m   Compiling[0m getrandom v0.2.17
[1m[92m   Compiling[0m ring v0.17.14
[1m[92m   Compiling[0m sct v0.7.1
[1m[92m   Compiling[0m rustls-webpki v0.101.7
[1m[92m   Compiling[0m minreq v2.14.1
[1m[92m   Compiling[0m http-market v0.0.0 (/home/runner/work/mosql/mosql/rust/bench/compare/http-market)
[1m[33mwarning[0m[1m: unused import: `std::io::Read`[0m
 [1m[94m--> [0msrc/main.rs:9:5
  [1m[94m|[0m
[1m[94m9[0m [1m[94m|[0m use std::io::Read;
  [1m[94m|[0m     [1m[33m^^^^^^^^^^^^^[0m
  [1m[94m|[0m
  [1m[94m= [0m[1mnote[0m: `#[warn(unused_imports)]` (part of `#[warn(unused)]`) on by default

[1m[91merror[E0599][0m[1m: no method named `map_err` found for struct `minreq::Request` in the current scope[0m
  [1m[94m--> [0msrc/main.rs:93:49
   [1m[94m|[0m
[1m[94m93[0m [1m[94m|[0m                 let response = minreq::get(url).map_err(|e| e.to_string())?;
   [1m[94m|[0m                                                 [1m[91m^^^^^^^[0m [1m[91mmethod not found in `minreq::Request`[0m

[1mFor more information about this error, try `rustc --explain E0599`.[0m
[1m[33mwarning[0m: `http-market` (bin "http-market") generated 1 warning
[1m[91merror[0m: could not compile `http-market` (bin "http-market") due to 1 previous error; 1 warning emitted
the build failed
