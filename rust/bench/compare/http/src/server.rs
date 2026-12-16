//! The server every client is measured against.
//!
//! It is a plain HTTP/1.1 server on the loopback interface, written
//! here so that nothing but the client is being measured: the same
//! process, the same socket, the same thread per connection for every
//! client.
//!
//! It counts the connections it accepts and the requests it answers, and
//! it will say so at `/__stats`. That count is the point of the whole
//! exercise: a client that reuses a connection opens one; a client that
//! does not opens one per request, and the difference shows up in the
//! latency column long before it shows up in the code.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

/// The body every request is answered with. Small, and the same size
/// every time, so the reply is not the variable.
pub const BODY: &str = "{\"ok\":true}";

/// The counters the server keeps.
#[derive(Default)]
pub struct Counters {
    pub connections: AtomicU64,
    pub requests: AtomicU64,
}

/// A running server.
pub struct Server {
    addr: SocketAddr,
    counters: Arc<Counters>,
    stop: Arc<AtomicBool>,
}

impl Server {
    /// Starts a server on an unused port of the loopback interface.
    pub fn start() -> std::io::Result<Server> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let addr = listener.local_addr()?;
        let counters = Arc::new(Counters::default());
        let stop = Arc::new(AtomicBool::new(false));

        let accept_counters = Arc::clone(&counters);
        let accept_stop = Arc::clone(&stop);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                if accept_stop.load(Ordering::Relaxed) {
                    break;
                }
                let stream = match stream {
                    Ok(stream) => stream,
                    Err(_) => continue,
                };
                accept_counters.connections.fetch_add(1, Ordering::Relaxed);
                let counter = Arc::clone(&accept_counters);
                std::thread::spawn(move || {
                    let _ = serve(stream, counter);
                });
            }
        });

        Ok(Server {
            addr,
            counters,
            stop,
        })
    }

    /// The address the server listens on.
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// A URL for a path on this server.
    pub fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }

    /// How many connections have been accepted.
    pub fn connections(&self) -> u64 {
        self.counters.connections.load(Ordering::Relaxed)
    }

    /// How many requests have been answered.
    pub fn requests(&self) -> u64 {
        self.counters.requests.load(Ordering::Relaxed)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // One connection to unblock the accept loop.
        let _ = TcpStream::connect(self.addr);
    }
}

/// Answers requests on one connection, for as long as the client keeps
/// it open.
fn serve(stream: TcpStream, counters: Arc<Counters>) -> std::io::Result<()> {
    // No delayed acknowledgements on this socket. A server that leaves
    // Nagle on punishes a client that keeps its connection: the reply's
    // second half waits for an acknowledgement that the peer's delayed
    // ACK timer will not send for forty milliseconds. Real servers turn
    // this off, and a benchmark that measured the server's Nagle
    // setting instead of the client would be measuring the wrong thing.
    let _ = stream.set_nodelay(true);
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut writer = stream;
    loop {
        let mut request_line = String::new();
        if reader.read_line(&mut request_line)? == 0 {
            return Ok(());
        }
        if request_line.trim().is_empty() {
            continue;
        }
        let mut length = 0usize;
        let mut close = false;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line)? == 0 {
                return Ok(());
            }
            if line == "\r\n" || line == "\n" {
                break;
            }
            let lower = line.to_ascii_lowercase();
            if let Some(rest) = lower.strip_prefix("content-length:") {
                length = rest.trim().parse().unwrap_or(0);
            }
            if lower.starts_with("connection:") && lower.contains("close") {
                close = true;
            }
        }
        if length > 0 {
            let mut body = vec![0u8; length];
            reader.read_exact(&mut body)?;
        }
        counters.requests.fetch_add(1, Ordering::Relaxed);

        let path = request_line.split_whitespace().nth(1).unwrap_or("/");
        let payload = if path.starts_with("/__stats") {
            format!(
                "{{\"connections\":{},\"requests\":{}}}",
                counters.connections.load(Ordering::Relaxed),
                counters.requests.load(Ordering::Relaxed)
            )
        } else {
            BODY.to_string()
        };
        let head = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: {}\r\n\r\n",
            payload.len(),
            if close { "close" } else { "keep-alive" }
        );
        // One write, not two: the head and the body leave together.
        let mut reply = Vec::with_capacity(head.len() + payload.len());
        reply.extend_from_slice(head.as_bytes());
        reply.extend_from_slice(payload.as_bytes());
        writer.write_all(&reply)?;
        writer.flush()?;
        if close {
            return Ok(());
        }
    }
}
