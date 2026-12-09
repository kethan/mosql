## The clients this repository ships, over plain HTTP

```
nanobase — the HTTP clients, measured
target      http://127.0.0.1:35193/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     3.19 ms     3.35 ms     3.74 ms     3.21 ms         311
nanobase CurlHttpClient (child process)  warm      300     3.21 ms     3.28 ms     3.59 ms     3.22 ms         310
nanobase PlainHttpClient (socket, close) cold      300    67.55 us    82.38 us   155.75 us    71.00 us       14065
nanobase PlainHttpClient (socket, close) warm      300    67.55 us    86.74 us   100.21 us    70.06 us       14265
hand-written client (socket, pooled)     cold      300    61.56 us    79.99 us   119.83 us    61.34 us       14592
hand-written client (socket, pooled)     warm        1    32.81 us    41.91 us    48.68 us    32.97 us       30224
libcurl in-process (nyquest-backend-curl shape) cold      300    72.84 us   113.05 us   139.87 us    77.44 us       11442
libcurl in-process (nyquest-backend-curl shape) warm        1    39.46 us    51.13 us    73.61 us    40.23 us       24827

conns is how many connections the server opened for that measurement.
```

## The clients this repository ships, over TLS

```
listening
nanobase — the HTTP clients, measured
target      https://127.0.0.1:40065/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

nanobase PlainHttpClient (socket, close): no TLS in this client, skipped
hand-written client (socket, pooled): no TLS in this client, skipped
client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     5.90 ms     6.27 ms     6.57 ms     5.94 ms         168
nanobase CurlHttpClient (child process)  warm      300     5.94 ms     6.54 ms     6.70 ms     6.05 ms         165
libcurl in-process (nyquest-backend-curl shape) cold      300     1.46 ms     1.55 ms     1.69 ms     1.47 ms         655
libcurl in-process (nyquest-backend-curl shape) warm        1    68.22 us    87.56 us    96.71 us    75.09 us       13311

conns is how many connections the server opened for that measurement.
```

## The clients from the market, over plain HTTP

```
[1m[92m    Updating[0m crates.io index
[1m[92m     Locking[0m 236 packages to highest compatible versions
[1m[92m      Adding[0m attohttpc v0.30.1 [1m[33m(available: v0.32.0)[0m
[1m[92m      Adding[0m nyquest v0.4.0 [1m[33m(available: v0.5.0)[0m
[1m[92m      Adding[0m nyquest-backend-reqwest v0.2.1 [1m[33m(available: v0.3.0)[0m
[1m[92m      Adding[0m reqwest v0.12.28 [1m[33m(available: v0.13.5)[0m
[1m[92m Downloading[0m crates ...
[1m[92m  Downloaded[0m cookie v0.18.3
[1m[92m  Downloaded[0m attohttpc v0.30.1
[1m[92m  Downloaded[0m atomic-waker v1.1.2
[1m[92m  Downloaded[0m smallvec v1.16.6
[1m[92m  Downloaded[0m time-core v0.1.9
[1m[92m  Downloaded[0m cmake v0.1.58
[1m[92m  Downloaded[0m cookie_store v0.22.1
[1m[92m  Downloaded[0m stable_deref_trait v1.2.1
[1m[92m  Downloaded[0m want v0.3.2
[1m[92m  Downloaded[0m minreq v3.0.0
[1m[92m  Downloaded[0m chacha20 v0.10.2
[1m[92m  Downloaded[0m zerofrom-derive v0.1.8
[1m[92m  Downloaded[0m proc-macro2 v1.0.107
[1m[92m  Downloaded[0m crc32fast v1.5.6
[1m[92m  Downloaded[0m base64 v0.23.1
[1m[92m  Downloaded[0m bitflags v2.13.2
[1m[92m  Downloaded[0m bytes v1.12.2
[1m[92m  Downloaded[0m cc v1.13.0
[1m[92m  Downloaded[0m hyper v1.13.1
[1m[92m  Downloaded[0m sync_wrapper v1.0.3
[1m[92m  Downloaded[0m hyper-rustls v0.27.10
[1m[92m  Downloaded[0m aws-lc-rs v1.19.0
[1m[92m  Downloaded[0m adler2 v2.0.1
[1m[92m  Downloaded[0m libc v0.2.191
[1m[92m  Downloaded[0m base64 v0.22.1
[1m[92m  Downloaded[0m idna_adapter v1.2.2
[1m[92m  Downloaded[0m log v0.4.35
[1m[92m  Downloaded[0m nyquest-backend-reqwest v0.2.1
[1m[92m  Downloaded[0m foreign-types-shared v0.1.1
[1m[92m  Downloaded[0m shlex v2.0.1
[1m[92m  Downloaded[0m form_urlencoded v1.2.3
[1m[92m  Downloaded[0m rustls-webpki v0.103.17
[1m[92m  Downloaded[0m native-tls v0.2.18
[1m[92m  Downloaded[0m cfg_aliases v0.2.2
[1m[92m  Downloaded[0m utf_types v1.0.0
[1m[92m  Downloaded[0m futures-io v0.3.34
[1m[92m  Downloaded[0m icu_collections v2.4.0
[1m[92m  Downloaded[0m num-conv v0.2.2
[1m[92m  Downloaded[0m displaydoc v0.2.7
[1m[92m  Downloaded[0m tokio-native-tls v0.3.1
[1m[92m  Downloaded[0m time-macros v0.2.32
[1m[92m  Downloaded[0m subtle v2.6.1
[1m[92m  Downloaded[0m synstructure v0.14.0
[1m[92m  Downloaded[0m futures-task v0.3.34
[1m[92m  Downloaded[0m document-features v0.2.12
[1m[92m  Downloaded[0m litrs v1.1.0
[1m[92m  Downloaded[0m potential_utf v0.1.6
[1m[92m  Downloaded[0m http-body v1.1.0
[1m[92m  Downloaded[0m tinyvec v1.13.3
[1m[92m  Downloaded[0m tokio-rustls v0.26.6
[1m[92m  Downloaded[0m try-lock v0.2.5
[1m[92m  Downloaded[0m socket2 v0.6.5
[1m[92m  Downloaded[0m zeroize v1.9.2
[1m[92m  Downloaded[0m thiserror v2.0.21
[1m[92m  Downloaded[0m ureq v3.6.0
[1m[92m  Downloaded[0m utf8-zero v0.8.1
[1m[92m  Downloaded[0m yoke-derive v0.8.4
[1m[92m  Downloaded[0m rand_pcg v0.10.3
[1m[92m  Downloaded[0m fs_extra v1.3.0
[1m[92m  Downloaded[0m futures-channel v0.3.34
[1m[92m  Downloaded[0m getrandom v0.4.4
[1m[92m  Downloaded[0m nyquest v0.4.0
[1m[92m  Downloaded[0m pkg-config v0.3.34
[1m[92m  Downloaded[0m quote v1.0.47
[1m[92m  Downloaded[0m thiserror-impl v2.0.21
[1m[92m  Downloaded[0m once_cell v1.21.4
[1m[92m  Downloaded[0m powerfmt v0.2.1
[1m[92m  Downloaded[0m utf8_iter v1.1.0
[1m[92m  Downloaded[0m http-body-util v0.1.5
[1m[92m  Downloaded[0m tower-layer v0.3.3
[1m[92m  Downloaded[0m tower-service v0.3.3
[1m[92m  Downloaded[0m openssl-macros v0.1.1
[1m[92m  Downloaded[0m serde_urlencoded v0.7.1
[1m[92m  Downloaded[0m futures-macro v0.3.34
[1m[92m  Downloaded[0m rustc-hash v2.1.4
[1m[92m  Downloaded[0m dunce v1.0.5
[1m[92m  Downloaded[0m icu_locale_core v2.4.0
[1m[92m  Downloaded[0m slab v0.4.12
[1m[92m  Downloaded[0m version_check v0.9.5
[1m[92m  Downloaded[0m zerofrom v0.1.8
[1m[92m  Downloaded[0m tinystr v0.8.5
[1m[92m  Downloaded[0m writeable v0.6.4
[1m[92m  Downloaded[0m miniz_oxide v0.9.1
[1m[92m  Downloaded[0m untrusted v0.9.0
[1m[92m  Downloaded[0m zerovec-derive v0.11.7
[1m[92m  Downloaded[0m unicode-ident v1.0.27
[1m[92m  Downloaded[0m yoke v0.8.4
[1m[92m  Downloaded[0m hyper-tls v0.6.0
[1m[92m  Downloaded[0m lru-slab v0.1.3
[1m[92m  Downloaded[0m percent-encoding v2.3.2
[1m[92m  Downloaded[0m psl-types v2.0.11
[1m[92m  Downloaded[0m serde_derive v1.0.230
[1m[92m  Downloaded[0m tower v0.5.3
[1m[92m  Downloaded[0m tracing-core v0.1.36
[1m[92m  Downloaded[0m ipnet v2.12.3
[1m[92m  Downloaded[0m litemap v0.8.3
[1m[92m  Downloaded[0m url v2.5.9
[1m[92m  Downloaded[0m zerovec v0.11.9
[1m[92m  Downloaded[0m ureq-proto v0.7.2
[1m[92m  Downloaded[0m zerotrie v0.2.5
[1m[92m  Downloaded[0m nyquest-interface v0.4.0
[1m[92m  Downloaded[0m tokio-util v0.7.20
[1m[92m  Downloaded[0m futures v0.3.34
[1m[92m  Downloaded[0m openssl-probe v0.2.2
[1m[92m  Downloaded[0m simd-adler32 v0.3.10
[1m[92m  Downloaded[0m icu_provider v2.4.0
[1m[92m  Downloaded[0m futures-sink v0.3.34
[1m[92m  Downloaded[0m rand_core v0.10.1
[1m[92m  Downloaded[0m deranged v0.5.9
[1m[92m  Downloaded[0m foreign-types v0.3.2
[1m[92m  Downloaded[0m futures-core v0.3.34
[1m[92m  Downloaded[0m jobserver v0.1.35
[1m[92m  Downloaded[0m tower-http v0.6.11
[1m[92m  Downloaded[0m webpki-roots v1.0.12
[1m[92m  Downloaded[0m zlib-rs v0.6.9
[1m[92m  Downloaded[0m time v0.3.55
[1m[92m  Downloaded[0m find-msvc-tools v0.1.17
[1m[92m  Downloaded[0m vcpkg v0.2.15
[1m[92m  Downloaded[0m pin-project-lite v0.2.19
[1m[92m  Downloaded[0m syn v2.0.119
[1m[92m  Downloaded[0m syn v3.0.10
[1m[92m  Downloaded[0m futures-executor v0.3.34
[1m[92m  Downloaded[0m getrandom v0.2.17
[1m[92m  Downloaded[0m quinn-udp v0.5.16
[1m[92m  Downloaded[0m rustls-pki-types v1.16.0
[1m[92m  Downloaded[0m ryu v1.0.23
[1m[92m  Downloaded[0m tracing v0.1.44
[1m[92m  Downloaded[0m openssl-sys v0.9.118
[1m[92m  Downloaded[0m icu_normalizer_data v2.4.0
[1m[92m  Downloaded[0m flate2 v1.1.11
[1m[92m  Downloaded[0m mio v1.2.5
[1m[92m  Downloaded[0m publicsuffix v2.3.0
[1m[92m  Downloaded[0m icu_properties v2.4.0
[1m[92m  Downloaded[0m reqwest v0.12.28
[1m[92m  Downloaded[0m quinn v0.11.12
[1m[92m  Downloaded[0m rand v0.10.4
[1m[92m  Downloaded[0m tokio v1.54.1
[1m[92m  Downloaded[0m hyper-util v0.1.21
[1m[92m  Downloaded[0m futures-util v0.3.34
[1m[92m  Downloaded[0m http v1.6.0
[1m[92m  Downloaded[0m icu_properties_data v2.4.0
[1m[92m  Downloaded[0m idna v1.1.0
[1m[92m  Downloaded[0m quinn-proto v0.11.19
[1m[92m  Downloaded[0m openssl v0.10.82
[1m[92m  Downloaded[0m rustls v0.23.48
[1m[92m  Downloaded[0m icu_normalizer v2.4.0
[1m[92m  Downloaded[0m ring v0.17.14
[1m[92m  Downloaded[0m aws-lc-sys v0.47.0
[1m[92m   Compiling[0m proc-macro2 v1.0.107
[1m[92m   Compiling[0m quote v1.0.47
[1m[92m   Compiling[0m unicode-ident v1.0.27
[1m[92m   Compiling[0m libc v0.2.191
[1m[92m   Compiling[0m shlex v2.0.1
[1m[92m   Compiling[0m find-msvc-tools v0.1.17
[1m[92m   Compiling[0m cfg-if v1.0.5
[1m[92m   Compiling[0m pkg-config v0.3.34
[1m[92m   Compiling[0m typenum v1.20.1
[1m[92m   Compiling[0m jobserver v0.1.35
[1m[92m   Compiling[0m itoa v1.0.19
[1m[92m   Compiling[0m syn v3.0.10
[1m[92m   Compiling[0m cc v1.13.0
[1m[92m   Compiling[0m hybrid-array v0.4.15
[1m[92m   Compiling[0m stable_deref_trait v1.2.1
[1m[92m   Compiling[0m memchr v2.8.4
[1m[92m   Compiling[0m crypto-common v0.2.2
[1m[92m   Compiling[0m bytes v1.12.2
[1m[92m   Compiling[0m pin-project-lite v0.2.19
[1m[92m   Compiling[0m cmake v0.1.58
[1m[92m   Compiling[0m fs_extra v1.3.0
[1m[92m   Compiling[0m dunce v1.0.5
[1m[92m   Compiling[0m block-buffer v0.12.2
[1m[92m   Compiling[0m futures-core v0.3.34
[1m[92m   Compiling[0m aws-lc-sys v0.47.0
[1m[92m   Compiling[0m cmov v0.5.4
[1m[92m   Compiling[0m smallvec v1.16.6
[1m[92m   Compiling[0m ctutils v0.4.9
[1m[92m   Compiling[0m percent-encoding v2.3.2
[1m[92m   Compiling[0m utf_types v1.0.0
[1m[92m   Compiling[0m litemap v0.8.3
[1m[92m   Compiling[0m writeable v0.6.4
[1m[92m   Compiling[0m serde_core v1.0.230
[1m[92m   Compiling[0m log v0.4.35
[1m[92m   Compiling[0m utf8_iter v1.1.0
[1m[92m   Compiling[0m ring v0.17.14
[1m[92m   Compiling[0m http v1.6.0
[1m[92m   Compiling[0m aws-lc-rs v1.19.0
[1m[92m   Compiling[0m synstructure v0.14.0
[1m[92m   Compiling[0m icu_normalizer_data v2.4.0
[1m[92m   Compiling[0m icu_properties_data v2.4.0
[1m[92m   Compiling[0m httparse v1.10.1
[1m[92m   Compiling[0m zeroize v1.9.2
[1m[92m   Compiling[0m once_cell v1.21.4
[1m[92m   Compiling[0m zerofrom-derive v0.1.8
[1m[92m   Compiling[0m zerofrom v0.1.8
[1m[92m   Compiling[0m yoke-derive v0.8.4
[1m[92m   Compiling[0m yoke v0.8.4
[1m[92m   Compiling[0m zerovec-derive v0.11.7
[1m[92m   Compiling[0m displaydoc v0.2.7
[1m[92m   Compiling[0m zerotrie v0.2.5
[1m[92m   Compiling[0m zerovec v0.11.9
[1m[92m   Compiling[0m mio v1.2.5
[1m[92m   Compiling[0m socket2 v0.6.5
[1m[92m   Compiling[0m tinystr v0.8.5
[1m[92m   Compiling[0m icu_locale_core v2.4.0
[1m[92m   Compiling[0m potential_utf v0.1.6
[1m[92m   Compiling[0m icu_collections v2.4.0
[1m[92m   Compiling[0m icu_provider v2.4.0
[1m[92m   Compiling[0m serde v1.0.230
[1m[92m   Compiling[0m futures-sink v0.3.34
[1m[92m   Compiling[0m zmij v1.0.23
[1m[92m   Compiling[0m vcpkg v0.2.15
[1m[92m   Compiling[0m futures-channel v0.3.34
[1m[92m   Compiling[0m tokio v1.54.1
[1m[92m   Compiling[0m openssl-sys v0.9.118
[1m[92m   Compiling[0m futures-macro v0.3.34
[1m[92m   Compiling[0m rustls-pki-types v1.16.0
[1m[92m   Compiling[0m getrandom v0.2.17
[1m[92m   Compiling[0m cpufeatures v0.3.1
[1m[92m   Compiling[0m serde_json v1.0.157
[1m[92m   Compiling[0m futures-task v0.3.34
[1m[92m   Compiling[0m untrusted v0.9.0
[1m[92m   Compiling[0m equivalent v1.0.3
[1m[92m   Compiling[0m hashbrown v0.17.2
[1m[92m   Compiling[0m futures-io v0.3.34
[1m[92m   Compiling[0m slab v0.4.12
[1m[92m   Compiling[0m futures-util v0.3.34
[1m[92m   Compiling[0m indexmap v2.14.2
[1m[92m   Compiling[0m icu_properties v2.4.0
[1m[92m   Compiling[0m icu_normalizer v2.4.0
[1m[92m   Compiling[0m inout v0.2.6
[1m[92m   Compiling[0m rustls v0.23.48
[1m[92m   Compiling[0m foldhash v0.2.0
[1m[92m   Compiling[0m idna_adapter v1.2.2
[1m[92m   Compiling[0m http-body v1.1.0
[1m[92m   Compiling[0m digest v0.11.3
[1m[92m   Compiling[0m subtle v2.6.1
[1m[92m   Compiling[0m idna v1.1.0
[1m[92m   Compiling[0m cipher v0.5.2
[1m[92m   Compiling[0m form_urlencoded v1.2.3
[1m[92m   Compiling[0m syn v2.0.119
[1m[92m   Compiling[0m foreign-types-shared v0.1.1
[1m[92m   Compiling[0m openssl v0.10.82
[1m[92m   Compiling[0m base64 v0.23.1
[1m[92m   Compiling[0m tower-service v0.3.3
[1m[92m   Compiling[0m try-lock v0.2.5
[1m[92m   Compiling[0m bitflags v2.13.2
[1m[92m   Compiling[0m want v0.3.2
[1m[92m   Compiling[0m foreign-types v0.3.2
[1m[92m   Compiling[0m webpki-roots v1.0.12
[1m[92m   Compiling[0m tracing-core v0.1.36
[1m[92m   Compiling[0m version_check v0.9.5
[1m[92m   Compiling[0m num-conv v0.2.2
[1m[92m   Compiling[0m native-tls v0.2.18
[1m[92m   Compiling[0m openssl-macros v0.1.1
[1m[92m   Compiling[0m cpubits v0.1.1
[1m[92m   Compiling[0m atomic-waker v1.1.2
[1m[92m   Compiling[0m time-core v0.1.9
[1m[92m   Compiling[0m time-macros v0.2.32
[1m[92m   Compiling[0m hyper v1.13.1
[1m[92m   Compiling[0m cookie v0.18.3
[1m[92m   Compiling[0m tracing v0.1.44
[1m[92m   Compiling[0m url v2.5.9
[1m[92m   Compiling[0m universal-hash v0.6.1
[1m[92m   Compiling[0m deranged v0.5.9
[1m[92m   Compiling[0m openssl-probe v0.2.2
[1m[92m   Compiling[0m ipnet v2.12.3
[1m[92m   Compiling[0m powerfmt v0.2.1
[1m[92m   Compiling[0m thiserror v2.0.21
[1m[92m   Compiling[0m time v0.3.55
[1m[92m   Compiling[0m hyper-util v0.1.21
[1m[92m   Compiling[0m polyval v0.7.3
[1m[92m   Compiling[0m mosql v0.1.0 (/home/runner/work/mosql/mosql/rust)
[1m[92m   Compiling[0m sha2 v0.11.3
[1m[92m   Compiling[0m hmac v0.13.0
[1m[92m   Compiling[0m thiserror-impl v2.0.21
[1m[92m   Compiling[0m sync_wrapper v1.0.3
[1m[92m   Compiling[0m tower-layer v0.3.3
[1m[92m   Compiling[0m crc32fast v1.5.6
[1m[92m   Compiling[0m psl-types v2.0.11
[1m[92m   Compiling[0m litrs v1.1.0
[1m[92m   Compiling[0m document-features v0.2.12
[1m[92m   Compiling[0m publicsuffix v2.3.0
[1m[92m   Compiling[0m tower v0.5.3
[1m[92m   Compiling[0m pbkdf2 v0.13.0
[1m[92m   Compiling[0m ghash v0.6.0
[1m[92m   Compiling[0m tokio-native-tls v0.3.1
[1m[92m   Compiling[0m aes v0.9.4
[1m[92m   Compiling[0m salsa20 v0.11.0
[1m[92m   Compiling[0m ctr v0.10.1
[1m[92m   Compiling[0m blake2 v0.11.0
[1m[92m   Compiling[0m http-body-util v0.1.5
[1m[92m   Compiling[0m aead v0.6.1
[1m[92m   Compiling[0m serde_derive v1.0.230
[1m[92m   Compiling[0m ryu v1.0.23
[1m[92m   Compiling[0m base64 v0.22.1
[1m[92m   Compiling[0m adler2 v2.0.1
[1m[92m   Compiling[0m simd-adler32 v0.3.10
[1m[92m   Compiling[0m nanobase v0.1.0 (/home/runner/work/mosql/mosql/nanobase)
[1m[92m   Compiling[0m base64ct v1.8.3
[1m[92m   Compiling[0m miniz_oxide v0.9.1
[1m[92m   Compiling[0m argon2 v0.6.0
[1m[92m   Compiling[0m serde_urlencoded v0.7.1
[1m[92m   Compiling[0m aes-gcm v0.11.1
[1m[92m   Compiling[0m hyper-tls v0.6.0
[1m[92m   Compiling[0m mosql-core v0.1.0 (/home/runner/work/mosql/mosql/mosql-core)
[1m[92m   Compiling[0m uflite v0.1.0 (/home/runner/work/mosql/mosql/uflite)
[1m[92m   Compiling[0m cookie_store v0.22.1
[1m[92m   Compiling[0m scrypt v0.12.0
[1m[92m   Compiling[0m nyquest-interface v0.4.0
[1m[92m   Compiling[0m tower-http v0.6.11
[1m[92m   Compiling[0m futures-executor v0.3.34
[1m[92m   Compiling[0m http-compare v0.0.0 (/home/runner/work/mosql/mosql/rust/bench/compare/http)
[1m[92m   Compiling[0m futures v0.3.34
[1m[92m   Compiling[0m flate2 v1.1.11
[1m[92m   Compiling[0m ureq-proto v0.7.2
[1m[92m   Compiling[0m utf8-zero v0.8.1
[1m[92m   Compiling[0m nyquest v0.4.0
[1m[92m   Compiling[0m rustls-webpki v0.103.17
[1m[92m   Compiling[0m tokio-rustls v0.26.6
[1m[92m   Compiling[0m ureq v3.6.0
[1m[92m   Compiling[0m hyper-rustls v0.27.10
[1m[92m   Compiling[0m reqwest v0.12.28
[1m[92m   Compiling[0m minreq v3.0.0
[1m[92m   Compiling[0m nyquest-backend-reqwest v0.2.1
[1m[92m   Compiling[0m attohttpc v0.30.1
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

[1m[33mwarning[0m: `http-market` (bin "http-market") generated 1 warning (run `cargo fix --bin "http-market" -p http-market` to apply 1 suggestion)
[1m[92m    Finished[0m `release` profile [optimized] target(s) in 1m 16s
nanobase — the HTTP clients, measured
target      http://127.0.0.1:42695/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     3.22 ms     3.34 ms     3.55 ms     3.24 ms         309
nanobase CurlHttpClient (child process)  warm      300     3.20 ms     3.33 ms     3.61 ms     3.21 ms         311
nanobase PlainHttpClient (socket, close) cold      300    72.37 us    89.86 us   129.95 us    73.95 us       13501
nanobase PlainHttpClient (socket, close) warm      300    65.28 us    79.30 us   118.94 us    68.78 us       14532
hand-written client (socket, pooled)     cold      300    61.19 us    75.73 us    90.46 us    57.34 us       15272
hand-written client (socket, pooled)     warm        1     7.96 us     9.60 us    23.05 us     8.76 us      113256
libcurl in-process (nyquest-backend-curl shape) cold      300    72.28 us   108.44 us   116.68 us    76.20 us       11581
libcurl in-process (nyquest-backend-curl shape) warm        1    38.92 us    49.95 us    57.96 us    40.09 us       24920
ureq 3 (rustls)                          cold      300    66.03 us    89.13 us   105.40 us    65.45 us       13684
ureq 3 (rustls)                          warm        1    11.11 us    37.23 us    50.50 us    19.52 us       51094
reqwest 0.12 blocking (rustls)           cold      300   202.40 us   228.59 us   244.27 us   201.65 us         128
reqwest 0.12 blocking (rustls)           warm        1    70.02 us    81.29 us    85.82 us    59.44 us       16808
nyquest 0.4 blocking (reqwest backend)   cold      300   169.72 us   205.94 us   222.72 us   174.29 us         128
nyquest 0.4 blocking (reqwest backend)   warm        1    39.76 us    51.57 us    58.15 us    41.06 us       24333
attohttpc 0.30 (rustls)                  cold      300    68.30 us    93.50 us   108.23 us    71.78 us       13711
attohttpc 0.30 (rustls)                  warm      300    67.64 us    89.78 us   104.32 us    70.41 us       14194
minreq 3 (rustls)                        cold      300    67.67 us    88.40 us   109.50 us    70.44 us       14141
minreq 3 (rustls)                        warm      300    64.74 us    83.17 us   122.42 us    68.81 us       14513

conns is how many connections the server opened for that measurement.
```

## The clients from the market, over TLS

```
listening
nanobase — the HTTP clients, measured
target      https://127.0.0.1:34301/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

nanobase PlainHttpClient (socket, close): no TLS in this client, skipped
hand-written client (socket, pooled): no TLS in this client, skipped
warning: minreq 3 (rustls) failed 600 of 600 requests; first: invalid peer certificate: UnknownIssuer
client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     6.34 ms     6.56 ms     6.59 ms     6.25 ms         160
nanobase CurlHttpClient (child process)  warm      300     6.14 ms     6.56 ms     6.63 ms     6.15 ms         163
libcurl in-process (nyquest-backend-curl shape) cold      300     1.45 ms     1.54 ms     1.68 ms     1.46 ms         659
libcurl in-process (nyquest-backend-curl shape) warm        1    68.27 us    87.58 us    95.12 us    75.22 us       13288
ureq 3 (rustls)                          cold      300     1.10 ms     1.26 ms     1.42 ms     1.12 ms         859
ureq 3 (rustls)                          warm        1    70.49 us    90.30 us   100.61 us    75.86 us       13174
reqwest 0.12 blocking (rustls)           cold      300     1.44 ms     1.52 ms     1.68 ms     1.45 ms         513
reqwest 0.12 blocking (rustls)           warm        1   103.27 us   124.63 us   138.57 us   110.60 us        9036
nyquest 0.4 blocking (reqwest backend)   cold      300     1.36 ms     1.42 ms     1.61 ms     1.37 ms         605
nyquest 0.4 blocking (reqwest backend)   warm        1    70.87 us    87.94 us    94.57 us    77.25 us       12938
attohttpc 0.30 (rustls)                  cold      300     1.06 ms     1.12 ms     1.30 ms     1.07 ms         918
attohttpc 0.30 (rustls)                  warm      300     1.09 ms     1.21 ms     1.36 ms     1.11 ms         904
minreq 3 (rustls)                        cold        0        0 ns        0 ns        0 ns        0 ns        1666
minreq 3 (rustls)                        warm        0        0 ns        0 ns        0 ns        0 ns        1720

conns is how many connections the server opened for that measurement.
```

## The size of each client on its own

base: 623200 bytes
[1m[92m   Compiling[0m serde_json v1.0.157
[1m[92m   Compiling[0m serde v1.0.230
[1m[92m   Compiling[0m httparse v1.10.1
[1m[92m   Compiling[0m memchr v2.8.4
[1m[92m   Compiling[0m rustls v0.23.48
[1m[92m   Compiling[0m rustls-webpki v0.103.17
[1m[92m   Compiling[0m http v1.6.0
[1m[92m   Compiling[0m base64 v0.23.1
[1m[92m   Compiling[0m once_cell v1.21.4
[1m[92m   Compiling[0m ureq-proto v0.7.2
[1m[92m   Compiling[0m mosql v0.1.0 (/home/runner/work/mosql/mosql/rust)
[1m[92m   Compiling[0m ureq v3.6.0
[1m[92m   Compiling[0m mosql-core v0.1.0 (/home/runner/work/mosql/mosql/mosql-core)
[1m[92m   Compiling[0m uflite v0.1.0 (/home/runner/work/mosql/mosql/uflite)
[1m[92m   Compiling[0m nanobase v0.1.0 (/home/runner/work/mosql/mosql/nanobase)
[1m[92m   Compiling[0m http-compare v0.0.0 (/home/runner/work/mosql/mosql/rust/bench/compare/http)
[1m[92m   Compiling[0m http-market v0.0.0 (/home/runner/work/mosql/mosql/rust/bench/compare/http-market)
[1m[33mwarning[0m[1m: type alias `Answer` is never used[0m
  [1m[94m--> [0msrc/main.rs:22:6
   [1m[94m|[0m
[1m[94m22[0m [1m[94m|[0m type Answer = Result<(u16, Vec<u8>), String>;
   [1m[94m|[0m      [1m[33m^^^^^^[0m
   [1m[94m|[0m
   [1m[94m= [0m[1mnote[0m: `#[warn(dead_code)]` (part of `#[warn(unused)]`) on by default

[1m[33mwarning[0m: `http-market` (bin "http-market") generated 1 warning
[1m[92m    Finished[0m `release` profile [optimized] target(s) in 28.55s
ureq: 4899152 bytes
[1m[92m   Compiling[0m syn v3.0.10
[1m[92m   Compiling[0m cc v1.13.0
[1m[92m   Compiling[0m tokio v1.54.1
[1m[92m   Compiling[0m futures-sink v0.3.34
[1m[92m   Compiling[0m futures-util v0.3.34
[1m[92m   Compiling[0m ring v0.17.14
[1m[92m   Compiling[0m synstructure v0.14.0
[1m[92m   Compiling[0m zerovec-derive v0.11.7
[1m[92m   Compiling[0m zerofrom-derive v0.1.8
[1m[92m   Compiling[0m zerofrom v0.1.8
[1m[92m   Compiling[0m yoke-derive v0.8.4
[1m[92m   Compiling[0m displaydoc v0.2.7
[1m[92m   Compiling[0m serde_json v1.0.157
[1m[92m   Compiling[0m yoke v0.8.4
[1m[92m   Compiling[0m zerovec v0.11.9
[1m[92m   Compiling[0m tinystr v0.8.5
[1m[92m   Compiling[0m icu_locale_core v2.4.0
[1m[92m   Compiling[0m potential_utf v0.1.6
[1m[92m   Compiling[0m zerotrie v0.2.5
[1m[92m   Compiling[0m icu_provider v2.4.0
[1m[92m   Compiling[0m icu_collections v2.4.0
[1m[92m   Compiling[0m rustls v0.23.48
[1m[92m   Compiling[0m mosql v0.1.0 (/home/runner/work/mosql/mosql/rust)
[1m[92m   Compiling[0m hyper v1.13.1
[1m[92m   Compiling[0m icu_normalizer v2.4.0
[1m[92m   Compiling[0m icu_properties v2.4.0
[1m[92m   Compiling[0m futures-channel v0.3.34
[1m[92m   Compiling[0m tower v0.5.3
[1m[92m   Compiling[0m idna_adapter v1.2.2
[1m[92m   Compiling[0m hyper-util v0.1.21
[1m[92m   Compiling[0m idna v1.1.0
[1m[92m   Compiling[0m url v2.5.9
[1m[92m   Compiling[0m rustls-webpki v0.103.17
[1m[92m   Compiling[0m tower-http v0.6.11
[1m[92m   Compiling[0m uflite v0.1.0 (/home/runner/work/mosql/mosql/uflite)
[1m[92m   Compiling[0m mosql-core v0.1.0 (/home/runner/work/mosql/mosql/mosql-core)
[1m[92m   Compiling[0m nanobase v0.1.0 (/home/runner/work/mosql/mosql/nanobase)
[1m[92m   Compiling[0m tokio-rustls v0.26.6
[1m[92m   Compiling[0m hyper-rustls v0.27.10
[1m[92m   Compiling[0m reqwest v0.12.28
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
[1m[92m    Finished[0m `release` profile [optimized] target(s) in 36.86s
reqwest: 3547032 bytes
[1m[92m   Compiling[0m openssl-sys v0.9.118
[1m[92m   Compiling[0m openssl v0.10.82
[1m[92m   Compiling[0m native-tls v0.2.18
[1m[92m   Compiling[0m tokio-native-tls v0.3.1
[1m[92m   Compiling[0m hyper-tls v0.6.0
[1m[92m   Compiling[0m reqwest v0.12.28
[1m[92m   Compiling[0m nyquest-backend-reqwest v0.2.1
[1m[92m   Compiling[0m http-market v0.0.0 (/home/runner/work/mosql/mosql/rust/bench/compare/http-market)
[1m[33mwarning[0m[1m: function `authority` is never used[0m
  [1m[94m--> [0msrc/main.rs:16:4
   [1m[94m|[0m
[1m[94m16[0m [1m[94m|[0m fn authority() -> Option<Vec<u8>> {
   [1m[94m|[0m    [1m[33m^^^^^^^^^[0m
   [1m[94m|[0m
   [1m[94m= [0m[1mnote[0m: `#[warn(dead_code)]` (part of `#[warn(unused)]`) on by default

[1m[33mwarning[0m: `http-market` (bin "http-market") generated 1 warning
[1m[92m    Finished[0m `release` profile [optimized] target(s) in 16.12s
nyquest: 2211288 bytes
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
[1m[92m    Finished[0m `release` profile [optimized] target(s) in 16.78s
attohttpc: 4940768 bytes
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
[1m[92m    Finished[0m `release` profile [optimized] target(s) in 13.93s
minreq: 4498728 bytes
