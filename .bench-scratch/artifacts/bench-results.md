## The clients this repository ships, over plain HTTP

```
nanobase — the HTTP clients, measured
target      http://127.0.0.1:43123/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     5.67 ms     6.06 ms     6.21 ms     5.67 ms         176
nanobase CurlHttpClient (child process)  warm      300     5.90 ms     6.22 ms     6.63 ms     5.91 ms         169
nanobase PlainHttpClient (socket, pooled) cold      300    94.54 us   124.90 us   169.64 us    98.78 us        9102
nanobase PlainHttpClient (socket, pooled) warm        1    24.98 us    30.39 us    41.70 us    26.80 us       37248
nanobase CurlFfiHttpClient (in-process libcurl) cold      300   121.20 us   143.30 us   256.77 us   127.08 us        6780
nanobase CurlFfiHttpClient (in-process libcurl) warm        1    32.95 us    37.09 us    54.83 us    34.47 us       28983
hand-written client (socket, pooled)     cold      300    91.87 us   111.44 us   143.97 us    93.57 us        9549
hand-written client (socket, pooled)     warm        1    27.11 us    28.68 us    60.14 us    27.50 us       36313
libcurl in-process (nyquest-backend-curl shape) cold      300   120.20 us   427.11 us   593.71 us   156.26 us        5464
libcurl in-process (nyquest-backend-curl shape) warm        1    31.83 us    39.96 us    55.40 us    33.16 us       30125

conns is how many connections the server opened for that measurement.
```

## The clients this repository ships, over TLS

```
listening
nanobase — the HTTP clients, measured
target      https://127.0.0.1:37137/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

nanobase PlainHttpClient (socket, pooled): no TLS in this client, skipped
hand-written client (socket, pooled): no TLS in this client, skipped
client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300    10.10 ms    10.44 ms    10.76 ms    10.10 ms          99
nanobase CurlHttpClient (child process)  warm      300     9.91 ms    10.37 ms    10.84 ms     9.90 ms         101
nanobase CurlFfiHttpClient (in-process libcurl) cold      300     1.70 ms     1.79 ms     1.98 ms     1.71 ms         561
nanobase CurlFfiHttpClient (in-process libcurl) warm        1   142.34 us   164.16 us   172.18 us   133.21 us        7504
libcurl in-process (nyquest-backend-curl shape) cold      300     1.70 ms     1.77 ms     1.99 ms     1.70 ms         565
libcurl in-process (nyquest-backend-curl shape) warm        1    83.25 us   150.93 us   164.01 us   104.60 us        9556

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
[1m[92m  Downloaded[0m form_urlencoded v1.2.3
[1m[92m  Downloaded[0m atomic-waker v1.1.2
[1m[92m  Downloaded[0m getrandom v0.2.17
[1m[92m  Downloaded[0m http-body-util v0.1.5
[1m[92m  Downloaded[0m getrandom v0.4.4
[1m[92m  Downloaded[0m adler2 v2.0.1
[1m[92m  Downloaded[0m futures-sink v0.3.34
[1m[92m  Downloaded[0m bytes v1.12.2
[1m[92m  Downloaded[0m quote v1.0.47
[1m[92m  Downloaded[0m icu_normalizer_data v2.4.0
[1m[92m  Downloaded[0m futures-task v0.3.34
[1m[92m  Downloaded[0m foreign-types v0.3.2
[1m[92m  Downloaded[0m cmake v0.1.58
[1m[92m  Downloaded[0m fs_extra v1.3.0
[1m[92m  Downloaded[0m futures-executor v0.3.34
[1m[92m  Downloaded[0m cfg_aliases v0.2.2
[1m[92m  Downloaded[0m futures-core v0.3.34
[1m[92m  Downloaded[0m futures-io v0.3.34
[1m[92m  Downloaded[0m dunce v1.0.5
[1m[92m  Downloaded[0m foreign-types-shared v0.1.1
[1m[92m  Downloaded[0m http-body v1.1.0
[1m[92m  Downloaded[0m tinyvec v1.13.3
[1m[92m  Downloaded[0m tinystr v0.8.5
[1m[92m  Downloaded[0m document-features v0.2.12
[1m[92m  Downloaded[0m percent-encoding v2.3.2
[1m[92m  Downloaded[0m sync_wrapper v1.0.3
[1m[92m  Downloaded[0m thiserror v2.0.21
[1m[92m  Downloaded[0m try-lock v0.2.5
[1m[92m  Downloaded[0m time-core v0.1.9
[1m[92m  Downloaded[0m thiserror-impl v2.0.21
[1m[92m  Downloaded[0m futures-macro v0.3.34
[1m[92m  Downloaded[0m openssl-probe v0.2.2
[1m[92m  Downloaded[0m smallvec v1.16.6
[1m[92m  Downloaded[0m synstructure v0.14.0
[1m[92m  Downloaded[0m time-macros v0.2.32
[1m[92m  Downloaded[0m tower-layer v0.3.3
[1m[92m  Downloaded[0m hyper-tls v0.6.0
[1m[92m  Downloaded[0m idna_adapter v1.2.2
[1m[92m  Downloaded[0m num-conv v0.2.2
[1m[92m  Downloaded[0m futures v0.3.34
[1m[92m  Downloaded[0m jobserver v0.1.35
[1m[92m  Downloaded[0m tower-service v0.3.3
[1m[92m  Downloaded[0m zerofrom v0.1.8
[1m[92m  Downloaded[0m openssl-macros v0.1.1
[1m[92m  Downloaded[0m native-tls v0.2.18
[1m[92m  Downloaded[0m nyquest-interface v0.4.0
[1m[92m  Downloaded[0m potential_utf v0.1.6
[1m[92m  Downloaded[0m powerfmt v0.2.1
[1m[92m  Downloaded[0m psl-types v2.0.11
[1m[92m  Downloaded[0m rand_pcg v0.10.3
[1m[92m  Downloaded[0m serde_urlencoded v0.7.1
[1m[92m  Downloaded[0m shlex v2.0.1
[1m[92m  Downloaded[0m simd-adler32 v0.3.10
[1m[92m  Downloaded[0m stable_deref_trait v1.2.1
[1m[92m  Downloaded[0m utf8-zero v0.8.1
[1m[92m  Downloaded[0m version_check v0.9.5
[1m[92m  Downloaded[0m want v0.3.2
[1m[92m  Downloaded[0m yoke-derive v0.8.4
[1m[92m  Downloaded[0m zerofrom-derive v0.1.8
[1m[92m  Downloaded[0m base64 v0.22.1
[1m[92m  Downloaded[0m chacha20 v0.10.2
[1m[92m  Downloaded[0m displaydoc v0.2.7
[1m[92m  Downloaded[0m find-msvc-tools v0.1.17
[1m[92m  Downloaded[0m futures-channel v0.3.34
[1m[92m  Downloaded[0m lru-slab v0.1.3
[1m[92m  Downloaded[0m nyquest v0.4.0
[1m[92m  Downloaded[0m nyquest-backend-reqwest v0.2.1
[1m[92m  Downloaded[0m pkg-config v0.3.34
[1m[92m  Downloaded[0m rand_core v0.10.1
[1m[92m  Downloaded[0m rustc-hash v2.1.4
[1m[92m  Downloaded[0m slab v0.4.12
[1m[92m  Downloaded[0m subtle v2.6.1
[1m[92m  Downloaded[0m untrusted v0.9.0
[1m[92m  Downloaded[0m utf8_iter v1.1.0
[1m[92m  Downloaded[0m writeable v0.6.4
[1m[92m  Downloaded[0m zeroize v1.9.2
[1m[92m  Downloaded[0m zerovec-derive v0.11.7
[1m[92m  Downloaded[0m cookie v0.18.3
[1m[92m  Downloaded[0m cookie_store v0.22.1
[1m[92m  Downloaded[0m crc32fast v1.5.6
[1m[92m  Downloaded[0m deranged v0.5.9
[1m[92m  Downloaded[0m hyper-rustls v0.27.10
[1m[92m  Downloaded[0m ipnet v2.12.3
[1m[92m  Downloaded[0m litemap v0.8.3
[1m[92m  Downloaded[0m minreq v3.0.0
[1m[92m  Downloaded[0m once_cell v1.21.4
[1m[92m  Downloaded[0m pin-project-lite v0.2.19
[1m[92m  Downloaded[0m quinn-udp v0.5.16
[1m[92m  Downloaded[0m rustls-pki-types v1.16.0
[1m[92m  Downloaded[0m socket2 v0.6.5
[1m[92m  Downloaded[0m tokio-native-tls v0.3.1
[1m[92m  Downloaded[0m tokio-rustls v0.26.6
[1m[92m  Downloaded[0m unicode-ident v1.0.27
[1m[92m  Downloaded[0m utf_types v1.0.0
[1m[92m  Downloaded[0m yoke v0.8.4
[1m[92m  Downloaded[0m attohttpc v0.30.1
[1m[92m  Downloaded[0m bitflags v2.13.2
[1m[92m  Downloaded[0m log v0.4.35
[1m[92m  Downloaded[0m miniz_oxide v0.9.1
[1m[92m  Downloaded[0m openssl-sys v0.9.118
[1m[92m  Downloaded[0m proc-macro2 v1.0.107
[1m[92m  Downloaded[0m publicsuffix v2.3.0
[1m[92m  Downloaded[0m ryu v1.0.23
[1m[92m  Downloaded[0m serde_derive v1.0.230
[1m[92m  Downloaded[0m tracing-core v0.1.36
[1m[92m  Downloaded[0m flate2 v1.1.11
[1m[92m  Downloaded[0m icu_locale_core v2.4.0
[1m[92m  Downloaded[0m icu_provider v2.4.0
[1m[92m  Downloaded[0m litrs v1.1.0
[1m[92m  Downloaded[0m quinn v0.11.12
[1m[92m  Downloaded[0m rustls-webpki v0.103.17
[1m[92m  Downloaded[0m ureq-proto v0.7.2
[1m[92m  Downloaded[0m url v2.5.9
[1m[92m  Downloaded[0m zerotrie v0.2.5
[1m[92m  Downloaded[0m base64 v0.23.1
[1m[92m  Downloaded[0m icu_collections v2.4.0
[1m[92m  Downloaded[0m mio v1.2.5
[1m[92m  Downloaded[0m rand v0.10.4
[1m[92m  Downloaded[0m cc v1.13.0
[1m[92m  Downloaded[0m tower v0.5.3
[1m[92m  Downloaded[0m http v1.6.0
[1m[92m  Downloaded[0m hyper-util v0.1.21
[1m[92m  Downloaded[0m icu_properties v2.4.0
[1m[92m  Downloaded[0m tokio-util v0.7.20
[1m[92m  Downloaded[0m zerovec v0.11.9
[1m[92m  Downloaded[0m futures-util v0.3.34
[1m[92m  Downloaded[0m idna v1.1.0
[1m[92m  Downloaded[0m reqwest v0.12.28
[1m[92m  Downloaded[0m aws-lc-rs v1.19.0
[1m[92m  Downloaded[0m hyper v1.13.1
[1m[92m  Downloaded[0m icu_properties_data v2.4.0
[1m[92m  Downloaded[0m tower-http v0.6.11
[1m[92m  Downloaded[0m time v0.3.55
[1m[92m  Downloaded[0m ureq v3.6.0
[1m[92m  Downloaded[0m webpki-roots v1.0.12
[1m[92m  Downloaded[0m vcpkg v0.2.15
[1m[92m  Downloaded[0m zlib-rs v0.6.9
[1m[92m  Downloaded[0m syn v3.0.10
[1m[92m  Downloaded[0m quinn-proto v0.11.19
[1m[92m  Downloaded[0m openssl v0.10.82
[1m[92m  Downloaded[0m syn v2.0.119
[1m[92m  Downloaded[0m rustls v0.23.48
[1m[92m  Downloaded[0m tracing v0.1.44
[1m[92m  Downloaded[0m icu_normalizer v2.4.0
[1m[92m  Downloaded[0m libc v0.2.191
[1m[92m  Downloaded[0m tokio v1.54.1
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
[1m[92m   Compiling[0m syn v3.0.10
[1m[92m   Compiling[0m jobserver v0.1.35
[1m[92m   Compiling[0m hybrid-array v0.4.15
[1m[92m   Compiling[0m itoa v1.0.19
[1m[92m   Compiling[0m cc v1.13.0
[1m[92m   Compiling[0m stable_deref_trait v1.2.1
[1m[92m   Compiling[0m memchr v2.8.4
[1m[92m   Compiling[0m crypto-common v0.2.2
[1m[92m   Compiling[0m bytes v1.12.2
[1m[92m   Compiling[0m pin-project-lite v0.2.19
[1m[92m   Compiling[0m cmake v0.1.58
[1m[92m   Compiling[0m dunce v1.0.5
[1m[92m   Compiling[0m fs_extra v1.3.0
[1m[92m   Compiling[0m block-buffer v0.12.2
[1m[92m   Compiling[0m smallvec v1.16.6
[1m[92m   Compiling[0m aws-lc-sys v0.47.0
[1m[92m   Compiling[0m futures-core v0.3.34
[1m[92m   Compiling[0m cmov v0.5.4
[1m[92m   Compiling[0m utf_types v1.0.0
[1m[92m   Compiling[0m ctutils v0.4.9
[1m[92m   Compiling[0m serde_core v1.0.230
[1m[92m   Compiling[0m litemap v0.8.3
[1m[92m   Compiling[0m log v0.4.35
[1m[92m   Compiling[0m writeable v0.6.4
[1m[92m   Compiling[0m percent-encoding v2.3.2
[1m[92m   Compiling[0m utf8_iter v1.1.0
[1m[92m   Compiling[0m synstructure v0.14.0
[1m[92m   Compiling[0m ring v0.17.14
[1m[92m   Compiling[0m http v1.6.0
[1m[92m   Compiling[0m httparse v1.10.1
[1m[92m   Compiling[0m icu_normalizer_data v2.4.0
[1m[92m   Compiling[0m aws-lc-rs v1.19.0
[1m[92m   Compiling[0m icu_properties_data v2.4.0
[1m[92m   Compiling[0m once_cell v1.21.4
[1m[92m   Compiling[0m zeroize v1.9.2
[1m[92m   Compiling[0m zerofrom-derive v0.1.8
[1m[92m   Compiling[0m yoke-derive v0.8.4
[1m[92m   Compiling[0m zerofrom v0.1.8
[1m[92m   Compiling[0m zerovec-derive v0.11.7
[1m[92m   Compiling[0m yoke v0.8.4
[1m[92m   Compiling[0m displaydoc v0.2.7
[1m[92m   Compiling[0m zerotrie v0.2.5
[1m[92m   Compiling[0m zerovec v0.11.9
[1m[92m   Compiling[0m tinystr v0.8.5
[1m[92m   Compiling[0m icu_locale_core v2.4.0
[1m[92m   Compiling[0m potential_utf v0.1.6
[1m[92m   Compiling[0m icu_provider v2.4.0
[1m[92m   Compiling[0m icu_collections v2.4.0
[1m[92m   Compiling[0m mio v1.2.5
[1m[92m   Compiling[0m socket2 v0.6.5
[1m[92m   Compiling[0m futures-sink v0.3.34
[1m[92m   Compiling[0m zmij v1.0.23
[1m[92m   Compiling[0m vcpkg v0.2.15
[1m[92m   Compiling[0m serde v1.0.230
[1m[92m   Compiling[0m tokio v1.54.1
[1m[92m   Compiling[0m openssl-sys v0.9.118
[1m[92m   Compiling[0m futures-channel v0.3.34
[1m[92m   Compiling[0m futures-macro v0.3.34
[1m[92m   Compiling[0m rustls-pki-types v1.16.0
[1m[92m   Compiling[0m getrandom v0.2.17
[1m[92m   Compiling[0m futures-task v0.3.34
[1m[92m   Compiling[0m slab v0.4.12
[1m[92m   Compiling[0m serde_json v1.0.157
[1m[92m   Compiling[0m futures-io v0.3.34
[1m[92m   Compiling[0m equivalent v1.0.3
[1m[92m   Compiling[0m hashbrown v0.17.2
[1m[92m   Compiling[0m untrusted v0.9.0
[1m[92m   Compiling[0m cpufeatures v0.3.1
[1m[92m   Compiling[0m indexmap v2.14.2
[1m[92m   Compiling[0m futures-util v0.3.34
[1m[92m   Compiling[0m icu_properties v2.4.0
[1m[92m   Compiling[0m icu_normalizer v2.4.0
[1m[92m   Compiling[0m inout v0.2.6
[1m[92m   Compiling[0m foldhash v0.2.0
[1m[92m   Compiling[0m rustls v0.23.48
[1m[92m   Compiling[0m idna_adapter v1.2.2
[1m[92m   Compiling[0m http-body v1.1.0
[1m[92m   Compiling[0m digest v0.11.3
[1m[92m   Compiling[0m subtle v2.6.1
[1m[92m   Compiling[0m idna v1.1.0
[1m[92m   Compiling[0m cipher v0.5.2
[1m[92m   Compiling[0m form_urlencoded v1.2.3
[1m[92m   Compiling[0m syn v2.0.119
[1m[92m   Compiling[0m tower-service v0.3.3
[1m[92m   Compiling[0m base64 v0.23.1
[1m[92m   Compiling[0m try-lock v0.2.5
[1m[92m   Compiling[0m bitflags v2.13.2
[1m[92m   Compiling[0m foreign-types-shared v0.1.1
[1m[92m   Compiling[0m openssl v0.10.82
[1m[92m   Compiling[0m foreign-types v0.3.2
[1m[92m   Compiling[0m want v0.3.2
[1m[92m   Compiling[0m webpki-roots v1.0.12
[1m[92m   Compiling[0m tracing-core v0.1.36
[1m[92m   Compiling[0m atomic-waker v1.1.2
[1m[92m   Compiling[0m num-conv v0.2.2
[1m[92m   Compiling[0m version_check v0.9.5
[1m[92m   Compiling[0m time-core v0.1.9
[1m[92m   Compiling[0m native-tls v0.2.18
[1m[92m   Compiling[0m cpubits v0.1.1
[1m[92m   Compiling[0m time-macros v0.2.32
[1m[92m   Compiling[0m cookie v0.18.3
[1m[92m   Compiling[0m hyper v1.13.1
[1m[92m   Compiling[0m openssl-macros v0.1.1
[1m[92m   Compiling[0m tracing v0.1.44
[1m[92m   Compiling[0m url v2.5.9
[1m[92m   Compiling[0m universal-hash v0.6.1
[1m[92m   Compiling[0m openssl-probe v0.2.2
[1m[92m   Compiling[0m ipnet v2.12.3
[1m[92m   Compiling[0m thiserror v2.0.21
[1m[92m   Compiling[0m deranged v0.5.9
[1m[92m   Compiling[0m powerfmt v0.2.1
[1m[92m   Compiling[0m hyper-util v0.1.21
[1m[92m   Compiling[0m time v0.3.55
[1m[92m   Compiling[0m polyval v0.7.3
[1m[92m   Compiling[0m mosql v0.1.0 (/home/runner/work/mosql/mosql/rust)
[1m[92m   Compiling[0m hmac v0.13.0
[1m[92m   Compiling[0m sha2 v0.11.3
[1m[92m   Compiling[0m thiserror-impl v2.0.21
[1m[92m   Compiling[0m sync_wrapper v1.0.3
[1m[92m   Compiling[0m crc32fast v1.5.6
[1m[92m   Compiling[0m tower-layer v0.3.3
[1m[92m   Compiling[0m psl-types v2.0.11
[1m[92m   Compiling[0m litrs v1.1.0
[1m[92m   Compiling[0m publicsuffix v2.3.0
[1m[92m   Compiling[0m document-features v0.2.12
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
[1m[92m   Compiling[0m adler2 v2.0.1
[1m[92m   Compiling[0m base64ct v1.8.3
[1m[92m   Compiling[0m simd-adler32 v0.3.10
[1m[92m   Compiling[0m base64 v0.22.1
[1m[92m   Compiling[0m nanobase v0.1.0 (/home/runner/work/mosql/mosql/nanobase)
[1m[92m   Compiling[0m ryu v1.0.23
[1m[92m   Compiling[0m serde_urlencoded v0.7.1
[1m[92m   Compiling[0m miniz_oxide v0.9.1
[1m[92m   Compiling[0m cookie_store v0.22.1
[1m[92m   Compiling[0m argon2 v0.6.0
[1m[92m   Compiling[0m mosql-core v0.1.0 (/home/runner/work/mosql/mosql/mosql-core)
[1m[92m   Compiling[0m uflite v0.1.0 (/home/runner/work/mosql/mosql/uflite)
[1m[92m   Compiling[0m hyper-tls v0.6.0
[1m[92m   Compiling[0m aes-gcm v0.11.1
[1m[92m   Compiling[0m scrypt v0.12.0
[1m[92m   Compiling[0m tower-http v0.6.11
[1m[92m   Compiling[0m nyquest-interface v0.4.0
[1m[92m   Compiling[0m futures-executor v0.3.34
[1m[92m   Compiling[0m http-compare v0.0.0 (/home/runner/work/mosql/mosql/rust/bench/compare/http)
[1m[92m   Compiling[0m futures v0.3.34
[1m[92m   Compiling[0m flate2 v1.1.11
[1m[92m   Compiling[0m ureq-proto v0.7.2
[1m[92m   Compiling[0m utf8-zero v0.8.1
[1m[92m   Compiling[0m nyquest v0.4.0
[1m[92m   Compiling[0m rustls-webpki v0.103.17
[1m[92m   Compiling[0m tokio-rustls v0.26.6
[1m[92m   Compiling[0m minreq v3.0.0
[1m[92m   Compiling[0m ureq v3.6.0
[1m[92m   Compiling[0m hyper-rustls v0.27.10
[1m[92m   Compiling[0m reqwest v0.12.28
[1m[92m   Compiling[0m attohttpc v0.30.1
[1m[92m   Compiling[0m nyquest-backend-reqwest v0.2.1
[1m[92m   Compiling[0m http-market v0.0.0 (/home/runner/work/mosql/mosql/rust/bench/compare/http-market)
[1m[33mwarning[0m[1m: variable does not need to be mutable[0m
  [1m[94m--> [0msrc/main.rs:81:21
   [1m[94m|[0m
[1m[94m81[0m [1m[94m|[0m                 let mut response = client.get(url).send().map_err(|e| e.to_string())?;
   [1m[94m|[0m                     [1m[94m----[0m[1m[33m^^^^^^^^[0m
   [1m[94m|[0m                     [1m[94m|[0m
   [1m[94m|[0m                     [1m[94mhelp: remove this `mut`[0m
   [1m[94m|[0m
   [1m[94m= [0m[1mnote[0m: `#[warn(unused_mut)]` (part of `#[warn(unused)]`) on by default

[1m[33mwarning[0m: `http-market` (bin "http-market") generated 1 warning (run `cargo fix --bin "http-market" -p http-market` to apply 1 suggestion)
[1m[92m    Finished[0m `release` profile [optimized] target(s) in 1m 28s
nanobase — the HTTP clients, measured
target      http://127.0.0.1:44209/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     6.02 ms     6.28 ms     6.33 ms     6.01 ms         166
nanobase CurlHttpClient (child process)  warm      300     6.02 ms     6.33 ms     6.44 ms     6.01 ms         166
nanobase PlainHttpClient (socket, pooled) cold      300    91.48 us   114.40 us   152.75 us    94.96 us        9428
nanobase PlainHttpClient (socket, pooled) warm        1    25.60 us    30.89 us    49.01 us    27.77 us       35958
nanobase CurlFfiHttpClient (in-process libcurl) cold      300   120.09 us   142.89 us   162.90 us   124.27 us        6912
nanobase CurlFfiHttpClient (in-process libcurl) warm        1    34.15 us    46.53 us    66.91 us    37.26 us       26812
hand-written client (socket, pooled)     cold      300    92.52 us   114.42 us   138.36 us    93.95 us        9489
hand-written client (socket, pooled)     warm        1    24.39 us    27.06 us    59.11 us    25.51 us       38949
libcurl in-process (nyquest-backend-curl shape) cold      300   117.98 us   145.16 us   158.45 us   120.70 us        7141
libcurl in-process (nyquest-backend-curl shape) warm        1    37.89 us    44.78 us    61.89 us    37.48 us       26656
ureq 3 (rustls)                          cold      300   101.06 us   128.20 us   160.96 us   106.37 us        8405
ureq 3 (rustls)                          warm        1    29.49 us    35.79 us    73.98 us    31.43 us       31778
reqwest 0.12 blocking (rustls)           cold      300     8.63 ms     8.82 ms     8.90 ms     8.62 ms         108
reqwest 0.12 blocking (rustls)           warm        1    49.13 us    57.58 us    68.76 us    50.99 us       19599
nyquest 0.4 blocking (reqwest backend)   cold      300     8.51 ms     8.75 ms     9.05 ms     8.52 ms         110
nyquest 0.4 blocking (reqwest backend)   warm        1    34.20 us    38.84 us    53.91 us    35.78 us       27916
attohttpc 0.30 (rustls)                  cold      300   113.48 us   140.86 us   172.58 us   118.23 us        8448
attohttpc 0.30 (rustls)                  warm      300   113.50 us   143.33 us   192.43 us   118.10 us        8464
minreq 3 (rustls)                        cold      300   104.24 us   132.68 us   159.30 us   107.34 us        9305
minreq 3 (rustls)                        warm      300   103.72 us   131.39 us   160.91 us   107.35 us        9309

conns is how many connections the server opened for that measurement.
```

## The clients from the market, over TLS

```
listening
nanobase — the HTTP clients, measured
target      https://127.0.0.1:44663/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

nanobase PlainHttpClient (socket, pooled): no TLS in this client, skipped
hand-written client (socket, pooled): no TLS in this client, skipped
warning: minreq 3 (rustls) failed 600 of 600 requests; first: invalid peer certificate: UnknownIssuer
client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300    10.16 ms    10.62 ms    10.79 ms    10.14 ms          99
nanobase CurlHttpClient (child process)  warm      300     9.86 ms    10.44 ms    10.53 ms     9.91 ms         101
nanobase CurlFfiHttpClient (in-process libcurl) cold      300     1.78 ms     1.89 ms     2.08 ms     1.78 ms         538
nanobase CurlFfiHttpClient (in-process libcurl) warm        1    87.38 us   112.04 us   140.15 us    96.87 us       10320
libcurl in-process (nyquest-backend-curl shape) cold      300     1.78 ms     1.87 ms     2.10 ms     1.79 ms         536
libcurl in-process (nyquest-backend-curl shape) warm        1   135.69 us   158.35 us   167.25 us   127.24 us        7856
ureq 3 (rustls)                          cold      300     1.22 ms     1.33 ms     1.57 ms     1.24 ms         780
ureq 3 (rustls)                          warm        1   119.80 us   144.74 us   151.12 us   127.12 us        7858
reqwest 0.12 blocking (rustls)           cold      300     2.06 ms     2.21 ms     2.39 ms     2.06 ms         462
reqwest 0.12 blocking (rustls)           warm        1   119.20 us   146.75 us   163.01 us   128.97 us        7750
nyquest 0.4 blocking (reqwest backend)   cold      300     1.86 ms     1.95 ms     2.17 ms     1.88 ms         517
nyquest 0.4 blocking (reqwest backend)   warm        1    89.06 us   113.53 us   135.24 us    97.81 us       10220
attohttpc 0.30 (rustls)                  cold      300     1.22 ms     1.29 ms     1.57 ms     1.23 ms         816
attohttpc 0.30 (rustls)                  warm      300     1.25 ms     1.32 ms     1.55 ms     1.26 ms         795
minreq 3 (rustls)                        cold        0        0 ns        0 ns        0 ns        0 ns        1337
minreq 3 (rustls)                        warm        0        0 ns        0 ns        0 ns        0 ns        1328

conns is how many connections the server opened for that measurement.
```

## The size of each client on its own

base: 648056 bytes
[1m[92m   Compiling[0m serde v1.0.230
[1m[92m   Compiling[0m serde_json v1.0.157
[1m[92m   Compiling[0m httparse v1.10.1
[1m[92m   Compiling[0m memchr v2.8.4
[1m[92m   Compiling[0m rustls v0.23.48
[1m[92m   Compiling[0m http v1.6.0
[1m[92m   Compiling[0m rustls-webpki v0.103.17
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
  [1m[94m--> [0msrc/main.rs:31:6
   [1m[94m|[0m
[1m[94m31[0m [1m[94m|[0m type Answer = Result<(u16, Vec<u8>), String>;
   [1m[94m|[0m      [1m[33m^^^^^^[0m
   [1m[94m|[0m
   [1m[94m= [0m[1mnote[0m: `#[warn(dead_code)]` (part of `#[warn(unused)]`) on by default

[1m[33mwarning[0m: `http-market` (bin "http-market") generated 1 warning
[1m[92m    Finished[0m `release` profile [optimized] target(s) in 33.09s
ureq: 4923272 bytes
[1m[92m   Compiling[0m syn v3.0.10
[1m[92m   Compiling[0m cc v1.13.0
[1m[92m   Compiling[0m tokio v1.54.1
[1m[92m   Compiling[0m futures-sink v0.3.34
[1m[92m   Compiling[0m serde_json v1.0.157
[1m[92m   Compiling[0m ring v0.17.14
[1m[92m   Compiling[0m synstructure v0.14.0
[1m[92m   Compiling[0m zerovec-derive v0.11.7
[1m[92m   Compiling[0m zerofrom-derive v0.1.8
[1m[92m   Compiling[0m zerofrom v0.1.8
[1m[92m   Compiling[0m yoke-derive v0.8.4
[1m[92m   Compiling[0m displaydoc v0.2.7
[1m[92m   Compiling[0m futures-util v0.3.34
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
[1m[92m   Compiling[0m icu_properties v2.4.0
[1m[92m   Compiling[0m icu_normalizer v2.4.0
[1m[92m   Compiling[0m futures-channel v0.3.34
[1m[92m   Compiling[0m hyper-util v0.1.21
[1m[92m   Compiling[0m idna_adapter v1.2.2
[1m[92m   Compiling[0m idna v1.1.0
[1m[92m   Compiling[0m url v2.5.9
[1m[92m   Compiling[0m tower v0.5.3
[1m[92m   Compiling[0m tower-http v0.6.11
[1m[92m   Compiling[0m rustls-webpki v0.103.17
[1m[92m   Compiling[0m mosql-core v0.1.0 (/home/runner/work/mosql/mosql/mosql-core)
[1m[92m   Compiling[0m uflite v0.1.0 (/home/runner/work/mosql/mosql/uflite)
[1m[92m   Compiling[0m nanobase v0.1.0 (/home/runner/work/mosql/mosql/nanobase)
[1m[92m   Compiling[0m tokio-rustls v0.26.6
[1m[92m   Compiling[0m hyper-rustls v0.27.10
[1m[92m   Compiling[0m reqwest v0.12.28
[1m[92m   Compiling[0m http-compare v0.0.0 (/home/runner/work/mosql/mosql/rust/bench/compare/http)
[1m[92m   Compiling[0m http-market v0.0.0 (/home/runner/work/mosql/mosql/rust/bench/compare/http-market)
[1m[33mwarning[0m[1m: variable does not need to be mutable[0m
  [1m[94m--> [0msrc/main.rs:81:21
   [1m[94m|[0m
[1m[94m81[0m [1m[94m|[0m                 let mut response = client.get(url).send().map_err(|e| e.to_string())?;
   [1m[94m|[0m                     [1m[94m----[0m[1m[33m^^^^^^^^[0m
   [1m[94m|[0m                     [1m[94m|[0m
   [1m[94m|[0m                     [1m[94mhelp: remove this `mut`[0m
   [1m[94m|[0m
   [1m[94m= [0m[1mnote[0m: `#[warn(unused_mut)]` (part of `#[warn(unused)]`) on by default

[1m[33mwarning[0m[1m: type alias `Answer` is never used[0m
  [1m[94m--> [0msrc/main.rs:31:6
   [1m[94m|[0m
[1m[94m31[0m [1m[94m|[0m type Answer = Result<(u16, Vec<u8>), String>;
   [1m[94m|[0m      [1m[33m^^^^^^[0m
   [1m[94m|[0m
   [1m[94m= [0m[1mnote[0m: `#[warn(dead_code)]` (part of `#[warn(unused)]`) on by default

[1m[33mwarning[0m: `http-market` (bin "http-market") generated 2 warnings (run `cargo fix --bin "http-market" -p http-market` to apply 1 suggestion)
[1m[92m    Finished[0m `release` profile [optimized] target(s) in 42.21s
reqwest: 3570952 bytes
[1m[92m   Compiling[0m openssl-sys v0.9.118
[1m[92m   Compiling[0m openssl v0.10.82
[1m[92m   Compiling[0m native-tls v0.2.18
[1m[92m   Compiling[0m tokio-native-tls v0.3.1
[1m[92m   Compiling[0m hyper-tls v0.6.0
[1m[92m   Compiling[0m reqwest v0.12.28
[1m[92m   Compiling[0m nyquest-backend-reqwest v0.2.1
[1m[92m   Compiling[0m http-market v0.0.0 (/home/runner/work/mosql/mosql/rust/bench/compare/http-market)
[1m[33mwarning[0m[1m: function `authority` is never used[0m
  [1m[94m--> [0msrc/main.rs:20:4
   [1m[94m|[0m
[1m[94m20[0m [1m[94m|[0m fn authority() -> Option<&'static [u8]> {
   [1m[94m|[0m    [1m[33m^^^^^^^^^[0m
   [1m[94m|[0m
   [1m[94m= [0m[1mnote[0m: `#[warn(dead_code)]` (part of `#[warn(unused)]`) on by default

[1m[33mwarning[0m: `http-market` (bin "http-market") generated 1 warning
[1m[92m    Finished[0m `release` profile [optimized] target(s) in 18.88s
nyquest: 2235584 bytes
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
[1m[33mwarning[0m[1m: type alias `Answer` is never used[0m
  [1m[94m--> [0msrc/main.rs:31:6
   [1m[94m|[0m
[1m[94m31[0m [1m[94m|[0m type Answer = Result<(u16, Vec<u8>), String>;
   [1m[94m|[0m      [1m[33m^^^^^^[0m
   [1m[94m|[0m
   [1m[94m= [0m[1mnote[0m: `#[warn(dead_code)]` (part of `#[warn(unused)]`) on by default

[1m[33mwarning[0m: `http-market` (bin "http-market") generated 1 warning
[1m[92m    Finished[0m `release` profile [optimized] target(s) in 19.74s
attohttpc: 4965184 bytes
[1m[92m   Compiling[0m rustls-webpki v0.103.17
[1m[92m   Compiling[0m rustls v0.23.48
[1m[92m   Compiling[0m minreq v3.0.0
[1m[92m   Compiling[0m http-market v0.0.0 (/home/runner/work/mosql/mosql/rust/bench/compare/http-market)
[1m[33mwarning[0m[1m: function `authority` is never used[0m
  [1m[94m--> [0msrc/main.rs:20:4
   [1m[94m|[0m
[1m[94m20[0m [1m[94m|[0m fn authority() -> Option<&'static [u8]> {
   [1m[94m|[0m    [1m[33m^^^^^^^^^[0m
   [1m[94m|[0m
   [1m[94m= [0m[1mnote[0m: `#[warn(dead_code)]` (part of `#[warn(unused)]`) on by default

[1m[33mwarning[0m[1m: type alias `Answer` is never used[0m
  [1m[94m--> [0msrc/main.rs:31:6
   [1m[94m|[0m
[1m[94m31[0m [1m[94m|[0m type Answer = Result<(u16, Vec<u8>), String>;
   [1m[94m|[0m      [1m[33m^^^^^^[0m

[1m[33mwarning[0m: `http-market` (bin "http-market") generated 2 warnings
[1m[92m    Finished[0m `release` profile [optimized] target(s) in 16.29s
minreq: 4522096 bytes
