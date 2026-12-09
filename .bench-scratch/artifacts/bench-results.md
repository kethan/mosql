## The clients this repository ships, over plain HTTP

```
nanobase — the HTTP clients, measured
target      http://127.0.0.1:43167/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     5.69 ms     5.97 ms     7.55 ms     5.75 ms         174
nanobase CurlHttpClient (child process)  warm      300     5.76 ms     6.00 ms     6.18 ms     5.77 ms         173
nanobase PlainHttpClient (socket, close) cold      300   141.37 us   166.80 us   193.56 us   143.56 us        6960
nanobase PlainHttpClient (socket, close) warm      300   139.03 us   170.29 us   185.00 us   141.30 us        7073
hand-written client (socket, pooled)     cold      300   108.05 us   140.24 us   187.52 us   114.18 us        7819
hand-written client (socket, pooled)     warm        1    34.85 us    36.78 us    74.81 us    34.72 us       28760
libcurl in-process (nyquest-backend-curl shape) cold      300   140.81 us   173.86 us   202.37 us   147.35 us        5778
libcurl in-process (nyquest-backend-curl shape) warm        1    41.23 us    52.09 us    92.52 us    43.31 us       23069

conns is how many connections the server opened for that measurement.
```

## The clients this repository ships, over TLS

```
listening
nanobase — the HTTP clients, measured
target      https://127.0.0.1:41661/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

nanobase PlainHttpClient (socket, close): no TLS in this client, skipped
hand-written client (socket, pooled): no TLS in this client, skipped
client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300    10.60 ms    11.27 ms    11.74 ms    10.64 ms          94
nanobase CurlHttpClient (child process)  warm      300    10.58 ms    11.40 ms    12.02 ms    10.67 ms          94
libcurl in-process (nyquest-backend-curl shape) cold      300     2.54 ms     2.64 ms     2.93 ms     2.56 ms         378
libcurl in-process (nyquest-backend-curl shape) warm        1   107.24 us   139.11 us   155.90 us   119.52 us        8363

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
[1m[92m  Downloaded[0m dunce v1.0.5
[1m[92m  Downloaded[0m untrusted v0.9.0
[1m[92m  Downloaded[0m subtle v2.6.1
[1m[92m  Downloaded[0m percent-encoding v2.3.2
[1m[92m  Downloaded[0m cmake v0.1.58
[1m[92m  Downloaded[0m jobserver v0.1.35
[1m[92m  Downloaded[0m utf8-zero v0.8.1
[1m[92m  Downloaded[0m simd-adler32 v0.3.10
[1m[92m  Downloaded[0m fs_extra v1.3.0
[1m[92m  Downloaded[0m shlex v2.0.1
[1m[92m  Downloaded[0m zeroize v1.9.2
[1m[92m  Downloaded[0m find-msvc-tools v0.1.17
[1m[92m  Downloaded[0m getrandom v0.2.17
[1m[92m  Downloaded[0m once_cell v1.21.4
[1m[92m  Downloaded[0m pkg-config v0.3.34
[1m[92m  Downloaded[0m rustls-pki-types v1.16.0
[1m[92m  Downloaded[0m crc32fast v1.5.6
[1m[92m  Downloaded[0m log v0.4.35
[1m[92m  Downloaded[0m base64 v0.23.1
[1m[92m  Downloaded[0m miniz_oxide v0.9.1
[1m[92m  Downloaded[0m rustls-webpki v0.103.17
[1m[92m  Downloaded[0m ureq-proto v0.7.2
[1m[92m  Downloaded[0m flate2 v1.1.11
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
[1m[92m   Compiling[0m cmov v0.5.4
[1m[92m   Compiling[0m libc v0.2.191
[1m[92m   Compiling[0m find-msvc-tools v0.1.17
[1m[92m   Compiling[0m shlex v2.0.1
[1m[92m   Compiling[0m ctutils v0.4.9
[1m[92m   Compiling[0m cpufeatures v0.3.1
[1m[92m   Compiling[0m cfg-if v1.0.5
[1m[92m   Compiling[0m itoa v1.0.19
[1m[92m   Compiling[0m pkg-config v0.3.34
[1m[92m   Compiling[0m fs_extra v1.3.0
[1m[92m   Compiling[0m dunce v1.0.5
[1m[92m   Compiling[0m serde_core v1.0.230
[1m[92m   Compiling[0m hybrid-array v0.4.15
[1m[92m   Compiling[0m zmij v1.0.23
[1m[92m   Compiling[0m serde v1.0.230
[1m[92m   Compiling[0m hashbrown v0.17.2
[1m[92m   Compiling[0m crypto-common v0.2.2
[1m[92m   Compiling[0m block-buffer v0.12.2
[1m[92m   Compiling[0m jobserver v0.1.35
[1m[92m   Compiling[0m cc v1.13.0
[1m[92m   Compiling[0m inout v0.2.6
[1m[92m   Compiling[0m serde_json v1.0.157
[1m[92m   Compiling[0m digest v0.11.3
[1m[92m   Compiling[0m cipher v0.5.2
[1m[92m   Compiling[0m equivalent v1.0.3
[1m[92m   Compiling[0m indexmap v2.14.2
[1m[92m   Compiling[0m aws-lc-rs v1.19.0
[1m[92m   Compiling[0m cmake v0.1.58
[1m[92m   Compiling[0m httparse v1.10.1
[1m[92m   Compiling[0m cpubits v0.1.1
[1m[92m   Compiling[0m memchr v2.8.4
[1m[92m   Compiling[0m foldhash v0.2.0
[1m[92m   Compiling[0m zeroize v1.9.2
[1m[92m   Compiling[0m universal-hash v0.6.1
[1m[92m   Compiling[0m aws-lc-sys v0.47.0
[1m[92m   Compiling[0m polyval v0.7.3
[1m[92m   Compiling[0m rustls-pki-types v1.16.0
[1m[92m   Compiling[0m hmac v0.13.0
[1m[92m   Compiling[0m sha2 v0.11.3
[1m[92m   Compiling[0m crc32fast v1.5.6
[1m[92m   Compiling[0m pbkdf2 v0.13.0
[1m[92m   Compiling[0m ghash v0.6.0
[1m[92m   Compiling[0m aes v0.9.4
[1m[92m   Compiling[0m ctr v0.10.1
[1m[92m   Compiling[0m salsa20 v0.11.0
[1m[92m   Compiling[0m blake2 v0.11.0
[1m[92m   Compiling[0m aead v0.6.1
[1m[92m   Compiling[0m simd-adler32 v0.3.10
[1m[92m   Compiling[0m untrusted v0.9.0
[1m[92m   Compiling[0m nanobase v0.1.0 (/home/runner/work/mosql/mosql/nanobase)
[1m[92m   Compiling[0m log v0.4.35
[1m[92m   Compiling[0m adler2 v2.0.1
[1m[92m   Compiling[0m base64ct v1.8.3
[1m[92m   Compiling[0m rustls v0.23.48
[1m[92m   Compiling[0m bytes v1.12.2
[1m[92m   Compiling[0m argon2 v0.6.0
[1m[92m   Compiling[0m mosql v0.1.0 (/home/runner/work/mosql/mosql/rust)
[1m[92m   Compiling[0m http v1.6.0
[1m[92m   Compiling[0m miniz_oxide v0.9.1
[1m[92m   Compiling[0m aes-gcm v0.11.1
[1m[92m   Compiling[0m scrypt v0.12.0
[1m[92m   Compiling[0m once_cell v1.21.4
[1m[92m   Compiling[0m http-compare v0.0.0 (/home/runner/work/mosql/mosql/rust/bench/compare/http)
[1m[92m   Compiling[0m base64 v0.23.1
[1m[92m   Compiling[0m subtle v2.6.1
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

```
nanobase — the HTTP clients, measured
target      http://127.0.0.1:37365/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     5.73 ms     6.08 ms     8.31 ms     5.80 ms         172
nanobase CurlHttpClient (child process)  warm      300     5.93 ms     6.87 ms     7.21 ms     6.09 ms         164
nanobase PlainHttpClient (socket, close) cold      300   131.29 us   168.78 us   194.80 us   137.51 us        7265
nanobase PlainHttpClient (socket, close) warm      300   132.98 us   165.42 us   184.16 us   138.80 us        7200
hand-written client (socket, pooled)     cold      300   115.87 us   145.68 us   165.46 us   117.91 us        7542
hand-written client (socket, pooled)     warm        1    33.98 us    42.86 us    54.40 us    34.67 us       28801
libcurl in-process (nyquest-backend-curl shape) cold      300   146.49 us   176.04 us   229.99 us   150.12 us        5682
libcurl in-process (nyquest-backend-curl shape) warm        1    40.22 us    50.27 us    69.08 us    41.81 us       23893
ureq 3 (rustls)                          cold      300   128.76 us   163.75 us   191.24 us   132.50 us        6683
ureq 3 (rustls)                          warm        1    36.58 us    43.73 us    76.64 us    38.34 us       26043

conns is how many connections the server opened for that measurement.
```

```
listening
nanobase — the HTTP clients, measured
target      https://127.0.0.1:42151/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

nanobase PlainHttpClient (socket, close): no TLS in this client, skipped
hand-written client (socket, pooled): no TLS in this client, skipped
client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300    12.29 ms    12.81 ms    12.97 ms    12.32 ms          81
nanobase CurlHttpClient (child process)  warm      300    12.33 ms    12.77 ms    13.29 ms    12.33 ms          81
libcurl in-process (nyquest-backend-curl shape) cold      300     2.63 ms     2.76 ms     3.10 ms     2.64 ms         365
libcurl in-process (nyquest-backend-curl shape) warm        1   108.52 us   137.73 us   147.22 us   121.01 us        8260
ureq 3 (rustls)                          cold      300     1.96 ms     2.09 ms     2.36 ms     1.97 ms         488
ureq 3 (rustls)                          warm        1   150.02 us   180.63 us   185.09 us   158.88 us        6288

conns is how many connections the server opened for that measurement.
```

## reqwest

[1m[92m Downloading[0m crates ...
[1m[92m  Downloaded[0m bitflags v2.13.2
[1m[92m  Downloaded[0m atomic-waker v1.1.2
[1m[92m  Downloaded[0m chacha20 v0.10.2
[1m[92m  Downloaded[0m cfg_aliases v0.2.2
[1m[92m  Downloaded[0m base64 v0.22.1
[1m[92m  Downloaded[0m icu_collections v2.4.0
[1m[92m  Downloaded[0m rand_pcg v0.10.3
[1m[92m  Downloaded[0m proc-macro2 v1.0.107
[1m[92m  Downloaded[0m lru-slab v0.1.3
[1m[92m  Downloaded[0m stable_deref_trait v1.2.1
[1m[92m  Downloaded[0m form_urlencoded v1.2.3
[1m[92m  Downloaded[0m futures-io v0.3.34
[1m[92m  Downloaded[0m futures-task v0.3.34
[1m[92m  Downloaded[0m sync_wrapper v1.0.3
[1m[92m  Downloaded[0m thiserror v2.0.21
[1m[92m  Downloaded[0m rustc-hash v2.1.4
[1m[92m  Downloaded[0m want v0.3.2
[1m[92m  Downloaded[0m yoke-derive v0.8.4
[1m[92m  Downloaded[0m futures-core v0.3.34
[1m[92m  Downloaded[0m idna_adapter v1.2.2
[1m[92m  Downloaded[0m zerofrom-derive v0.1.8
[1m[92m  Downloaded[0m zerofrom v0.1.8
[1m[92m  Downloaded[0m tower-layer v0.3.3
[1m[92m  Downloaded[0m futures-sink v0.3.34
[1m[92m  Downloaded[0m slab v0.4.12
[1m[92m  Downloaded[0m quinn v0.11.12
[1m[92m  Downloaded[0m utf8_iter v1.1.0
[1m[92m  Downloaded[0m potential_utf v0.1.6
[1m[92m  Downloaded[0m try-lock v0.2.5
[1m[92m  Downloaded[0m tower-service v0.3.3
[1m[92m  Downloaded[0m serde_urlencoded v0.7.1
[1m[92m  Downloaded[0m utf_types v1.0.0
[1m[92m  Downloaded[0m tokio-rustls v0.26.6
[1m[92m  Downloaded[0m http-body v1.1.0
[1m[92m  Downloaded[0m synstructure v0.14.0
[1m[92m  Downloaded[0m rand_core v0.10.1
[1m[92m  Downloaded[0m zerovec-derive v0.11.7
[1m[92m  Downloaded[0m hyper-rustls v0.27.10
[1m[92m  Downloaded[0m tinystr v0.8.5
[1m[92m  Downloaded[0m quote v1.0.47
[1m[92m  Downloaded[0m thiserror-impl v2.0.21
[1m[92m  Downloaded[0m yoke v0.8.4
[1m[92m  Downloaded[0m pin-project-lite v0.2.19
[1m[92m  Downloaded[0m displaydoc v0.2.7
[1m[92m  Downloaded[0m icu_provider v2.4.0
[1m[92m  Downloaded[0m unicode-ident v1.0.27
[1m[92m  Downloaded[0m futures-channel v0.3.34
[1m[92m  Downloaded[0m writeable v0.6.4
[1m[92m  Downloaded[0m http-body-util v0.1.5
[1m[92m  Downloaded[0m litemap v0.8.3
[1m[92m  Downloaded[0m smallvec v1.16.6
[1m[92m  Downloaded[0m ipnet v2.12.3
[1m[92m  Downloaded[0m quinn-udp v0.5.16
[1m[92m  Downloaded[0m ryu v1.0.23
[1m[92m  Downloaded[0m getrandom v0.4.4
[1m[92m  Downloaded[0m tinyvec v1.13.3
[1m[92m  Downloaded[0m tracing-core v0.1.36
[1m[92m  Downloaded[0m icu_normalizer_data v2.4.0
[1m[92m  Downloaded[0m socket2 v0.6.5
[1m[92m  Downloaded[0m url v2.5.9
[1m[92m  Downloaded[0m zerotrie v0.2.5
[1m[92m  Downloaded[0m icu_locale_core v2.4.0
[1m[92m  Downloaded[0m rand v0.10.4
[1m[92m  Downloaded[0m mio v1.2.5
[1m[92m  Downloaded[0m tower v0.5.3
[1m[92m  Downloaded[0m zerovec v0.11.9
[1m[92m  Downloaded[0m hyper-util v0.1.21
[1m[92m  Downloaded[0m reqwest v0.12.28
[1m[92m  Downloaded[0m icu_properties v2.4.0
[1m[92m  Downloaded[0m idna v1.1.0
[1m[92m  Downloaded[0m hyper v1.13.1
[1m[92m  Downloaded[0m tower-http v0.6.11
[1m[92m  Downloaded[0m icu_properties_data v2.4.0
[1m[92m  Downloaded[0m futures-util v0.3.34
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
[1m[92m   Compiling[0m serde v1.0.230
[1m[92m   Compiling[0m litemap v0.8.3
[1m[92m   Compiling[0m writeable v0.6.4
[1m[92m   Compiling[0m smallvec v1.16.6
[1m[92m   Compiling[0m utf_types v1.0.0
[1m[92m   Compiling[0m mio v1.2.5
[1m[92m   Compiling[0m utf8_iter v1.1.0
[1m[92m   Compiling[0m socket2 v0.6.5
[1m[92m   Compiling[0m httparse v1.10.1
[1m[92m   Compiling[0m ring v0.17.14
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
[1m[92m   Compiling[0m zerovec v0.11.9
[1m[92m   Compiling[0m zerotrie v0.2.5
[1m[92m   Compiling[0m once_cell v1.21.4
[1m[92m   Compiling[0m http-body v1.1.0
[1m[92m   Compiling[0m tinystr v0.8.5
[1m[92m   Compiling[0m icu_locale_core v2.4.0
[1m[92m   Compiling[0m potential_utf v0.1.6
[1m[92m   Compiling[0m icu_collections v2.4.0
[1m[92m   Compiling[0m getrandom v0.2.17
[1m[92m   Compiling[0m icu_provider v2.4.0
[1m[92m   Compiling[0m futures-io v0.3.34
[1m[92m   Compiling[0m futures-task v0.3.34
[1m[92m   Compiling[0m slab v0.4.12
[1m[92m   Compiling[0m futures-util v0.3.34
[1m[92m   Compiling[0m serde_json v1.0.157
[1m[92m   Compiling[0m icu_properties v2.4.0
[1m[92m   Compiling[0m icu_normalizer v2.4.0
[1m[92m   Compiling[0m try-lock v0.2.5
[1m[92m   Compiling[0m tower-service v0.3.3
[1m[92m   Compiling[0m rustls v0.23.48
[1m[92m   Compiling[0m mosql v0.1.0 (/home/runner/work/mosql/mosql/rust)
[1m[92m   Compiling[0m want v0.3.2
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
[1m[92m    Finished[0m `release` profile [optimized] target(s) in 53.79s

binary: 3547032 bytes

```
nanobase — the HTTP clients, measured
target      http://127.0.0.1:37913/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     5.87 ms     6.34 ms     6.46 ms     5.90 ms         169
nanobase CurlHttpClient (child process)  warm      300     5.86 ms     6.17 ms     6.33 ms     5.87 ms         170
nanobase PlainHttpClient (socket, close) cold      300   139.62 us   168.82 us   179.33 us   142.01 us        7033
nanobase PlainHttpClient (socket, close) warm      300   136.98 us   171.52 us   187.48 us   141.06 us        7085
hand-written client (socket, pooled)     cold      300   116.47 us   149.41 us   183.87 us   119.92 us        7416
hand-written client (socket, pooled)     warm        1    30.48 us    42.80 us    61.34 us    32.27 us       30951
libcurl in-process (nyquest-backend-curl shape) cold      300   138.41 us   170.28 us   242.18 us   147.46 us        5801
libcurl in-process (nyquest-backend-curl shape) warm        1    47.24 us    62.02 us    70.66 us    49.28 us       20274
reqwest 0.12 blocking (rustls)           cold      300   199.06 us   238.28 us   266.72 us   204.49 us        2720
reqwest 0.12 blocking (rustls)           warm        1    60.52 us    77.11 us    87.39 us    63.37 us       15771

conns is how many connections the server opened for that measurement.
```

```
listening
nanobase — the HTTP clients, measured
target      https://127.0.0.1:38141/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

nanobase PlainHttpClient (socket, close): no TLS in this client, skipped
hand-written client (socket, pooled): no TLS in this client, skipped
client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300    11.20 ms    11.77 ms    11.92 ms    11.19 ms          89
nanobase CurlHttpClient (child process)  warm      300    11.32 ms    12.02 ms    12.28 ms    11.31 ms          88
libcurl in-process (nyquest-backend-curl shape) cold      300     2.52 ms     2.58 ms     2.89 ms     2.53 ms         382
libcurl in-process (nyquest-backend-curl shape) warm        1   106.67 us   140.30 us   181.47 us   119.94 us        8335
reqwest 0.12 blocking (rustls)           cold      300     2.50 ms     2.57 ms     2.87 ms     2.51 ms         368
reqwest 0.12 blocking (rustls)           warm        1   142.03 us   170.80 us   186.16 us   154.20 us        6482

conns is how many connections the server opened for that measurement.
```

## nyquest

[1m[92m Downloading[0m crates ...
[1m[92m  Downloaded[0m deranged v0.5.9
[1m[92m  Downloaded[0m cookie_store v0.22.1
[1m[92m  Downloaded[0m foreign-types v0.3.2
[1m[92m  Downloaded[0m document-features v0.2.12
[1m[92m  Downloaded[0m cookie v0.18.3
[1m[92m  Downloaded[0m futures-macro v0.3.34
[1m[92m  Downloaded[0m nyquest-interface v0.4.0
[1m[92m  Downloaded[0m num-conv v0.2.2
[1m[92m  Downloaded[0m litrs v1.1.0
[1m[92m  Downloaded[0m foreign-types-shared v0.1.1
[1m[92m  Downloaded[0m openssl-probe v0.2.2
[1m[92m  Downloaded[0m time-core v0.1.9
[1m[92m  Downloaded[0m psl-types v2.0.11
[1m[92m  Downloaded[0m openssl-macros v0.1.1
[1m[92m  Downloaded[0m hyper-tls v0.6.0
[1m[92m  Downloaded[0m time-macros v0.2.32
[1m[92m  Downloaded[0m tokio-native-tls v0.3.1
[1m[92m  Downloaded[0m powerfmt v0.2.1
[1m[92m  Downloaded[0m nyquest v0.4.0
[1m[92m  Downloaded[0m futures v0.3.34
[1m[92m  Downloaded[0m version_check v0.9.5
[1m[92m  Downloaded[0m futures-executor v0.3.34
[1m[92m  Downloaded[0m serde_derive v1.0.230
[1m[92m  Downloaded[0m native-tls v0.2.18
[1m[92m  Downloaded[0m openssl-sys v0.9.118
[1m[92m  Downloaded[0m publicsuffix v2.3.0
[1m[92m  Downloaded[0m tokio-util v0.7.20
[1m[92m  Downloaded[0m vcpkg v0.2.15
[1m[92m  Downloaded[0m openssl v0.10.82
[1m[92m  Downloaded[0m syn v2.0.119
[1m[92m  Downloaded[0m time v0.3.55
[1m[92m  Downloaded[0m nyquest-backend-reqwest v0.2.1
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
[1m[92m   Compiling[0m zerovec v0.11.9
[1m[92m   Compiling[0m displaydoc v0.2.7
[1m[92m   Compiling[0m zerotrie v0.2.5
[1m[92m   Compiling[0m tinystr v0.8.5
[1m[92m   Compiling[0m icu_locale_core v2.4.0
[1m[92m   Compiling[0m potential_utf v0.1.6
[1m[92m   Compiling[0m icu_collections v2.4.0
[1m[92m   Compiling[0m futures-macro v0.3.34
[1m[92m   Compiling[0m openssl-probe v0.2.2
[1m[92m   Compiling[0m futures-util v0.3.34
[1m[92m   Compiling[0m powerfmt v0.2.1
[1m[92m   Compiling[0m icu_provider v2.4.0
[1m[92m   Compiling[0m icu_properties v2.4.0
[1m[92m   Compiling[0m icu_normalizer v2.4.0
[1m[92m   Compiling[0m deranged v0.5.9
[1m[92m   Compiling[0m idna_adapter v1.2.2
[1m[92m   Compiling[0m idna v1.1.0
[1m[92m   Compiling[0m thiserror v2.0.21
[1m[92m   Compiling[0m url v2.5.9
[1m[92m   Compiling[0m time v0.3.55
[1m[92m   Compiling[0m hyper v1.13.1
[1m[92m   Compiling[0m thiserror-impl v2.0.21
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
[1m[92m    Finished[0m `release` profile [optimized] target(s) in 48.08s

binary: 2210144 bytes

```
nanobase — the HTTP clients, measured
target      http://127.0.0.1:33303/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10


thread 'main' (21147) panicked at /home/runner/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/nyquest-interface-0.4.0/src/register.rs:75:9:
Backend already registered
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace
```

```
listening
nanobase — the HTTP clients, measured
target      https://127.0.0.1:42663/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

nanobase PlainHttpClient (socket, close): no TLS in this client, skipped
hand-written client (socket, pooled): no TLS in this client, skipped

thread 'main' (23578) panicked at /home/runner/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/nyquest-interface-0.4.0/src/register.rs:75:9:
Backend already registered
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace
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
[1m[92m    Finished[0m `release` profile [optimized] target(s) in 22.01s

binary: 4927016 bytes

```
nanobase — the HTTP clients, measured
target      http://127.0.0.1:39471/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     5.59 ms     5.90 ms     6.24 ms     5.60 ms         178
nanobase CurlHttpClient (child process)  warm      300     5.72 ms     6.19 ms     6.52 ms     5.76 ms         174
nanobase PlainHttpClient (socket, close) cold      300   130.11 us   163.33 us   184.90 us   135.36 us        7379
nanobase PlainHttpClient (socket, close) warm      300   130.67 us   165.44 us   184.30 us   136.47 us        7324
hand-written client (socket, pooled)     cold      300   108.08 us   148.16 us   182.30 us   114.58 us        7789
hand-written client (socket, pooled)     warm        1    30.88 us    35.02 us    49.12 us    31.81 us       31399
libcurl in-process (nyquest-backend-curl shape) cold      300   138.37 us   175.96 us   208.20 us   144.71 us        5898
libcurl in-process (nyquest-backend-curl shape) warm        1    40.86 us    48.47 us    69.50 us    42.43 us       23546
attohttpc 0.30 (rustls)                  cold      300   135.26 us   168.65 us   179.95 us   140.94 us        7016
attohttpc 0.30 (rustls)                  warm      300   142.33 us   175.05 us   188.26 us   146.09 us        6843

conns is how many connections the server opened for that measurement.
```

```
listening
nanobase — the HTTP clients, measured
target      https://127.0.0.1:44321/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

nanobase PlainHttpClient (socket, close): no TLS in this client, skipped
hand-written client (socket, pooled): no TLS in this client, skipped
warning: attohttpc 0.30 (rustls) failed 600 of 600 requests; first: Io Error: invalid peer certificate: UnknownIssuer
client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300    10.94 ms    11.96 ms    12.43 ms    11.01 ms          91
nanobase CurlHttpClient (child process)  warm      300    11.15 ms    11.70 ms    12.24 ms    11.17 ms          90
libcurl in-process (nyquest-backend-curl shape) cold      300     2.55 ms     2.66 ms     2.94 ms     2.55 ms         378
libcurl in-process (nyquest-backend-curl shape) warm        1   108.13 us   139.78 us   181.10 us   121.51 us        8227
attohttpc 0.30 (rustls)                  cold        0        0 ns        0 ns        0 ns        0 ns         776
attohttpc 0.30 (rustls)                  warm        0        0 ns        0 ns        0 ns        0 ns         774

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
[1m[92m    Finished[0m `release` profile [optimized] target(s) in 18.97s

binary: 4498728 bytes

```
nanobase — the HTTP clients, measured
target      http://127.0.0.1:46267/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     6.14 ms     6.52 ms     6.76 ms     6.15 ms         163
nanobase CurlHttpClient (child process)  warm      300     6.04 ms     6.70 ms     6.87 ms     6.13 ms         163
nanobase PlainHttpClient (socket, close) cold      300   128.96 us   156.36 us   178.66 us   133.63 us        7474
nanobase PlainHttpClient (socket, close) warm      300   128.74 us   161.70 us   186.00 us   134.28 us        7442
hand-written client (socket, pooled)     cold      300   107.07 us   141.54 us   169.75 us   112.78 us        7886
hand-written client (socket, pooled)     warm        1    30.20 us    33.48 us    54.98 us    31.40 us       31802
libcurl in-process (nyquest-backend-curl shape) cold      300   146.45 us   176.49 us   187.04 us   150.81 us        5644
libcurl in-process (nyquest-backend-curl shape) warm        1    40.47 us    51.62 us    67.45 us    43.35 us       23043
minreq 3 (rustls)                        cold      300   132.16 us   159.78 us   187.73 us   133.46 us        7485
minreq 3 (rustls)                        warm      300   129.10 us   158.90 us   182.02 us   131.79 us        7583

conns is how many connections the server opened for that measurement.
```

```
listening
nanobase — the HTTP clients, measured
target      https://127.0.0.1:40741/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

nanobase PlainHttpClient (socket, close): no TLS in this client, skipped
hand-written client (socket, pooled): no TLS in this client, skipped
warning: minreq 3 (rustls) failed 600 of 600 requests; first: invalid peer certificate: UnknownIssuer
client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300    11.77 ms    12.56 ms    12.81 ms    11.73 ms          85
nanobase CurlHttpClient (child process)  warm      300    11.96 ms    12.58 ms    12.91 ms    11.95 ms          84
libcurl in-process (nyquest-backend-curl shape) cold      300     2.55 ms     2.84 ms     2.98 ms     2.58 ms         375
libcurl in-process (nyquest-backend-curl shape) warm        1   106.79 us   137.38 us   178.56 us   119.86 us        8341
minreq 3 (rustls)                        cold        0        0 ns        0 ns        0 ns        0 ns         737
minreq 3 (rustls)                        warm        0        0 ns        0 ns        0 ns        0 ns         762

conns is how many connections the server opened for that measurement.
```
