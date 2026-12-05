// The cryptographic primitives: the repository's own, before and after.
//
// The same three functions — SHA-256, HMAC-SHA256 and PBKDF2 — measured
// through whichever crate is linked in, so the only difference between the
// two builds is the implementation itself.
use std::time::Instant;

fn bench(label: &str, rounds: u32, mut f: impl FnMut() -> Vec<u8>) {
    // warm up
    for _ in 0..2 {
        std::hint::black_box(f());
    }
    let mut best = f64::INFINITY;
    for _ in 0..rounds {
        let t = Instant::now();
        let out = f();
        let ns = t.elapsed().as_nanos() as f64;
        std::hint::black_box(&out);
        if ns < best {
            best = ns;
        }
    }
    println!("{label:32} {best:>14.0} ns");
}

fn main() {
    let data = vec![0x5au8; 1024 * 1024];
    let small = vec![0x5au8; 4096];
    let key = b"a key for the hmac";
    let password = b"correct horse battery staple";
    let salt = b"a salt for the pbkdf2";

    bench("sha256, 4 KiB", 7, || {
        nanobase::crypto::sha256(&small).to_vec()
    });
    bench("sha256, 1 MiB", 7, || {
        nanobase::crypto::sha256(&data).to_vec()
    });
    bench("hmac-sha256, 4 KiB", 7, || {
        nanobase::crypto::hmac_sha256(key, &small).to_vec()
    });
    bench("pbkdf2-sha256, 1,000 rounds", 7, || {
        nanobase::crypto::pbkdf2_sha256(password, salt, 1_000, 32)
    });
    bench("pbkdf2-sha256, 600,000 rounds", 3, || {
        nanobase::crypto::pbkdf2_sha256(password, salt, 600_000, 32)
    });
}
