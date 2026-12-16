//! HTTP/1.1 on `std::net`: just enough for a JSON API, and no more.
//!
//! The engine speaks one shape of HTTP — small JSON or form requests, JSON
//! or redirect replies — and a general-purpose server stack would be most of
//! its binary size for features this never uses. So: a fixed pool of worker
//! threads pulling accepted sockets from a queue, one request parsed and
//! answered at a time per connection, keep-alive honoured, chunked bodies
//! read, anything larger than a megabyte refused.
//!
//! The request head is parsed by `httparse`, the parser `hyper` uses, and
//! the connection keeps its read buffer between requests. The two together
//! are worth about 1.6 times the throughput at four connections on two
//! cores: the parser this replaces read the head a line at a time through a
//! reader that was rebuilt for every request, and the reply head was
//! formatted into a fresh string for every header. At one connection the
//! difference is smaller, because the round trip is then mostly the cost
//! of waking a thread.
//!
//! The handler is a plain function, so the caller decides how to run it. The
//! binary wraps the engine's boxed futures in `uflite::db::block_on`; a
//! tokio host can drive them its own way and skip this module entirely.
//!
//! The engine lives here, in the platform crate, so the platform's own API
//! and the authentication server that embeds it speak exactly the same
//! protocol and fail in exactly the same way.

#[cfg(feature = "native")]
use std::collections::VecDeque;
#[cfg(feature = "native")]
use std::io::{Read as IoRead, Write};
use std::net::SocketAddr;
#[cfg(feature = "native")]
use std::net::{TcpListener, TcpStream};
#[cfg(feature = "native")]
use std::sync::{Arc, Condvar, Mutex};

use mosql::Value;

/// A failure with a status, a machine-readable code and a human-readable line.
///
/// Every failure leaves the engine as `{"code": CODE, "message": "…"}` with
/// an HTTP status that says which kind of failure it is.
#[derive(Debug, Clone, PartialEq)]
pub struct ApiError {
    pub status: u16,
    pub code: &'static str,
    pub message: String,
    /// The fields that are wrong, path by path.
    ///
    /// The wire form has an `errors` object whatever happens, so a
    /// client has one error contract and not two. It is empty for an
    /// error that has no field to point at.
    pub errors: Option<Value>,
}

impl ApiError {
    pub fn new(status: u16, code: &'static str, message: impl Into<String>) -> Self {
        ApiError {
            status,
            code,
            message: message.into(),
            errors: None,
        }
    }

    /// The error, with the fields that are wrong.
    ///
    /// The path of each field and what is wrong with it — the shape the
    /// configuration errors use, so a client reads one contract and a
    /// form can point at the field.
    pub fn with_errors(
        status: u16,
        code: &'static str,
        message: impl Into<String>,
        errors: Value,
    ) -> Self {
        ApiError {
            status,
            code,
            message: message.into(),
            errors: Some(errors),
        }
    }

    /// 400 — the request cannot be acted on as sent.
    pub fn bad_request(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(400, code, message)
    }

    /// 401 — no or invalid credentials.
    pub fn unauthorized(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(401, code, message)
    }

    /// 403 — authenticated, not allowed.
    pub fn forbidden(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(403, code, message)
    }

    /// 404 — the thing named does not exist.
    pub fn not_found(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(404, code, message)
    }

    /// 500 — the engine or its store failed, not the caller.
    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(500, "UNKNOWN_ERROR", message)
    }

    pub fn invalid_request(message: impl Into<String>) -> Self {
        Self::bad_request("INVALID_REQUEST", message)
    }

    pub fn invalid_token(message: impl Into<String>) -> Self {
        Self::unauthorized("INVALID_TOKEN", message)
    }

    pub fn unauthorized_plain() -> Self {
        Self::unauthorized("UNAUTHORIZED", "unauthorized")
    }

    /// The wire form.
    pub fn to_json(&self) -> Value {
        let mut body = mosql::Object::new();
        body.set("code", Value::str(self.code));
        body.set("message", Value::str(self.message.clone()));
        Value::Object(body)
    }

    /// The wire form the versioned API uses.
    ///
    /// ```json
    /// { "name": "NotFound", "message": "no such app",
    ///   "code": 404, "className": "not-found", "errors": {} }
    /// ```
    ///
    /// It is the shape the configuration errors already use, so a client has
    /// one error contract and not two. `name` is for a human, `className` is
    /// the machine-readable form, and `code` is the status itself.
    pub fn to_wire(&self) -> Value {
        let (name, class_name) = wire_name(self.status);
        let mut body = mosql::Object::new();
        body.set("name", Value::str(name));
        body.set("message", Value::str(self.message.clone()));
        body.set("code", Value::Int(i64::from(self.status)));
        body.set("className", Value::str(class_name));
        let errors = match &self.errors {
            Some(errors) => errors.clone(),
            None => Value::Object(mosql::Object::new()),
        };
        body.set("errors", errors);
        Value::Object(body)
    }
}

/// The name and the class name a status is reported under.
fn wire_name(status: u16) -> (&'static str, &'static str) {
    match status {
        400 => ("BadRequest", "bad-request"),
        401 => ("NotAuthenticated", "not-authenticated"),
        403 => ("Forbidden", "forbidden"),
        404 => ("NotFound", "not-found"),
        405 => ("MethodNotAllowed", "method-not-allowed"),
        409 => ("Conflict", "conflict"),
        422 => ("Unprocessable", "unprocessable"),
        429 => ("TooManyRequests", "too-many-requests"),
        503 => ("Unavailable", "service-unavailable"),
        _ => ("GeneralError", "general"),
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({})", self.message, self.code)
    }
}

impl std::error::Error for ApiError {}

impl From<uflite::error::Error> for ApiError {
    fn from(e: uflite::error::Error) -> Self {
        match e.status() {
            409 => ApiError::new(409, "CONFLICT", e.to_string()),
            _ => ApiError::internal(format!("store: {e}")),
        }
    }
}

impl From<mosql::Error> for ApiError {
    fn from(e: mosql::Error) -> Self {
        ApiError::invalid_request(format!("not valid JSON: {e}"))
    }
}

#[cfg(any(feature = "native", feature = "curl"))]
impl From<std::io::Error> for ApiError {
    fn from(e: std::io::Error) -> Self {
        ApiError::internal(format!("i/o: {e}"))
    }
}

/// The largest request body accepted. Verification emails and sign-ups are
/// a few hundred bytes; a megabyte is already generous.
pub const MAX_BODY_BYTES: usize = 1024 * 1024;
#[cfg(feature = "native")]
const MAX_HEADER_BYTES: usize = 64 * 1024;

/// One request, parsed. Header names are lower-cased for lookup.
#[derive(Debug, Clone)]
pub struct Request {
    pub method: String,
    /// Path without the query string, percent-decoded.
    pub path: String,
    pub query: Vec<(String, String)>,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub remote: SocketAddr,
}

impl Request {
    /// A request built by hand, for tests and embedders.
    pub fn new(method: &str, path: &str) -> Self {
        let (path, query) = split_query(path);
        Request {
            method: method.to_ascii_uppercase(),
            path: percent_decode(&path),
            query: parse_query(&query),
            headers: Vec::new(),
            body: Vec::new(),
            remote: "127.0.0.1:0".parse().expect("socket address"),
        }
    }

    pub fn with_header(mut self, name: &str, value: &str) -> Self {
        self.headers
            .push((name.to_ascii_lowercase(), value.to_string()));
        self
    }

    pub fn with_json(mut self, body: Value) -> Self {
        self.body = mosql::to_json(&body).into_bytes();
        self.headers
            .push(("content-type".into(), "application/json".into()));
        self
    }

    pub fn with_form(mut self, fields: &[(&str, &str)]) -> Self {
        self.body = form_encode(fields).into_bytes();
        self.headers.push((
            "content-type".into(),
            "application/x-www-form-urlencoded".into(),
        ));
        self
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        let name = name.to_ascii_lowercase();
        self.headers
            .iter()
            .find(|(k, _)| *k == name)
            .map(|(_, v)| v.as_str())
    }

    /// The token in `Authorization: Bearer <token>`.
    pub fn bearer_token(&self) -> Option<&str> {
        let value = self.header("authorization")?;
        let (scheme, token) = value.split_once(' ')?;
        if scheme.eq_ignore_ascii_case("bearer") && !token.trim().is_empty() {
            Some(token.trim())
        } else {
            None
        }
    }

    pub fn query_param(&self, key: &str) -> Option<&str> {
        self.query
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    /// The body as a JSON value. An empty body is an empty object, so a
    /// route that takes nothing does not have to special-case it.
    pub fn json(&self) -> Result<Value, ApiError> {
        if self.body.iter().all(|b| b.is_ascii_whitespace()) {
            return Ok(Value::Object(mosql::Object::new()));
        }
        let text = std::str::from_utf8(&self.body)
            .map_err(|_| ApiError::invalid_request("body is not UTF-8"))?;
        mosql::parse_json(text)
            .map_err(|e| ApiError::invalid_request(format!("body is not JSON: {e}")))
    }

    /// The body as `application/x-www-form-urlencoded` fields — what Apple
    /// posts to the callback, and what token endpoints expect back.
    pub fn form(&self) -> Vec<(String, String)> {
        parse_query(&String::from_utf8_lossy(&self.body))
    }

    pub fn content_type(&self) -> &str {
        self.header("content-type").unwrap_or("")
    }

    pub fn is_form(&self) -> bool {
        self.content_type()
            .starts_with("application/x-www-form-urlencoded")
    }

    pub fn client_ip(&self) -> String {
        self.header("x-forwarded-for")
            .and_then(|v| v.split(',').next())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| self.remote.ip().to_string())
    }
}

/// One response, ready to write.
#[derive(Debug, Clone)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    pub fn json(status: u16, value: &Value) -> Response {
        Response {
            status,
            headers: vec![("content-type".into(), "application/json".into())],
            body: mosql::to_json(value).into_bytes(),
        }
    }

    pub fn error(error: &ApiError) -> Response {
        Response::json(error.status, &error.to_json())
    }

    pub fn redirect(location: &str) -> Response {
        Response {
            status: 302,
            headers: vec![
                ("location".into(), location.to_string()),
                ("content-type".into(), "text/plain".into()),
            ],
            body: Vec::new(),
        }
    }

    pub fn text(status: u16, body: &str) -> Response {
        Response {
            status,
            headers: vec![("content-type".into(), "text/plain; charset=utf-8".into())],
            body: body.as_bytes().to_vec(),
        }
    }

    pub fn with_header(mut self, name: &str, value: &str) -> Response {
        self.headers.push((name.to_string(), value.to_string()));
        self
    }

    #[cfg(feature = "native")]
    fn reason(&self) -> &'static str {
        status_text(self.status)
    }
}

pub fn status_text(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        204 => "No Content",
        206 => "Partial Content",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        304 => "Not Modified",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        406 => "Not Acceptable",
        408 => "Request Timeout",
        409 => "Conflict",
        410 => "Gone",
        413 => "Payload Too Large",
        415 => "Unsupported Media Type",
        422 => "Unprocessable Entity",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "Unknown",
    }
}

// --------------------------------------------------------------- encoding ---

pub fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 3 <= bytes.len() => {
                // Two hex digits follow, or the `%` is literal.
                match std::str::from_utf8(&bytes[i + 1..i + 3])
                    .ok()
                    .and_then(|hex| u8::from_str_radix(hex, 16).ok())
                {
                    Some(byte) => {
                        out.push(byte);
                        i += 3;
                    }
                    None => {
                        out.push(b'%');
                        i += 1;
                    }
                }
            }
            byte => {
                out.push(byte);
                i += 1;
            }
        }
    }
    // The bytes are taken over rather than copied: a lossy conversion
    // would allocate a second time for text that is already valid.
    match String::from_utf8(out) {
        Ok(text) => text,
        Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
    }
}

pub fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// Split `key=value&key=value`, decoding both sides.
pub fn parse_query(query: &str) -> Vec<(String, String)> {
    let mut fields = Vec::with_capacity(query.split('&').filter(|p| !p.is_empty()).count());
    for part in query.split('&') {
        if part.is_empty() {
            continue;
        }
        fields.push(match part.split_once('=') {
            Some((k, v)) => (percent_decode(k), percent_decode(v)),
            None => (percent_decode(part), String::new()),
        });
    }
    fields
}

pub fn form_encode(fields: &[(&str, &str)]) -> String {
    fields
        .iter()
        .map(|(k, v)| format!("{}={}", percent_encode(k), percent_encode(v)))
        .collect::<Vec<_>>()
        .join("&")
}

fn split_query(target: &str) -> (String, String) {
    match target.split_once('?') {
        Some((path, query)) => (path.to_string(), query.to_string()),
        None => (target.to_string(), String::new()),
    }
}

// ---------------------------------------------------------------- reading ---

/// What reading from a connection produced.
#[cfg(feature = "native")]
pub enum Incoming {
    /// The peer closed before sending anything: a clean end.
    Eof,
    Request(Request),
    /// Headers or body over the limit. The caller answers 413 and closes.
    TooLarge,
    /// Something unreadable. The caller answers 400 and closes.
    Malformed,
}

/// How many bytes are read from the socket at a time.
#[cfg(feature = "native")]
const READ_BUFFER_BYTES: usize = 16 * 1024;

/// How many headers one request may carry.
#[cfg(feature = "native")]
const MAX_HEADERS: usize = 100;

/// The largest body copied into the reply buffer rather than written on
/// its own. A copy is cheaper than a system call up to about this size.
#[cfg(feature = "native")]
const SMALL_BODY_BYTES: usize = 64 * 1024;

/// A connection, and the buffer that reads it.
///
/// The buffer belongs to the connection rather than to the request. The
/// reader this replaces was rebuilt for every request: it cloned the
/// socket, which asks the kernel for a second file descriptor, and it
/// allocated an eight-kilobyte buffer behind it. Both happened on the path
/// every request takes, and a connection that serves a hundred requests
/// paid for both a hundred times.
///
/// The buffer also keeps what it read. A client that sends the next
/// request before the answer is written has its bytes read early and
/// held here, rather than being read again from the socket.
#[cfg(feature = "native")]
pub struct Connection {
    stream: TcpStream,
    /// Where the peer is. Asked once: the answer cannot change while the
    /// connection is open, and asking costs a system call.
    remote: Option<SocketAddr>,
    /// The bytes read from the socket and not yet consumed.
    buf: Vec<u8>,
    /// Where the unconsumed bytes begin.
    start: usize,
    /// Where the unconsumed bytes end.
    end: usize,
    /// The response head, built here and reused. It is bytes rather than
    /// text because the body may be bytes too: a file served from storage
    /// is not text, and a reply that goes through a string would replace
    /// everything that is not valid UTF-8 with a replacement character.
    out: Vec<u8>,
}

#[cfg(feature = "native")]
impl Connection {
    pub fn new(stream: TcpStream) -> Self {
        Connection {
            remote: stream.peer_addr().ok(),
            stream,
            buf: Vec::with_capacity(READ_BUFFER_BYTES),
            start: 0,
            end: 0,
            out: Vec::with_capacity(1024),
        }
    }

    /// The socket, for the caller to set options on or to close.
    pub fn stream(&self) -> &TcpStream {
        &self.stream
    }

    pub fn stream_mut(&mut self) -> &mut TcpStream {
        &mut self.stream
    }

    /// The bytes read but not yet consumed. A caller that reads from the
    /// socket itself has to take these first.
    pub fn buffered(&self) -> &[u8] {
        &self.buf[self.start..self.end]
    }

    /// Read one request from the connection.
    pub fn read_request(&mut self) -> Incoming {
        let Some(remote) = self.remote else {
            return Incoming::Malformed;
        };

        // The head ends at the first blank line. Finding it first means
        // the parser is handed a complete head rather than a fragment.
        let head_len = loop {
            match head_end(self.buffered()) {
                Some(n) => break n,
                None => {
                    if self.end - self.start > MAX_HEADER_BYTES {
                        return Incoming::TooLarge;
                    }
                    match self.fill() {
                        Ok(0) => {
                            return if self.end == self.start {
                                Incoming::Eof
                            } else {
                                Incoming::Malformed
                            }
                        }
                        Ok(_) => {}
                        Err(_) => return Incoming::Malformed,
                    }
                }
            }
        };

        // The header table the parser fills. It lives on the stack for
        // the length of the call: the parser borrows it, and so does every
        // header value it points at.
        let mut headers: [httparse::Header<'_>; MAX_HEADERS] =
            [httparse::EMPTY_HEADER; MAX_HEADERS];
        let head = &self.buf[self.start..self.start + head_len];
        let mut parsed = httparse::Request::new(&mut headers);
        // The offset of the body, which is the end of the head.
        let Ok(httparse::Status::Complete(body_at)) = parsed.parse(head) else {
            return Incoming::Malformed;
        };

        let Some(method) = parsed.method else {
            return Incoming::Malformed;
        };
        let Some(target) = parsed.path else {
            return Incoming::Malformed;
        };
        if parsed.version.is_none() {
            return Incoming::Malformed;
        }

        let mut headers = Vec::with_capacity(parsed.headers.len());
        for h in parsed.headers.iter() {
            // The name is a token, so it is ASCII; the value may be
            // anything, and a header that is not text is a bad request.
            let name = h.name.to_ascii_lowercase();
            let value = match String::from_utf8(h.value.to_vec()) {
                Ok(v) => v,
                Err(_) => return Incoming::Malformed,
            };
            headers.push((name, value));
        }

        let (path, query) = split_query(target);
        let mut request = Request {
            method: method.to_ascii_uppercase(),
            path: percent_decode(&path),
            query: parse_query(&query),
            headers,
            body: Vec::new(),
            remote,
        };

        // The head is consumed; the body follows it in the buffer, or in
        // the socket.
        self.consume(body_at);

        let content_length: Option<usize> = request
            .header("content-length")
            .and_then(|v| v.trim().parse().ok());
        let chunked = request
            .header("transfer-encoding")
            .is_some_and(|v| v.to_ascii_lowercase().contains("chunked"));

        let body = if chunked {
            match self.read_chunked() {
                Ok(body) => body,
                Err(ReadError::TooLarge) => return Incoming::TooLarge,
                Err(ReadError::Malformed) => return Incoming::Malformed,
            }
        } else {
            let len = content_length.unwrap_or(0);
            if len > MAX_BODY_BYTES {
                return Incoming::TooLarge;
            }
            match self.read_body(len) {
                Ok(body) => body,
                Err(ReadError::TooLarge) => return Incoming::TooLarge,
                Err(ReadError::Malformed) => return Incoming::Malformed,
            }
        };
        request.body = body;
        Incoming::Request(request)
    }

    /// Write a response.
    ///
    /// The head is built in a buffer that is reused, so a reply costs no
    /// allocation at all: the old one formatted a fresh string for every
    /// header.
    pub fn write_response(&mut self, response: &Response, keep_alive: bool) -> std::io::Result<()> {
        self.out.clear();
        put(
            &mut self.out,
            format_args!("HTTP/1.1 {} {}\r\n", response.status, response.reason()),
        );
        for (name, value) in &response.headers {
            put(&mut self.out, format_args!("{name}: {value}\r\n"));
        }
        put(
            &mut self.out,
            format_args!("content-length: {}\r\n", response.body.len()),
        );
        self.out.extend_from_slice(if keep_alive {
            b"connection: keep-alive\r\n"
        } else {
            b"connection: close\r\n"
        });
        self.out.extend_from_slice(b"\r\n");
        // The head and the body go out together when the body is small
        // enough to be worth copying: one write is one system call, and
        // the call is more expensive than the copy.
        if response.body.len() <= SMALL_BODY_BYTES {
            self.out.extend_from_slice(&response.body);
            self.stream.write_all(&self.out)
        } else {
            self.stream.write_all(&self.out)?;
            self.stream.write_all(&response.body)
        }
    }

    /// Read more bytes from the socket into the buffer.
    fn fill(&mut self) -> std::io::Result<usize> {
        // The unread bytes move to the front, so the buffer does not have
        // to grow for every request.
        if self.start > 0 {
            self.buf.copy_within(self.start..self.end, 0);
            self.end -= self.start;
            self.start = 0;
        }
        if self.end == self.buf.len() {
            let wanted = self.buf.capacity().max(READ_BUFFER_BYTES);
            if wanted > MAX_HEADER_BYTES + MAX_BODY_BYTES {
                return Ok(0);
            }
            self.buf.resize(wanted, 0);
        }
        let n = self.stream.read(&mut self.buf[self.end..])?;
        self.end += n;
        Ok(n)
    }

    /// Make sure at least `n` bytes are buffered. `false` means the peer
    /// closed first.
    fn ensure(&mut self, n: usize) -> Result<bool, ReadError> {
        while self.end - self.start < n {
            match self.fill() {
                Ok(0) => return Ok(false),
                Ok(_) => {}
                Err(_) => return Err(ReadError::Malformed),
            }
        }
        Ok(true)
    }

    /// Drop the first `n` buffered bytes.
    fn consume(&mut self, n: usize) {
        self.start += n;
        if self.start == self.end {
            self.start = 0;
            self.end = 0;
        }
    }

    /// A body of a known length.
    fn read_body(&mut self, len: usize) -> Result<Vec<u8>, ReadError> {
        if len > MAX_BODY_BYTES {
            return Err(ReadError::TooLarge);
        }
        if !self.ensure(len)? {
            return Err(ReadError::Malformed);
        }
        let body = self.buf[self.start..self.start + len].to_vec();
        self.consume(len);
        Ok(body)
    }

    /// RFC 9112 chunked transfer coding, as browsers send it.
    fn read_chunked(&mut self) -> Result<Vec<u8>, ReadError> {
        let mut body = Vec::new();
        loop {
            let line = self.read_line()?;
            let text = String::from_utf8_lossy(&line);
            let size =
                usize::from_str_radix(text.trim().split(';').next().unwrap_or("").trim(), 16)
                    .map_err(|_| ReadError::Malformed)?;
            if body.len() + size > MAX_BODY_BYTES {
                return Err(ReadError::TooLarge);
            }
            let chunk = self.read_body(size)?;
            body.extend_from_slice(&chunk);
            // The line that ends the chunk.
            let _ = self.read_line()?;
            if size == 0 {
                return Ok(body);
            }
        }
    }

    /// One line, up to and including its newline.
    fn read_line(&mut self) -> Result<Vec<u8>, ReadError> {
        loop {
            let buffered = self.buffered();
            if let Some(i) = buffered.iter().position(|&b| b == b'\n') {
                let line = buffered[..=i].to_vec();
                self.consume(i + 1);
                return Ok(line);
            }
            if buffered.len() > MAX_HEADER_BYTES {
                return Err(ReadError::TooLarge);
            }
            match self.fill() {
                Ok(0) => return Err(ReadError::Malformed),
                Ok(_) => {}
                Err(_) => return Err(ReadError::Malformed),
            }
        }
    }
}

/// Write formatted text into a buffer without allocating.
#[cfg(feature = "native")]
fn put(out: &mut Vec<u8>, args: std::fmt::Arguments<'_>) {
    let _ = out.write_fmt(args);
}

/// Where the head ends: the first blank line, counting its own newline.
#[cfg(feature = "native")]
fn head_end(buf: &[u8]) -> Option<usize> {
    let mut i = 0;
    while let Some(off) = buf[i..].iter().position(|&b| b == b'\n') {
        let at = i + off;
        // "\n\n" and "\n\r\n" both end the head.
        if buf.get(at + 1) == Some(&b'\n') {
            return Some(at + 2);
        }
        if buf.get(at + 1) == Some(&b'\r') && buf.get(at + 2) == Some(&b'\n') {
            return Some(at + 3);
        }
        i = at + 1;
    }
    None
}

#[cfg(feature = "native")]
enum ReadError {
    TooLarge,
    Malformed,
}

// ---------------------------------------------------------------- writing ---

// ---------------------------------------------------------------- serving ---

/// Accept connections on `addr` and answer them with `handler`, using
/// `threads` workers. Blocks until the listener fails.
#[cfg(feature = "native")]
pub fn serve<H>(addr: SocketAddr, threads: usize, handler: H) -> std::io::Result<()>
where
    H: Fn(Request) -> Response + Send + Sync + 'static,
{
    serve_on(TcpListener::bind(addr)?, threads, handler)
}

/// [`serve`] on a listener the caller already holds.
#[cfg(feature = "native")]
pub fn serve_on<H>(listener: TcpListener, threads: usize, handler: H) -> std::io::Result<()>
where
    H: Fn(Request) -> Response + Send + Sync + 'static,
{
    let handler = Arc::new(handler);
    let queue: Arc<(Mutex<VecDeque<TcpStream>>, Condvar)> = Arc::default();

    for _ in 0..threads.max(1) {
        let queue = Arc::clone(&queue);
        let handler = Arc::clone(&handler);
        std::thread::spawn(move || loop {
            let stream = {
                let (lock, signal) = &*queue;
                let mut pending = lock.lock().expect("accept queue poisoned");
                loop {
                    match pending.pop_front() {
                        Some(stream) => break stream,
                        None => pending = signal.wait(pending).expect("accept queue poisoned"),
                    }
                }
            };
            let _ = handle_connection(stream, handler.as_ref());
        });
    }

    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                let (lock, signal) = &*queue;
                lock.lock()
                    .expect("accept queue poisoned")
                    .push_back(stream);
                signal.notify_one();
            }
            Err(_) => continue,
        }
    }
    Ok(())
}

/// Answer every request on one connection until it closes or asks to.
#[cfg(feature = "native")]
fn handle_connection<H>(stream: TcpStream, handler: &H) -> std::io::Result<()>
where
    H: Fn(Request) -> Response,
{
    // An idle keep-alive connection is dropped rather than held forever.
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(30)));
    let _ = stream.set_nodelay(true);
    let mut connection = Connection::new(stream);
    loop {
        match connection.read_request() {
            Incoming::Eof => return Ok(()),
            Incoming::TooLarge => {
                let response = Response::error(&ApiError::new(
                    413,
                    "PAYLOAD_TOO_LARGE",
                    "request body too large",
                ));
                return connection.write_response(&response, false);
            }
            Incoming::Malformed => {
                let response = Response::error(&ApiError::invalid_request("malformed request"));
                return connection.write_response(&response, false);
            }
            Incoming::Request(request) => {
                let keep_alive = request
                    .header("connection")
                    .map(|c| !c.eq_ignore_ascii_case("close"))
                    .unwrap_or(true);
                let response = handler(request);
                connection.write_response(&response, keep_alive)?;
                if !keep_alive {
                    return Ok(());
                }
            }
        }
    }
}

#[cfg(all(test, feature = "native"))]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};

    /// Read one reply from a socket as text: status line, headers, body.
    fn exchange(stream: &mut TcpStream, request: &str) -> String {
        stream.write_all(request.as_bytes()).unwrap();
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut reply = String::new();
        let mut line = String::new();
        let mut length = 0;
        loop {
            line.clear();
            reader.read_line(&mut line).unwrap();
            if line == "\r\n" {
                break;
            }
            if let Some(len) = line.strip_prefix("content-length: ") {
                length = len.trim().parse().unwrap();
            }
            reply.push_str(&line);
        }
        let mut body = vec![0u8; length];
        reader.read_exact(&mut body).unwrap();
        reply.push_str("\r\n");
        reply.push_str(&String::from_utf8(body).unwrap());
        reply
    }

    fn body_of(reply: &str) -> &str {
        reply.split_once("\r\n\r\n").expect("header terminator").1
    }

    #[test]
    fn query_and_form_decoding() {
        let q = parse_query("a=1&b=hello+world&c=x%40y&flag&d=a%26b&e=%zz&f=%");
        assert_eq!(q[0], ("a".into(), "1".into()));
        assert_eq!(q[1], ("b".into(), "hello world".into()));
        assert_eq!(q[2], ("c".into(), "x@y".into()));
        assert_eq!(q[3], ("flag".into(), String::new()));
        assert_eq!(q[4], ("d".into(), "a&b".into()));
        assert_eq!(q[5], ("e".into(), "%zz".into()));
        assert_eq!(q[6], ("f".into(), "%".into()));
        assert_eq!(percent_encode("a b&c"), "a%20b%26c");
        let req = Request::new("GET", "/x?token=abc%20def");
        assert_eq!(req.path, "/x");
        assert_eq!(req.query_param("token"), Some("abc def"));
        assert_eq!(Request::new("get", "/x").method, "GET");
    }

    #[test]
    fn bearer_and_bodies() {
        let req = Request::new("POST", "/x")
            .with_header("Authorization", "Bearer tok.en")
            .with_json(mosql::parse_json(r#"{"a":1}"#).unwrap());
        assert_eq!(req.bearer_token(), Some("tok.en"));
        assert_eq!(req.json().unwrap().get("a"), Some(&Value::Int(1)));
        let req = Request::new("POST", "/callback").with_form(&[("code", "a b"), ("state", "s")]);
        assert_eq!(
            req.form(),
            vec![("code".into(), "a b".into()), ("state".into(), "s".into())]
        );
        assert!(req.is_form());
        assert_eq!(Request::new("GET", "/x").bearer_token(), None);
        assert_eq!(
            Request::new("GET", "/x")
                .with_header("Authorization", "Basic abc")
                .bearer_token(),
            None
        );
        assert!(Request::new("POST", "/x")
            .json()
            .unwrap()
            .get("a")
            .is_none());
        let bad = Request {
            body: vec![0xff],
            ..Request::new("POST", "/x")
        };
        assert!(bad.json().is_err());
    }

    /// A body is bytes, not text: a file served out of storage is not
    /// UTF-8, and a reply that went through a string would replace every
    /// byte that is not valid UTF-8 with a replacement character.
    #[test]
    fn a_binary_body_arrives_unchanged() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        // Every byte value, so nothing is valid UTF-8 by accident.
        let body: Vec<u8> = (0..=255u8).collect();
        let served = std::sync::Arc::new(body.clone());
        std::thread::spawn(move || {
            serve_on(listener, 1, move |_req| Response {
                status: 200,
                headers: vec![("content-type".into(), "application/octet-stream".into())],
                body: served.as_ref().clone(),
            })
            .unwrap();
        });
        let mut stream = TcpStream::connect(addr).unwrap();
        stream
            .write_all(b"GET /f HTTP/1.1\r\nhost: x\r\n\r\n")
            .unwrap();
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut line = String::new();
        let mut length = 0;
        loop {
            line.clear();
            reader.read_line(&mut line).unwrap();
            if line == "\r\n" {
                break;
            }
            if let Some(len) = line.strip_prefix("content-length: ") {
                length = len.trim().parse().unwrap();
            }
        }
        assert_eq!(length, body.len());
        let mut got = vec![0u8; length];
        reader.read_exact(&mut got).unwrap();
        assert_eq!(got, body);
    }

    #[test]
    fn server_answers_and_keeps_alive() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let mut ok = mosql::Object::new();
        ok.set("ok", Value::Bool(true));
        let body = Value::Object(ok);
        std::thread::spawn(move || {
            serve_on(listener, 2, move |req| match req.path.as_str() {
                "/ok" => Response::json(200, &body),
                "/echo" => Response::json(200, &req.json().unwrap_or(Value::Null)),
                _ => Response::error(&ApiError::not_found("NOT_FOUND", "no such route")),
            })
            .unwrap();
        });
        let mut stream = TcpStream::connect(addr).unwrap();
        let reply = exchange(&mut stream, "GET /ok HTTP/1.1\r\nhost: x\r\n\r\n");
        assert!(reply.starts_with("HTTP/1.1 200 OK\r\n"), "{reply}");
        assert!(reply.contains("\r\nconnection: keep-alive\r\n"));
        assert!(reply.contains("\r\ncontent-type: application/json\r\n"));
        assert_eq!(body_of(&reply), r#"{"ok":true}"#);
        // Second request on the same connection.
        let reply = exchange(&mut stream, "GET /nope HTTP/1.1\r\nhost: x\r\n\r\n");
        assert!(reply.starts_with("HTTP/1.1 404 Not Found\r\n"), "{reply}");
        assert!(body_of(&reply).contains("NOT_FOUND"));
        // Chunked body.
        let reply = exchange(
            &mut stream,
            "POST /echo HTTP/1.1\r\nhost: x\r\ntransfer-encoding: chunked\r\ncontent-type: application/json\r\n\r\n5\r\n{\"a\":\r\n4\r\n123}\r\n0\r\n\r\n",
        );
        assert!(reply.starts_with("HTTP/1.1 200"), "{reply}");
        assert_eq!(body_of(&reply), r#"{"a":123}"#);
        // `Connection: close` is honoured.
        let reply = exchange(
            &mut stream,
            "GET /ok HTTP/1.1\r\nhost: x\r\nconnection: close\r\n\r\n",
        );
        assert!(reply.contains("\r\nconnection: close\r\n"));
        assert_eq!(stream.read(&mut [0u8; 1]).unwrap(), 0);
    }

    #[test]
    fn oversized_body_refused_before_reading() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            serve_on(listener, 1, |_| Response::json(200, &Value::Null)).unwrap();
        });
        let mut stream = TcpStream::connect(addr).unwrap();
        let reply = exchange(
            &mut stream,
            &format!(
                "POST /x HTTP/1.1\r\nhost: x\r\ncontent-length: {}\r\n\r\n",
                MAX_BODY_BYTES + 1
            ),
        );
        assert!(reply.starts_with("HTTP/1.1 413"), "{reply}");
        assert!(body_of(&reply).contains("PAYLOAD_TOO_LARGE"));
        assert!(reply.contains("\r\nconnection: close\r\n"));
    }

    #[test]
    fn malformed_request_answered_400() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            serve_on(listener, 1, |_| Response::json(200, &Value::Null)).unwrap();
        });
        let mut stream = TcpStream::connect(addr).unwrap();
        let reply = exchange(&mut stream, "NOT HTTP AT ALL\r\n\r\n");
        assert!(reply.starts_with("HTTP/1.1 400"), "{reply}");
    }

    #[test]
    fn status_text_known() {
        assert_eq!(status_text(404), "Not Found");
        assert_eq!(status_text(204), "No Content");
        assert_eq!(status_text(429), "Too Many Requests");
        assert_eq!(status_text(500), "Internal Server Error");
        // A status the table does not know is not an internal error: it is
        // a status nobody has a phrase for.
        assert_eq!(status_text(418), "Unknown");
        let r = Response::redirect("https://x.test/cb?token=a");
        assert_eq!(r.status, 302);
        assert_eq!(
            r.headers[0],
            ("location".into(), "https://x.test/cb?token=a".into())
        );
    }
}
