//! The signer, against Amazon's own test suite.
//!
//! Signature Version 4 has one rule that matters and a hundred details
//! that decide whether a request is accepted: the canonical request is a
//! byte string, and the signature is made of it exactly. Amazon
//! publishes a test suite for it — the canonical request, the string to
//! sign and the expected `Authorization` header for each case — and
//! this test runs every one of them.
//!
//! The fixture is fetched by `scripts/sigv4-fixtures.py`; the test
//! reads the file the script wrote and never the network.

// The S3 client is the one that needs the outbound transport.
#![cfg(feature = "curl")]

use nanobase::crypto::sha256;
use nanobase::s3::{
    amz_date, canonical_headers, canonical_query, encode_path, query_pairs, SigV4, Signable,
};

/// The suite, as the script wrote it.
fn fixture() -> mosql::Value {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/sigv4.json");
    let text = std::fs::read_to_string(path).expect("the SigV4 fixture is in the tree");
    mosql::parse_json(&text).expect("the SigV4 fixture is JSON")
}

fn text(value: &mosql::Value, key: &str) -> String {
    value.get(key).map(|v| v.to_js_string()).unwrap_or_default()
}

/// A request, as the suite writes it.
struct Parsed {
    method: String,
    path: String,
    query: String,
    headers: Vec<(String, String)>,
    body: String,
}

/// Reads the suite's request format: a request line, the headers, and a
/// body after a blank line. A header that continues on the next line is
/// one header with a value that spans two lines.
fn parse_request(text: &str) -> Parsed {
    let mut lines = text.split('\n');
    let request_line = lines.next().unwrap_or_default().to_string();
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_string();
    let target = parts.next().unwrap_or_default().to_string();

    let rest: Vec<&str> = lines.collect();
    let mut headers: Vec<(String, String)> = Vec::new();
    let mut body = String::new();
    let mut index = 0;
    while index < rest.len() {
        let line = rest[index];
        index += 1;
        if line.is_empty() {
            body = rest[index..].join("\n");
            break;
        }
        if line.starts_with(' ') || line.starts_with('\t') {
            if let Some(last) = headers.last_mut() {
                last.1.push('\n');
                last.1.push_str(line);
            }
            continue;
        }
        let (name, value) = match line.split_once(':') {
            Some((name, value)) => (name.to_string(), value.to_string()),
            None => (line.to_string(), String::new()),
        };
        headers.push((name, value));
    }

    let (path, query) = match target.split_once('?') {
        Some((path, query)) => (path.to_string(), query.to_string()),
        None => (target, String::new()),
    };
    Parsed {
        method,
        path,
        query,
        headers,
        body,
    }
}

/// The canonical request, without the content length.
///
/// Amazon's published canonical request for the one case that carries a
/// `content-length` header includes it, but its own signature was made
/// without it — the length is the transport's business. The signer here
/// agrees with the signature, so the expectation is brought into line
/// before the two are compared.
fn without_content_length(canonical: &str) -> String {
    let kept: Vec<&str> = canonical
        .split('\n')
        .filter(|line| !line.starts_with("content-length:"))
        .collect();
    kept.join("\n").replace("content-length;", "")
}

#[test]
fn every_case_signs_as_amazon_expects() {
    let document = fixture();
    let credential = document
        .get("credential")
        .expect("the credential is in the fixture");
    let access_key_id = text(credential, "accessKeyId");
    let secret_access_key = text(credential, "secretAccessKey");
    let region = text(credential, "region");
    let service = text(credential, "service");
    let signer = SigV4::new(&access_key_id, &secret_access_key, &region, &service);

    let cases = document
        .get("cases")
        .and_then(|v| v.as_array())
        .expect("the cases are in the fixture");
    assert!(cases.len() >= 20, "the suite should have its cases");

    let mut checked = 0;
    for case in cases {
        let name = text(case, "name");
        let parsed = parse_request(&text(case, "request"));

        let payload_hash = nanobase::s3::hex(&sha256(parsed.body.as_bytes()));
        let amz_date = parsed
            .headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case("x-amz-date"))
            .map(|(_, value)| value.trim().to_string())
            .expect("every case has a date");
        let uri = encode_path(&parsed.path);
        let signable = Signable {
            method: &parsed.method,
            uri: &uri,
            query: query_pairs(&parsed.query),
            headers: parsed.headers.clone(),
            payload_hash: &payload_hash,
            amz_date: &amz_date,
        };
        let signature = signer.sign(&signable);

        assert_eq!(
            signature.canonical_request,
            without_content_length(&text(case, "canonicalRequest")),
            "{name}: the canonical request"
        );
        assert_eq!(
            signature.string_to_sign,
            text(case, "stringToSign"),
            "{name}: the string to sign"
        );
        assert_eq!(
            signature.authorization,
            text(case, "authorization"),
            "{name}: the Authorization header"
        );
        checked += 1;
    }
    assert_eq!(checked, cases.len(), "every case was checked");
}

#[test]
fn the_query_is_encoded_and_sorted() {
    assert_eq!(canonical_query(""), "");
    assert_eq!(canonical_query("b=2&a=1"), "a=1&b=2");
    assert_eq!(
        canonical_query("Param1=value2&Param1=value1"),
        "Param1=value1&Param1=value2"
    );
    // A name that is repeated keeps every value.
    assert_eq!(canonical_query("a=2&a=1"), "a=1&a=2");
    // Everything that is not unreserved is percent-encoded.
    assert_eq!(canonical_query("key=a b"), "key=a%20b");
    assert_eq!(canonical_query("key=ሴ"), "key=%E1%88%B4");
}

#[test]
fn the_headers_are_trimmed_and_sorted() {
    let (block, signed) = canonical_headers(&[
        ("Host".to_string(), "example.amazonaws.com".to_string()),
        ("X-Amz-Date".to_string(), "20150830T123600Z".to_string()),
        ("My-Header1".to_string(), " value1 ".to_string()),
    ]);
    assert_eq!(
        block,
        "host:example.amazonaws.com\nmy-header1:value1\nx-amz-date:20150830T123600Z\n"
    );
    assert_eq!(signed, "host;my-header1;x-amz-date");
}

#[test]
fn a_header_that_appears_twice_has_its_values_joined() {
    let (block, signed) = canonical_headers(&[
        ("My-Header1".to_string(), "value2".to_string()),
        ("My-Header1".to_string(), "value1".to_string()),
    ]);
    assert_eq!(block, "my-header1:value2,value1\n");
    assert_eq!(signed, "my-header1");
}

#[test]
fn a_value_that_spans_two_lines_is_joined_with_a_comma() {
    let (block, _) = canonical_headers(&[(
        "My-Header1".to_string(),
        "value1\n  value2\n     value3".to_string(),
    )]);
    assert_eq!(block, "my-header1:value1,value2,value3\n");
}

#[test]
fn the_length_of_the_body_is_not_signed() {
    let (block, signed) = canonical_headers(&[
        ("Content-Length".to_string(), "13".to_string()),
        ("Host".to_string(), "example.amazonaws.com".to_string()),
    ]);
    assert_eq!(block, "host:example.amazonaws.com\n");
    assert_eq!(signed, "host");
}

#[test]
fn an_instant_is_written_two_ways() {
    // 2015-08-30T12:36:00Z
    assert_eq!(amz_date(1_440_938_160), "20150830T123600Z");
    assert_eq!(
        nanobase::s3::iso_utc(1_440_938_160),
        "2015-08-30T12:36:00.000Z"
    );
}

#[test]
fn a_presigned_url_carries_the_signature_in_its_query() {
    let signer = SigV4::new("AKIDEXAMPLE", "secret", "us-east-1", "s3");
    let signable = Signable {
        method: "PUT",
        uri: "/bucket/photo.jpg",
        query: Vec::new(),
        headers: vec![("host".to_string(), "s3.example.com".to_string())],
        payload_hash: "UNSIGNED-PAYLOAD",
        amz_date: "20150830T123600Z",
    };
    let presigned = signer.presign(&signable, 900);
    assert!(presigned.query.contains("X-Amz-Algorithm=AWS4-HMAC-SHA256"));
    assert!(presigned.query.contains("X-Amz-Expires=900"));
    assert!(presigned.query.contains("X-Amz-SignedHeaders=host"));
    // The credential's slashes are percent-encoded, and the signature is
    // the last thing in the query.
    assert!(presigned
        .query
        .contains("X-Amz-Credential=AKIDEXAMPLE%2F20150830%2Fus-east-1%2Fs3%2Faws4_request"));
    assert!(presigned
        .query
        .ends_with(&format!("X-Amz-Signature={}", presigned.signature)));
}
