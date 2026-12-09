//! A hand-written HTTP/1.1 client with a connection pool.
//!
//! This is the shape the repository would have if it wrote its own TLS
//! client: a socket it opened itself, kept open, and used again. It is
//! here as the *ceiling* of what can be done without a registry — the
//! same bytes on the wire as the clients above, with no child process
//! and no shared library between the request and the reply.
//!
//! It speaks plain HTTP only. The TLS is the part that needs a stack,
//! and the stack is what the benchmark is not measuring.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::sync::Mutex;

use super::{Backend, Reply};

/// A client that keeps its connections.
pub struct Pooled {
    pool: Mutex<Vec<BufReader<TcpStream>>>,
}

impl Pooled {
    /// A client with no connections yet.
    pub fn new() -> Pooled {
        Pooled {
            pool: Mutex::new(Vec::new()),
        }
    }
}

impl Default for Pooled {
    fn default() -> Self {
        Pooled::new()
    }
}

impl Backend for Pooled {
    fn name(&self) -> &str {
        "hand-written client (socket, pooled)"
    }

    fn get(&mut self, url: &str) -> Result<Reply, String> {
        let (host, port, path) = split(url)?;
        // Take a connection if there is one, otherwise open one.
        let mut reader = match self.pool.lock().unwrap().pop() {
            Some(reader) => reader,
            None => {
                let stream = TcpStream::connect((host.as_str(), port))
                    .map_err(|e| format!("cannot reach {host}:{port}: {e}"))?;
                stream
                    .set_read_timeout(Some(std::time::Duration::from_secs(15)))
                    .map_err(|e| format!("{e}"))?;
                BufReader::new(stream)
            }
        };

        let mut writer = reader
            .get_ref()
            .try_clone()
            .map_err(|e| format!("{e}"))?;
        let request = format!(
            "GET {path} HTTP/1.1\r\nhost: {host}\r\nconnection: keep-alive\r\naccept: */*\r\n\r\n"
        );
        writer
            .write_all(request.as_bytes())
            .map_err(|e| format!("{e}"))?;
        writer.flush().map_err(|e| format!("{e}"))?;

        let (status, headers, body) = read_reply(&mut reader)?;
        let keep = !headers
            .iter()
            .any(|(name, value)| name == "connection" && value.contains("close"));
        if keep {
            self.pool.lock().unwrap().push(reader);
        }
        Ok(Reply { status, body })
    }
}

/// The status, the headers and the body of one reply.
type Parts = (u16, Vec<(String, String)>, Vec<u8>);

/// Reads one reply.
fn read_reply<R: BufRead>(reader: &mut R) -> Result<Parts, String> {
    let mut line = String::new();
    read_line(reader, &mut line)?;
    let status = line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| "malformed status line".to_string())?;
    let mut length: Option<usize> = None;
    let mut chunked = false;
    let mut headers = Vec::new();
    loop {
        let mut header = String::new();
        read_line(reader, &mut header)?;
        if header == "\r\n" || header == "\n" {
            break;
        }
        let lower = header.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("content-length:") {
            length = rest.trim().parse().ok();
        }
        if lower.starts_with("transfer-encoding:") && lower.contains("chunked") {
            chunked = true;
        }
        if let Some((name, value)) = header.split_once(':') {
            headers.push((name.trim().to_string(), value.trim().to_string()));
        }
    }
    let body = if chunked {
        let mut body = Vec::new();
        loop {
            let mut size_line = String::new();
            read_line(reader, &mut size_line)?;
            let size = usize::from_str_radix(size_line.trim().split(';').next().unwrap_or("").trim(), 16)
                .map_err(|_| "bad chunk size".to_string())?;
            let mut chunk = vec![0u8; size];
            reader
                .read_exact(&mut chunk)
                .map_err(|e| format!("{e}"))?;
            body.extend_from_slice(&chunk);
            let mut crlf = String::new();
            read_line(reader, &mut crlf)?;
            if size == 0 {
                break body;
            }
        }
    } else {
        let mut body = vec![0u8; length.unwrap_or(0)];
        reader.read_exact(&mut body).map_err(|e| format!("{e}"))?;
        body
    };
    Ok((status, headers, body))
}

fn read_line<R: BufRead>(reader: &mut R, into: &mut String) -> Result<(), String> {
    into.clear();
    let read = reader.read_line(into).map_err(|e| format!("{e}"))?;
    if read == 0 {
        return Err("the connection closed".to_string());
    }
    Ok(())
}

/// A URL, split into the host, the port and the path.
fn split(url: &str) -> Result<(String, u16, String), String> {
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| "this client speaks http:// only".to_string())?;
    let (authority, path) = match rest.find('/') {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, "/"),
    };
    let (host, port) = match authority.rfind(':') {
        Some(index) => (
            authority[..index].to_string(),
            authority[index + 1..]
                .parse::<u16>()
                .map_err(|_| "a malformed port".to_string())?,
        ),
        None => (authority.to_string(), 80),
    };
    Ok((host, port, path.to_string()))
}
