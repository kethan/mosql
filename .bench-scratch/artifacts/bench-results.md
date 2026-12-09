## The clients this repository ships, over plain HTTP

```
nanobase — the HTTP clients, measured
target      http://127.0.0.1:37137/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     4.35 ms     4.76 ms     5.13 ms     4.42 ms         226
nanobase CurlHttpClient (child process)  warm      300     4.35 ms     4.60 ms     4.78 ms     4.37 ms         229
nanobase PlainHttpClient (socket, close) cold      300   104.52 us   139.60 us   158.69 us   107.74 us        9273
nanobase PlainHttpClient (socket, close) warm      300    98.49 us   123.23 us   148.42 us   102.38 us        9761
hand-written client (socket, pooled)     cold      300    81.38 us   102.42 us   125.65 us    84.72 us       10539
hand-written client (socket, pooled)     warm        1    28.34 us    34.14 us    45.00 us    28.60 us       34905
libcurl in-process (nyquest-backend-curl shape) cold      300   112.86 us   143.08 us   206.37 us   117.76 us        7313
libcurl in-process (nyquest-backend-curl shape) warm        1    31.61 us    39.97 us    61.43 us    33.36 us       29942

conns is how many connections the server opened for that measurement.
```

## The clients this repository ships, over TLS

```
listening
nanobase — the HTTP clients, measured
target      https://127.0.0.1:46183/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

nanobase PlainHttpClient (socket, close): no TLS in this client, skipped
hand-written client (socket, pooled): no TLS in this client, skipped
client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     7.42 ms     7.96 ms    10.51 ms     7.50 ms         133
nanobase CurlHttpClient (child process)  warm      300     7.47 ms     7.83 ms     7.96 ms     7.51 ms         133
libcurl in-process (nyquest-backend-curl shape) cold      300     1.61 ms     1.79 ms     1.91 ms     1.60 ms         597
libcurl in-process (nyquest-backend-curl shape) warm        1   137.72 us   157.99 us   168.13 us   145.17 us        6885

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
[1m[92m  Downloaded[0m atomic-waker v1.1.2
[1m[92m  Downloaded[0m cfg_aliases v0.2.2
[1m[92m  Downloaded[0m stable_deref_trait v1.2.1
[1m[92m  Downloaded[0m foreign-types v0.3.2
[1m[92m  Downloaded[0m foreign-types-shared v0.1.1
[1m[92m  Downloaded[0m form_urlencoded v1.2.3
[1m[92m  Downloaded[0m subtle v2.6.1
[1m[92m  Downloaded[0m futures-core v0.3.34
[1m[92m  Downloaded[0m futures-io v0.3.34
[1m[92m  Downloaded[0m adler2 v2.0.1
[1m[92m  Downloaded[0m displaydoc v0.2.7
[1m[92m  Downloaded[0m futures-macro v0.3.34
[1m[92m  Downloaded[0m cmake v0.1.58
[1m[92m  Downloaded[0m futures-executor v0.3.34
[1m[92m  Downloaded[0m futures-task v0.3.34
[1m[92m  Downloaded[0m deranged v0.5.9
[1m[92m  Downloaded[0m lru-slab v0.1.3
[1m[92m  Downloaded[0m rand_core v0.10.1
[1m[92m  Downloaded[0m smallvec v1.16.6
[1m[92m  Downloaded[0m http-body v1.1.0
[1m[92m  Downloaded[0m num-conv v0.2.2
[1m[92m  Downloaded[0m openssl-macros v0.1.1
[1m[92m  Downloaded[0m chacha20 v0.10.2
[1m[92m  Downloaded[0m cookie_store v0.22.1
[1m[92m  Downloaded[0m fs_extra v1.3.0
[1m[92m  Downloaded[0m futures-channel v0.3.34
[1m[92m  Downloaded[0m rustc-hash v2.1.4
[1m[92m  Downloaded[0m socket2 v0.6.5
[1m[92m  Downloaded[0m hyper-tls v0.6.0
[1m[92m  Downloaded[0m potential_utf v0.1.6
[1m[92m  Downloaded[0m powerfmt v0.2.1
[1m[92m  Downloaded[0m openssl-probe v0.2.2
[1m[92m  Downloaded[0m hyper-rustls v0.27.10
[1m[92m  Downloaded[0m serde_urlencoded v0.7.1
[1m[92m  Downloaded[0m tower-service v0.3.3
[1m[92m  Downloaded[0m try-lock v0.2.5
[1m[92m  Downloaded[0m document-features v0.2.12
[1m[92m  Downloaded[0m psl-types v2.0.11
[1m[92m  Downloaded[0m want v0.3.2
[1m[92m  Downloaded[0m percent-encoding v2.3.2
[1m[92m  Downloaded[0m idna_adapter v1.2.2
[1m[92m  Downloaded[0m nyquest-interface v0.4.0
[1m[92m  Downloaded[0m rustls-pki-types v1.16.0
[1m[92m  Downloaded[0m jobserver v0.1.35
[1m[92m  Downloaded[0m futures-sink v0.3.34
[1m[92m  Downloaded[0m cookie v0.18.3
[1m[92m  Downloaded[0m native-tls v0.2.18
[1m[92m  Downloaded[0m shlex v2.0.1
[1m[92m  Downloaded[0m http-body-util v0.1.5
[1m[92m  Downloaded[0m nyquest-backend-reqwest v0.2.1
[1m[92m  Downloaded[0m pkg-config v0.3.34
[1m[92m  Downloaded[0m quote v1.0.47
[1m[92m  Downloaded[0m pin-project-lite v0.2.19
[1m[92m  Downloaded[0m slab v0.4.12
[1m[92m  Downloaded[0m dunce v1.0.5
[1m[92m  Downloaded[0m futures v0.3.34
[1m[92m  Downloaded[0m getrandom v0.2.17
[1m[92m  Downloaded[0m icu_provider v2.4.0
[1m[92m  Downloaded[0m ipnet v2.12.3
[1m[92m  Downloaded[0m log v0.4.35
[1m[92m  Downloaded[0m once_cell v1.21.4
[1m[92m  Downloaded[0m simd-adler32 v0.3.10
[1m[92m  Downloaded[0m untrusted v0.9.0
[1m[92m  Downloaded[0m attohttpc v0.30.1
[1m[92m  Downloaded[0m find-msvc-tools v0.1.17
[1m[92m  Downloaded[0m getrandom v0.4.4
[1m[92m  Downloaded[0m minreq v3.0.0
[1m[92m  Downloaded[0m nyquest v0.4.0
[1m[92m  Downloaded[0m quinn-udp v0.5.16
[1m[92m  Downloaded[0m zerofrom v0.1.8
[1m[92m  Downloaded[0m litemap v0.8.3
[1m[92m  Downloaded[0m rand_pcg v0.10.3
[1m[92m  Downloaded[0m tower-layer v0.3.3
[1m[92m  Downloaded[0m crc32fast v1.5.6
[1m[92m  Downloaded[0m litrs v1.1.0
[1m[92m  Downloaded[0m sync_wrapper v1.0.3
[1m[92m  Downloaded[0m aws-lc-rs v1.19.0
[1m[92m  Downloaded[0m base64 v0.22.1
[1m[92m  Downloaded[0m bitflags v2.13.2
[1m[92m  Downloaded[0m flate2 v1.1.11
[1m[92m  Downloaded[0m proc-macro2 v1.0.107
[1m[92m  Downloaded[0m serde_derive v1.0.230
[1m[92m  Downloaded[0m ryu v1.0.23
[1m[92m  Downloaded[0m miniz_oxide v0.9.1
[1m[92m  Downloaded[0m rustls-webpki v0.103.17
[1m[92m  Downloaded[0m time-core v0.1.9
[1m[92m  Downloaded[0m version_check v0.9.5
[1m[92m  Downloaded[0m bytes v1.12.2
[1m[92m  Downloaded[0m utf8_iter v1.1.0
[1m[92m  Downloaded[0m icu_collections v2.4.0
[1m[92m  Downloaded[0m icu_normalizer_data v2.4.0
[1m[92m  Downloaded[0m quinn v0.11.12
[1m[92m  Downloaded[0m publicsuffix v2.3.0
[1m[92m  Downloaded[0m openssl-sys v0.9.118
[1m[92m  Downloaded[0m base64 v0.23.1
[1m[92m  Downloaded[0m icu_locale_core v2.4.0
[1m[92m  Downloaded[0m mio v1.2.5
[1m[92m  Downloaded[0m rand v0.10.4
[1m[92m  Downloaded[0m http v1.6.0
[1m[92m  Downloaded[0m icu_properties v2.4.0
[1m[92m  Downloaded[0m hyper-util v0.1.21
[1m[92m  Downloaded[0m idna v1.1.0
[1m[92m  Downloaded[0m reqwest v0.12.28
[1m[92m  Downloaded[0m cc v1.13.0
[1m[92m  Downloaded[0m futures-util v0.3.34
[1m[92m  Downloaded[0m zerofrom-derive v0.1.8
[1m[92m  Downloaded[0m hyper v1.13.1
[1m[92m  Downloaded[0m icu_properties_data v2.4.0
[1m[92m  Downloaded[0m quinn-proto v0.11.19
[1m[92m  Downloaded[0m openssl v0.10.82
[1m[92m  Downloaded[0m utf8-zero v0.8.1
[1m[92m  Downloaded[0m zerovec-derive v0.11.7
[1m[92m  Downloaded[0m rustls v0.23.48
[1m[92m  Downloaded[0m yoke-derive v0.8.4
[1m[92m  Downloaded[0m thiserror v2.0.21
[1m[92m  Downloaded[0m thiserror-impl v2.0.21
[1m[92m  Downloaded[0m tinystr v0.8.5
[1m[92m  Downloaded[0m tokio-native-tls v0.3.1
[1m[92m  Downloaded[0m utf_types v1.0.0
[1m[92m  Downloaded[0m writeable v0.6.4
[1m[92m  Downloaded[0m zeroize v1.9.2
[1m[92m  Downloaded[0m icu_normalizer v2.4.0
[1m[92m  Downloaded[0m libc v0.2.191
[1m[92m  Downloaded[0m synstructure v0.14.0
[1m[92m  Downloaded[0m unicode-ident v1.0.27
[1m[92m  Downloaded[0m time-macros v0.2.32
[1m[92m  Downloaded[0m tokio-rustls v0.26.6
[1m[92m  Downloaded[0m yoke v0.8.4
[1m[92m  Downloaded[0m tracing-core v0.1.36
[1m[92m  Downloaded[0m tinyvec v1.13.3
[1m[92m  Downloaded[0m ring v0.17.14
[1m[92m  Downloaded[0m url v2.5.9
[1m[92m  Downloaded[0m ureq-proto v0.7.2
[1m[92m  Downloaded[0m zerotrie v0.2.5
[1m[92m  Downloaded[0m tower v0.5.3
[1m[92m  Downloaded[0m zerovec v0.11.9
[1m[92m  Downloaded[0m tokio-util v0.7.20
[1m[92m  Downloaded[0m tower-http v0.6.11
[1m[92m  Downloaded[0m ureq v3.6.0
[1m[92m  Downloaded[0m webpki-roots v1.0.12
[1m[92m  Downloaded[0m syn v2.0.119
[1m[92m  Downloaded[0m vcpkg v0.2.15
[1m[92m  Downloaded[0m zlib-rs v0.6.9
[1m[92m  Downloaded[0m time v0.3.55
[1m[92m  Downloaded[0m syn v3.0.10
[1m[92m  Downloaded[0m tracing v0.1.44
[1m[92m  Downloaded[0m tokio v1.54.1
[1m[92m  Downloaded[0m aws-lc-sys v0.47.0
[1m[92m   Compiling[0m proc-macro2 v1.0.107
[1m[92m   Compiling[0m quote v1.0.47
[1m[92m   Compiling[0m unicode-ident v1.0.27
[1m[92m   Compiling[0m libc v0.2.191
[1m[92m   Compiling[0m find-msvc-tools v0.1.17
[1m[92m   Compiling[0m shlex v2.0.1
[1m[92m   Compiling[0m cfg-if v1.0.5
[1m[92m   Compiling[0m pkg-config v0.3.34
[1m[92m   Compiling[0m typenum v1.20.1
[1m[92m   Compiling[0m syn v3.0.10
[1m[92m   Compiling[0m jobserver v0.1.35
[1m[92m   Compiling[0m itoa v1.0.19
[1m[92m   Compiling[0m cc v1.13.0
[1m[92m   Compiling[0m hybrid-array v0.4.15
[1m[92m   Compiling[0m stable_deref_trait v1.2.1
[1m[92m   Compiling[0m bytes v1.12.2
[1m[92m   Compiling[0m crypto-common v0.2.2
[1m[92m   Compiling[0m memchr v2.8.4
[1m[92m   Compiling[0m pin-project-lite v0.2.19
[1m[92m   Compiling[0m cmake v0.1.58
[1m[92m   Compiling[0m fs_extra v1.3.0
[1m[92m   Compiling[0m dunce v1.0.5
[1m[92m   Compiling[0m block-buffer v0.12.2
[1m[92m   Compiling[0m smallvec v1.16.6
[1m[92m   Compiling[0m aws-lc-sys v0.47.0
[1m[92m   Compiling[0m futures-core v0.3.34
[1m[92m   Compiling[0m cmov v0.5.4
[1m[92m   Compiling[0m litemap v0.8.3
[1m[92m   Compiling[0m ctutils v0.4.9
[1m[92m   Compiling[0m writeable v0.6.4
[1m[92m   Compiling[0m serde_core v1.0.230
[1m[92m   Compiling[0m log v0.4.35
[1m[92m   Compiling[0m utf_types v1.0.0
[1m[92m   Compiling[0m percent-encoding v2.3.2
[1m[92m   Compiling[0m ring v0.17.14
[1m[92m   Compiling[0m utf8_iter v1.1.0
[1m[92m   Compiling[0m synstructure v0.14.0
[1m[92m   Compiling[0m http v1.6.0
[1m[92m   Compiling[0m icu_properties_data v2.4.0
[1m[92m   Compiling[0m httparse v1.10.1
[1m[92m   Compiling[0m aws-lc-rs v1.19.0
[1m[92m   Compiling[0m once_cell v1.21.4
[1m[92m   Compiling[0m zeroize v1.9.2
[1m[92m   Compiling[0m icu_normalizer_data v2.4.0
[1m[92m   Compiling[0m zerofrom-derive v0.1.8
[1m[92m   Compiling[0m yoke-derive v0.8.4
[1m[92m   Compiling[0m zerovec-derive v0.11.7
[1m[92m   Compiling[0m zerofrom v0.1.8
[1m[92m   Compiling[0m displaydoc v0.2.7
[1m[92m   Compiling[0m yoke v0.8.4
[1m[92m   Compiling[0m zerovec v0.11.9
[1m[92m   Compiling[0m zerotrie v0.2.5
[1m[92m   Compiling[0m tinystr v0.8.5
[1m[92m   Compiling[0m icu_locale_core v2.4.0
[1m[92m   Compiling[0m potential_utf v0.1.6
[1m[92m   Compiling[0m icu_collections v2.4.0
[1m[92m   Compiling[0m icu_provider v2.4.0
[1m[92m   Compiling[0m mio v1.2.5
[1m[92m   Compiling[0m socket2 v0.6.5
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
[1m[92m   Compiling[0m icu_normalizer v2.4.0
[1m[92m   Compiling[0m icu_properties v2.4.0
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
[1m[92m   Compiling[0m base64 v0.23.1
[1m[92m   Compiling[0m try-lock v0.2.5
[1m[92m   Compiling[0m bitflags v2.13.2
[1m[92m   Compiling[0m foreign-types-shared v0.1.1
[1m[92m   Compiling[0m openssl v0.10.82
[1m[92m   Compiling[0m tower-service v0.3.3
[1m[92m   Compiling[0m foreign-types v0.3.2
[1m[92m   Compiling[0m want v0.3.2
[1m[92m   Compiling[0m webpki-roots v1.0.12
[1m[92m   Compiling[0m tracing-core v0.1.36
[1m[92m   Compiling[0m time-core v0.1.9
[1m[92m   Compiling[0m native-tls v0.2.18
[1m[92m   Compiling[0m version_check v0.9.5
[1m[92m   Compiling[0m num-conv v0.2.2
[1m[92m   Compiling[0m atomic-waker v1.1.2
[1m[92m   Compiling[0m cpubits v0.1.1
[1m[92m   Compiling[0m hyper v1.13.1
[1m[92m   Compiling[0m openssl-macros v0.1.1
[1m[92m   Compiling[0m time-macros v0.2.32
[1m[92m   Compiling[0m cookie v0.18.3
[1m[92m   Compiling[0m tracing v0.1.44
[1m[92m   Compiling[0m url v2.5.9
[1m[92m   Compiling[0m universal-hash v0.6.1
[1m[92m   Compiling[0m ipnet v2.12.3
[1m[92m   Compiling[0m powerfmt v0.2.1
[1m[92m   Compiling[0m thiserror v2.0.21
[1m[92m   Compiling[0m openssl-probe v0.2.2
[1m[92m   Compiling[0m deranged v0.5.9
[1m[92m   Compiling[0m hyper-util v0.1.21
[1m[92m   Compiling[0m polyval v0.7.3
[1m[92m   Compiling[0m mosql v0.1.0 (/home/runner/work/mosql/mosql/rust)
[1m[92m   Compiling[0m time v0.3.55
[1m[92m   Compiling[0m sha2 v0.11.3
[1m[92m   Compiling[0m hmac v0.13.0
[1m[92m   Compiling[0m thiserror-impl v2.0.21
[1m[92m   Compiling[0m sync_wrapper v1.0.3
[1m[92m   Compiling[0m tower-layer v0.3.3
[1m[92m   Compiling[0m litrs v1.1.0
[1m[92m   Compiling[0m psl-types v2.0.11
[1m[92m   Compiling[0m crc32fast v1.5.6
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
[1m[92m   Compiling[0m simd-adler32 v0.3.10
[1m[92m   Compiling[0m nanobase v0.1.0 (/home/runner/work/mosql/mosql/nanobase)
[1m[92m   Compiling[0m base64ct v1.8.3
[1m[92m   Compiling[0m ryu v1.0.23
[1m[92m   Compiling[0m base64 v0.22.1
[1m[92m   Compiling[0m uflite v0.1.0 (/home/runner/work/mosql/mosql/uflite)
[1m[92m   Compiling[0m mosql-core v0.1.0 (/home/runner/work/mosql/mosql/mosql-core)
[1m[92m   Compiling[0m cookie_store v0.22.1
[1m[92m   Compiling[0m serde_urlencoded v0.7.1
[1m[92m   Compiling[0m argon2 v0.6.0
[1m[92m   Compiling[0m miniz_oxide v0.9.1
[1m[92m   Compiling[0m aes-gcm v0.11.1
[1m[92m   Compiling[0m hyper-tls v0.6.0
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
[1m[92m   Compiling[0m attohttpc v0.30.1
[1m[92m   Compiling[0m hyper-rustls v0.27.10
[1m[92m   Compiling[0m reqwest v0.12.28
[1m[92m   Compiling[0m ureq v3.6.0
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
[1m[92m    Finished[0m `release` profile [optimized] target(s) in 1m 21s
nanobase — the HTTP clients, measured
target      http://127.0.0.1:40881/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     4.53 ms     5.14 ms     5.65 ms     4.61 ms         217
nanobase CurlHttpClient (child process)  warm      300     4.56 ms     4.97 ms     5.23 ms     4.59 ms         218
nanobase PlainHttpClient (socket, close) cold      300   107.37 us   139.06 us   159.24 us   110.68 us        9024
nanobase PlainHttpClient (socket, close) warm      300   103.42 us   127.94 us   152.52 us   105.90 us        9437
hand-written client (socket, pooled)     cold      300    86.29 us   104.65 us   133.23 us    89.47 us        9921
hand-written client (socket, pooled)     warm        1    23.60 us    25.09 us    54.84 us    24.63 us       40548
libcurl in-process (nyquest-backend-curl shape) cold      300   114.50 us   138.03 us   153.28 us   116.70 us        7391
libcurl in-process (nyquest-backend-curl shape) warm        1    31.81 us    37.34 us    52.66 us    33.10 us       30176
ureq 3 (rustls)                          cold      300    97.62 us   122.01 us   142.99 us   101.53 us        8834
ureq 3 (rustls)                          warm        1    29.07 us    38.18 us    95.93 us    32.12 us       31092
reqwest 0.12 blocking (rustls)           cold      300     7.85 ms     8.05 ms     8.37 ms     7.87 ms         121
reqwest 0.12 blocking (rustls)           warm        1    49.02 us    60.64 us    72.15 us    50.82 us       19664
nyquest 0.4 blocking (reqwest backend)   cold      300     7.83 ms     8.05 ms     8.32 ms     7.84 ms         122
nyquest 0.4 blocking (reqwest backend)   warm        1    34.05 us    40.66 us    68.98 us    35.76 us       27936
attohttpc 0.30 (rustls)                  cold      300   110.25 us   144.00 us   153.95 us   115.28 us        8660
attohttpc 0.30 (rustls)                  warm      300   105.81 us   137.86 us   155.12 us   109.86 us        9099
minreq 3 (rustls)                        cold      300    96.07 us   124.51 us   140.56 us   100.86 us        9901
minreq 3 (rustls)                        warm      300   106.39 us   130.06 us   155.97 us   108.18 us        9238

conns is how many connections the server opened for that measurement.
```

## The clients from the market, over TLS

```
listening
nanobase — the HTTP clients, measured
target      https://127.0.0.1:34121/hello
requests    300 per measurement
libcurl     libcurl/8.18.0 OpenSSL/3.5.5 zlib/1.3.1 brotli/1.2.0 zstd/1.5.7 libidn2/2.3.8 libpsl/0.21.2 libssh2/1.11.1 nghttp2/1.68.0 librtmp/2.3 mit-krb5/1.22.1 OpenLDAP/2.6.10

nanobase PlainHttpClient (socket, close): no TLS in this client, skipped
hand-written client (socket, pooled): no TLS in this client, skipped
warning: minreq 3 (rustls) failed 600 of 600 requests; first: invalid peer certificate: UnknownIssuer
client                                   mode    conns         p50         p95         p99        mean       req/s
------------------------------------------------------------------------------------------------------------
nanobase CurlHttpClient (child process)  cold      300     8.25 ms     9.45 ms    12.33 ms     8.38 ms         119
nanobase CurlHttpClient (child process)  warm      300     8.09 ms     8.80 ms     9.26 ms     8.15 ms         123
libcurl in-process (nyquest-backend-curl shape) cold      300     1.60 ms     1.65 ms     1.89 ms     1.58 ms         603
libcurl in-process (nyquest-backend-curl shape) warm        1    81.81 us   106.78 us   121.57 us    90.07 us       11098
ureq 3 (rustls)                          cold      300     1.15 ms     1.19 ms     1.43 ms     1.16 ms         832
ureq 3 (rustls)                          warm        1    78.22 us   101.53 us   114.27 us    84.74 us       11795
reqwest 0.12 blocking (rustls)           cold      300     1.94 ms     1.99 ms     2.23 ms     1.94 ms         489
reqwest 0.12 blocking (rustls)           warm        1   120.21 us   167.00 us   182.31 us   135.82 us        7360
nyquest 0.4 blocking (reqwest backend)   cold      300     1.70 ms     1.76 ms     2.00 ms     1.72 ms         563
nyquest 0.4 blocking (reqwest backend)   warm        1   145.49 us   169.60 us   172.36 us   153.07 us        6531
attohttpc 0.30 (rustls)                  cold      300     1.17 ms     1.22 ms     1.46 ms     1.18 ms         844
attohttpc 0.30 (rustls)                  warm      300     1.17 ms     1.21 ms     1.46 ms     1.18 ms         845
minreq 3 (rustls)                        cold        0        0 ns        0 ns        0 ns        0 ns        1361
minreq 3 (rustls)                        warm        0        0 ns        0 ns        0 ns        0 ns        1347

conns is how many connections the server opened for that measurement.
```

## The size of each client on its own

base: 623232 bytes
[1m[92m   Compiling[0m serde v1.0.230
[1m[92m   Compiling[0m serde_json v1.0.157
[1m[92m   Compiling[0m httparse v1.10.1
[1m[92m   Compiling[0m memchr v2.8.4
[1m[92m   Compiling[0m rustls v0.23.48
[1m[92m   Compiling[0m rustls-webpki v0.103.17
[1m[92m   Compiling[0m http v1.6.0
[1m[92m   Compiling[0m once_cell v1.21.4
[1m[92m   Compiling[0m base64 v0.23.1
[1m[92m   Compiling[0m ureq-proto v0.7.2
[1m[92m   Compiling[0m mosql v0.1.0 (/home/runner/work/mosql/mosql/rust)
[1m[92m   Compiling[0m ureq v3.6.0
[1m[92m   Compiling[0m uflite v0.1.0 (/home/runner/work/mosql/mosql/uflite)
[1m[92m   Compiling[0m mosql-core v0.1.0 (/home/runner/work/mosql/mosql/mosql-core)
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
[1m[92m    Finished[0m `release` profile [optimized] target(s) in 29.40s
ureq: 4900360 bytes
[1m[92m   Compiling[0m syn v3.0.10
[1m[92m   Compiling[0m cc v1.13.0
[1m[92m   Compiling[0m tokio v1.54.1
[1m[92m   Compiling[0m futures-sink v0.3.34
[1m[92m   Compiling[0m futures-util v0.3.34
[1m[92m   Compiling[0m ring v0.17.14
[1m[92m   Compiling[0m synstructure v0.14.0
[1m[92m   Compiling[0m zerovec-derive v0.11.7
[1m[92m   Compiling[0m zerofrom-derive v0.1.8
[1m[92m   Compiling[0m yoke-derive v0.8.4
[1m[92m   Compiling[0m zerofrom v0.1.8
[1m[92m   Compiling[0m displaydoc v0.2.7
[1m[92m   Compiling[0m yoke v0.8.4
[1m[92m   Compiling[0m serde_json v1.0.157
[1m[92m   Compiling[0m zerovec v0.11.9
[1m[92m   Compiling[0m tinystr v0.8.5
[1m[92m   Compiling[0m icu_locale_core v2.4.0
[1m[92m   Compiling[0m potential_utf v0.1.6
[1m[92m   Compiling[0m zerotrie v0.2.5
[1m[92m   Compiling[0m icu_provider v2.4.0
[1m[92m   Compiling[0m icu_collections v2.4.0
[1m[92m   Compiling[0m rustls v0.23.48
[1m[92m   Compiling[0m hyper v1.13.1
[1m[92m   Compiling[0m mosql v0.1.0 (/home/runner/work/mosql/mosql/rust)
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
[1m[92m   Compiling[0m uflite v0.1.0 (/home/runner/work/mosql/mosql/uflite)
[1m[92m   Compiling[0m mosql-core v0.1.0 (/home/runner/work/mosql/mosql/mosql-core)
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
[1m[92m    Finished[0m `release` profile [optimized] target(s) in 39.99s
reqwest: 3548192 bytes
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
[1m[92m    Finished[0m `release` profile [optimized] target(s) in 17.54s
nyquest: 2211288 bytes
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
[1m[92m    Finished[0m `release` profile [optimized] target(s) in 18.04s
attohttpc: 4941824 bytes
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
[1m[92m    Finished[0m `release` profile [optimized] target(s) in 15.14s
minreq: 4498728 bytes
