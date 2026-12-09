## The clients this repository ships, over plain HTTP

```
nanobase — the HTTP clients, measured
target      http://127.0.0.1:36123/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     3.19 ms     3.27 ms     3.49 ms     3.19 ms         313
nanobase CurlHttpClient (child process)  warm      300     3.19 ms     3.37 ms     3.55 ms     3.20 ms         312
nanobase PlainHttpClient (socket, close) cold      300    66.63 us    87.34 us   102.07 us    69.58 us       14356
nanobase PlainHttpClient (socket, close) warm      300    66.38 us    81.60 us   103.94 us    69.38 us       14404
hand-written client (socket, pooled)     cold      300    62.59 us    75.72 us    84.88 us    58.01 us       15001
hand-written client (socket, pooled)     warm        1    33.59 us    43.26 us    51.23 us    34.13 us       29203
libcurl in-process (nyquest-backend-curl shape) cold      300    73.51 us    91.17 us   108.18 us    75.54 us       11760
libcurl in-process (nyquest-backend-curl shape) warm        1    13.55 us    16.30 us    27.17 us    14.34 us       69578

conns is how many connections the server opened for that measurement.
```

## The clients this repository ships, over TLS

```
listening
nanobase — the HTTP clients, measured
target      https://127.0.0.1:38297/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

nanobase PlainHttpClient (socket, close): no TLS in this client, skipped
hand-written client (socket, pooled): no TLS in this client, skipped
client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     5.89 ms     6.32 ms     6.39 ms     5.96 ms         168
nanobase CurlHttpClient (child process)  warm      300     5.85 ms     6.19 ms     6.45 ms     5.89 ms         170
libcurl in-process (nyquest-backend-curl shape) cold      300     1.44 ms     1.54 ms     1.69 ms     1.46 ms         660
libcurl in-process (nyquest-backend-curl shape) warm        1    68.07 us    86.31 us    93.48 us    74.55 us       13408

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
[1m[92m  Downloaded[0m pkg-config v0.3.34
[1m[92m  Downloaded[0m jobserver v0.1.35
[1m[92m  Downloaded[0m percent-encoding v2.3.2
[1m[92m  Downloaded[0m adler2 v2.0.1
[1m[92m  Downloaded[0m bytes v1.12.2
[1m[92m  Downloaded[0m untrusted v0.9.0
[1m[92m  Downloaded[0m dunce v1.0.5
[1m[92m  Downloaded[0m subtle v2.6.1
[1m[92m  Downloaded[0m fs_extra v1.3.0
[1m[92m  Downloaded[0m cmake v0.1.58
[1m[92m  Downloaded[0m utf8-zero v0.8.1
[1m[92m  Downloaded[0m shlex v2.0.1
[1m[92m  Downloaded[0m simd-adler32 v0.3.10
[1m[92m  Downloaded[0m find-msvc-tools v0.1.17
[1m[92m  Downloaded[0m zeroize v1.9.2
[1m[92m  Downloaded[0m getrandom v0.2.17
[1m[92m  Downloaded[0m crc32fast v1.5.6
[1m[92m  Downloaded[0m log v0.4.35
[1m[92m  Downloaded[0m once_cell v1.21.4
[1m[92m  Downloaded[0m rustls-pki-types v1.16.0
[1m[92m  Downloaded[0m miniz_oxide v0.9.1
[1m[92m  Downloaded[0m flate2 v1.1.11
[1m[92m  Downloaded[0m ureq-proto v0.7.2
[1m[92m  Downloaded[0m base64 v0.23.1
[1m[92m  Downloaded[0m rustls-webpki v0.103.17
[1m[92m  Downloaded[0m http v1.6.0
[1m[92m  Downloaded[0m ureq v3.6.0
[1m[92m  Downloaded[0m webpki-roots v1.0.12
[1m[92m  Downloaded[0m zlib-rs v0.6.9
[1m[92m  Downloaded[0m aws-lc-rs v1.19.0
[1m[92m  Downloaded[0m rustls v0.23.48
[1m[92m  Downloaded[0m libc v0.2.191
[1m[92m  Downloaded[0m ring v0.17.14
[1m[92m  Downloaded[0m cc v1.13.0
[1m[92m  Downloaded[0m aws-lc-sys v0.47.0
[1m[92m   Compiling[0m typenum v1.20.1
[1m[92m   Compiling[0m cmov v0.5.4
[1m[92m   Compiling[0m libc v0.2.191
[1m[92m   Compiling[0m shlex v2.0.1
[1m[92m   Compiling[0m find-msvc-tools v0.1.17
[1m[92m   Compiling[0m ctutils v0.4.9
[1m[92m   Compiling[0m cpufeatures v0.3.1
[1m[92m   Compiling[0m itoa v1.0.19
[1m[92m   Compiling[0m serde_core v1.0.230
[1m[92m   Compiling[0m cfg-if v1.0.5
[1m[92m   Compiling[0m dunce v1.0.5
[1m[92m   Compiling[0m fs_extra v1.3.0
[1m[92m   Compiling[0m pkg-config v0.3.34
[1m[92m   Compiling[0m hybrid-array v0.4.15
[1m[92m   Compiling[0m zmij v1.0.23
[1m[92m   Compiling[0m hashbrown v0.17.2
[1m[92m   Compiling[0m crypto-common v0.2.2
[1m[92m   Compiling[0m block-buffer v0.12.2
[1m[92m   Compiling[0m jobserver v0.1.35
[1m[92m   Compiling[0m inout v0.2.6
[1m[92m   Compiling[0m serde v1.0.230
[1m[92m   Compiling[0m cc v1.13.0
[1m[92m   Compiling[0m digest v0.11.3
[1m[92m   Compiling[0m cipher v0.5.2
[1m[92m   Compiling[0m equivalent v1.0.3
[1m[92m   Compiling[0m serde_json v1.0.157
[1m[92m   Compiling[0m indexmap v2.14.2
[1m[92m   Compiling[0m zeroize v1.9.2
[1m[92m   Compiling[0m cpubits v0.1.1
[1m[92m   Compiling[0m aws-lc-rs v1.19.0
[1m[92m   Compiling[0m httparse v1.10.1
[1m[92m   Compiling[0m cmake v0.1.58
[1m[92m   Compiling[0m foldhash v0.2.0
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
[1m[92m   Compiling[0m bytes v1.12.2
[1m[92m   Compiling[0m simd-adler32 v0.3.10
[1m[92m   Compiling[0m untrusted v0.9.0
[1m[92m   Compiling[0m base64ct v1.8.3
[1m[92m   Compiling[0m log v0.4.35
[1m[92m   Compiling[0m nanobase v0.1.0 (/home/runner/work/mosql/mosql/nanobase)
[1m[92m   Compiling[0m adler2 v2.0.1
[1m[92m   Compiling[0m rustls v0.23.48
[1m[92m   Compiling[0m miniz_oxide v0.9.1
[1m[92m   Compiling[0m argon2 v0.6.0
[1m[92m   Compiling[0m mosql v0.1.0 (/home/runner/work/mosql/mosql/rust)
[1m[92m   Compiling[0m http v1.6.0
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
[1m[92m    Finished[0m `release` profile [optimized] target(s) in 57.32s

binary: 4899152 bytes
base: 623200 bytes

```
nanobase — the HTTP clients, measured
target      http://127.0.0.1:38205/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     3.18 ms     3.26 ms     3.57 ms     3.19 ms         313
nanobase CurlHttpClient (child process)  warm      300     3.20 ms     3.42 ms     3.57 ms     3.22 ms         311
nanobase PlainHttpClient (socket, close) cold      300    67.60 us    85.05 us   107.48 us    70.90 us       14088
nanobase PlainHttpClient (socket, close) warm      300    66.72 us    80.38 us   102.20 us    68.77 us       14532
hand-written client (socket, pooled)     cold      300    59.12 us    74.35 us   102.10 us    56.16 us       15445
hand-written client (socket, pooled)     warm        1    11.40 us    19.41 us    26.03 us    11.38 us       87590
libcurl in-process (nyquest-backend-curl shape) cold      300    72.48 us   100.05 us   131.08 us    75.70 us       11643
libcurl in-process (nyquest-backend-curl shape) warm        1    39.49 us    52.00 us    65.03 us    40.43 us       24709
ureq 3 (rustls)                          cold      300    65.81 us    86.46 us   118.04 us    66.73 us       13688
ureq 3 (rustls)                          warm        1    36.42 us    47.05 us    59.50 us    37.25 us       26806

conns is how many connections the server opened for that measurement.
```

```
listening
nanobase — the HTTP clients, measured
target      https://127.0.0.1:42451/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

nanobase PlainHttpClient (socket, close): no TLS in this client, skipped
hand-written client (socket, pooled): no TLS in this client, skipped
client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     5.89 ms     6.45 ms     6.58 ms     5.97 ms         168
nanobase CurlHttpClient (child process)  warm      300     5.90 ms     6.40 ms     6.45 ms     5.98 ms         167
libcurl in-process (nyquest-backend-curl shape) cold      300     1.44 ms     1.54 ms     1.70 ms     1.46 ms         659
libcurl in-process (nyquest-backend-curl shape) warm        1    68.09 us    84.86 us    94.15 us    74.67 us       13384
ureq 3 (rustls)                          cold      300     1.08 ms     1.16 ms     1.31 ms     1.09 ms         879
ureq 3 (rustls)                          warm        1    59.22 us    87.64 us    97.86 us    67.48 us       14806

conns is how many connections the server opened for that measurement.
```

## reqwest

[1m[92m Downloading[0m crates ...
[1m[92m  Downloaded[0m idna_adapter v1.2.2
[1m[92m  Downloaded[0m chacha20 v0.10.2
[1m[92m  Downloaded[0m zerofrom v0.1.8
[1m[92m  Downloaded[0m futures-io v0.3.34
[1m[92m  Downloaded[0m utf8_iter v1.1.0
[1m[92m  Downloaded[0m futures-sink v0.3.34
[1m[92m  Downloaded[0m http-body v1.1.0
[1m[92m  Downloaded[0m atomic-waker v1.1.2
[1m[92m  Downloaded[0m cfg_aliases v0.2.2
[1m[92m  Downloaded[0m futures-task v0.3.34
[1m[92m  Downloaded[0m writeable v0.6.4
[1m[92m  Downloaded[0m displaydoc v0.2.7
[1m[92m  Downloaded[0m hyper-util v0.1.21
[1m[92m  Downloaded[0m litemap v0.8.3
[1m[92m  Downloaded[0m http-body-util v0.1.5
[1m[92m  Downloaded[0m form_urlencoded v1.2.3
[1m[92m  Downloaded[0m bitflags v2.13.2
[1m[92m  Downloaded[0m futures-core v0.3.34
[1m[92m  Downloaded[0m sync_wrapper v1.0.3
[1m[92m  Downloaded[0m thiserror-impl v2.0.21
[1m[92m  Downloaded[0m hyper-rustls v0.27.10
[1m[92m  Downloaded[0m rustc-hash v2.1.4
[1m[92m  Downloaded[0m zerofrom-derive v0.1.8
[1m[92m  Downloaded[0m potential_utf v0.1.6
[1m[92m  Downloaded[0m ipnet v2.12.3
[1m[92m  Downloaded[0m futures-channel v0.3.34
[1m[92m  Downloaded[0m rand_core v0.10.1
[1m[92m  Downloaded[0m try-lock v0.2.5
[1m[92m  Downloaded[0m tower-service v0.3.3
[1m[92m  Downloaded[0m icu_provider v2.4.0
[1m[92m  Downloaded[0m quote v1.0.47
[1m[92m  Downloaded[0m rand_pcg v0.10.3
[1m[92m  Downloaded[0m serde_urlencoded v0.7.1
[1m[92m  Downloaded[0m tinystr v0.8.5
[1m[92m  Downloaded[0m slab v0.4.12
[1m[92m  Downloaded[0m socket2 v0.6.5
[1m[92m  Downloaded[0m synstructure v0.14.0
[1m[92m  Downloaded[0m stable_deref_trait v1.2.1
[1m[92m  Downloaded[0m utf_types v1.0.0
[1m[92m  Downloaded[0m yoke-derive v0.8.4
[1m[92m  Downloaded[0m lru-slab v0.1.3
[1m[92m  Downloaded[0m want v0.3.2
[1m[92m  Downloaded[0m smallvec v1.16.6
[1m[92m  Downloaded[0m thiserror v2.0.21
[1m[92m  Downloaded[0m yoke v0.8.4
[1m[92m  Downloaded[0m base64 v0.22.1
[1m[92m  Downloaded[0m unicode-ident v1.0.27
[1m[92m  Downloaded[0m proc-macro2 v1.0.107
[1m[92m  Downloaded[0m getrandom v0.4.4
[1m[92m  Downloaded[0m tower-layer v0.3.3
[1m[92m  Downloaded[0m icu_collections v2.4.0
[1m[92m  Downloaded[0m tokio-rustls v0.26.6
[1m[92m  Downloaded[0m tracing-core v0.1.36
[1m[92m  Downloaded[0m zerovec-derive v0.11.7
[1m[92m  Downloaded[0m icu_normalizer_data v2.4.0
[1m[92m  Downloaded[0m quinn-udp v0.5.16
[1m[92m  Downloaded[0m ryu v1.0.23
[1m[92m  Downloaded[0m tinyvec v1.13.3
[1m[92m  Downloaded[0m icu_locale_core v2.4.0
[1m[92m  Downloaded[0m url v2.5.9
[1m[92m  Downloaded[0m pin-project-lite v0.2.19
[1m[92m  Downloaded[0m mio v1.2.5
[1m[92m  Downloaded[0m quinn v0.11.12
[1m[92m  Downloaded[0m zerotrie v0.2.5
[1m[92m  Downloaded[0m icu_properties v2.4.0
[1m[92m  Downloaded[0m rand v0.10.4
[1m[92m  Downloaded[0m idna v1.1.0
[1m[92m  Downloaded[0m zerovec v0.11.9
[1m[92m  Downloaded[0m futures-util v0.3.34
[1m[92m  Downloaded[0m tower v0.5.3
[1m[92m  Downloaded[0m icu_properties_data v2.4.0
[1m[92m  Downloaded[0m tower-http v0.6.11
[1m[92m  Downloaded[0m hyper v1.13.1
[1m[92m  Downloaded[0m reqwest v0.12.28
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
[1m[92m   Compiling[0m litemap v0.8.3
[1m[92m   Compiling[0m serde v1.0.230
[1m[92m   Compiling[0m syn v3.0.10
[1m[92m   Compiling[0m writeable v0.6.4
[1m[92m   Compiling[0m smallvec v1.16.6
[1m[92m   Compiling[0m utf_types v1.0.0
[1m[92m   Compiling[0m mio v1.2.5
[1m[92m   Compiling[0m utf8_iter v1.1.0
[1m[92m   Compiling[0m socket2 v0.6.5
[1m[92m   Compiling[0m ring v0.17.14
[1m[92m   Compiling[0m icu_properties_data v2.4.0
[1m[92m   Compiling[0m httparse v1.10.1
[1m[92m   Compiling[0m icu_normalizer_data v2.4.0
[1m[92m   Compiling[0m tokio v1.54.1
[1m[92m   Compiling[0m http v1.6.0
[1m[92m   Compiling[0m synstructure v0.14.0
[1m[92m   Compiling[0m zerovec-derive v0.11.7
[1m[92m   Compiling[0m zerofrom-derive v0.1.8
[1m[92m   Compiling[0m zerofrom v0.1.8
[1m[92m   Compiling[0m yoke-derive v0.8.4
[1m[92m   Compiling[0m displaydoc v0.2.7
[1m[92m   Compiling[0m futures-sink v0.3.34
[1m[92m   Compiling[0m once_cell v1.21.4
[1m[92m   Compiling[0m yoke v0.8.4
[1m[92m   Compiling[0m zerovec v0.11.9
[1m[92m   Compiling[0m zerotrie v0.2.5
[1m[92m   Compiling[0m http-body v1.1.0
[1m[92m   Compiling[0m tinystr v0.8.5
[1m[92m   Compiling[0m potential_utf v0.1.6
[1m[92m   Compiling[0m icu_locale_core v2.4.0
[1m[92m   Compiling[0m icu_collections v2.4.0
[1m[92m   Compiling[0m getrandom v0.2.17
[1m[92m   Compiling[0m futures-io v0.3.34
[1m[92m   Compiling[0m slab v0.4.12
[1m[92m   Compiling[0m icu_provider v2.4.0
[1m[92m   Compiling[0m futures-task v0.3.34
[1m[92m   Compiling[0m futures-util v0.3.34
[1m[92m   Compiling[0m icu_properties v2.4.0
[1m[92m   Compiling[0m icu_normalizer v2.4.0
[1m[92m   Compiling[0m serde_json v1.0.157
[1m[92m   Compiling[0m try-lock v0.2.5
[1m[92m   Compiling[0m tower-service v0.3.3
[1m[92m   Compiling[0m rustls v0.23.48
[1m[92m   Compiling[0m want v0.3.2
[1m[92m   Compiling[0m idna_adapter v1.2.2
[1m[92m   Compiling[0m tracing-core v0.1.36
[1m[92m   Compiling[0m form_urlencoded v1.2.3
[1m[92m   Compiling[0m atomic-waker v1.1.2
[1m[92m   Compiling[0m tracing v0.1.44
[1m[92m   Compiling[0m hyper v1.13.1
[1m[92m   Compiling[0m idna v1.1.0
[1m[92m   Compiling[0m mosql v0.1.0 (/home/runner/work/mosql/mosql/rust)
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
[1m[92m    Finished[0m `release` profile [optimized] target(s) in 39.09s

binary: 3547032 bytes
base: 623200 bytes

```
nanobase — the HTTP clients, measured
target      http://127.0.0.1:42629/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     3.20 ms     3.26 ms     3.39 ms     3.21 ms         312
nanobase CurlHttpClient (child process)  warm      300     3.18 ms     3.27 ms     3.46 ms     3.19 ms         313
nanobase PlainHttpClient (socket, close) cold      300    66.42 us    78.10 us   102.59 us    68.77 us       14528
nanobase PlainHttpClient (socket, close) warm      300    66.00 us    84.92 us   106.94 us    68.64 us       14555
hand-written client (socket, pooled)     cold      300    60.46 us    81.35 us   110.21 us    57.72 us       15106
hand-written client (socket, pooled)     warm        1    33.24 us    42.44 us    46.81 us    33.98 us       29328
libcurl in-process (nyquest-backend-curl shape) cold      300    72.87 us   102.81 us   132.06 us    76.31 us       11599
libcurl in-process (nyquest-backend-curl shape) warm        1    39.45 us    47.55 us    55.87 us    40.50 us       24652
reqwest 0.12 blocking (rustls)           cold      300   122.63 us   154.84 us   193.72 us   118.36 us        4597
reqwest 0.12 blocking (rustls)           warm        1    70.38 us    83.38 us    87.81 us    71.58 us       13961

conns is how many connections the server opened for that measurement.
```

```
listening
nanobase — the HTTP clients, measured
target      https://127.0.0.1:45385/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

nanobase PlainHttpClient (socket, close): no TLS in this client, skipped
hand-written client (socket, pooled): no TLS in this client, skipped
client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     5.88 ms     6.24 ms     6.33 ms     5.93 ms         169
nanobase CurlHttpClient (child process)  warm      300     6.00 ms     6.11 ms     6.30 ms     6.00 ms         167
libcurl in-process (nyquest-backend-curl shape) cold      300     1.45 ms     1.53 ms     1.69 ms     1.46 ms         659
libcurl in-process (nyquest-backend-curl shape) warm        1    68.10 us    85.59 us    97.96 us    74.60 us       13399
reqwest 0.12 blocking (rustls)           cold      300     1.36 ms     1.43 ms     1.64 ms     1.37 ms         658
reqwest 0.12 blocking (rustls)           warm        1    99.92 us   121.78 us   129.69 us   107.49 us        9298

conns is how many connections the server opened for that measurement.
```

## nyquest

[1m[92m Downloading[0m crates ...
[1m[92m  Downloaded[0m openssl-sys v0.9.118
[1m[92m  Downloaded[0m nyquest v0.4.0
[1m[92m  Downloaded[0m futures-macro v0.3.34
[1m[92m  Downloaded[0m powerfmt v0.2.1
[1m[92m  Downloaded[0m hyper-tls v0.6.0
[1m[92m  Downloaded[0m openssl-probe v0.2.2
[1m[92m  Downloaded[0m litrs v1.1.0
[1m[92m  Downloaded[0m nyquest-interface v0.4.0
[1m[92m  Downloaded[0m cookie_store v0.22.1
[1m[92m  Downloaded[0m psl-types v2.0.11
[1m[92m  Downloaded[0m cookie v0.18.3
[1m[92m  Downloaded[0m foreign-types v0.3.2
[1m[92m  Downloaded[0m foreign-types-shared v0.1.1
[1m[92m  Downloaded[0m futures-executor v0.3.34
[1m[92m  Downloaded[0m serde_derive v1.0.230
[1m[92m  Downloaded[0m num-conv v0.2.2
[1m[92m  Downloaded[0m publicsuffix v2.3.0
[1m[92m  Downloaded[0m openssl-macros v0.1.1
[1m[92m  Downloaded[0m tokio-native-tls v0.3.1
[1m[92m  Downloaded[0m deranged v0.5.9
[1m[92m  Downloaded[0m time v0.3.55
[1m[92m  Downloaded[0m tokio-util v0.7.20
[1m[92m  Downloaded[0m time-macros v0.2.32
[1m[92m  Downloaded[0m vcpkg v0.2.15
[1m[92m  Downloaded[0m native-tls v0.2.18
[1m[92m  Downloaded[0m syn v2.0.119
[1m[92m  Downloaded[0m futures v0.3.34
[1m[92m  Downloaded[0m version_check v0.9.5
[1m[92m  Downloaded[0m document-features v0.2.12
[1m[92m  Downloaded[0m openssl v0.10.82
[1m[92m  Downloaded[0m nyquest-backend-reqwest v0.2.1
[1m[92m  Downloaded[0m time-core v0.1.9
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
[1m[92m   Compiling[0m native-tls v0.2.18
[1m[92m   Compiling[0m time-core v0.1.9
[1m[92m   Compiling[0m num-conv v0.2.2
[1m[92m   Compiling[0m openssl-macros v0.1.1
[1m[92m   Compiling[0m version_check v0.9.5
[1m[92m   Compiling[0m cookie v0.18.3
[1m[92m   Compiling[0m zerofrom-derive v0.1.8
[1m[92m   Compiling[0m yoke-derive v0.8.4
[1m[92m   Compiling[0m zerovec-derive v0.11.7
[1m[92m   Compiling[0m zerofrom v0.1.8
[1m[92m   Compiling[0m yoke v0.8.4
[1m[92m   Compiling[0m displaydoc v0.2.7
[1m[92m   Compiling[0m zerovec v0.11.9
[1m[92m   Compiling[0m zerotrie v0.2.5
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
[1m[92m   Compiling[0m thiserror v2.0.21
[1m[92m   Compiling[0m openssl-probe v0.2.2
[1m[92m   Compiling[0m powerfmt v0.2.1
[1m[92m   Compiling[0m deranged v0.5.9
[1m[92m   Compiling[0m hyper v1.13.1
[1m[92m   Compiling[0m idna_adapter v1.2.2
[1m[92m   Compiling[0m idna v1.1.0
[1m[92m   Compiling[0m url v2.5.9
[1m[92m   Compiling[0m time v0.3.55
[1m[92m   Compiling[0m thiserror-impl v2.0.21
[1m[92m   Compiling[0m mosql v0.1.0 (/home/runner/work/mosql/mosql/rust)
[1m[92m   Compiling[0m litrs v1.1.0
[1m[92m   Compiling[0m psl-types v2.0.11
[1m[92m   Compiling[0m document-features v0.2.12
[1m[92m   Compiling[0m publicsuffix v2.3.0
[1m[92m   Compiling[0m hyper-util v0.1.21
[1m[92m   Compiling[0m tower v0.5.3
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
[1m[33mwarning[0m[1m: function `authority` is never used[0m
  [1m[94m--> [0msrc/main.rs:16:4
   [1m[94m|[0m
[1m[94m16[0m [1m[94m|[0m fn authority() -> Option<Vec<u8>> {
   [1m[94m|[0m    [1m[33m^^^^^^^^^[0m
   [1m[94m|[0m
   [1m[94m= [0m[1mnote[0m: `#[warn(dead_code)]` (part of `#[warn(unused)]`) on by default

[1m[33mwarning[0m: `http-market` (bin "http-market") generated 1 warning
[1m[92m    Finished[0m `release` profile [optimized] target(s) in 34.35s

binary: 2211288 bytes
base: 623200 bytes

```
nanobase — the HTTP clients, measured
target      http://127.0.0.1:35123/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     3.19 ms     3.32 ms     3.52 ms     3.20 ms         312
nanobase CurlHttpClient (child process)  warm      300     3.17 ms     3.34 ms     3.58 ms     3.19 ms         313
nanobase PlainHttpClient (socket, close) cold      300    66.35 us    84.57 us    99.25 us    69.65 us       14341
nanobase PlainHttpClient (socket, close) warm      300    73.70 us    86.99 us   102.55 us    75.13 us       13300
hand-written client (socket, pooled)     cold      300    61.85 us    77.31 us    84.24 us    56.27 us       15287
hand-written client (socket, pooled)     warm        1     8.05 us    33.67 us    44.35 us    12.45 us       80077
libcurl in-process (nyquest-backend-curl shape) cold      300    72.87 us    89.83 us   133.75 us    75.22 us       11802
libcurl in-process (nyquest-backend-curl shape) warm        1    14.31 us    45.16 us    55.98 us    25.62 us       38973
nyquest 0.4 blocking (reqwest backend)   cold      300   160.71 us   198.78 us   311.53 us   160.19 us         130
nyquest 0.4 blocking (reqwest backend)   warm        1    40.17 us    51.13 us    61.51 us    41.86 us       23868

conns is how many connections the server opened for that measurement.
```

```
listening
nanobase — the HTTP clients, measured
target      https://127.0.0.1:37125/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

nanobase PlainHttpClient (socket, close): no TLS in this client, skipped
hand-written client (socket, pooled): no TLS in this client, skipped
client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     5.89 ms     6.36 ms     6.51 ms     5.94 ms         168
nanobase CurlHttpClient (child process)  warm      300     5.92 ms     6.10 ms     6.46 ms     5.94 ms         168
libcurl in-process (nyquest-backend-curl shape) cold      300     1.45 ms     1.50 ms     1.70 ms     1.46 ms         659
libcurl in-process (nyquest-backend-curl shape) warm        1    68.15 us    87.25 us    92.62 us    75.01 us       13324
nyquest 0.4 blocking (reqwest backend)   cold      300     1.35 ms     1.40 ms     1.57 ms     1.36 ms         611
nyquest 0.4 blocking (reqwest backend)   warm        1    71.40 us    88.52 us    96.65 us    77.96 us       12823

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
[1m[33mwarning[0m[1m: type alias `Answer` is never used[0m
  [1m[94m--> [0msrc/main.rs:22:6
   [1m[94m|[0m
[1m[94m22[0m [1m[94m|[0m type Answer = Result<(u16, Vec<u8>), String>;
   [1m[94m|[0m      [1m[33m^^^^^^[0m
   [1m[94m|[0m
   [1m[94m= [0m[1mnote[0m: `#[warn(dead_code)]` (part of `#[warn(unused)]`) on by default

[1m[33mwarning[0m: `http-market` (bin "http-market") generated 1 warning
[1m[92m    Finished[0m `release` profile [optimized] target(s) in 16.27s

binary: 4940768 bytes
base: 623200 bytes

```
nanobase — the HTTP clients, measured
target      http://127.0.0.1:33803/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     3.17 ms     3.34 ms     3.50 ms     3.19 ms         314
nanobase CurlHttpClient (child process)  warm      300     3.17 ms     3.30 ms     3.40 ms     3.17 ms         315
nanobase PlainHttpClient (socket, close) cold      300    65.87 us    76.48 us   112.66 us    68.12 us       14665
nanobase PlainHttpClient (socket, close) warm      300    65.74 us    77.90 us    94.64 us    68.75 us       14538
hand-written client (socket, pooled)     cold      300    58.92 us    74.30 us   115.37 us    61.49 us       15234
hand-written client (socket, pooled)     warm        1     8.15 us     8.61 us    17.64 us     8.64 us      115351
libcurl in-process (nyquest-backend-curl shape) cold      300    72.92 us    97.99 us   118.70 us    75.07 us       11834
libcurl in-process (nyquest-backend-curl shape) warm        1    13.37 us    39.08 us    43.63 us    15.83 us       63034
attohttpc 0.30 (rustls)                  cold      300    67.09 us    85.72 us   121.98 us    70.05 us       14060
attohttpc 0.30 (rustls)                  warm      300    66.22 us    81.14 us   119.13 us    68.25 us       14643

conns is how many connections the server opened for that measurement.
```

```
listening
nanobase — the HTTP clients, measured
target      https://127.0.0.1:43463/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

nanobase PlainHttpClient (socket, close): no TLS in this client, skipped
hand-written client (socket, pooled): no TLS in this client, skipped
client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     5.89 ms     6.32 ms     6.41 ms     5.98 ms         167
nanobase CurlHttpClient (child process)  warm      300     5.93 ms     6.34 ms     6.41 ms     5.98 ms         167
libcurl in-process (nyquest-backend-curl shape) cold      300     1.45 ms     1.50 ms     1.69 ms     1.46 ms         659
libcurl in-process (nyquest-backend-curl shape) warm        1    54.50 us    74.97 us    85.52 us    61.51 us       16241
attohttpc 0.30 (rustls)                  cold      300     1.09 ms     1.26 ms     1.42 ms     1.11 ms         886
attohttpc 0.30 (rustls)                  warm      300     1.12 ms     1.29 ms     1.36 ms     1.14 ms         880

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
[1m[92m    Finished[0m `release` profile [optimized] target(s) in 13.55s

binary: 4498728 bytes
base: 623200 bytes

```
nanobase — the HTTP clients, measured
target      http://127.0.0.1:36775/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     3.18 ms     3.25 ms     3.46 ms     3.18 ms         314
nanobase CurlHttpClient (child process)  warm      300     3.17 ms     3.27 ms     3.42 ms     3.18 ms         315
nanobase PlainHttpClient (socket, close) cold      300    66.24 us    76.54 us    97.47 us    68.29 us       14631
nanobase PlainHttpClient (socket, close) warm      300    65.99 us    78.20 us   103.57 us    68.33 us       14625
hand-written client (socket, pooled)     cold      300    58.33 us    77.60 us    95.49 us    58.34 us       15312
hand-written client (socket, pooled)     warm        1    33.32 us    41.40 us    45.29 us    33.52 us       29737
libcurl in-process (nyquest-backend-curl shape) cold      300    72.79 us   102.74 us   121.06 us    75.75 us       11686
libcurl in-process (nyquest-backend-curl shape) warm        1    39.37 us    52.84 us    57.35 us    40.24 us       24826
minreq 3 (rustls)                        cold      300    72.01 us    86.80 us    98.45 us    68.39 us       14559
minreq 3 (rustls)                        warm      300    65.43 us    87.95 us   105.82 us    68.05 us       14676

conns is how many connections the server opened for that measurement.
```

```
listening
nanobase — the HTTP clients, measured
target      https://127.0.0.1:42533/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

nanobase PlainHttpClient (socket, close): no TLS in this client, skipped
hand-written client (socket, pooled): no TLS in this client, skipped
warning: minreq 3 (rustls) failed 600 of 600 requests; first: invalid peer certificate: UnknownIssuer
client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     5.92 ms     6.37 ms     6.47 ms     5.96 ms         168
nanobase CurlHttpClient (child process)  warm      300     5.91 ms     6.30 ms     6.44 ms     5.94 ms         168
libcurl in-process (nyquest-backend-curl shape) cold      300     1.45 ms     1.52 ms     1.70 ms     1.46 ms         659
libcurl in-process (nyquest-backend-curl shape) warm        1    55.97 us    77.36 us    95.44 us    65.85 us       15175
minreq 3 (rustls)                        cold        0        0 ns        0 ns        0 ns        0 ns        1528
minreq 3 (rustls)                        warm        0        0 ns        0 ns        0 ns        0 ns        1532

conns is how many connections the server opened for that measurement.
```
