//! The Resend provider, against a server of its own.
//!
//! The unit tests inside the crate check the body the mailer builds. This
//! file checks the wire: a server is started on a port of its own, the
//! mailer is pointed at it, and the request that arrives is read and
//! compared. That is the contract — the method, the path, the key in the
//! header, the document in the body — and it is checked without a key
//! and without sending anything to anybody.
//!
//! The last test is the other kind: it sends real mail, and it runs only
//! when `RESEND_API_KEY` names a real key. Without one it says so and
//! stops, so the suite is green either way.

// The mailer is the server's half of the crate: without the feature there
// is nothing here to test.
#![cfg(feature = "mail")]

use std::io::{BufRead, Read, Write};
use std::net::TcpListener;
use std::sync::mpsc::Receiver;
use std::sync::Arc;

use better_auth_core::auth::{HttpClient, Mailer, PlainHttpClient};
use better_auth_core::mail::ResendMailer;

/// A server that answers one request and remembers it.
struct Mock {
    /// Where it is.
    url: String,
    /// The request it received.
    request: Receiver<String>,
}

impl Mock {
    /// Start a server that answers `200` with a JSON document.
    fn start() -> Mock {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let port = listener.local_addr().expect("an address").port();
        let (sender, request) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("a connection");
            let mut reader = std::io::BufReader::new(stream.try_clone().expect("a clone"));
            let mut head = String::new();
            let mut length = 0usize;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).expect("a line");
                if line == "\r\n" || line.is_empty() {
                    break;
                }
                let lower = line.to_ascii_lowercase();
                if let Some(value) = lower.strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap_or(0);
                }
                head.push_str(&line);
            }
            let mut body = vec![0u8; length];
            if length > 0 {
                reader.read_exact(&mut body).expect("the body");
            }
            let _ = sender.send(format!("{head}\n{}", String::from_utf8_lossy(&body)));
            let answer = r#"{"id":"abc123"}"#;
            let reply = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}",
                answer.len()
            );
            let _ = stream.write_all(reply.as_bytes());
            let _ = stream.flush();
        });
        Mock {
            url: format!("http://127.0.0.1:{port}"),
            request,
        }
    }
}

/// The mailer, pointed at the mock.
fn mailer(url: &str) -> ResendMailer {
    ResendMailer::with_client(
        Arc::new(PlainHttpClient::new()),
        "re_test_key",
        "auth@example.com",
        url,
    )
}

#[test]
fn the_request_that_goes_out_is_the_one_resend_expects() {
    let mock = Mock::start();
    let mailer = mailer(&mock.url);
    mailer
        .send(
            "ada@example.com",
            "Verify your email",
            "https://auth.test/verify?token=abc",
            None,
        )
        .expect("the mail goes out");

    let request = mock
        .request
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("the request");
    assert!(request.starts_with("POST /emails HTTP/1.1"), "{request}");
    assert!(
        request
            .to_ascii_lowercase()
            .contains("authorization: bearer re_test_key"),
        "{request}"
    );
    assert!(
        request
            .to_ascii_lowercase()
            .contains("content-type: application/json"),
        "{request}"
    );
    assert!(
        request.contains("\"to\":[\"ada@example.com\"]"),
        "{request}"
    );
    assert!(
        request.contains("\"from\":\"auth@example.com\""),
        "{request}"
    );
    assert!(
        request.contains("\"subject\":\"Verify your email\""),
        "{request}"
    );
    assert!(
        request.contains("https://auth.test/verify?token=abc"),
        "{request}"
    );
}

#[test]
fn the_client_is_the_one_the_platform_carries() {
    // The mail goes out over the same transport the OAuth requests do,
    // so a deployment does not need a second HTTP stack.
    let mock = Mock::start();
    let mailer = ResendMailer::with_client(
        Arc::new(PlainHttpClient::new()),
        "re_test_key",
        "auth@example.com",
        &mock.url,
    );
    mailer
        .send("ada@example.com", "Verify", "the link", None)
        .expect("the mail goes out");
    assert!(mock
        .request
        .recv_timeout(std::time::Duration::from_secs(10))
        .is_ok());
    let _: &dyn HttpClient = &PlainHttpClient::new();
}

#[test]
fn real_mail_goes_out_only_with_a_real_key() {
    let key = match std::env::var("RESEND_API_KEY") {
        Ok(key) if !key.trim().is_empty() => key,
        _ => {
            eprintln!("RESEND_API_KEY is not set: the live mail test did not run");
            return;
        }
    };
    let from = std::env::var("RESEND_FROM").unwrap_or_else(|_| "auth@example.com".to_string());
    let mailer = ResendMailer::new(key, from);
    mailer
        .send(
            "ada@example.com",
            "Verify your email",
            "https://auth.test/verify?token=abc",
            None,
        )
        .expect("the mail goes out");
}
