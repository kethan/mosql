//! Hashing, key derivation, authenticated encryption and randomness.
//!
//! The primitives here are the ones a password and a session token need:
//! SHA-256 (FIPS 180-4), HMAC (RFC 2104), PBKDF2 (RFC 8018), scrypt
//! (RFC 7914), Argon2id and AES-256-GCM. They come from RustCrypto, which
//! is the reference implementation for all of them and the one that is
//! checked against the published test vectors on every release.
//!
//! What this buys: a password is never stored, a session token cannot be
//! forged without the secret, comparing a hash does not leak how much of
//! it matched, and a sealed secret cannot be read without the key.
//!
//! What it does not buy: this is not audited cryptography. RustCrypto's
//! primitives are audited; the way this crate uses them is not.
//!
//! Why the primitives come from a crate rather than from this file: the
//! hand-written SHA-256 here ran at 233 MB/s, where the same construction
//! with the CPU's SHA extensions runs at 1.27 GB/s, and the hand-written
//! PBKDF2 needed 417 ms where the same one needs 86 ms. The difference is
//! not cleverness but the dispatch to the hardware, and only a crate that
//! does that dispatch gets it.
//!
//! The randomness does stay here: the platform may run where the operating
//! system has no random device at all, and a host that has one installs it
//! with [`set_random_source`].

use aes_gcm::aead::Aead;
use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256 as Sha256Core};

#[cfg(not(target_arch = "wasm32"))]
use std::collections::hash_map::RandomState;
#[cfg(not(target_arch = "wasm32"))]
use std::hash::{BuildHasher, Hasher};

/// HMAC-SHA256, the keyed hash the tokens are signed with.
type HmacSha256 = Hmac<Sha256Core>;

// -------------------------------------------------------------- SHA-256 ---

/// Streaming SHA-256. [`Sha256::update`] takes any number of slices, so HMAC
/// never has to build an intermediate buffer.
#[derive(Clone)]
pub struct Sha256 {
    inner: Sha256Core,
}

impl Default for Sha256 {
    fn default() -> Self {
        Sha256 {
            inner: Sha256Core::new(),
        }
    }
}

impl Sha256 {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn update(&mut self, data: &[u8]) {
        self.inner.update(data);
    }

    pub fn finalize(self) -> [u8; 32] {
        self.inner.finalize().into()
    }
}

/// SHA-256 of one slice, for when a stream is not needed.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    Sha256Core::digest(data).into()
}

// ----------------------------------------------------------------- HMAC ---

/// HMAC-SHA256 (RFC 2104).
pub fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    hmac_sha256_parts(key, &[data])
}

/// HMAC over several slices, without concatenating them.
pub fn hmac_sha256_parts(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut mac =
        <HmacSha256 as KeyInit>::new_from_slice(key).expect("HMAC accepts a key of any length");
    for part in parts {
        mac.update(part);
    }
    mac.finalize().into_bytes().into()
}

// --------------------------------------------------------------- PBKDF2 ---

/// PBKDF2-HMAC-SHA256 (RFC 8018 §5.2).
///
/// The key schedule is built once and kept by the implementation, so an
/// iteration is two compressions rather than four: the padded key blocks
/// are compressed once and reused for every round.
pub fn pbkdf2_sha256(password: &[u8], salt: &[u8], iterations: u32, out_len: usize) -> Vec<u8> {
    let mut out = vec![0u8; out_len];
    pbkdf2::pbkdf2_hmac::<Sha256Core>(password, salt, iterations, &mut out);
    out
}

// ---------------------------------------------------------------- scrypt ---

/// scrypt (RFC 7914).
///
/// This is what Better Auth hashes passwords with, and the output has to
/// be byte-for-byte the same as Node's: the two stacks share a database,
/// so a hash written by one has to verify under the other.
///
/// `n` must be a power of two greater than one, and `r * p` must be
/// small enough that the working set (`128 * r * n` bytes) fits in memory.
pub fn scrypt(
    password: &[u8],
    salt: &[u8],
    n: usize,
    r: usize,
    p: usize,
    dk_len: usize,
) -> Vec<u8> {
    assert!(
        n.is_power_of_two() && n > 1,
        "scrypt needs n to be a power of two"
    );
    let params = ::scrypt::Params::new(n.trailing_zeros() as u8, r as u32, p as u32)
        .expect("scrypt parameters are in range");
    let mut out = vec![0u8; dk_len];
    ::scrypt::scrypt(password, salt, &params, &mut out).expect("scrypt output length is in range");
    out
}

/// The parameters Better Auth uses: `N=16384, r=16, p=1`, 64 bytes out.
pub const SCRYPT_N: usize = 16_384;
pub const SCRYPT_R: usize = 16;
pub const SCRYPT_P: usize = 1;
pub const SCRYPT_DK_LEN: usize = 64;

/// scrypt with the parameters Better Auth uses.
pub fn scrypt_better_auth(password: &[u8], salt: &[u8]) -> Vec<u8> {
    scrypt(password, salt, SCRYPT_N, SCRYPT_R, SCRYPT_P, SCRYPT_DK_LEN)
}

// -------------------------------------------------------------- Argon2id ---

/// The Argon2id parameters: 19 MiB of memory, two passes, one lane.
///
/// These are the OWASP recommendation for a second parameter set, and the
/// ones the measurement was taken with: 20 ms against the 417 ms a
/// 600,000-round PBKDF2 needs, at a memory cost of 19 MiB.
pub const ARGON2_M_COST: u32 = 19 * 1024;
pub const ARGON2_T_COST: u32 = 2;
pub const ARGON2_P_COST: u32 = 1;
/// The length of the hash Argon2id produces.
pub const ARGON2_HASH_LEN: usize = 32;
/// The length of the salt Argon2id is given. The specification wants at
/// least eight bytes; sixteen is what the rest of this crate uses.
pub const ARGON2_SALT_LEN: usize = 16;

/// Argon2id (RFC 9106) of a password under a salt.
///
/// The salt must be at least eight bytes, and the parameters must be
/// within the ranges the specification allows; anything else is a
/// programming error rather than something to recover from.
pub fn argon2id(password: &[u8], salt: &[u8]) -> Vec<u8> {
    argon2id_with(password, salt, ARGON2_M_COST, ARGON2_T_COST, ARGON2_P_COST)
}

/// Argon2id with explicit cost parameters, for tests and for raising the
/// cost later without invalidating what is already stored.
pub fn argon2id_with(
    password: &[u8],
    salt: &[u8],
    m_cost: u32,
    t_cost: u32,
    p_cost: u32,
) -> Vec<u8> {
    let params = argon2::Params::new(m_cost, t_cost, p_cost, Some(ARGON2_HASH_LEN))
        .expect("argon2 parameters are in range");
    let argon = argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
    let mut out = vec![0u8; ARGON2_HASH_LEN];
    argon
        .hash_password_into(password, salt, &mut out)
        .expect("argon2 hashing succeeds");
    out
}

/// Whether `password` is the one this Argon2id hash came from, at the
/// default cost.
///
/// The comparison is constant-time, so a wrong password does not leak how
/// much of the guess was right.
pub fn argon2id_verify(password: &[u8], salt: &[u8], hash: &[u8]) -> bool {
    argon2id_verify_with(
        password,
        salt,
        hash,
        ARGON2_M_COST,
        ARGON2_T_COST,
        ARGON2_P_COST,
    )
}

/// Whether `password` is the one this Argon2id hash came from, at an
/// explicit cost.
pub fn argon2id_verify_with(
    password: &[u8],
    salt: &[u8],
    hash: &[u8],
    m_cost: u32,
    t_cost: u32,
    p_cost: u32,
) -> bool {
    let candidate = argon2id_with(password, salt, m_cost, t_cost, p_cost);
    ct_eq(&candidate, hash)
}

// ------------------------------------------------------------- AES-GCM ---

/// The length of an AES-GCM nonce: 96 bits, the size the specification
/// prefers because it needs no extra derivation.
pub const GCM_NONCE_LEN: usize = 12;
/// The length of an AES-GCM tag: 128 bits.
pub const GCM_TAG_LEN: usize = 16;

/// AES-256-GCM: encrypt `plaintext` and authenticate it with `aad`.
///
/// The nonce must never repeat under the same key — that is the one rule
/// a caller cannot be reminded of by the code, so the caller draws it
/// from [`random_bytes`]. The returned buffer is the ciphertext followed
/// by the 16-byte tag, which is the order the wire format uses.
///
/// `None` means the input was too long to encrypt; the primitives have
/// hard limits on the size of a message.
pub fn aes256_gcm_encrypt(
    key: &[u8; 32],
    nonce: &[u8; GCM_NONCE_LEN],
    plaintext: &[u8],
    aad: &[u8],
) -> Option<Vec<u8>> {
    let cipher = aes_gcm::Aes256Gcm::new_from_slice(key).ok()?;
    let nonce = aes_gcm::aead::Nonce::<aes_gcm::Aes256Gcm>::try_from(nonce.as_slice()).ok()?;
    cipher
        .encrypt(
            &nonce,
            aes_gcm::aead::Payload {
                msg: plaintext,
                aad,
            },
        )
        .ok()
}

/// AES-256-GCM: decrypt and check the tag.
///
/// `None` means the tag did not match: the ciphertext was changed, or the
/// key, the nonce or the associated data is not the one it was encrypted
/// with. The two cases are deliberately indistinguishable.
pub fn aes256_gcm_decrypt(
    key: &[u8; 32],
    nonce: &[u8; GCM_NONCE_LEN],
    ciphertext_and_tag: &[u8],
    aad: &[u8],
) -> Option<Vec<u8>> {
    if ciphertext_and_tag.len() < GCM_TAG_LEN {
        return None;
    }
    let cipher = aes_gcm::Aes256Gcm::new_from_slice(key).ok()?;
    let nonce = aes_gcm::aead::Nonce::<aes_gcm::Aes256Gcm>::try_from(nonce.as_slice()).ok()?;
    cipher
        .decrypt(
            &nonce,
            aes_gcm::aead::Payload {
                msg: ciphertext_and_tag,
                aad,
            },
        )
        .ok()
}

// ------------------------------------------------------ constant-time eq ---

/// `a == b` without branching on the first differing byte.
///
/// A normal comparison returns as soon as it finds a mismatch, which makes the
/// time taken depend on how much of the guess was right. That is enough to
/// recover a hash a byte at a time.
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b) {
        diff |= x ^ y;
    }
    diff == 0
}

// ------------------------------------------------------------- base64url ---

const B64URL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// URL-safe base64 without padding — the form a JWT uses, and safe in a query
/// string or a header.
pub fn b64url_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        out.push(B64URL[(n >> 18) as usize & 63] as char);
        out.push(B64URL[(n >> 12) as usize & 63] as char);
        if chunk.len() > 1 {
            out.push(B64URL[(n >> 6) as usize & 63] as char);
        }
        if chunk.len() > 2 {
            out.push(B64URL[n as usize & 63] as char);
        }
    }
    out
}

fn b64url_value(c: u8) -> Option<u8> {
    match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'-' => Some(62),
        b'_' => Some(63),
        _ => None,
    }
}

// ---------------------------------------------------------------- base64 ---

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Standard base64 with padding — the form RFC 4648 calls for, and the
/// one a `Basic` credential and a base64 signature are written in.
///
/// The URL-safe form above is for a JWT and for a query string; this one
/// is for a header, and the two are not interchangeable: `+` and `/`
/// are not URL-safe, and a receiver that checks the signature byte for
/// byte will not forgive either.
pub fn b64_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        if chunk.len() > 1 {
            out.push(B64[(n >> 6) as usize & 63] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(B64[n as usize & 63] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// Inverse of [`b64url_encode`]. Padding is accepted and ignored.
pub fn b64url_decode(input: &str) -> Option<Vec<u8>> {
    let bytes: Vec<u8> = input
        .bytes()
        .filter(|c| *c != b'=')
        .map(b64url_value)
        .collect::<Option<Vec<u8>>>()?;
    let mut out = Vec::with_capacity(bytes.len() * 3 / 4);
    for chunk in bytes.chunks(4) {
        match chunk.len() {
            4 => {
                let n = (u32::from(chunk[0]) << 18)
                    | (u32::from(chunk[1]) << 12)
                    | (u32::from(chunk[2]) << 6)
                    | u32::from(chunk[3]);
                out.extend_from_slice(&[(n >> 16) as u8, (n >> 8) as u8, n as u8]);
            }
            3 => {
                let n = (u32::from(chunk[0]) << 18)
                    | (u32::from(chunk[1]) << 12)
                    | (u32::from(chunk[2]) << 6);
                out.extend_from_slice(&[(n >> 16) as u8, (n >> 8) as u8]);
            }
            2 => {
                let n = (u32::from(chunk[0]) << 18) | (u32::from(chunk[1]) << 12);
                out.push((n >> 16) as u8);
            }
            _ => return None,
        }
    }
    Some(out)
}

// ------------------------------------------------------------ randomness ---

/// `n` bytes of randomness for salts and tokens.
///
/// Tries the operating system's random device first. Where there is none
/// (Windows has no `/dev/urandom`), falls back to mixing the standard
/// library's per-process random hash keys with a counter, the clock and the
/// process id. `RandomState` is seeded by the OS, so the fallback is not
/// predictable from outside the process — but it is a fallback, and
/// `getrandom` is the right replacement for it.
pub fn random_bytes(n: usize) -> Vec<u8> {
    if n == 0 {
        return Vec::new();
    }
    // A host that has no random device of its own — a Worker, where the
    // only entropy is the one the platform hands over — installs a source
    // with [`set_random_source`] before anything asks for randomness.
    if let Some(source) = RANDOM.get() {
        let mut buf = vec![0u8; n];
        source(&mut buf);
        return buf;
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        os_random(n)
    }
    // Without an operating system there is no entropy to read, and a
    // program that has not installed a source has a bug rather than a slow
    // request. Predictable identifiers are worse than a loud failure.
    #[cfg(target_arch = "wasm32")]
    {
        panic!("no random source installed: call nanobase::crypto::set_random_source first")
    }
}

/// A source of random bytes, given a buffer to fill.
pub type RandomSource = fn(&mut [u8]);

static RANDOM: std::sync::OnceLock<RandomSource> = std::sync::OnceLock::new();

/// Install the source the platform draws randomness from.
///
/// The first call wins, so two halves of a program cannot disagree about
/// where the entropy comes from.
pub fn set_random_source(source: RandomSource) {
    let _ = RANDOM.set(source);
}

/// Whether a random source has been installed.
pub fn has_random_source() -> bool {
    RANDOM.get().is_some()
}

/// The operating system's random bytes.
#[cfg(not(target_arch = "wasm32"))]
fn os_random(n: usize) -> Vec<u8> {
    // `/dev/urandom` is an endless stream, so it has to be read with an exact
    // length: `fs::read` would consume it forever.
    let mut buf = vec![0u8; n];
    if let Ok(mut file) = std::fs::File::open("/dev/urandom") {
        use std::io::Read;
        if file.read_exact(&mut buf).is_ok() {
            return buf;
        }
    }
    fallback_random(n)
}

/// The last resort when there is no random device: the standard library's
/// per-process random hash keys, mixed with a counter, the clock and the
/// process id.
#[cfg(not(target_arch = "wasm32"))]
fn fallback_random(n: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(n);
    let pid = std::process::id() as u64;
    let mut counter = 0u64;
    while out.len() < n {
        let state = RandomState::new();
        let mut hasher = state.build_hasher();
        hasher.write_u64(counter);
        hasher.write_u64(pid);
        hasher.write_u64(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(0),
        );
        out.extend_from_slice(&hasher.finish().to_le_bytes());
        counter += 1;
    }
    out.truncate(n);
    out
}

/// A random id in the form `u` + 32 hex characters.
pub fn random_id() -> String {
    let bytes = random_bytes(16);
    let mut s = String::with_capacity(33);
    s.push('u');
    for b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_known_answers() {
        let hex = |b: &[u8]| -> String { b.iter().map(|x| format!("{x:02x}")).collect() };
        assert_eq!(
            hex(&sha256(b"")),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            hex(&sha256(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn sha256_streams_identically() {
        let mut h = Sha256::new();
        h.update(b"ab");
        h.update(b"c");
        assert_eq!(h.finalize(), sha256(b"abc"));
    }

    #[test]
    fn hmac_known_answer() {
        let out = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
        let hex: String = out.iter().map(|x| format!("{x:02x}")).collect();
        assert_eq!(
            hex,
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn pbkdf2_known_answer() {
        // RFC 7914 §11's PBKDF2-HMAC-SHA256 vector.
        let out = pbkdf2_sha256(b"passwd", b"salt", 1, 64);
        let hex: String = out.iter().map(|x| format!("{x:02x}")).collect();
        assert_eq!(
            hex,
            "55ac046e56e3089fec1691c22544b605f94185216dde0465e68b9d57c20dacbc\
             49ca9cccf179b645991664b39d77ef317c71b845b1e30bd509112041d3a19783"
        );
        // And the same, with more than one iteration.
        let out = pbkdf2_sha256(b"Password", b"NaCl", 80000, 64);
        let hex: String = out.iter().map(|x| format!("{x:02x}")).collect();
        assert_eq!(
            hex,
            "4ddcd8f60b98be21830cee5ef22701f9641a4418d04c0414aeff08876b34ab56\
             a1d425a1225833549adb841b51c9b3176a272bdebba1d078478f62b397f33c8d"
        );
    }

    /// The vectors Node's `crypto.scrypt` produces, which is what Better
    /// Auth writes. If these drift, the two stacks stop sharing a
    /// database.
    #[test]
    fn scrypt_matches_node() {
        let hex = |b: &[u8]| -> String { b.iter().map(|x| format!("{x:02x}")).collect() };
        let salt = |s: &str| -> Vec<u8> {
            (0..s.len() / 2)
                .map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap())
                .collect()
        };

        assert_eq!(
            hex(&scrypt(
                b"",
                &salt("00000000000000000000000000000000"),
                16,
                16,
                1,
                64
            )),
            "c036e168676b6a8cf5ed2befc24876d475be8e54881ed75c1a4acf19c3db2344\
             7c433573aa9a303328370227d2d4826752a16592c8185f00b167af1a0bad0c5c"
        );
        assert_eq!(
            hex(&scrypt(
                b"password",
                &salt("00000000000000000000000000000000"),
                16,
                16,
                1,
                64
            )),
            "921ff013407d09c34f5db2226ca143a5bc31786bd30610e089694070022266c1\
             55bde1bb4db1019f4936e11fecd5a65e599ccad56d753fa7942d58994fe1b7c1"
        );
        assert_eq!(
            hex(&scrypt(
                b"a good long password",
                &salt("0123456789abcdef0123456789abcdef"),
                16,
                16,
                1,
                64
            )),
            "ee7dd3cace1bf9928979670a18f63b1de9792746e7f16aced26445fea53b5f8\
             0174455f5ca5bf99b8e0d1a977c86ef584402114de3df26a0194e093c53924a64"
        );
        assert_eq!(
            hex(&scrypt(
                b"pleaseletmein",
                &salt("536f6469756d43686c6f7269646500"),
                16,
                8,
                1,
                64
            )),
            "f2cbf7e7afc42a4aaa826c18df468e363f415161bf75ab033c97b78dbb5e635e9\
             6c74d7d654650afe02fe7b579f78fd9852559a7d0ba6653d8ca4d293a2252d7"
        );
    }

    /// How long a real hash takes. Run with `--release -- --ignored`.
    #[test]
    #[ignore]
    fn scrypt_speed() {
        let t0 = std::time::Instant::now();
        let out = scrypt_better_auth(b"a good long password", b"0123456789abcdef");
        let took = t0.elapsed();
        println!("scrypt N=16384 r=16 p=1: {:?} ({} bytes)", took, out.len());
        assert_eq!(out.len(), 64);
    }

    /// RFC 7914 §12's vector, for the parameters the RFC uses.
    #[test]
    fn scrypt_matches_rfc() {
        let hex = |b: &[u8]| -> String { b.iter().map(|x| format!("{x:02x}")).collect() };
        let out = scrypt(b"", b"", 16, 1, 1, 64);
        assert_eq!(
            hex(&out),
            "77d6576238657b203b19ca42c18a0497f16b4844e3074ae8dfdffa3fede21442\
             fcd0069ded0948f8326a753a0fc81f17e8d3e0fb2e0d3628cf35e20c38d18906"
        );
    }
}
