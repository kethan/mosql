//! End-to-end HTTP tests for `mosql-file serve`.
//!
//! Each test spawns the real binary on a private port with its own working
//! directory (collections resolve against the server's CWD, so the temp dir
//! is the isolation boundary) and speaks raw HTTP/1.1 over a socket — no
//! client library, keeping the suite dependency-free like the rest of the
//! crate. Every request carries `Connection: close` so the server shuts the
//! socket down and `read_to_end` frames the response; the keep-alive test
//! opts out and frames the stream by hand.
//!
//! Run with `cargo t` (alias for `cargo test --features std-panic`): the
//! integration-test crate links `std`, so the library's own `#[panic_handler]`
//! must be off.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use mosql_file::json::{self, Val};

/// Serializes server startup so parallel test threads can't race on a
/// freshly probed port: probe, spawn, and first accept all happen under one
/// lock. A poisoned lock only means an earlier test panicked; the servers
/// themselves are independent, so carry on with the inner value.
static START_LOCK: Mutex<()> = Mutex::new(());

/// The binary under test. Cargo sets `CARGO_BIN_EXE_<name>` while building
/// integration tests (and builds the binary together with them); the
/// target-tree probe covers invocations where only a previously built
/// binary exists. If neither source yields a binary the suite panics
/// rather than silently skipping — these tests exist to be run.
fn binary() -> PathBuf {
    if let Some(p) = option_env!("CARGO_BIN_EXE_mosql-file") {
        return PathBuf::from(p);
    }
    let exe = if cfg!(windows) { "mosql-file.exe" } else { "mosql-file" };
    for dir in ["target/release", "target/debug"] {
        let p = PathBuf::from(dir).join(exe);
        if p.exists() {
            return p;
        }
    }
    panic!(
        "mosql-file binary not found: CARGO_BIN_EXE_mosql-file was unset and \
         neither target/release/{exe} nor target/debug/{exe} exists; run \
         `cargo build --features std-panic` first"
    );
}

/// A fresh working directory, unique per test tag and process.
fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "mosql-file-e2e-{}-{}",
        tag,
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn read_log(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| format!("<log unreadable: {}>", e))
}

/// A private port from the OS ephemeral range; the listener drops at the end
/// of the statement, leaving the number free for the server to bind.
fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .expect("probe a free port")
        .local_addr()
        .expect("probe local addr")
        .port()
}

/// One running `mosql-file serve` process: private port, private CWD.
struct Server {
    child: Child,
    addr: String,
}

impl Server {
    /// `extra` is appended after `serve --addr <addr>` — e.g. `--static
    /// <dir>` or `--paginate 2 --paginate-max 3`. Panics (with the server's
    /// stderr) if the process dies or never accepts within 10 seconds.
    fn start(tag: &str, extra: &[&str]) -> Server {
        let _guard = START_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = temp_dir(tag);
        let addr = format!("127.0.0.1:{}", free_port());
        let log = dir.join("serve.stderr");
        let log_file = std::fs::File::create(&log).expect("create serve log");
        let mut cmd = Command::new(binary());
        cmd.arg("serve")
            .arg("--addr")
            .arg(&addr)
            .args(extra)
            .current_dir(&dir)
            .stdout(Stdio::null())
            .stderr(Stdio::from(log_file));
        let mut child = cmd.spawn().expect("spawn `mosql-file serve`");
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            // The probe connection is accepted and immediately EOFs; the
            // server treats that as a finished request and keeps listening.
            if TcpStream::connect(addr.as_str()).is_ok() {
                return Server { child, addr };
            }
            match child.try_wait() {
                Ok(Some(status)) => panic!(
                    "serve exited early ({}) on {}: {}",
                    status,
                    addr,
                    read_log(&log)
                ),
                Ok(None) => {}
                Err(e) => panic!("waiting on serve: {}", e),
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("serve never accepted on {}: {}", addr, read_log(&log));
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    fn send(&self, request: &[u8]) -> Resp {
        send(&self.addr, request)
    }

    fn get(&self, target: &str) -> Resp {
        self.send(&request("GET", target, None))
    }

    fn head(&self, target: &str) -> Resp {
        self.send(&request("HEAD", target, None))
    }

    fn options(&self, target: &str) -> Resp {
        self.send(&request("OPTIONS", target, None))
    }

    fn post(&self, target: &str, body: &str) -> Resp {
        self.send(&request("POST", target, Some(body.as_bytes())))
    }

    fn put(&self, target: &str, body: &str) -> Resp {
        self.send(&request("PUT", target, Some(body.as_bytes())))
    }

    fn patch(&self, target: &str, body: &str) -> Resp {
        self.send(&request("PATCH", target, Some(body.as_bytes())))
    }

    fn delete(&self, target: &str) -> Resp {
        self.send(&request("DELETE", target, None))
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

// -----------------------------------------------------------------------
// Raw HTTP client
// -----------------------------------------------------------------------

/// One parsed response.
struct Resp {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

impl Resp {
    /// Case-insensitive header lookup.
    fn header(&self, name: &str) -> Option<&str> {
        let want = name.to_ascii_lowercase();
        self.headers
            .iter()
            .find(|(k, _)| k.to_ascii_lowercase() == want)
            .map(|(_, v)| v.as_str())
    }

    fn json(&self) -> Val {
        json::parse(&self.body).unwrap_or_else(|e| panic!("body is not JSON ({}): {}", e, self.body))
    }
}

/// Build a request with `Connection: close`, which makes the server close
/// after the response so `read_to_end` knows where the message ends.
fn request(method: &str, target: &str, body: Option<&[u8]>) -> Vec<u8> {
    let mut head = format!(
        "{} {} HTTP/1.1\r\nhost: 127.0.0.1\r\nconnection: close\r\n",
        method, target
    );
    if let Some(b) = body {
        head.push_str("content-type: application/json\r\n");
        head.push_str(&format!("content-length: {}\r\n", b.len()));
    }
    head.push_str("\r\n");
    let mut out = head.into_bytes();
    out.extend_from_slice(body.unwrap_or(&[]));
    out
}

/// A request that leaves keep-alive in play (no `Connection: close`).
fn request_keep(method: &str, target: &str) -> Vec<u8> {
    format!(
        "{} {} HTTP/1.1\r\nhost: 127.0.0.1\r\n\r\n",
        method, target
    )
    .into_bytes()
}

fn send(addr: &str, request: &[u8]) -> Resp {
    let mut s = TcpStream::connect(addr).expect("connect to serve");
    s.set_read_timeout(Some(Duration::from_secs(10)))
        .expect("set read timeout");
    s.set_write_timeout(Some(Duration::from_secs(10)))
        .expect("set write timeout");
    s.write_all(request).expect("write request");
    let mut buf = Vec::new();
    if let Err(e) = s.read_to_end(&mut buf) {
        panic!(
            "read response to EOF ({}): {}",
            e,
            String::from_utf8_lossy(&buf)
        );
    }
    parse_resp(&buf)
}

fn parse_resp(buf: &[u8]) -> Resp {
    let text = String::from_utf8_lossy(buf);
    match text.find("\r\n\r\n") {
        Some(i) => parse_head(&text[..i], text[i + 4..].to_string()),
        None => panic!("response has no header terminator: {}", text),
    }
}

fn parse_head(head: &str, body: String) -> Resp {
    let mut lines = head.split("\r\n");
    let status_line = lines.next().expect("status line");
    let mut parts = status_line.split_whitespace();
    let _version = parts.next().expect("HTTP version");
    let status: u16 = parts
        .next()
        .expect("status code")
        .parse()
        .unwrap_or_else(|_| panic!("unparsable status line: {:?}", status_line));
    let headers = lines
        .filter_map(|line| {
            let (k, v) = line.split_once(':')?;
            Some((k.trim().to_string(), v.trim().to_string()))
        })
        .collect();
    Resp {
        status,
        headers,
        body,
    }
}

/// Read one framed response off a connection the server keeps open: head to
/// `\r\n\r\n`, then exactly `content-length` body bytes.
fn read_framed(s: &mut TcpStream) -> Resp {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        s.read_exact(&mut byte).expect("read head byte");
        head.push(byte[0]);
        if head.ends_with(b"\r\n\r\n") {
            break;
        }
    }
    let text = String::from_utf8_lossy(&head).to_string();
    let resp = parse_head(&text, String::new());
    let cl: usize = resp
        .header("content-length")
        .expect("content-length header")
        .parse()
        .expect("content-length parses");
    let mut body = vec![0u8; cl];
    s.read_exact(&mut body).expect("read body bytes");
    Resp {
        status: resp.status,
        headers: resp.headers,
        body: String::from_utf8_lossy(&body).into_owned(),
    }
}

// -----------------------------------------------------------------------
// Tests
// -----------------------------------------------------------------------

/// The embedded pages and the in-process stdio engine over a real socket:
/// health, dashboard (with its size budget), `/query` round-trip, and the
/// error shapes for bad input.
#[test]
fn health_dashboard_and_query_over_http() {
    let srv = Server::start("hdq", &[]);

    // Health: byte-exact body, no CORS (it is not a browser endpoint).
    let r = srv.get("/health");
    assert_eq!(r.status, 200, "body: {}", r.body);
    assert_eq!(r.body, r#"{"ok":true,"service":"mosql-file"}"#);
    assert_eq!(r.header("access-control-allow-origin"), None);

    // The dashboard: HTML, right title, inside its 20 KiB budget.
    let r = srv.get("/dashboard");
    assert_eq!(r.status, 200, "body: {}", r.body);
    assert!(r.header("content-type").unwrap_or("").starts_with("text/html"));
    assert!(r.body.contains("<title>mosql-file dashboard</title>"));
    // The three dashboard features are wired to real endpoints: theme
    // toggle (localStorage), pagination (find skip/limit), row edit
    // (contenteditable + update $set).
    assert!(r.body.contains("classList.toggle(\"light\")"));
    assert!(r.body.contains("skip:sk"));
    assert!(r.body.contains("contentEditable"));
    assert!(r.body.contains("$set"));
    assert!(r.body.contains("P(\"collections\")"));
    assert!(r.body.contains("P(\"count\""));
    assert!(r.body.contains("id=\"addSt\""));
    assert!(r.body.contains("id=\"dlm\""));
    let len: usize = r
        .header("content-length")
        .expect("content-length")
        .parse()
        .expect("numeric content-length");
    assert!(len < 20480, "dashboard grew past its 20 KiB budget: {}", len);

    // "/" without --static is the embedded dashboard too.
    let r = srv.get("/");
    assert_eq!(r.status, 200, "body: {}", r.body);
    assert!(r.body.contains("<title>mosql-file dashboard</title>"));

    // Anything else, with no --static configured, says exactly that.
    let r = srv.get("/definitely-not-here");
    assert_eq!(r.status, 404, "body: {}", r.body);
    assert!(
        r.body.contains("no --static dir configured"),
        "body: {}",
        r.body
    );

    // POST /query is the stdio engine in-process: insert, then find it back.
    let r = srv.post(
        "/query",
        r#"{"op":"insert","file":"q.ndjson","doc":{"n":1,"tag":"x"}}"#,
    );
    assert_eq!(r.status, 200, "body: {}", r.body);
    let v = r.json();
    let o = v.as_obj().expect("insert response is an object");
    assert_eq!(o.get("ok"), Some(&Val::Bool(true)));

    let r = srv.post("/query", r#"{"op":"find","file":"q.ndjson","query":{}}"#);
    assert_eq!(r.status, 200, "body: {}", r.body);
    let v = r.json();
    let o = v.as_obj().expect("find response is an object");
    let rows = o.get("data").and_then(|d| d.as_arr()).expect("data array");
    assert_eq!(rows.len(), 1);
    let row = rows[0].as_obj().expect("row");
    assert_eq!(row.get("n"), Some(&Val::int(1)));
    assert_eq!(row.get("tag"), Some(&Val::str("x")));

    // Wrong input stays a Feathers-style error at HTTP 200.
    let r = srv.post("/query", "{not json");
    assert_eq!(r.status, 200, "body: {}", r.body);
    let v = r.json();
    assert_eq!(v.as_obj().unwrap().get("ok"), Some(&Val::Bool(false)));

    let r = srv.post("/query", r#"{"op":"frobnicate","file":"q.ndjson"}"#);
    assert_eq!(r.status, 200, "body: {}", r.body);
    let v = r.json();
    assert_eq!(v.as_obj().unwrap().get("ok"), Some(&Val::Bool(false)));

    // A non-UTF-8 body never reaches the engine.
    let raw =
        b"POST /query HTTP/1.1\r\nhost: 127.0.0.1\r\nconnection: close\r\ncontent-length: 2\r\n\r\n\xff\xfe";
    let r = srv.send(raw);
    assert_eq!(r.status, 400, "body: {}", r.body);
}

/// The REST layer over the wire: 201-with-doc, plain-array list, merge
/// patch, replace put, Feathers error envelopes, exact Allow headers, and
/// the routing refusals (traversal, depth, trailing slash).
#[test]
fn rest_crud_and_errors_over_http() {
    let srv = Server::start("crud", &[]);

    // Create: 201 with the assigned _id, CORS headers attached.
    let r = srv.post("/api/v1/notes", r#"{"title":"hi","done":false}"#);
    assert_eq!(r.status, 201, "body: {}", r.body);
    assert!(r
        .header("content-type")
        .unwrap_or("")
        .starts_with("application/json"));
    assert_eq!(r.header("access-control-allow-origin"), Some("*"));
    let v = r.json();
    let created = v.as_obj().expect("created doc is an object");
    let id = match created.get("_id") {
        Some(Val::Str(s)) => s.clone(),
        other => panic!("_id missing or not a string: {:?}", other),
    };
    assert_eq!(created.get("title"), Some(&Val::str("hi")));

    // List: pagination is off by default, so the wire stays a plain array.
    let r = srv.get("/api/v1/notes");
    assert_eq!(r.status, 200, "body: {}", r.body);
    assert!(r.body.starts_with('['), "expected array: {}", r.body);
    let v = r.json();
    assert_eq!(v.as_arr().expect("array").len(), 1);

    // Read, merge-patch, replace.
    let item = format!("/api/v1/notes/{}", id);
    let r = srv.get(&item);
    assert_eq!(r.status, 200, "body: {}", r.body);
    let v = r.json();
    assert_eq!(v.as_obj().unwrap().get("done"), Some(&Val::Bool(false)));

    let r = srv.patch(&item, r#"{"done":true}"#);
    assert_eq!(r.status, 200, "body: {}", r.body);
    let v = r.json();
    let row = v.as_obj().expect("patched row");
    assert_eq!(row.get("done"), Some(&Val::Bool(true)));
    assert_eq!(row.get("title"), Some(&Val::str("hi")));

    let r = srv.put(&item, r#"{"title":"only"}"#);
    assert_eq!(r.status, 200, "body: {}", r.body);
    let v = r.json();
    let row = v.as_obj().expect("replaced row");
    assert_eq!(row.get("title"), Some(&Val::str("only")));
    assert!(row.get("done").is_none(), "PUT replaces, not merges");
    assert_eq!(row.get("_id"), Some(&Val::Str(id.clone())));

    // Wrong verbs: 405 plus the exact Allow a client should obey.
    let r = srv.post(&item, r#"{"x":1}"#);
    assert_eq!(r.status, 405, "body: {}", r.body);
    assert_eq!(r.header("allow"), Some("GET, HEAD, PUT, PATCH, DELETE"));
    let v = r.json();
    assert_eq!(
        v.as_obj().unwrap().get("name"),
        Some(&Val::str("MethodNotAllowed"))
    );

    let r = srv.put("/api/v1/notes", r#"{}"#);
    assert_eq!(r.status, 405, "body: {}", r.body);
    assert_eq!(r.header("allow"), Some("GET, HEAD, POST"));

    // /api/v1/health is a route of its own.
    let r = srv.get("/api/v1/health");
    assert_eq!(r.status, 200, "body: {}", r.body);
    assert!(r.body.contains("mosql-file"));
    let r = srv.post("/api/v1/health", "{}");
    assert_eq!(r.status, 405, "body: {}", r.body);
    assert_eq!(r.header("allow"), Some("GET, HEAD"));

    // Client mistakes: Feathers envelope, real status.
    let r = srv.post("/api/v1/notes", "{not json");
    assert_eq!(r.status, 400, "body: {}", r.body);
    let v = r.json();
    let env = v.as_obj().expect("envelope");
    assert_eq!(env.get("code"), Some(&Val::int(400)));
    assert!(env.get("name").is_some() && env.get("message").is_some());

    let r = srv.get("/api/v1/notes?$limit=abc");
    assert_eq!(r.status, 400, "body: {}", r.body);

    // Routing: traversal, trailing slash, and depth are refused...
    let r = srv.get("/api/v1/..%2f..%2fetc%2fpasswd");
    assert_eq!(r.status, 400, "body: {}", r.body);
    let r = srv.get("/api/v1/notes/");
    assert_eq!(r.status, 400, "body: {}", r.body);
    let r = srv.get("/api/v1");
    assert_eq!(r.status, 404, "body: {}", r.body);
    let r = srv.get("/api/v1/a/b/c");
    assert_eq!(r.status, 404, "body: {}", r.body);

    // ...while a collection that was never created is an empty list, not a 404.
    let r = srv.get("/api/v1/never-created");
    assert_eq!(r.status, 200, "body: {}", r.body);
    let v = r.json();
    assert_eq!(v.as_arr().expect("empty array").len(), 0);

    // DELETE returns the row; the next delete and a GET are 404s.
    let r = srv.delete(&item);
    assert_eq!(r.status, 200, "body: {}", r.body);
    let v = r.json();
    assert_eq!(v.as_obj().unwrap().get("title"), Some(&Val::str("only")));
    let r = srv.delete(&item);
    assert_eq!(r.status, 404, "body: {}", r.body);
    let r = srv.get(&item);
    assert_eq!(r.status, 404, "body: {}", r.body);
    let v = r.json();
    assert_eq!(v.as_obj().unwrap().get("name"), Some(&Val::str("NotFound")));

    let r = srv.put("/api/v1/notes/nope", r#"{"a":1}"#);
    assert_eq!(r.status, 404, "body: {}", r.body);

    // Recognized verbs outside /api/v1 know what the server does not host.
    let r = srv.post("/random", "{}");
    assert_eq!(r.status, 404, "body: {}", r.body);
    assert!(r.body.contains("\"error\":\"not found\""), "body: {}", r.body);
    let r = srv.put("/random", "{}");
    assert_eq!(r.status, 405, "body: {}", r.body);
    assert_eq!(
        r.header("allow"),
        Some("GET, HEAD, POST, PUT, PATCH, DELETE, OPTIONS")
    );
}

/// CORS, the OPTIONS preflight, HEAD framing, and a keep-alive connection
/// serving two requests on one socket.
#[test]
fn cors_options_head_and_keepalive() {
    let srv = Server::start("coh", &[]);

    // CORS rides every REST reply.
    let r = srv.get("/api/v1/notes");
    assert_eq!(r.status, 200, "body: {}", r.body);
    assert_eq!(r.header("access-control-allow-origin"), Some("*"));

    // Preflight: 204, full CORS triple, no body.
    let r = srv.options("/api/v1/notes");
    assert_eq!(r.status, 204, "body: {}", r.body);
    assert!(r.body.is_empty(), "204 must have no body: {:?}", r.body);
    assert_eq!(r.header("access-control-allow-origin"), Some("*"));
    assert_eq!(
        r.header("access-control-allow-methods"),
        Some("GET, HEAD, POST, OPTIONS")
    );
    assert_eq!(
        r.header("access-control-allow-headers"),
        Some("content-type")
    );
    assert_eq!(r.header("content-length"), Some("0"));

    // OPTIONS is answered at the serve layer for any path.
    let r = srv.options("/whatever");
    assert_eq!(r.status, 204, "body: {}", r.body);

    // HEAD: identical headers, no body — content-length matches the GET.
    let get = srv.get("/health");
    let r = srv.head("/health");
    assert_eq!(r.status, 200, "body: {}", r.body);
    assert!(r.body.is_empty(), "HEAD must not carry a body: {:?}", r.body);
    assert_eq!(r.header("content-length"), get.header("content-length"));

    // HEAD through the REST layer maps onto find with head_only.
    let get = srv.get("/api/v1/notes");
    let r = srv.head("/api/v1/notes");
    assert_eq!(r.status, 200, "body: {}", r.body);
    assert!(r.body.is_empty(), "HEAD must not carry a body: {:?}", r.body);
    assert_eq!(r.header("content-length"), get.header("content-length"));

    // Keep-alive: two requests, one socket, framed by hand.
    let mut s = TcpStream::connect(srv.addr.as_str()).expect("connect");
    s.set_read_timeout(Some(Duration::from_secs(10)))
        .expect("read timeout");
    s.write_all(&request_keep("GET", "/health"))
        .expect("first request");
    let first = read_framed(&mut s);
    assert_eq!(first.status, 200, "body: {}", first.body);
    assert_eq!(first.body, r#"{"ok":true,"service":"mosql-file"}"#);
    assert_eq!(first.header("connection"), Some("keep-alive"));
    s.write_all(&request_keep("GET", "/dashboard"))
        .expect("second request");
    let second = read_framed(&mut s);
    assert_eq!(second.status, 200, "body: {}", second.body);
    assert!(second.body.contains("<title>mosql-file dashboard</title>"));
}

/// `--paginate` over HTTP: the Feathers page object end to end — default
/// window, $skip, max clamp, count-only, filter totals, negative 400s —
/// with item reads and creates staying unpaged.
#[test]
fn pagination_over_http() {
    let srv = Server::start("page", &["--paginate", "2", "--paginate-max", "3"]);
    let base = "/api/v1/nums";

    for n in 0..5 {
        let r = srv.post(base, &format!("{{\"n\":{}}}", n));
        assert_eq!(r.status, 201, "seed {}: body: {}", n, r.body);
    }

    // Default window: total counts all five, data holds paginate.default.
    let r = srv.get(base);
    assert_eq!(r.status, 200, "body: {}", r.body);
    assert!(
        r.body.starts_with("{\"total\":"),
        "Feathers key order expected: {}",
        r.body
    );
    let v = r.json();
    let page = v.as_obj().expect("page object");
    assert_eq!(page.get("total"), Some(&Val::int(5)));
    assert_eq!(page.get("limit"), Some(&Val::int(2)));
    assert_eq!(page.get("skip"), Some(&Val::int(0)));
    assert_eq!(
        page.get("data").and_then(|d| d.as_arr()).map(|a| a.len()),
        Some(2)
    );

    // $skip pages forward; total stays window-free.
    let r = srv.get(&format!("{}?$skip=4", base));
    assert_eq!(r.status, 200, "body: {}", r.body);
    let v = r.json();
    let page = v.as_obj().expect("page object");
    assert_eq!(page.get("total"), Some(&Val::int(5)));
    assert_eq!(page.get("skip"), Some(&Val::int(4)));
    assert_eq!(
        page.get("data").and_then(|d| d.as_arr()).map(|a| a.len()),
        Some(1)
    );

    // $limit above max clamps instead of failing.
    let r = srv.get(&format!("{}?$limit=99", base));
    assert_eq!(r.status, 200, "body: {}", r.body);
    let v = r.json();
    let page = v.as_obj().expect("page object");
    assert_eq!(page.get("limit"), Some(&Val::int(3)));
    assert_eq!(
        page.get("data").and_then(|d| d.as_arr()).map(|a| a.len()),
        Some(3)
    );

    // $limit=0 is count-only: total intact, empty data.
    let r = srv.get(&format!("{}?$limit=0", base));
    assert_eq!(r.status, 200, "body: {}", r.body);
    let v = r.json();
    let page = v.as_obj().expect("page object");
    assert_eq!(page.get("total"), Some(&Val::int(5)));
    assert_eq!(page.get("limit"), Some(&Val::int(0)));
    assert_eq!(
        page.get("data").and_then(|d| d.as_arr()).map(|a| a.len()),
        Some(0)
    );

    // total counts the filter, not the file.
    let r = srv.get(&format!("{}?n[$gte]=3", base));
    assert_eq!(r.status, 200, "body: {}", r.body);
    let v = r.json();
    let page = v.as_obj().expect("page object");
    assert_eq!(page.get("total"), Some(&Val::int(2)));

    // Negative windows are a 400, not a silent clamp.
    let r = srv.get(&format!("{}?$limit=-1", base));
    assert_eq!(r.status, 400, "body: {}", r.body);
    let r = srv.get(&format!("{}?$skip=-2", base));
    assert_eq!(r.status, 400, "body: {}", r.body);

    // An item read is a row, never a page object.
    let r = srv.post(base, r#"{"n":99}"#);
    assert_eq!(r.status, 201, "body: {}", r.body);
    let v = r.json();
    let created = v.as_obj().expect("created doc");
    let id = match created.get("_id") {
        Some(Val::Str(s)) => s.clone(),
        other => panic!("_id missing or not a string: {:?}", other),
    };
    let r = srv.get(&format!("{}/{}", base, id));
    assert_eq!(r.status, 200, "body: {}", r.body);
    assert!(
        r.body.starts_with('{'),
        "item must not be a page object: {}",
        r.body
    );
    let v = r.json();
    let row = v.as_obj().expect("row");
    assert!(row.get("total").is_none(), "row must not carry page keys");
    assert_eq!(row.get("n"), Some(&Val::int(99)));

    // A create answers with the document, not a page.
    let r = srv.post(base, r#"{"n":100}"#);
    assert_eq!(r.status, 201, "body: {}", r.body);
    let v = r.json();
    let doc = v.as_obj().expect("created doc");
    assert!(doc.get("total").is_none(), "create must not carry page keys");
    assert!(doc.get("_id").is_some());
}

/// `--static` file serving with the path jail: index.html at "/", extension
/// mimes, 404 for misses, traversal refused in encoded and literal form
/// without leaking a file that sits one level above the root — while the
/// embedded routes keep priority.
#[test]
fn static_files_and_path_jail() {
    let base_dir = temp_dir("statroot");
    let root = base_dir.join("www");
    std::fs::create_dir_all(root.join("sub")).expect("static tree");
    std::fs::write(
        root.join("index.html"),
        "<html><body>static index</body></html>",
    )
    .expect("index");
    std::fs::write(root.join("style.css"), "body{color:red}").expect("css");
    std::fs::write(root.join("sub").join("note.txt"), "nested note").expect("nested");
    // The prize: one level ABOVE the static root. The jail must keep it out.
    std::fs::write(base_dir.join("secret.txt"), "TOP-SECRET-VALUE").expect("secret");

    let root_str = root.to_str().expect("utf-8 static root");
    let srv = Server::start("staticsrv", &["--static", root_str]);

    // GET / resolves to index.html; mime comes from the extension.
    let r = srv.get("/");
    assert_eq!(r.status, 200, "body: {}", r.body);
    assert!(r.body.contains("static index"), "body: {}", r.body);
    assert!(r.header("content-type").unwrap_or("").starts_with("text/html"));

    let r = srv.get("/style.css");
    assert_eq!(r.status, 200, "body: {}", r.body);
    assert!(r.header("content-type").unwrap_or("").starts_with("text/css"));
    assert!(r.body.contains("color:red"));

    let r = srv.get("/sub/note.txt");
    assert_eq!(r.status, 200, "body: {}", r.body);
    assert!(r.body.contains("nested note"));

    let r = srv.get("/missing.html");
    assert_eq!(r.status, 404, "body: {}", r.body);

    // Path jail: encoded or literal traversal answers 404 and leaks nothing.
    let r = srv.get("/..%2fsecret.txt");
    assert_eq!(r.status, 404, "body: {}", r.body);
    assert!(!r.body.contains("TOP-SECRET-VALUE"), "jail leaked the secret");
    let r = srv.get("/sub/../secret.txt");
    assert_eq!(r.status, 404, "body: {}", r.body);
    assert!(!r.body.contains("TOP-SECRET-VALUE"), "jail leaked the secret");

    // Embedded routes outrank --static.
    let r = srv.get("/dashboard");
    assert_eq!(r.status, 200, "body: {}", r.body);
    assert!(r.body.contains("<title>mosql-file dashboard</title>"));
    let r = srv.get("/health");
    assert_eq!(r.status, 200, "body: {}", r.body);
    assert_eq!(r.body, r#"{"ok":true,"service":"mosql-file"}"#);
}

/// Protocol-level refusals on the wire: malformed request lines, unsupported
/// versions and transfer encodings, the body and header caps, and unknown
/// methods — each answered with the documented status instead of a hang or
/// a dropped socket.
#[test]
fn malformed_requests_are_refused() {
    let srv = Server::start("proto", &[]);

    // No HTTP version on the request line.
    let r = srv.send(b"NOT-A-REQUEST\r\n\r\n");
    assert_eq!(r.status, 400, "body: {}", r.body);

    // Versions other than 1.0/1.1 are refused, not guessed.
    let r = srv.send(b"GET / HTTP/2.0\r\nhost: 127.0.0.1\r\nconnection: close\r\n\r\n");
    assert_eq!(r.status, 400, "body: {}", r.body);

    // Chunked request bodies are explicitly unsupported.
    let r = srv.send(
        b"POST /query HTTP/1.1\r\nhost: 127.0.0.1\r\nconnection: close\r\n\
          transfer-encoding: chunked\r\n\r\n0\r\n\r\n",
    );
    assert_eq!(r.status, 501, "body: {}", r.body);

    // A body over the 1 MiB cap is refused before a byte is read.
    let r = srv.send(
        b"POST /query HTTP/1.1\r\nhost: 127.0.0.1\r\nconnection: close\r\n\
          content-type: application/json\r\ncontent-length: 2000000\r\n\r\n",
    );
    assert_eq!(r.status, 413, "body: {}", r.body);

    // Header fields over the 8 KiB cap, with no terminator in sight: the
    // cap must fire on accumulated bytes, not on a completed head.
    let mut big = b"GET / HTTP/1.1\r\nhost: 127.0.0.1\r\nx-pad: ".to_vec();
    big.extend_from_slice(&[b'A'; 9000]);
    let r = srv.send(&big);
    assert_eq!(r.status, 431, "body: {}", r.body);

    // Unknown methods are 405s with the full Allow list.
    let r = srv.send(b"FOO / HTTP/1.1\r\nhost: 127.0.0.1\r\nconnection: close\r\n\r\n");
    assert_eq!(r.status, 405, "body: {}", r.body);
    assert_eq!(
        r.header("allow"),
        Some("GET, HEAD, POST, PUT, PATCH, DELETE, OPTIONS")
    );
}
