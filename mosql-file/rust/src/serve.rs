//! `mosql-file serve` — a production-grade HTTP/1.1 front door.
//!
//! * `POST /query` — one JSON request body, answered by [`stdio::handle_line`]
//!   **in-process**: no child process, no second copy of the protocol.
//! * `GET|HEAD /health` — liveness probe.
//! * `GET|HEAD /dashboard` — the embedded dashboard (one inlined HTML page,
//!   compiled in via `include_str!`, no CDN and no `--static` needed). `/`
//!   serves it too when no `--static` dir is configured.
//! * `GET|HEAD /…` — static files when `--static <dir>` is set: percent-decoded,
//!   `..`-rejected, `realpath`-jailed (symlink escapes land outside the root
//!   and are refused), `index.html` for directory paths.
//! * `GET|POST|PUT|PATCH|DELETE /api/v1/{collection}[/{id}]` — Feathers /
//!   uflite-compatible REST (find · get · create · update · patch · remove)
//!   over the same engine; `--paginate` opts find into Feathers
//!   `{total,limit,skip,data}` page objects. See [`rest`].
//! * CORS (`access-control-allow-origin: *`) on `/query` and preflights, so a
//!   browser frontend on any origin can talk to it.
//!
//! * `serve --target <name>` (feature `remote`) — every `/api/v1` route and
//!   `POST /query` executes against the serverless DB named in
//!   `./mosql-targets.json` instead of local files. The bytes on the wire do
//!   not change: one API, two backends.
//!
//! Deliberate scope, documented rather than hidden:
//!
//! * **Sequential accept** — one connection at a time. Fine for a local,
//!   single-user tool: the listen backlog absorbs a browser's parallel
//!   connects and each request is milliseconds. A thread pool is a later step.
//! * **No TLS** — loopback/offline has no network adversary; reverse-proxy it
//!   if it ever leaves the host.
//! * **`Content-Length` bodies only** — chunked requests get `501`; browsers
//!   never send chunked `fetch` POSTs.
//! * **IPv4 literal addresses** — `--addr 127.0.0.1:8787` (the default binds
//!   loopback; anything non-local is an explicit act by the operator).

use crate::rest;
use crate::stdio;
use crate::sys;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

const HEADER_CAP: usize = 8 * 1024;
const BODY_CAP: usize = 1024 * 1024;
const FIRST_HEADER_TIMEOUT_MS: i32 = 15_000;
// Between keep-alive requests the server must get back to accept() quickly:
// a sequential accept loop that waits even a few seconds on an idle
// connection starves every connection queued behind it (benchmark round9:
// hey's20s client timeout fired as error32 while the server sat in a30s
// idle wait).300 ms still absorbs back-to-back requests on a hot connection;
// an idle one closes and the next client is served immediately.
const IDLE_TIMEOUT_MS: i32 = 300;
const MAX_REQUESTS_PER_CONN: usize = 100;
const READ_CHUNK: usize = 4096;

/// The dashboard page, compiled into the binary (`static/dashboard.html` —
/// shipped minified: terser for the inline script, collapsed markup/styles;
/// re-minify after any large hand-edit to keep the embed small).
/// Kept under 16 KB — the unit test below pins it.
const DASHBOARD: &str = include_str!("../static/dashboard.html");

/// Run the server until the process is killed. Setup failures return `Err`;
/// the accept loop itself never exits. `paginate` is the Feathers pagination
/// config for `/api/v1` finds (`--paginate` / `--paginate-max`).
pub fn run(
    addr: &str,
    static_dir: Option<&str>,
    paginate: Option<rest::Pagination>,
    target: Option<&str>,
) -> Result<(), String> {
    let (ip, port) = parse_addr(addr)?;
    let root = match static_dir {
        Some(dir) => Some(sys::realpath(dir)?),
        None => None,
    };
    sys::net_startup()?;
    let listener = sys::tcp_listen(ip, port)?;
    let mut banner = format!("mosql-serve: http://{}/query", addr);
    if let Some(t) = target {
        banner.push_str(" -> target ");
        banner.push_str(t);
    }
    if let Some(r) = &root {
        banner.push_str(" + static ");
        banner.push_str(r);
    }
    banner.push('\n');
    sys::stderr_write(banner.as_bytes());
    loop {
        // Accept errors are transient by contract (EINTR is retried inside);
        // anything else (EMFILE, aborted connection) drops and continues, the
        // same shape every production accept loop uses.
        if let Ok(stream) = listener.accept() {
            let _ = serve_conn(stream, root.as_deref(), paginate, target);
        }
    }
}

// ---------------------------------------------------------------------------
// Address parsing
// ---------------------------------------------------------------------------

/// `"127.0.0.1:8787"` → (`[127,0,0,1]`, `8787`). IPv4 literal only.
fn parse_addr(s: &str) -> Result<([u8; 4], u16), String> {
    let at = s
        .rfind(':')
        .ok_or_else(|| String::from("--addr needs [ip]:port, e.g. 127.0.0.1:8787"))?;
    let (host, port_s) = (&s[..at], &s[at + 1..]);
    let port: u16 = port_s
        .parse()
        .map_err(|_| alloc::format!("--addr port '{}' is not a number", port_s))?;
    if port == 0 {
        return Err(String::from("--addr port must be 1-65535"));
    }
    let mut ip = [0u8; 4];
    let mut parts = host.split('.');
    for slot in ip.iter_mut() {
        let part = parts.next().ok_or_else(|| {
            alloc::format!("--addr '{}' is not an IPv4 literal like 127.0.0.1", host)
        })?;
        *slot = part.parse::<u8>().map_err(|_| {
            alloc::format!("--addr '{}' is not an IPv4 literal like 127.0.0.1", host)
        })?;
    }
    if parts.next().is_some() {
        return Err(alloc::format!(
            "--addr '{}' is not an IPv4 literal like 127.0.0.1",
            host
        ));
    }
    Ok((ip, port))
}

// ---------------------------------------------------------------------------
// Request head parsing
// ---------------------------------------------------------------------------

#[derive(PartialEq, Eq, Clone, Copy, Debug)]
enum Method {
    Get,
    Head,
    Post,
    Put,
    Patch,
    Delete,
    Options,
    Other,
}

struct Head<'a> {
    method: Method,
    target: &'a str,
    minor: u8,
    content_length: u64,
    connection_close: bool,
    keep_alive_request: bool,
    chunked: bool,
}

fn find_sub(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if hay.len() < needle.len() {
        return None;
    }
    let mut i = 0;
    while i + needle.len() <= hay.len() {
        if &hay[i..i + needle.len()] == needle {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn ci_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b.iter()).all(|(x, y)| x.to_ascii_lowercase() == y.to_ascii_lowercase())
}

/// Parse the bytes up to and including `\r\n\r\n`.
fn parse_head(head: &[u8]) -> Result<Head<'_>, String> {
    let text = core::str::from_utf8(head).map_err(|_| String::from("non-UTF-8 request head"))?;
    let mut lines = text.split("\r\n");
    let request_line = lines.next().unwrap_or("");
    let mut parts = request_line.split(' ');
    let method_s = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("");
    let version = parts.next().unwrap_or("");
    if target.is_empty() || parts.next().is_some() || version.is_empty() {
        return Err(String::from("malformed request line"));
    }
    let method = match method_s {
        "GET" => Method::Get,
        "HEAD" => Method::Head,
        "POST" => Method::Post,
        "PUT" => Method::Put,
        "PATCH" => Method::Patch,
        "DELETE" => Method::Delete,
        "OPTIONS" => Method::Options,
        _ => Method::Other,
    };
    let minor = match version {
        "HTTP/1.1" => 1u8,
        "HTTP/1.0" => 0u8,
        _ => return Err(alloc::format!("unsupported version '{}'", version)),
    };
    let mut content_length: Option<u64> = None;
    let mut connection_close = false;
    let mut keep_alive_request = false;
    let mut chunked = false;
    for line in lines {
        if line.is_empty() {
            break;
        }
        let colon = match line.find(':') {
            Some(c) => c,
            None => continue,
        };
        let name = &line[..colon];
        let value = line[colon + 1..].trim();
        if ci_eq(name.as_bytes(), b"content-length") {
            let n: u64 = value
                .parse()
                .map_err(|_| String::from("invalid Content-Length"))?;
            if let Some(prev) = content_length {
                if prev != n {
                    return Err(String::from("conflicting Content-Length"));
                }
            }
            content_length = Some(n);
        } else if ci_eq(name.as_bytes(), b"connection") {
            if ci_eq(value.as_bytes(), b"close") {
                connection_close = true;
            } else if ci_eq(value.as_bytes(), b"keep-alive") {
                keep_alive_request = true;
            }
        } else if ci_eq(name.as_bytes(), b"transfer-encoding") {
            // Chunked request bodies are the one thing this server refuses
            // outright rather than parsing: no browser client sends them.
            chunked = true;
        }
    }
    Ok(Head {
        method,
        target,
        minor,
        content_length: content_length.unwrap_or(0),
        connection_close,
        keep_alive_request,
        chunked,
    })
}

/// Keep-alive per RFC 7230: 1.1 defaults on, 1.0 defaults off.
fn keep_alive(head: &Head) -> bool {
    if head.connection_close {
        false
    } else if head.minor >= 1 {
        true
    } else {
        head.keep_alive_request
    }
}

// ---------------------------------------------------------------------------
// Responses
// ---------------------------------------------------------------------------

fn respond(
    stream: &mut sys::TcpStream,
    status: &str,
    content_type: Option<&str>,
    extra: &[(&str, &str)],
    body: &[u8],
    keep: bool,
    head_only: bool,
) -> Result<(), String> {
    let conn = if keep { "keep-alive" } else { "close" };
    let mut h = String::with_capacity(256 + extra.len() * 48);
    h.push_str("HTTP/1.1 ");
    h.push_str(status);
    h.push_str("\r\ncontent-length: ");
    h.push_str(&format!("{}", body.len()));
    h.push_str("\r\nconnection: ");
    h.push_str(conn);
    if let Some(ct) = content_type {
        h.push_str("\r\ncontent-type: ");
        h.push_str(ct);
    }
    for (name, value) in extra {
        h.push_str("\r\n");
        h.push_str(name);
        h.push_str(": ");
        h.push_str(value);
    }
    h.push_str("\r\n\r\n");
    stream.write_all(h.as_bytes())?;
    if !head_only && !body.is_empty() {
        stream.write_all(body)?;
    }
    Ok(())
}

const CORS: &[(&str, &str)] = &[
    ("access-control-allow-origin", "*"),
    ("access-control-allow-methods", "GET, HEAD, POST, OPTIONS"),
    ("access-control-allow-headers", "content-type"),
];

fn respond_json(
    stream: &mut sys::TcpStream,
    status: &str,
    body: &[u8],
    keep: bool,
    head_only: bool,
    cors: bool,
) -> Result<(), String> {
    let extra: &[(&str, &str)] = if cors { CORS } else { &[] };
    respond(
        stream,
        status,
        Some("application/json"),
        extra,
        body,
        keep,
        head_only,
    )
}

// ---------------------------------------------------------------------------
// Static files
// ---------------------------------------------------------------------------

/// Percent-decode a path; rejects bad escapes, NUL, and backslashes.
fn decode_path(path: &str) -> Result<Vec<u8>, String> {
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        if c == b'%' {
            if i + 2 >= bytes.len() {
                return Err(String::from("truncated % escape"));
            }
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            let (hi, lo) = match (hi, lo) {
                (Some(h), Some(l)) => (h, l),
                _ => return Err(String::from("invalid % escape")),
            };
            let v = ((hi << 4) | lo) as u8;
            if v == 0 || v == b'\\' {
                return Err(String::from("forbidden byte in path"));
            }
            out.push(v);
            i += 3;
        } else {
            if c == 0 || c == b'\\' {
                return Err(String::from("forbidden byte in path"));
            }
            out.push(c);
            i += 1;
        }
    }
    Ok(out)
}

/// Turn a decoded path into a safe relative path: no `.`/`..` segments, no
/// leading slash, `index.html` for directory paths. Returns `Err` on any
/// traversal attempt.
fn safe_rel_path(decoded: &[u8]) -> Result<String, String> {
    let text = core::str::from_utf8(decoded).map_err(|_| String::from("path is not UTF-8"))?;
    let mut path = text;
    while path.starts_with('/') {
        path = &path[1..];
    }
    let mut path = String::from(path);
    if path.is_empty() || path.ends_with('/') {
        path.push_str("index.html");
    }
    let mut cleaned = String::with_capacity(path.len());
    for seg in path.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err(String::from("path traversal"));
        }
        if !cleaned.is_empty() {
            cleaned.push('/');
        }
        cleaned.push_str(seg);
    }
    if cleaned.is_empty() {
        return Err(String::from("empty path"));
    }
    Ok(cleaned)
}

/// Canonical-prefix check: `path` is `root` itself or lives under it.
/// ASCII case-insensitive (Windows paths are; on Linux the boundary segment
/// check keeps this from loosening anything).
fn under_root(root: &str, path: &str) -> bool {
    let mut r = root.as_bytes();
    while r.len() > 1 && r.last() == Some(&b'/') {
        r = &r[..r.len() - 1];
    }
    let p = path.as_bytes();
    if p.len() < r.len() {
        return false;
    }
    if !p[..r.len()]
        .iter()
        .zip(r.iter())
        .all(|(x, y)| x.to_ascii_lowercase() == y.to_ascii_lowercase())
    {
        return false;
    }
    if p.len() == r.len() {
        return true;
    }
    // The separator that must follow the root prefix. Canonical Windows
    // paths use `\`, POSIX paths `/`; the path itself says which: a POSIX
    // path always contains `/`, so a backslash (legal in a POSIX file
    // name) can never be read as a separator, while a Windows path with
    // no `/` takes `\`.
    let sep = if p.contains(&b'/') { b'/' } else { b'\\' };
    p[r.len()] == sep || (r.len() == 1 && r[0] == b'/')
}

fn mime_of(path: &str) -> &'static str {
    let ext = match path.rfind('.') {
        // The dot must live after the last slash (`a.b/c` has no extension).
        Some(at) if path.rfind('/').map_or(true, |sl| at > sl) => &path[at + 1..],
        _ => return "application/octet-stream",
    };
    if ci_eq(ext.as_bytes(), b"html") || ci_eq(ext.as_bytes(), b"htm") {
        return "text/html; charset=utf-8";
    }
    if ci_eq(ext.as_bytes(), b"css") {
        return "text/css; charset=utf-8";
    }
    if ci_eq(ext.as_bytes(), b"js") || ci_eq(ext.as_bytes(), b"mjs") {
        return "text/javascript; charset=utf-8";
    }
    if ci_eq(ext.as_bytes(), b"json") || ci_eq(ext.as_bytes(), b"map") {
        return "application/json";
    }
    if ci_eq(ext.as_bytes(), b"svg") {
        return "image/svg+xml";
    }
    if ci_eq(ext.as_bytes(), b"png") {
        return "image/png";
    }
    if ci_eq(ext.as_bytes(), b"jpg") || ci_eq(ext.as_bytes(), b"jpeg") {
        return "image/jpeg";
    }
    if ci_eq(ext.as_bytes(), b"gif") {
        return "image/gif";
    }
    if ci_eq(ext.as_bytes(), b"ico") {
        return "image/x-icon";
    }
    if ci_eq(ext.as_bytes(), b"webp") {
        return "image/webp";
    }
    if ci_eq(ext.as_bytes(), b"woff") {
        return "font/woff";
    }
    if ci_eq(ext.as_bytes(), b"woff2") {
        return "font/woff2";
    }
    if ci_eq(ext.as_bytes(), b"txt") {
        return "text/plain; charset=utf-8";
    }
    if ci_eq(ext.as_bytes(), b"wasm") {
        return "application/wasm";
    }
    "application/octet-stream"
}

fn target_path(target: &str) -> &str {
    match target.find(['?', '#']) {
        Some(at) => &target[..at],
        None => target,
    }
}

fn serve_static(
    stream: &mut sys::TcpStream,
    root: &str,
    target: &str,
    head_only: bool,
    keep: bool,
) -> Result<(), String> {
    // Any decoding/traversal refusal answers a clean 404 (never a dropped
    // socket — the client learns nothing about why).
    let decoded = match decode_path(target_path(target)) {
        Ok(d) => d,
        Err(_) => {
            return respond_json(
                stream,
                "404 Not Found",
                b"{\"ok\":false,\"error\":\"not found\"}",
                keep,
                head_only,
                false,
            )
        }
    };
    let rel = match safe_rel_path(&decoded) {
        Ok(r) => r,
        Err(_) => {
            return respond_json(
                stream,
                "404 Not Found",
                b"{\"ok\":false,\"error\":\"not found\"}",
                keep,
                head_only,
                false,
            )
        }
    };
    let joined = format!("{}/{}", root.trim_end_matches('/'), rel);
    // realpath: missing file →404; symlink pointing outside the root →
    // resolved path fails the prefix check →404.
    let resolved = match sys::realpath(&joined) {
        Ok(p) => p,
        Err(_) => {
            return respond_json(
                stream,
                "404 Not Found",
                b"{\"ok\":false,\"error\":\"not found\"}",
                keep,
                head_only,
                false,
            )
        }
    };
    if !under_root(root, &resolved) {
        return respond_json(
            stream,
            "404 Not Found",
            b"{\"ok\":false,\"error\":\"not found\"}",
            keep,
            head_only,
            false,
        );
    }
    let bytes = match sys::read_file(&resolved) {
        Ok(b) => b,
        Err(_) => {
            return respond_json(
                stream,
                "404 Not Found",
                b"{\"ok\":false,\"error\":\"not found\"}",
                keep,
                head_only,
                false,
            )
        }
    };
    respond(
        stream,
        "200 OK",
        Some(mime_of(&resolved)),
        &[],
        &bytes,
        keep,
        head_only,
    )
}

/// Translate an `/api/v1/...` request into the REST layer and write the reply.
fn rest_reply(
    stream: &mut sys::TcpStream,
    method: Method,
    http_target: &str,
    body: &[u8],
    keep: bool,
    head_only: bool,
    paginate: Option<rest::Pagination>,
    db_target: Option<&str>,
) -> Result<(), String> {
    let (path, query) = match http_target.find('?') {
        Some(i) => (&http_target[..i], &http_target[i + 1..]),
        None => (http_target, ""),
    };
    let verb = match method {
        Method::Get | Method::Head => "GET",
        Method::Post => "POST",
        Method::Put => "PUT",
        Method::Patch => "PATCH",
        Method::Delete => "DELETE",
        _ => "GET",
    };
    let resp = rest::handle_with_target(verb, path, query, body, paginate, db_target);
    let mut extra: Vec<(&str, &str)> = CORS.to_vec();
    if let Some(a) = resp.allow {
        extra.push(("allow", a));
    }
    respond(
        stream,
        resp.status,
        Some("application/json; charset=utf-8"),
        &extra,
        resp.body.as_bytes(),
        keep,
        head_only,
    )
}

// ---------------------------------------------------------------------------
// Connection loop
// ---------------------------------------------------------------------------

fn serve_conn(
    mut stream: sys::TcpStream,
    root: Option<&str>,
    paginate: Option<rest::Pagination>,
    db_target: Option<&str>,
) -> Result<(), String> {
    let mut rbuf: Vec<u8> = Vec::with_capacity(HEADER_CAP + READ_CHUNK);
    let mut pos: usize = 0;
    let mut requests = 0usize;
    loop {
        if requests >= MAX_REQUESTS_PER_CONN {
            return Ok(());
        }
        let timeout = if requests == 0 {
            FIRST_HEADER_TIMEOUT_MS
        } else {
            IDLE_TIMEOUT_MS
        };
        // --- head -----------------------------------------------------------
        let head_end = loop {
            if let Some(i) = find_sub(&rbuf[pos..], b"\r\n\r\n") {
                break pos + i + 4;
            }
            if rbuf.len() - pos > HEADER_CAP {
                let _ = respond_json(
                    &mut stream,
                    "431 Request Header Fields Too Large",
                    b"{\"ok\":false,\"error\":\"headers too large\"}",
                    false,
                    false,
                    false,
                );
                return Ok(());
            }
            match read_more(&mut stream, &mut rbuf, timeout)? {
                ReadMore::Timeout => return Ok(()), // idle keep-alive close
                ReadMore::Eof => return Ok(()),
                ReadMore::Data => {}
            }
        };
        let head_slice = &rbuf[pos..head_end];
        let head = match parse_head(head_slice) {
            Ok(h) => h,
            Err(e) => {
                let body = format!("{{\"ok\":false,\"error\":\"{}\"}}", e);
                let _ = respond_json(&mut stream, "400 Bad Request", body.as_bytes(), false, false, false);
                return Ok(());
            }
        };
        pos = head_end;
        let keep = keep_alive(&head);
        // Extract everything still needed while `head` (a borrow of `rbuf`)
        // is alive; the body read below needs `&mut rbuf`.
        let method = head.method;
        let target = String::from(head.target);
        let need = head.content_length as usize;

        if head.chunked {
            let _ = respond_json(
                &mut stream,
                "501 Not Implemented",
                b"{\"ok\":false,\"error\":\"chunked request bodies are not supported\"}",
                false,
                false,
                false,
            );
            return Ok(());
        }
        if head.content_length > BODY_CAP as u64 {
            let _ = respond_json(
                &mut stream,
                "413 Payload Too Large",
                b"{\"ok\":false,\"error\":\"body too large\"}",
                false,
                false,
                false,
            );
            return Ok(());
        }

        // --- body -----------------------------------------------------------
        while rbuf.len() - pos < need {
            match read_more(&mut stream, &mut rbuf, FIRST_HEADER_TIMEOUT_MS)? {
                ReadMore::Timeout | ReadMore::Eof => return Ok(()),
                ReadMore::Data => {}
            }
        }
        let body: Vec<u8> = rbuf[pos..pos + need].to_vec();
        pos += need;

        // --- route ----------------------------------------------------------
        let path = target_path(&target);
        let head_only = method == Method::Head;
        let outcome = match method {
            Method::Options => respond(
                &mut stream,
                "204 No Content",
                None,
                CORS,
                b"",
                keep,
                false,
            ),
            Method::Get | Method::Head => {
                if path.starts_with("/api/v1") {
                    rest_reply(&mut stream, method, &target, &body, keep, head_only, paginate, db_target)
                } else if path == "/health" {
                    respond_json(
                        &mut stream,
                        "200 OK",
                        b"{\"ok\":true,\"service\":\"mosql-file\"}",
                        keep,
                        head_only,
                        false,
                    )
                } else if path == "/dashboard" {
                    respond(
                        &mut stream,
                        "200 OK",
                        Some("text/html; charset=utf-8"),
                        CORS,
                        DASHBOARD.as_bytes(),
                        keep,
                        head_only,
                    )
                } else if let Some(r) = root {
                    serve_static(&mut stream, r, &target, head_only, keep)
                } else if path == "/" {
                    // No `--static`: the embedded dashboard is the landing page.
                    respond(
                        &mut stream,
                        "200 OK",
                        Some("text/html; charset=utf-8"),
                        CORS,
                        DASHBOARD.as_bytes(),
                        keep,
                        head_only,
                    )
                } else {
                    respond_json(
                        &mut stream,
                        "404 Not Found",
                        b"{\"ok\":false,\"error\":\"not found (no --static dir configured)\"}",
                        keep,
                        head_only,
                        false,
                    )
                }
            }
            Method::Post | Method::Put | Method::Patch | Method::Delete => {
                if path.starts_with("/api/v1") {
                    rest_reply(&mut stream, method, &target, &body, keep, head_only, paginate, db_target)
                } else if method == Method::Post && path == "/query" {
                    let text = match core::str::from_utf8(&body) {
                        Ok(t) => t,
                        Err(_) => {
                            let _ = respond_json(
                                &mut stream,
                                "400 Bad Request",
                                b"{\"ok\":false,\"error\":\"body must be UTF-8 JSON\"}",
                                keep,
                                false,
                                true,
                            );
                            return Ok(());
                        }
                    };
                    // The whole point: the stdio engine, in-process.
                    let response = stdio::handle_line_target(text, db_target);
                    respond_json(
                        &mut stream,
                        "200 OK",
                        response.as_bytes(),
                        keep,
                        false,
                        true,
                    )
                } else if method == Method::Post {
                    respond_json(
                        &mut stream,
                        "404 Not Found",
                        b"{\"ok\":false,\"error\":\"not found\"}",
                        keep,
                        false,
                        false,
                    )
                } else {
                    // PUT/PATCH/DELETE outside /api/v1: recognized verbs with
                    // nowhere to go, so say which paths would accept them.
                    respond(
                        &mut stream,
                        "405 Method Not Allowed",
                        Some("application/json; charset=utf-8"),
                        &[("allow", "GET, HEAD, POST, PUT, PATCH, DELETE, OPTIONS")],
                        b"{\"name\":\"MethodNotAllowed\",\"message\":\"method not allowed\",\"code\":405}",
                        keep,
                        false,
                    )
                }
            }
            Method::Other => respond(
                &mut stream,
                "405 Method Not Allowed",
                Some("application/json"),
                &[("allow", "GET, HEAD, POST, PUT, PATCH, DELETE, OPTIONS")],
                b"{\"ok\":false,\"error\":\"method not allowed\"}",
                keep,
                false,
            ),
        };
        if let Err(e) = outcome {
            return Err(e); // peer gone mid-write: drop the connection
        }
        if !keep {
            return Ok(());
        }
        requests += 1;
        // Compact the consumed prefix so the buffer stays bounded.
        if pos > 0 {
            rbuf.drain(..pos);
            pos = 0;
        }
    }
}

enum ReadMore {
    Data,
    Timeout,
    Eof,
}

fn read_more(
    stream: &mut sys::TcpStream,
    rbuf: &mut Vec<u8>,
    timeout_ms: i32,
) -> Result<ReadMore, String> {
    if !stream.wait_readable(timeout_ms)? {
        return Ok(ReadMore::Timeout);
    }
    let mut chunk = [0u8; READ_CHUNK];
    let n = stream.read(&mut chunk)?;
    if n == 0 {
        return Ok(ReadMore::Eof);
    }
    rbuf.extend_from_slice(&chunk[..n]);
    Ok(ReadMore::Data)
}

// ---------------------------------------------------------------------------
// Tests (the pure parsing layer; sockets are exercised in CI smoke)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_addrs() {
        assert_eq!(parse_addr("127.0.0.1:8787").unwrap(), ([127, 0, 0, 1], 8787));
        assert_eq!(parse_addr("0.0.0.0:80").unwrap(), ([0, 0, 0, 0], 80));
        assert!(parse_addr("localhost:80").is_err());
        assert!(parse_addr("127.0.0.1").is_err());
        assert!(parse_addr("127.0.0.1:0").is_err());
        assert!(parse_addr("127.0.0.1:99999").is_err());
        assert!(parse_addr("1.2.3.4.5:80").is_err());
    }

    #[test]
    fn decodes_paths_and_refuses_tricks() {
        assert_eq!(decode_path("/a%20b").unwrap(), b"/a b");
        assert!(decode_path("/a%zz").is_err());
        assert!(decode_path("/a%2").is_err());
        assert!(decode_path("/a%00").is_err());
        assert!(decode_path("/a%5cb").is_err()); // encoded backslash
        assert!(decode_path("/a\\b").is_err());
    }

    #[test]
    fn safe_paths_reject_traversal() {
        assert_eq!(safe_rel_path(b"").unwrap(), "index.html");
        assert_eq!(safe_rel_path(b"/").unwrap(), "index.html");
        assert_eq!(safe_rel_path(b"/app.js").unwrap(), "app.js");
        assert_eq!(safe_rel_path(b"/a/./b.html").unwrap(), "a/b.html");
        assert!(safe_rel_path(b"/../etc/passwd").is_err());
        assert!(safe_rel_path(b"/a/../../etc/passwd").is_err());
        assert!(safe_rel_path(b"..").is_err());
    }

    #[test]
    fn root_jail_boundaries() {
        assert!(under_root("/srv/app", "/srv/app"));
        assert!(under_root("/srv/app", "/srv/app/index.html"));
        assert!(!under_root("/srv/app", "/srv/app2/x")); // sibling prefix
        assert!(!under_root("/srv/app", "/etc/passwd"));
        assert!(under_root("/", "/anything"));
        // A backslash is a legal POSIX file-name byte, never a separator:
        assert!(!under_root("/srv/app", "/srv/app\\evil"));
        // Windows-style canonical paths (no `/` anywhere) take `\`:
        assert!(under_root(r"C:\srv\app", r"C:\srv\app\index.html"));
        assert!(!under_root(r"C:\srv\app", r"C:\srv\app2\x"));
        assert!(!under_root(r"C:\srv\app", r"C:\other\x"));
    }

    #[test]
    fn parses_heads() {
        let raw = b"POST /query HTTP/1.1\r\ncontent-length: 11\r\nconnection: close\r\n\r\n";
        let head = parse_head(&raw[..find_sub(raw, b"\r\n\r\n").unwrap() + 4]).unwrap();
        assert_eq!(head.method, Method::Post);
        assert_eq!(head.target, "/query");
        assert_eq!(head.content_length, 11);
        assert!(head.connection_close);
        assert!(!keep_alive(&head));

        let raw2 = b"GET /health HTTP/1.1\r\n\r\n";
        let head2 = parse_head(&raw2[..find_sub(raw2, b"\r\n\r\n").unwrap() + 4]).unwrap();
        assert_eq!(head2.method, Method::Get);
        assert!(keep_alive(&head2));

        let raw3 = b"GET / HTTP/1.0\r\nconnection: keep-alive\r\n\r\n";
        let head3 = parse_head(&raw3[..find_sub(raw3, b"\r\n\r\n").unwrap() + 4]).unwrap();
        assert!(keep_alive(&head3));

        let raw4 = b"PATCH /api/v1/notes/x HTTP/1.1\r\ncontent-length: 2\r\n\r\n";
        let head4 = parse_head(&raw4[..find_sub(raw4, b"\r\n\r\n").unwrap() + 4]).unwrap();
        assert_eq!(head4.method, Method::Patch);
        let raw5 = b"DELETE /api/v1/notes/x HTTP/1.1\r\n\r\n";
        let head5 = parse_head(&raw5[..find_sub(raw5, b"\r\n\r\n").unwrap() + 4]).unwrap();
        assert_eq!(head5.method, Method::Delete);
        let raw6 = b"PUT /api/v1/notes/x HTTP/1.1\r\ncontent-length: 4\r\n\r\n";
        let head6 = parse_head(&raw6[..find_sub(raw6, b"\r\n\r\n").unwrap() + 4]).unwrap();
        assert_eq!(head6.method, Method::Put);

        assert!(parse_head(b"GET / HTTP/2.0\r\n\r\n").is_err());
        assert!(parse_head(b"NOT A REQUEST LINE AT ALL\r\n\r\n").is_err());
        assert!(parse_head(b"GET / HTTP/1.1\r\ncontent-length: x\r\n\r\n").is_err());
    }

    /// The dashboard is compiled into the binary — pin the size promise.
    #[test]
    fn embedded_dashboard_under_16kb() {
        assert!(
            DASHBOARD.len() < 16_000,
            "dashboard.html is {} bytes (budget 16 KB)",
            DASHBOARD.len()
        );
        assert!(DASHBOARD.starts_with("<!doctype html>"));
        assert!(DASHBOARD.contains("fetch(\"/query\""));
        assert!(DASHBOARD.contains("/health"));
    }

    #[test]
    fn mime_map() {
        assert_eq!(mime_of("index.html"), "text/html; charset=utf-8");
        assert_eq!(mime_of("a/b/app.JS"), "text/javascript; charset=utf-8");
        assert_eq!(mime_of("x.png"), "image/png");
        assert_eq!(mime_of("noext"), "application/octet-stream");
        assert_eq!(mime_of("a.b.unknown"), "application/octet-stream");
    }

    #[test]
    fn strips_query_and_fragment() {
        assert_eq!(target_path("/query?x=1"), "/query");
        assert_eq!(target_path("/a.html#f"), "/a.html");
        assert_eq!(target_path("/plain"), "/plain");
    }
}
