//! The S3 client: Signature Version 4, and the four calls the storage
//! service needs.
//!
//! The storage service in `uflite` owns every rule that is not the wire
//! protocol — the key checks, the page limits, the expiry bounds — and
//! asks an [`S3Client`](uflite::storage::S3Client) for the rest. This
//! module is that client: it signs a request the way Amazon specifies,
//! sends it through the platform's own HTTP seam, and reads the answer.
//!
//! There is no HTTP client here and no TLS. The request goes out through
//! [`HttpClient`](crate::httpclient::HttpClient), which is `curl` on a
//! server and whatever the host offers in a Worker — the same seam every
//! other outbound request in this platform uses. `curl` brings the TLS,
//! so an S3 bucket over `https://` costs no dependency.
//!
//! # The signature
//!
//! Version 4 is a hash of a hash. The canonical request — the method,
//! the path, the query, the headers and a hash of the body, each in one
//! exact shape — is hashed, and the hash is signed with a key derived
//! from the secret and the scope. The rules are unforgiving: the header
//! names are sorted, the values are trimmed, the query is sorted, and
//! every byte that is not unreserved is percent-encoded. Amazon
//! publishes a test suite for exactly this, and `nanobase/tests/sigv4.rs`
//! runs it against the signer below.
//!
//! # What is not here
//!
//! The path is **not** normalized. S3 keeps the path as it was given, so
//! a key with `//` in it is a different key from one with `/`, and
//! normalizing it would ask for an object that is not there.

use std::collections::BTreeMap;

use mosql::{Object, Value};
use uflite::error::{Error, Result};
use uflite::storage::{
    HeadObject, ListResult, LocalStorage, PresignCommand, S3Options, S3Storage as S3Service,
    Storage, StorageKind as ServiceKind,
};

use crate::config::{StorageConfig, StorageKind};
use crate::crypto::{hmac_sha256, sha256};
use crate::httpclient::{HttpClient, HttpRequest, HttpResponse};

/// The hash of an empty body — what a request without a payload signs.
pub const EMPTY_PAYLOAD_SHA256: &str =
    "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

// ---------------------------------------------------------------------------
// The clock
// ---------------------------------------------------------------------------

/// Where the client gets the time.
///
/// The signature carries the instant it was made, so a test that wants a
/// known signature needs a known time. The host supplies one — a Worker
/// has no clock of its own — and the system clock is the default.
pub trait Clock: Send + Sync {
    /// The time now, in seconds since the epoch.
    fn now(&self) -> i64;
}

/// The clock of the machine.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> i64 {
        match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
            Ok(since) => since.as_secs() as i64,
            // A clock before 1970 is a broken clock, but it is still a
            // clock: sign with the instant rather than refuse to sign.
            Err(_) => 0,
        }
    }
}

// ---------------------------------------------------------------------------
// The signer
// ---------------------------------------------------------------------------

/// The credentials a request is signed with, and the service it is for.
#[derive(Debug, Clone, PartialEq)]
pub struct SigV4 {
    pub access_key_id: String,
    pub secret_access_key: String,
    /// A temporary credential's session token, when there is one.
    pub session_token: Option<String>,
    pub region: String,
    /// The service the scope names: `s3` for a bucket.
    pub service: String,
}

impl SigV4 {
    pub fn new(
        access_key_id: impl Into<String>,
        secret_access_key: impl Into<String>,
        region: impl Into<String>,
        service: impl Into<String>,
    ) -> Self {
        SigV4 {
            access_key_id: access_key_id.into(),
            secret_access_key: secret_access_key.into(),
            session_token: None,
            region: region.into(),
            service: service.into(),
        }
    }

    /// The token of a temporary credential.
    pub fn with_session_token(mut self, token: impl Into<String>) -> Self {
        self.session_token = Some(token.into());
        self
    }

    /// The scope: `date/region/service/aws4_request`.
    pub fn scope(&self, amz_date: &str) -> String {
        format!(
            "{}/{}/{}/aws4_request",
            date_stamp(amz_date),
            self.region,
            self.service
        )
    }

    /// The signing key: four HMACs, one for each part of the scope.
    pub fn signing_key(&self, amz_date: &str) -> [u8; 32] {
        let date = date_stamp(amz_date).as_bytes();
        let key = hmac_sha256(format!("AWS4{}", self.secret_access_key).as_bytes(), date);
        let key = hmac_sha256(&key, self.region.as_bytes());
        let key = hmac_sha256(&key, self.service.as_bytes());
        hmac_sha256(&key, b"aws4_request")
    }

    /// The canonical request: the exact text the signature is made of.
    pub fn canonical_request(&self, request: &Signable<'_>) -> CanonicalRequest {
        let (headers, signed) = canonical_headers(&request.headers);
        CanonicalRequest {
            text: format!(
                "{}\n{}\n{}\n{}\n{}\n{}",
                request.method,
                request.uri,
                canonical_query_pairs(&request.query),
                headers,
                signed,
                request.payload_hash
            ),
            signed_headers: signed,
        }
    }

    /// The string to sign: the algorithm, the instant, the scope, and the
    /// hash of the canonical request.
    pub fn string_to_sign(&self, request: &Signable<'_>, canonical: &CanonicalRequest) -> String {
        format!(
            "AWS4-HMAC-SHA256\n{}\n{}\n{}",
            request.amz_date,
            self.scope(request.amz_date),
            hex(&sha256(canonical.text.as_bytes()))
        )
    }

    /// The signature of a request, and the header that carries it.
    pub fn sign(&self, request: &Signable<'_>) -> Signature {
        let canonical = self.canonical_request(request);
        let string_to_sign = self.string_to_sign(request, &canonical);
        let signature = hex(&hmac_sha256(
            &self.signing_key(request.amz_date),
            string_to_sign.as_bytes(),
        ));
        Signature {
            authorization: format!(
                "AWS4-HMAC-SHA256 Credential={}/{}, SignedHeaders={}, Signature={}",
                self.access_key_id,
                self.scope(request.amz_date),
                canonical.signed_headers,
                signature
            ),
            canonical_request: canonical.text,
            string_to_sign,
            signed_headers: canonical.signed_headers,
            signature,
        }
    }

    /// A signature that lives in the query instead of in a header: a URL
    /// the caller can hand to somebody else.
    ///
    /// The body is not signed — the caller has it, and nobody knows its
    /// hash yet — so the payload is `UNSIGNED-PAYLOAD` and the signature
    /// covers the method, the path, the query and the headers instead.
    pub fn presign(&self, request: &Signable<'_>, expires_in: i64) -> Presigned {
        let (headers, signed) = canonical_headers(&request.headers);
        let mut params: Vec<(String, String)> = request.query.clone();
        params.push((
            "X-Amz-Algorithm".to_string(),
            "AWS4-HMAC-SHA256".to_string(),
        ));
        params.push((
            "X-Amz-Credential".to_string(),
            format!("{}/{}", self.access_key_id, self.scope(request.amz_date)),
        ));
        params.push(("X-Amz-Date".to_string(), request.amz_date.to_string()));
        params.push(("X-Amz-Expires".to_string(), expires_in.to_string()));
        params.push(("X-Amz-SignedHeaders".to_string(), signed.clone()));
        if let Some(token) = &self.session_token {
            params.push(("X-Amz-Security-Token".to_string(), token.clone()));
        }
        let query = canonical_query_pairs(&params);
        let canonical = format!(
            "{}\n{}\n{}\n{}\n{}\n{}",
            request.method, request.uri, query, headers, signed, "UNSIGNED-PAYLOAD"
        );
        let string_to_sign = format!(
            "AWS4-HMAC-SHA256\n{}\n{}\n{}",
            request.amz_date,
            self.scope(request.amz_date),
            hex(&sha256(canonical.as_bytes()))
        );
        let signature = hex(&hmac_sha256(
            &self.signing_key(request.amz_date),
            string_to_sign.as_bytes(),
        ));
        Presigned {
            query: format!("{query}&X-Amz-Signature={signature}"),
            signed_headers: signed,
            signature,
        }
    }
}

/// The parts of a request that the signature covers.
#[derive(Debug, Clone)]
pub struct Signable<'a> {
    pub method: &'a str,
    /// The path, already percent-encoded the way it goes on the wire.
    pub uri: &'a str,
    /// The query, as the pairs it is made of. They are encoded and sorted
    /// when the canonical request is built.
    pub query: Vec<(String, String)>,
    /// The headers, in any order. `host` is one of them.
    pub headers: Vec<(String, String)>,
    /// The hex SHA-256 of the body, or `UNSIGNED-PAYLOAD`.
    pub payload_hash: &'a str,
    /// The instant, as `YYYYMMDDTHHMMSSZ`.
    pub amz_date: &'a str,
}

/// The canonical request, and the header names it signed.
#[derive(Debug, Clone, PartialEq)]
pub struct CanonicalRequest {
    /// The exact text that was hashed.
    pub text: String,
    /// The header names, sorted, joined with `;`.
    pub signed_headers: String,
}

/// What a signature is made of.
#[derive(Debug, Clone, PartialEq)]
pub struct Signature {
    /// The `Authorization` header.
    pub authorization: String,
    /// The canonical request that was hashed.
    pub canonical_request: String,
    /// The string that was signed.
    pub string_to_sign: String,
    /// The header names that were signed.
    pub signed_headers: String,
    /// The signature itself, as hex.
    pub signature: String,
}

/// A signature that lives in the query.
#[derive(Debug, Clone, PartialEq)]
pub struct Presigned {
    /// The query string, with the signature at the end.
    pub query: String,
    /// The header names that were signed.
    pub signed_headers: String,
    /// The signature itself, as hex.
    pub signature: String,
}

// ---------------------------------------------------------------------------
// Canonicalisation
// ---------------------------------------------------------------------------

/// The characters RFC 3986 calls unreserved: the ones that are never
/// percent-encoded.
fn is_unreserved(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~')
}

fn push_percent(out: &mut String, byte: u8) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    out.push('%');
    out.push(HEX[(byte >> 4) as usize] as char);
    out.push(HEX[(byte & 0x0f) as usize] as char);
}

/// Percent-encodes a path: the unreserved characters and the slashes stay,
/// everything else becomes `%XX`.
///
/// The path is not normalized: a key with `//` in it is a different key.
pub fn encode_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for byte in path.as_bytes() {
        if is_unreserved(*byte) || *byte == b'/' {
            out.push(*byte as char);
        } else {
            push_percent(&mut out, *byte);
        }
    }
    out
}

/// Percent-encodes one name or value of a query.
pub fn encode_query_component(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.as_bytes() {
        if is_unreserved(*byte) {
            out.push(*byte as char);
        } else {
            push_percent(&mut out, *byte);
        }
    }
    out
}

/// The query as the pairs it is made of, before they are encoded.
pub fn query_pairs(query: &str) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    for part in query.split('&') {
        if part.is_empty() {
            continue;
        }
        let (name, value) = match part.split_once('=') {
            Some((name, value)) => (name, value),
            None => (part, ""),
        };
        pairs.push((name.to_string(), value.to_string()));
    }
    pairs
}

/// The canonical query string: every name and value percent-encoded, the
/// pairs sorted by name and then by value.
pub fn canonical_query(query: &str) -> String {
    canonical_query_pairs(&query_pairs(query))
}

/// The canonical query string of a set of pairs.
pub fn canonical_query_pairs(pairs: &[(String, String)]) -> String {
    let mut encoded: Vec<(String, String)> = pairs
        .iter()
        .map(|(name, value)| (encode_query_component(name), encode_query_component(value)))
        .collect();
    encoded.sort();
    encoded
        .iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect::<Vec<_>>()
        .join("&")
}

/// The value of a header, as the canonical request carries it: the parts of
/// a value that spans several lines are joined with a comma, and every run
/// of spaces inside it is one space.
fn canonical_header_value(value: &str) -> String {
    let parts: Vec<&str> = value.split('\n').map(|part| part.trim()).collect();
    let joined = parts.join(",");
    let mut out = String::with_capacity(joined.len());
    let mut in_space = false;
    for ch in joined.chars() {
        if ch == ' ' || ch == '\t' {
            if !in_space {
                out.push(' ');
                in_space = true;
            }
        } else {
            out.push(ch);
            in_space = false;
        }
    }
    out.trim().to_string()
}

/// The canonical headers block, and the header names that were signed.
///
/// The names are lowercased and sorted; a name that appears more than
/// once has its values joined with a comma, in the order they came.
///
/// `content-length` is left out. The length of the body is the
/// transport's business — it is set from the bytes, not from the
/// signature — and Amazon's own test suite signs without it.
pub fn canonical_headers(headers: &[(String, String)]) -> (String, String) {
    let mut values: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (name, value) in headers {
        let name = name.trim().to_ascii_lowercase();
        if name == "content-length" {
            continue;
        }
        values
            .entry(name)
            .or_default()
            .push(canonical_header_value(value));
    }
    let mut block = String::new();
    let mut signed = Vec::with_capacity(values.len());
    for (name, values) in &values {
        block.push_str(name);
        block.push(':');
        block.push_str(&values.join(","));
        block.push('\n');
        signed.push(name.clone());
    }
    (block, signed.join(";"))
}

// ---------------------------------------------------------------------------
// Time
// ---------------------------------------------------------------------------

/// The first eight characters of an instant: the day, as `YYYYMMDD`.
fn date_stamp(amz_date: &str) -> &str {
    &amz_date[..8.min(amz_date.len())]
}

/// The instant, as `YYYYMMDDTHHMMSSZ`.
pub fn amz_date(epoch_secs: i64) -> String {
    let days = epoch_secs.div_euclid(86_400);
    let rest = epoch_secs.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}{month:02}{day:02}T{:02}{:02}{:02}Z",
        rest / 3600,
        (rest % 3600) / 60,
        rest % 60
    )
}

/// The instant, as `2024-01-01T00:00:00.000Z` — the form a JSON date takes.
pub fn iso_utc(epoch_secs: i64) -> String {
    let days = epoch_secs.div_euclid(86_400);
    let rest = epoch_secs.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.000Z",
        rest / 3600,
        (rest % 3600) / 60,
        rest % 60
    )
}

/// The civil date of a day, from the epoch day.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = (if z >= 0 { z } else { z - 146_096 }) / 146_097;
    let day_of_era = (z - era * 146_097) as u64;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era as i64 + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let mp = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * mp + 2) / 5 + 1) as u32;
    let month = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

/// The epoch day of a civil date.
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = (if y >= 0 { y } else { y - 399 }) / 400;
    let year_of_era = (y - era * 400) as u64;
    let mp = if month > 2 {
        (month - 3) as u64
    } else {
        (month + 9) as u64
    };
    let day_of_year = (153 * mp + 2) / 5 + day as u64 - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era as i64 - 719_468
}

/// The ISO form of an HTTP date: `Wed, 21 Oct 2015 07:28:00 GMT`.
pub fn iso_from_http_date(value: &str) -> Option<String> {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    // "Wed, 21 Oct 2015 07:28:00 GMT" — the day of the week is decoration.
    let rest = value.split_once(", ").map(|(_, rest)| rest)?;
    let mut parts = rest.split(' ');
    let day: u32 = parts.next()?.parse().ok()?;
    let month = parts.next()?;
    let month = MONTHS.iter().position(|name| *name == month)? as u32 + 1;
    let year: i64 = parts.next()?.parse().ok()?;
    let time = parts.next()?;
    let mut clock = time.split(':');
    let hour: i64 = clock.next()?.parse().ok()?;
    let minute: i64 = clock.next()?.parse().ok()?;
    let second: i64 = clock.next()?.parse().ok()?;
    let epoch = days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second;
    Some(iso_utc(epoch))
}

/// The ISO form of a date S3 itself writes: `2024-01-01T00:00:00.000Z`.
pub fn iso_from_iso(value: &str) -> Option<String> {
    if value.len() < 19 {
        return None;
    }
    let year: i64 = value.get(0..4)?.parse().ok()?;
    let month: u32 = value.get(5..7)?.parse().ok()?;
    let day: u32 = value.get(8..10)?.parse().ok()?;
    let hour: i64 = value.get(11..13)?.parse().ok()?;
    let minute: i64 = value.get(14..16)?.parse().ok()?;
    let second: i64 = value.get(17..19)?.parse().ok()?;
    let epoch = days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second;
    Some(iso_utc(epoch))
}

// ---------------------------------------------------------------------------
// The client
// ---------------------------------------------------------------------------

/// An S3 client that signs its own requests.
///
/// The bucket, the region and the credentials are the ones the storage
/// service was built with; the requests go out through the platform's
/// HTTP seam.
pub struct S3Client<C> {
    options: S3Options,
    http: C,
    clock: Box<dyn Clock>,
}

impl<C: HttpClient> S3Client<C> {
    /// A client for the service the options describe.
    pub fn new(options: S3Options, http: C) -> Self {
        S3Client {
            options,
            http,
            clock: Box::new(SystemClock),
        }
    }

    /// A client that asks a different clock for the time.
    pub fn with_clock(options: S3Options, http: C, clock: impl Clock + 'static) -> Self {
        S3Client {
            options,
            http,
            clock: Box::new(clock),
        }
    }

    /// The options the client was built with.
    pub fn options(&self) -> &S3Options {
        &self.options
    }

    /// The signer the client signs with.
    fn signer(&self) -> SigV4 {
        let mut signer = SigV4::new(
            self.options.access_key_id.clone(),
            self.options.secret_access_key.clone(),
            self.options.region.clone(),
            "s3",
        );
        signer.session_token = self.options.session_token.clone();
        signer
    }

    /// The base URL of the service, for a bucket.
    ///
    /// An endpoint given in the configuration is used as it is, and the
    /// bucket goes in the path — that is how a service that is not AWS
    /// wants to be addressed. Without an endpoint, the bucket is the host
    /// and the region is in it.
    fn base(&self, bucket: &str) -> String {
        let Some(endpoint) = &self.options.endpoint else {
            return format!("https://{bucket}.s3.{}.amazonaws.com", self.options.region);
        };
        let endpoint = endpoint.trim_end_matches('/');
        if self.options.force_path_style {
            return endpoint.to_string();
        }
        match endpoint.split_once("://") {
            Some((scheme, rest)) => {
                let authority = rest.split('/').next().unwrap_or(rest);
                format!("{scheme}://{bucket}.{authority}")
            }
            None => endpoint.to_string(),
        }
    }

    /// The path of an object, percent-encoded.
    fn object_path(&self, bucket: &str, key: &str) -> String {
        let encoded = encode_path(key);
        if self.options.endpoint.is_some() && self.options.force_path_style {
            format!("/{bucket}/{encoded}")
        } else {
            format!("/{encoded}")
        }
    }

    /// The path of a URL, without its query.
    fn path_of(url: &str) -> &str {
        let rest = url.split_once("://").map(|(_, rest)| rest).unwrap_or(url);
        let path = rest.find('/').map(|i| &rest[i..]).unwrap_or("/");
        match path.find('?') {
            Some(i) => &path[..i],
            None => path,
        }
    }

    /// The host a request goes to, and the one that is signed.
    ///
    /// It is the authority as the `Host` header carries it: the host, and
    /// the port when the port is not the default for the scheme. The
    /// transport writes that header, and the service compares the
    /// signature against what it sees.
    fn host_of(url: &str) -> String {
        crate::httpclient::host_authority(url)
    }

    /// One signed request, and the reply.
    fn send(
        &self,
        method: &str,
        base: &str,
        path: &str,
        query: &[(String, String)],
        body: Vec<u8>,
        content_type: Option<&str>,
    ) -> Result<HttpResponse> {
        let signer = self.signer();
        let amz_date = amz_date(self.clock.now());
        let payload_hash = hex(&sha256(&body));
        // The query that goes on the wire is the canonical one: the same
        // text the signature is made of.
        let canonical_query = canonical_query_pairs(query);
        let url = if canonical_query.is_empty() {
            format!("{base}{path}")
        } else {
            format!("{base}{path}?{canonical_query}")
        };
        let host = Self::host_of(&url);

        // The headers that are signed: the host, the date, the hash of the
        // payload, and the content type when there is one.
        let mut signed_headers: Vec<(String, String)> = vec![
            ("host".to_string(), host.clone()),
            ("x-amz-content-sha256".to_string(), payload_hash.clone()),
            ("x-amz-date".to_string(), amz_date.clone()),
        ];
        if let Some(content_type) = content_type {
            signed_headers.push(("content-type".to_string(), content_type.to_string()));
        }
        if let Some(token) = &signer.session_token {
            signed_headers.push(("x-amz-security-token".to_string(), token.clone()));
        }

        let signable = Signable {
            method,
            uri: Self::path_of(&url),
            query: query.to_vec(),
            headers: signed_headers,
            payload_hash: &payload_hash,
            amz_date: &amz_date,
        };
        let signature = signer.sign(&signable);

        // The headers that are sent. The host is not among them: the
        // transport sets it from the URL, and the value it sets is the one
        // that was signed.
        let mut headers: Vec<(String, String)> = vec![
            ("x-amz-content-sha256".to_string(), payload_hash),
            ("x-amz-date".to_string(), amz_date),
            ("authorization".to_string(), signature.authorization),
        ];
        if let Some(content_type) = content_type {
            headers.push(("content-type".to_string(), content_type.to_string()));
        }
        if let Some(token) = &signer.session_token {
            headers.push(("x-amz-security-token".to_string(), token.clone()));
        }

        let request = HttpRequest {
            method: method.to_string(),
            url,
            headers,
            body,
        };
        self.http
            .request(&request)
            .map_err(|e| Error::unavailable(format!("the object store could not be reached: {e}")))
    }

    /// The error a reply carries, in the words the service said.
    fn failure(&self, response: &HttpResponse, what: &str) -> Error {
        let text = String::from_utf8_lossy(&response.body);
        let code = xml_tag(&text, "Code").unwrap_or_default();
        let message = xml_tag(&text, "Message").unwrap_or_default();
        let detail = if code.is_empty() && message.is_empty() {
            String::new()
        } else {
            format!(": {code} {message}").trim().to_string()
        };
        let text = format!(
            "the object store refused {what} (status {}){detail}",
            response.status
        );
        match response.status {
            404 => Error::not_found(text),
            403 => Error::forbidden(text),
            401 => Error::unauthorized(text),
            400 => Error::bad_request(text),
            429 => Error::too_many_requests(text),
            503 => Error::unavailable(text),
            _ => Error::internal(text),
        }
    }

    /// The header of a reply, by name, in any case.
    fn header<'a>(response: &'a HttpResponse, name: &str) -> Option<&'a str> {
        response
            .headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

impl<C: HttpClient> uflite::storage::S3Client for S3Client<C> {
    async fn head_object(&self, bucket: &str, key: &str) -> Result<HeadObject> {
        let base = self.base(bucket);
        let path = self.object_path(bucket, key);
        let response = self.send("HEAD", &base, &path, &[], Vec::new(), None)?;
        if response.status == 404 {
            return Err(Error::not_found(format!(
                "the object store has no object at {key}"
            )));
        }
        if response.status >= 400 {
            return Err(self.failure(&response, "the request"));
        }
        let mut metadata = Object::new();
        for (name, value) in &response.headers {
            let lower = name.to_ascii_lowercase();
            if let Some(key) = lower.strip_prefix("x-amz-meta-") {
                metadata.set(key, Value::str(value.as_str()));
            }
        }
        Ok(HeadObject {
            key: String::new(),
            size: Self::header(&response, "content-length")
                .and_then(|value| value.trim().parse::<i64>().ok()),
            content_type: Self::header(&response, "content-type").map(str::to_string),
            etag: Self::header(&response, "etag").map(str::to_string),
            last_modified: Self::header(&response, "last-modified")
                .and_then(iso_from_http_date)
                .or_else(|| Self::header(&response, "x-amz-last-modified").map(str::to_string)),
            metadata: if metadata.is_empty() {
                None
            } else {
                Some(Value::Object(metadata))
            },
        })
    }

    async fn delete_object(&self, bucket: &str, key: &str) -> Result<()> {
        let base = self.base(bucket);
        let path = self.object_path(bucket, key);
        let response = self.send("DELETE", &base, &path, &[], Vec::new(), None)?;
        // S3 deletes a key that is not there without complaining, so a
        // refusal here is a refusal of the request, not of the key.
        if response.status >= 400 && response.status != 404 {
            return Err(self.failure(&response, "the deletion"));
        }
        Ok(())
    }

    async fn list_objects(
        &self,
        bucket: &str,
        prefix: Option<&str>,
        max_keys: i64,
        continuation_token: Option<&str>,
    ) -> Result<ListResult> {
        let base = self.base(bucket);
        let path = if self.options.endpoint.is_some() && self.options.force_path_style {
            format!("/{bucket}")
        } else {
            String::new()
        };
        let mut query: Vec<(String, String)> = vec![("list-type".to_string(), "2".to_string())];
        if let Some(prefix) = prefix {
            query.push(("prefix".to_string(), prefix.to_string()));
        }
        query.push(("max-keys".to_string(), max_keys.to_string()));
        if let Some(token) = continuation_token {
            query.push(("continuation-token".to_string(), token.to_string()));
        }
        let response = self.send("GET", &base, &path, &query, Vec::new(), None)?;
        if response.status >= 400 {
            return Err(self.failure(&response, "the listing"));
        }
        let text = String::from_utf8_lossy(&response.body);
        let mut contents = Vec::new();
        for block in xml_blocks(&text, "Contents") {
            let Some(key) = xml_tag(block, "Key") else {
                continue;
            };
            contents.push(HeadObject {
                key,
                size: xml_tag(block, "Size").and_then(|value| value.trim().parse().ok()),
                content_type: xml_tag(block, "ContentType"),
                etag: xml_tag(block, "ETag"),
                last_modified: xml_tag(block, "LastModified")
                    .and_then(|value| iso_from_iso(&value).or(Some(value))),
                metadata: None,
            });
        }
        Ok(ListResult {
            contents,
            is_truncated: xml_tag(&text, "IsTruncated")
                .map(|value| value.trim().eq_ignore_ascii_case("true"))
                .unwrap_or(false),
            next_token: xml_tag(&text, "NextContinuationToken"),
        })
    }

    async fn presign(&self, command: PresignCommand<'_>, expires_in: i64) -> Result<String> {
        let bucket = command.bucket().to_string();
        let base = self.base(&bucket);
        let path = self.object_path(&bucket, command.key());
        let signer = self.signer();
        let amz_date = amz_date(self.clock.now());
        let host = Self::host_of(&base);

        // The headers the caller must send, and that are therefore
        // signed: the host always, and the content type when the upload
        // names one.
        let mut headers: Vec<(String, String)> = vec![("host".to_string(), host)];
        let method = match &command {
            PresignCommand::Put { content_type, .. } => {
                if let Some(content_type) = content_type {
                    headers.push(("content-type".to_string(), (*content_type).to_string()));
                }
                "PUT"
            }
            PresignCommand::Get { .. } => "GET",
        };
        let signable = Signable {
            method,
            uri: &path,
            query: Vec::new(),
            headers,
            payload_hash: "UNSIGNED-PAYLOAD",
            amz_date: &amz_date,
        };
        let presigned = signer.presign(&signable, expires_in);
        Ok(format!("{base}{path}?{}", presigned.query))
    }
}

// ---------------------------------------------------------------------------
// The storage service
// ---------------------------------------------------------------------------

/// The region a bucket is addressed in when the configuration does not say.
///
/// The region is part of the credential scope — the string the signature
/// is made over — so it cannot be left out. `us-east-1` is the one AWS
/// defaults to, and the one every S3-compatible service accepts when it
/// does not care which region it is.
pub const DEFAULT_REGION: &str = "us-east-1";

/// The storage service an app's configuration asks for.
///
/// The configuration is checked when the app is imported: the bucket, the
/// endpoint, the keys. A checked configuration is not yet a service —
/// something has to answer the calls. This is that something: the options
/// the service takes, and the client that signs the requests, over the
/// platform's own HTTP seam.
///
/// A local configuration gets the same service with the disk behind it; an
/// S3 configuration gets the bucket, and every request to it carries a
/// SigV4 signature.
///
/// The keys are usually not in the document: they come from the
/// environment (`SECRET_S3_ACCESS_KEY`, `SECRET_S3_SECRET_KEY`), which the
/// document's overlay has already put in place by the time this is
/// called.
pub fn storage_service<C: HttpClient>(
    config: &StorageConfig,
    http: C,
) -> Result<Storage<S3Client<C>>> {
    storage_service_with_clock(config, http, SystemClock)
}

/// The same service, with a clock of the caller's choosing.
///
/// The signature carries the instant it was made, so a test that wants a
/// known signature needs a known time.
pub fn storage_service_with_clock<C: HttpClient, K: Clock + 'static>(
    config: &StorageConfig,
    http: C,
    clock: K,
) -> Result<Storage<S3Client<C>>> {
    let kind = ServiceKind::from_value(&options_of(config)?)?;
    match kind {
        ServiceKind::Local(o) => Ok(Storage::Local(LocalStorage::new(o)?)),
        ServiceKind::S3(o) => {
            // The service names the bucket and the client signs for it,
            // so the two share one set of options.
            let client = S3Client::with_clock(o.clone(), http, clock);
            Ok(Storage::S3(S3Service::new(client, o)))
        }
    }
}

/// The storage options of a configuration, in the shape the service takes.
///
/// The service speaks the shape the JavaScript one does — `bucket`,
/// `region`, `accessKeyId`, `secretAccessKey` — so the options are built
/// here rather than read twice in two shapes.
fn options_of(config: &StorageConfig) -> Result<Value> {
    let mut options = Object::new();
    match config.kind {
        StorageKind::Local => {
            let local = config.local.clone().unwrap_or_default();
            options.set("type", Value::str("local"));
            options.set("basePath", Value::str(local.base_path));
            // Only when the operator named a place for the files: with
            // none, the platform serves them itself.
            if !local.public_url.trim().is_empty() {
                options.set("publicUrl", Value::str(local.public_url));
            }
        }
        StorageKind::S3 => {
            let s3 = config.s3.as_ref().ok_or_else(|| {
                Error::bad_request("config.storage.s3 is required when the storage type is \"s3\"")
            })?;
            options.set("type", Value::str("s3"));
            options.set("bucket", Value::str(required(&s3.bucket, "bucket", "")?));
            options.set(
                "region",
                Value::str(
                    s3.region
                        .as_deref()
                        .map(str::trim)
                        .filter(|r| !r.is_empty())
                        .unwrap_or(DEFAULT_REGION),
                ),
            );
            options.set(
                "accessKeyId",
                Value::str(required(
                    &s3.access_key,
                    "accessKey",
                    "SECRET_S3_ACCESS_KEY",
                )?),
            );
            options.set(
                "secretAccessKey",
                Value::str(required(
                    &s3.secret_key,
                    "secretKey",
                    "SECRET_S3_SECRET_KEY",
                )?),
            );
            if let Some(endpoint) = s3
                .endpoint
                .as_deref()
                .map(str::trim)
                .filter(|e| !e.is_empty())
            {
                options.set("endpoint", Value::str(endpoint));
            }
            options.set("forcePathStyle", Value::Bool(s3.force_path_style));
        }
    }
    Ok(Value::Object(options))
}

/// A field of the configuration that the service cannot do without.
///
/// The keys are usually not in the document — they come from the
/// environment — so the message says where else to look.
fn required(value: &Option<String>, name: &str, secret: &str) -> Result<String> {
    match value.as_deref().map(str::trim) {
        Some(v) if !v.is_empty() => Ok(v.to_string()),
        _ => {
            let mut message = format!("config.storage.s3.{name} is required");
            if !secret.is_empty() {
                message.push_str(&format!("; {secret} may supply it"));
            }
            Err(Error::bad_request(message))
        }
    }
}

// ---------------------------------------------------------------------------
// XML
// ---------------------------------------------------------------------------

/// The text inside the first `<tag>…</tag>`.
fn xml_tag(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    Some(unescape_xml(&xml[start..end]))
}

/// The text inside every `<tag>…</tag>`.
fn xml_blocks<'a>(xml: &'a str, tag: &str) -> Vec<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let mut blocks = Vec::new();
    let mut position = 0;
    while let Some(found) = xml[position..].find(&open) {
        let start = position + found;
        let body = start + open.len();
        let Some(end) = xml[body..].find(&close) else {
            break;
        };
        blocks.push(&xml[body..body + end]);
        position = body + end + close.len();
    }
    blocks
}

/// The five entities XML has, and the numeric ones.
fn unescape_xml(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut position = 0;
    while let Some(found) = text[position..].find('&') {
        let start = position + found;
        out.push_str(&text[position..start]);
        let Some(end) = text[start..].find(';') else {
            out.push('&');
            position = start + 1;
            continue;
        };
        let entity = &text[start + 1..start + end];
        let replacement = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            other => {
                let code =
                    if let Some(digits) = other.strip_prefix("#x").or(other.strip_prefix("#X")) {
                        u32::from_str_radix(digits, 16).ok()
                    } else {
                        other
                            .strip_prefix('#')
                            .and_then(|digits| digits.parse::<u32>().ok())
                    };
                code.and_then(char::from_u32)
            }
        };
        match replacement {
            Some(ch) => {
                out.push(ch);
                position = start + end + 1;
            }
            None => {
                out.push('&');
                position = start + 1;
            }
        }
    }
    out.push_str(&text[position..]);
    out
}

// ---------------------------------------------------------------------------
// Hex
// ---------------------------------------------------------------------------

/// Some bytes, as hex.
pub fn hex(data: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(data.len() * 2);
    for byte in data {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}
