//! The plain HTTP/1.1 client, with a pool of connections.
//!
//! The client that was here opened a socket for every request and closed
//! it again, which is correct and slow: the measurement in
//! [`http-benchmark.md`](../../../http-benchmark.md) puts a request over
//! a fresh socket at 107 µs and the same request over a kept one at
//! 24 µs, against 4.5 ms for the transport that spawns a process.
//!
//! Keeping the connection is the whole of the difference. The replies
//! are framed, so a reply that says how long its body is can be read to
//! the end without closing the connection; a reply that does not say
//! ends the connection, and the connection is not kept.
//!
//! A connection that has been in the pool may have been closed by the
//! server while it sat there. The first attempt at such a connection can
//! fail before a single byte of the reply arrives; that is not a fault in
//! the request, so it is tried again on a fresh connection.

use std::io::{BufRead, BufReader, Read as IoRead, Write};
use std::net::TcpStream;
use std::sync::Mutex;
use std::time::Duration;

use super::{host_authority, split_url, ApiResult, HttpClient, HttpRequest, HttpResponse};
use crate::http::ApiError;

/// How long a request may take before it is given up on.
const TIMEOUT: Duration = Duration::from_secs(15);

/// A connection that is open, and the place it goes back to.
#[derive(Debug)]
struct Connection {
    reader: BufReader<TcpStream>,
    host: String,
    port: u16,
}

impl Connection {
    /// Opens a connection to a host.
    fn open(host: &str, port: u16) -> ApiResult<Connection> {
        let stream = TcpStream::connect((host, port))
            .map_err(|e| ApiError::internal(format!("cannot reach {host}:{port}: {e}")))?;
        stream.set_read_timeout(Some(TIMEOUT)).map_err(ApiError::from)?;
        stream.set_write_timeout(Some(TIMEOUT)).map_err(ApiError::from)?;
        // Without this the reply waits for the other end to acknowledge
        // the request before it is sent, which is forty milliseconds on
        // a loopback and a very visible number in the measurement.
        stream.set_nodelay(true).map_err(ApiError::from)?;
        Ok(Connection {
            reader: BufReader::new(stream),
            host: host.to_string(),
            port,
        })
    }
}

/// A failure that the caller may be able to try again.
enum Failure {
    /// The connection did not work. The message says why.
    Dead(String),
}

/// A plain `std::net` HTTP/1.1 client that keeps its connections.
///
/// `https://` is refused: there is no TLS in this build, and pretending
/// otherwise would be worse than an error the operator can act on.
#[derive(Debug)]
pub struct PlainHttpClient {
    pool: Mutex<Vec<Connection>>,
}

impl PlainHttpClient {
    /// A client with no connections yet.
    pub fn new() -> PlainHttpClient {
        PlainHttpClient {
            pool: Mutex::new(Vec::new()),
        }
    }

    /// Takes a connection to this host out of the pool, if there is one.
    fn take(&self, host: &str, port: u16) -> Option<Connection> {
        let mut pool = self.pool.lock().unwrap_or_else(|e| e.into_inner());
        let index = pool
            .iter()
            .position(|c| c.host == host && c.port == port)?;
        Some(pool.remove(index))
    }

    /// Puts a connection back, so that the next request can use it.
    fn give(&self, connection: Connection) {
        let mut pool = self.pool.lock().unwrap_or_else(|e| e.into_inner());
        // A handful is plenty: this is one client for one host, and a
        // client that is asked to make requests at the same time takes
        // the connection out of the pool while it uses it.
        if pool.len() < 8 {
            pool.push(connection);
        }
    }
}

impl Default for PlainHttpClient {
    fn default() -> PlainHttpClient {
        PlainHttpClient::new()
    }
}

impl HttpClient for PlainHttpClient {
    fn request(&self, request: &HttpRequest) -> ApiResult<HttpResponse> {
        let (host, port, path) = split_url(&request.url)?;
        if request.url.starts_with("https://") {
            return Err(ApiError::internal(
                "https:// needs a TLS-capable HttpClient; configure the host's client or use CurlHttpClient",
            ));
        }
        // A pooled connection may have been closed while it sat in the
        // pool. One attempt on a fresh connection is the answer for
        // that; a second failure is the answer for the request.
        for attempt in 0..2 {
            let (mut connection, pooled) = match self.take(&host, port) {
                Some(connection) => (connection, true),
                None => (Connection::open(&host, port)?, false),
            };
            match send(&mut connection, request, &path) {
                Ok((reply, keep)) => {
                    if keep {
                        self.give(connection);
                    }
                    return Ok(reply);
                }
                Err(Failure::Dead(_)) if pooled && attempt == 0 => continue,
                Err(Failure::Dead(message)) => {
                    return Err(ApiError::internal(message));
                }
            }
        }
        Err(ApiError::internal("the request could not be sent"))
    }
}

/// Sends a request on a connection, and reads the reply.
///
/// The reply is returned with a flag saying whether the connection may
/// be used again.
fn send(
    connection: &mut Connection,
    request: &HttpRequest,
    path: &str,
) -> Result<(HttpResponse, bool), Failure> {
    let mut head = format!(
        "{} {} HTTP/1.1\r\nhost: {authority}\r\nconnection: keep-alive\r\naccept-encoding: identity\r\n",
        request.method,
        path,
        authority = host_authority(&request.url),
    );
    for (name, value) in &request.headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    if !request
        .headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("content-length"))
    {
        head.push_str(&format!("content-length: {}\r\n", request.body.len()));
    }
    head.push_str("\r\n");

    let mut writer = connection
        .reader
        .get_ref()
        .try_clone()
        .map_err(|e| Failure::Dead(e.to_string()))?;
    writer
        .write_all(head.as_bytes())
        .map_err(|e| Failure::Dead(e.to_string()))?;
    writer
        .write_all(&request.body)
        .map_err(|e| Failure::Dead(e.to_string()))?;
    writer.flush().map_err(|e| Failure::Dead(e.to_string()))?;

    let (reply, keep) = read_reply(connection)?;
    Ok((reply, keep))
}

/// Reads one reply: the status line, the headers, and the body.
fn read_reply(connection: &mut Connection) -> Result<(HttpResponse, bool), Failure> {
    let mut line = String::new();
    // A server may answer with `100 Continue` before the real reply.
    // That is not the reply the caller is waiting for.
    loop {
        let (reply, keep, interim) = read_one(connection, &mut line)?;
        if !interim {
            return Ok((reply, keep));
        }
    }
}

/// Reads one reply, and says whether it was an interim one.
fn read_one(
    connection: &mut Connection,
    line: &mut String,
) -> Result<(HttpResponse, bool, bool), Failure> {
    let reader = &mut connection.reader;
    read_line(reader, line).map_err(Failure::Dead)?;
    let mut parts = line.split_whitespace();
    let version = parts.next().unwrap_or_default().to_string();
    let status = parts
        .next()
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| Failure::Dead("upstream sent a malformed status line".to_string()))?;

    let mut length: Option<usize> = None;
    let mut chunked = false;
    let mut keep_alive = version.eq_ignore_ascii_case("HTTP/1.1");
    let mut headers: Vec<(String, String)> = Vec::new();
    loop {
        read_line(reader, line).map_err(Failure::Dead)?;
        if line == "\r\n" || line == "\n" || line.is_empty() {
            break;
        }
        let lower = line.to_ascii_lowercase();
        if let Some(value) = lower.strip_prefix("content-length:") {
            length = value.trim().parse().ok();
        } else if lower.starts_with("transfer-encoding:") && lower.contains("chunked") {
            chunked = true;
        } else if lower.starts_with("connection:") {
            let value = lower["connection:".len()..].trim().to_string();
            if value.contains("close") {
                keep_alive = false;
            } else if value.contains("keep-alive") {
                keep_alive = true;
            }
        }
        if let Some((name, value)) = line.split_once(':') {
            headers.push((name.trim().to_string(), value.trim().to_string()));
        }
    }

    // A reply that says how long its body is can be read to the end
    // without closing the connection. One that does not ends at the
    // close, and the connection is finished.
    let bodyless = status < 200 || status == 204 || status == 304;
    let framed = bodyless || chunked || length.is_some();
    let body = if bodyless {
        Vec::new()
    } else if chunked {
        let mut body = Vec::new();
        loop {
            read_line(reader, line).map_err(Failure::Dead)?;
            let size = usize::from_str_radix(
                line.trim().split(';').next().unwrap_or("").trim(),
                16,
            )
            .map_err(|_| Failure::Dead("bad chunk size".to_string()))?;
            let mut chunk = vec![0u8; size];
            reader
                .read_exact(&mut chunk)
                .map_err(|e| Failure::Dead(e.to_string()))?;
            body.extend_from_slice(&chunk);
            line.clear();
            read_line(reader, line).map_err(Failure::Dead)?;
            if size == 0 {
                break body;
            }
        }
    } else if let Some(length) = length {
        let mut body = vec![0u8; length];
        reader
            .read_exact(&mut body)
            .map_err(|e| Failure::Dead(e.to_string()))?;
        body
    } else {
        let mut body = Vec::new();
        reader
            .read_to_end(&mut body)
            .map_err(|e| Failure::Dead(e.to_string()))?;
        body
    };

    let interim = status == 100;
    Ok((
        HttpResponse {
            status,
            body,
            headers,
        },
        keep_alive && framed,
        interim,
    ))
}

/// Reads one line, and refuses to go on if the connection has closed.
fn read_line<R: BufRead>(reader: &mut R, into: &mut String) -> Result<(), String> {
    into.clear();
    let read = reader.read_line(into).map_err(|e| e.to_string())?;
    if read == 0 {
        return Err("the connection closed".to_string());
    }
    Ok(())
}
