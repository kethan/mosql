//! The outbound HTTP clients, against a server that is really there.
//!
//! The measurement in `http-benchmark.md` says the transport that spawns
//! a process costs four milliseconds where a kept connection costs
//! twenty-four microseconds. This test is the other half of that claim:
//! the clients this crate ships really do keep their connections, and
//! really do recover when the server closes one.
//!
//! The server here is a listener that speaks HTTP/1.1, counts the
//! connections it accepts, and can be told to close the connection after
//! each reply — which is what a server does when it does not want to
//! keep one, and what makes a pooled connection go stale.

#![cfg(feature = "native")]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use nanobase::httpclient::{HttpClient, HttpRequest, PlainHttpClient};

/// A server that answers, and counts what it was asked.
struct Server {
    addr: SocketAddr,
    connections: Arc<AtomicUsize>,
    requests: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
}

impl Server {
    /// Starts a server that keeps its connections.
    fn start() -> Server {
        Server::start_with(false)
    }

    /// Starts a server that closes the connection after every reply.
    ///
    /// This is what makes a pooled connection stale: the client keeps
    /// one, the server drops it, and the next request finds a socket
    /// that is closed at the other end.
    fn start_with(close_each: bool) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let addr = listener.local_addr().expect("the address");
        let connections = Arc::new(AtomicUsize::new(0));
        let requests = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));

        let thread_connections = Arc::clone(&connections);
        let thread_requests = Arc::clone(&requests);
        let thread_stop = Arc::clone(&stop);
        thread::spawn(move || {
            for stream in listener.incoming() {
                if thread_stop.load(Ordering::Relaxed) {
                    return;
                }
                let stream = match stream {
                    Ok(stream) => stream,
                    Err(_) => return,
                };
                thread_connections.fetch_add(1, Ordering::Relaxed);
                let requests = Arc::clone(&thread_requests);
                thread::spawn(move || {
                    serve(stream, requests, close_each);
                });
            }
        });

        Server {
            addr,
            connections,
            requests,
            stop,
        }
    }

    /// The URL of a path on this server.
    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }

    /// How many connections the server has accepted.
    fn connections(&self) -> usize {
        self.connections.load(Ordering::Relaxed)
    }

    /// How many requests the server has answered.
    fn requests(&self) -> usize {
        self.requests.load(Ordering::Relaxed)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // Unblock the listener so the thread can notice.
        let _ = TcpStream::connect(self.addr);
    }
}

/// Answers requests on one connection, until it is closed.
fn serve(mut stream: TcpStream, requests: Arc<AtomicUsize>, close_each: bool) {
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .expect("a timeout");
    let mut reader = BufReader::new(stream.try_clone().expect("a clone"));
    loop {
        let mut head = String::new();
        if reader.read_line(&mut head).unwrap_or(0) == 0 {
            return;
        }
        // The first line is the request line: the method and the path.
        let method = head.split_whitespace().next().unwrap_or("").to_string();
        let mut length = 0usize;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                return;
            }
            if line == "\r\n" || line.is_empty() {
                break;
            }
            let lower = line.to_ascii_lowercase();
            if let Some(value) = lower.strip_prefix("content-length:") {
                length = value.trim().parse().unwrap_or(0);
            }
        }
        let mut body = vec![0u8; length];
        if length > 0 && reader.read_exact(&mut body).is_err() {
            return;
        }
        requests.fetch_add(1, Ordering::Relaxed);

        let payload = format!(
            "{{\"method\":\"{method}\",\"body\":{}}}",
            String::from_utf8_lossy(&body).len()
        );
        let reply = format!(
            "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nx-test: yes\r\n\r\n{payload}",
            payload.len()
        );
        if stream.write_all(reply.as_bytes()).is_err() {
            return;
        }
        let _ = stream.flush();
        if close_each {
            return;
        }
    }
}

/// A request with nothing in it but the method and the URL.
fn get(url: &str) -> HttpRequest {
    HttpRequest {
        method: "GET".to_string(),
        url: url.to_string(),
        headers: Vec::new(),
        body: Vec::new(),
    }
}

/// The plain client keeps the connection between requests.
#[test]
fn the_plain_client_keeps_its_connection() {
    let server = Server::start();
    let client = PlainHttpClient::new();

    for _ in 0..5 {
        let reply = client
            .request(&get(&server.url("/hello")))
            .expect("a reply");
        assert_eq!(reply.status, 200);
        assert_eq!(
            reply
                .headers
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case("x-test"))
                .map(|(_, value)| value.as_str()),
            Some("yes")
        );
        assert!(reply.body.starts_with(b"{\"method\":\"GET\""));
    }

    assert_eq!(server.requests(), 5, "every request was answered");
    assert_eq!(
        server.connections(),
        1,
        "the connection was kept between the requests"
    );
}

/// The plain client answers a request that carries a body.
#[test]
fn the_plain_client_sends_a_body() {
    let server = Server::start();
    let client = PlainHttpClient::new();
    let mut request = get(&server.url("/echo"));
    request.method = "POST".to_string();
    request
        .headers
        .push(("content-type".to_string(), "application/json".to_string()));
    request.body = b"{\"a\":1}".to_vec();

    let reply = client.request(&request).expect("a reply");
    assert_eq!(reply.status, 200);
    assert!(
        reply.body.starts_with(b"{\"method\":\"POST\",\"body\":7}"),
        "the body arrived: {:?}",
        String::from_utf8_lossy(&reply.body)
    );
}

/// A connection the server closed is not the end of the request.
#[test]
fn the_plain_client_survives_a_closed_connection() {
    let server = Server::start_with(true);
    let client = PlainHttpClient::new();

    for _ in 0..3 {
        let reply = client
            .request(&get(&server.url("/hello")))
            .expect("a reply");
        assert_eq!(reply.status, 200);
    }
    assert_eq!(server.requests(), 3);
    // The server closed every connection, so the client could not have
    // kept one: it had to open a new one each time, and still answered.
    assert_eq!(server.connections(), 3);
}

/// The plain client refuses `https://`, because it has no TLS.
#[test]
fn the_plain_client_refuses_https() {
    let client = PlainHttpClient::new();
    let error = client
        .request(&get("https://example.com/"))
        .expect_err("a refusal");
    assert!(
        error.to_string().contains("https://"),
        "the error says what is wrong: {error}"
    );
}

/// The libcurl client speaks through the library, in this process.
#[cfg(feature = "transport-curl")]
#[test]
fn the_libcurl_client_keeps_its_connection() {
    use nanobase::httpclient::CurlFfiHttpClient;

    let server = Server::start();
    let client = CurlFfiHttpClient::new();

    for _ in 0..5 {
        let reply = client
            .request(&get(&server.url("/hello")))
            .expect("a reply");
        assert_eq!(reply.status, 200);
        assert_eq!(
            reply
                .headers
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case("x-test"))
                .map(|(_, value)| value.as_str()),
            Some("yes")
        );
        assert!(reply.body.starts_with(b"{\"method\":\"GET\""));
    }

    assert_eq!(server.requests(), 5);
    assert_eq!(
        server.connections(),
        1,
        "the connection was kept between the requests"
    );
}

/// The libcurl client sends the body and the method it was given.
#[cfg(feature = "transport-curl")]
#[test]
fn the_libcurl_client_sends_a_body() {
    use nanobase::httpclient::CurlFfiHttpClient;

    let server = Server::start();
    let client = CurlFfiHttpClient::new();
    let mut request = get(&server.url("/echo"));
    request.method = "POST".to_string();
    request
        .headers
        .push(("content-type".to_string(), "application/json".to_string()));
    request.body = b"{\"a\":1}".to_vec();

    let reply = client.request(&request).expect("a reply");
    assert_eq!(reply.status, 200);
    assert!(
        reply.body.starts_with(b"{\"method\":\"POST\",\"body\":7}"),
        "the body arrived: {:?}",
        String::from_utf8_lossy(&reply.body)
    );
}

/// The libcurl client does not carry the body of one request into the
/// next: the handle is reused, and a reused handle has to be reset.
#[cfg(feature = "transport-curl")]
#[test]
fn the_libcurl_client_does_not_carry_a_body_over() {
    use nanobase::httpclient::CurlFfiHttpClient;

    let server = Server::start();
    let client = CurlFfiHttpClient::new();

    let mut request = get(&server.url("/echo"));
    request.method = "POST".to_string();
    request.body = b"{\"a\":1}".to_vec();
    let reply = client.request(&request).expect("a reply");
    assert!(reply.body.starts_with(b"{\"method\":\"POST\",\"body\":7}"));

    let reply = client
        .request(&get(&server.url("/hello")))
        .expect("a reply");
    assert!(
        reply.body.starts_with(b"{\"method\":\"GET\",\"body\":0}"),
        "the body of the last request was not carried over: {:?}",
        String::from_utf8_lossy(&reply.body)
    );
}
