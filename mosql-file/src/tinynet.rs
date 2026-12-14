//! Rust bindings to **all three** tiny-net modules — HTTP client, TCP
//! server, filesystem — over the same linked object.
//!
//! `build.rs` packs the whole `tiny_net` object whenever the `remote`
//! feature is on, so every symbol declared below already resolves in that
//! configuration; this module is the safe(ish) API surface on top of it,
//! mirroring `tiny-net/tiny-net.js` (the Node/Bun binding) one-to-one:
//!
//! * [`HttpClient`] / [`HttpResponse`] — `tn_http_request` (system libcurl
//!   does the TLS; raw status + body, no retries — policy lives in
//!   [`crate::remote`])
//! * [`Server`] / [`Client`] / [`Request`] — `tn_server_*`, the blocking
//!   accept loop primitive
//! * [`File`] / [`stream_copy`] — `tn_fs_*`, handle-based file IO
//!
//! Compiled only with `--features remote`; the default build is unchanged
//! (no zig, no curl, 350 KB gate). Product paths are unchanged too:
//! `serve.rs` still serves HTTP and `codec.rs` still reads collections —
//! this module exists for interop, tests and shared-behaviour work.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

// ---------------------------------------------------------------------------
// tiny-net FFI — caller-owned buffers, no cross-boundary allocation.
// ---------------------------------------------------------------------------

extern "C" {
    // fs
    fn tn_fs_open_read(path_ptr: *const u8, path_len: usize) -> i64;
    fn tn_fs_open_write(path_ptr: *const u8, path_len: usize) -> i64;
    fn tn_fs_read(handle: i64, buf: *mut u8, cap: usize) -> i32;
    fn tn_fs_write(handle: i64, data: *const u8, len: usize) -> i32;
    fn tn_fs_close(handle: i64);
    fn tn_fs_stream_copy(src_ptr: *const u8, src_len: usize, dst_ptr: *const u8, dst_len: usize) -> i64;

    // HTTP client
    fn tn_http_request(
        method_ptr: *const u8,
        method_len: usize,
        is_https: bool,
        host_ptr: *const u8,
        host_len: usize,
        port: u32,
        path_ptr: *const u8,
        path_len: usize,
        headers_ptr: *const u8,
        headers_len: usize,
        body_ptr: *const u8,
        body_len: usize,
        timeout_ms: u32,
        out_ptr: *mut u8,
        out_cap: usize,
    ) -> i32;
    fn tn_http_last_body_len() -> i32;

    // server
    fn tn_server_listen(port: u32) -> i64;
    fn tn_server_accept(listen_handle: i64) -> i64;
    fn tn_server_recv_request(
        client: i64,
        method_ptr: *mut u8,
        method_cap: usize,
        path_ptr: *mut u8,
        path_cap: usize,
        query_ptr: *mut u8,
        query_cap: usize,
        body_ptr: *mut u8,
        body_cap: usize,
    ) -> i32;
    fn tn_server_respond(client: i64, status: u32, body_ptr: *const u8, body_len: usize) -> i32;
    fn tn_server_respond_typed(
        client: i64,
        status: u32,
        body_ptr: *const u8,
        body_len: usize,
        ct_ptr: *const u8,
        ct_len: usize,
    ) -> i32;
    fn tn_server_send_file(
        client: i64,
        root_ptr: *const u8,
        root_len: usize,
        path_ptr: *const u8,
        path_len: usize,
        is_head: bool,
    ) -> i32;
    fn tn_server_close(handle: i64);
}

// ---------------------------------------------------------------------------
// fs
// ---------------------------------------------------------------------------

/// An open file handle from `tn_fs_open_read` / `tn_fs_open_write`.
/// Closed on drop.
pub struct File {
    handle: i64,
}

impl File {
    pub fn open_read(path: &str) -> Option<File> {
        // SAFETY: pointer and length describe the caller's slice for the
        // duration of the call; zig copies what it needs.
        let handle = unsafe { tn_fs_open_read(path.as_ptr(), path.len()) };
        if handle < 0 {
            None
        } else {
            Some(File { handle })
        }
    }

    pub fn open_write(path: &str) -> Option<File> {
        let handle = unsafe { tn_fs_open_write(path.as_ptr(), path.len()) };
        if handle < 0 {
            None
        } else {
            Some(File { handle })
        }
    }

    /// Read up to `cap` bytes; empty when at EOF or on error.
    pub fn read(&mut self, cap: usize) -> Vec<u8> {
        let mut buf = alloc::vec![0u8; cap];
        // SAFETY: buf owns cap bytes; handle is open for the call.
        let n = unsafe { tn_fs_read(self.handle, buf.as_mut_ptr(), cap) };
        if n <= 0 {
            Vec::new()
        } else {
            buf.truncate(n as usize);
            buf
        }
    }

    /// Write the whole slice; `false` means a short/failed write.
    pub fn write_all(&mut self, data: &[u8]) -> bool {
        // SAFETY: data owns len bytes for the duration of the call.
        let n = unsafe { tn_fs_write(self.handle, data.as_ptr(), data.len()) };
        n == data.len() as i32
    }
}

impl Drop for File {
    fn drop(&mut self) {
        // SAFETY: handle was validated on open and is closed at most once.
        unsafe { tn_fs_close(self.handle) };
    }
}

/// Zero-copy streaming copy (128 KB sequential buffer inside the core).
/// Returns bytes copied, or -1.
pub fn stream_copy(src: &str, dst: &str) -> i64 {
    // SAFETY: both slices are valid for their lengths for the call.
    unsafe { tn_fs_stream_copy(src.as_ptr(), src.len(), dst.as_ptr(), dst.len()) }
}

// ---------------------------------------------------------------------------
// server
// ---------------------------------------------------------------------------

const METHOD_CAP: usize = 16;
const PATH_CAP: usize = 2048;
const QUERY_CAP: usize = 1024;
const BODY_CAP: usize = 64 * 1024;

/// One parsed request from [`Client::recv_request`].
#[derive(Debug, Default)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub query: String,
    pub body: Vec<u8>,
}

/// A connected client. Closed on drop (after you respond).
pub struct Client {
    handle: i64,
}

impl Client {
    /// Read one request; `None` on a negative error code (bad request,
    /// closed connection, body too large).
    pub fn recv_request(&self) -> Option<Request> {
        let mut method = [0u8; METHOD_CAP];
        let mut path = [0u8; PATH_CAP];
        let mut query = [0u8; QUERY_CAP];
        let mut body = alloc::vec![0u8; BODY_CAP];
        // SAFETY: every buffer is exclusively owned and passed with its
        // real capacity; zig NUL-terminates the text fields on success.
        let rc = unsafe {
            tn_server_recv_request(
                self.handle,
                method.as_mut_ptr(),
                METHOD_CAP,
                path.as_mut_ptr(),
                PATH_CAP,
                query.as_mut_ptr(),
                QUERY_CAP,
                body.as_mut_ptr(),
                body.len(),
            )
        };
        if rc < 0 {
            return None;
        }
        body.truncate(rc as usize);
        Some(Request {
            method: cstr(&method),
            path: cstr(&path),
            query: cstr(&query),
            body,
        })
    }

    /// Respond with an explicit status and raw body.
    pub fn respond(&self, status: u32, body: &[u8]) -> i32 {
        // SAFETY: body owns its bytes for the call.
        unsafe { tn_server_respond(self.handle, status, body.as_ptr(), body.len()) }
    }

    /// Respond with a `Content-Type` as well.
    pub fn respond_typed(&self, status: u32, body: &[u8], content_type: &str) -> i32 {
        // SAFETY: both slices are valid for the call.
        unsafe {
            tn_server_respond_typed(
                self.handle,
                status,
                body.as_ptr(),
                body.len(),
                content_type.as_ptr(),
                content_type.len(),
            )
        }
    }

    /// Serve a file from `root` with MIME + traversal protection
    /// (`is_head` sends headers only).
    pub fn send_file(&self, root: &str, path: &str, is_head: bool) -> i32 {
        // SAFETY: both slices are valid for the call.
        unsafe {
            tn_server_send_file(
                self.handle,
                root.as_ptr(),
                root.len(),
                path.as_ptr(),
                path.len(),
                is_head,
            )
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        // SAFETY: handle comes from accept and is closed at most once.
        unsafe { tn_server_close(self.handle) };
    }
}

/// A listening socket. Closed on drop.
pub struct Server {
    handle: i64,
}

impl Server {
    pub fn listen(port: u32) -> Option<Server> {
        // SAFETY: plain syscall wrapper; negative means bind failure.
        let handle = unsafe { tn_server_listen(port) };
        if handle < 0 {
            None
        } else {
            Some(Server { handle })
        }
    }

    /// Block until one connection arrives; `None` if the listener died.
    pub fn accept(&self) -> Option<Client> {
        // SAFETY: handle is a live listener for the call.
        let handle = unsafe { tn_server_accept(self.handle) };
        if handle < 0 {
            None
        } else {
            Some(Client { handle })
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        // SAFETY: handle comes from listen and is closed at most once.
        unsafe { tn_server_close(self.handle) };
    }
}

/// Bytes up to the first NUL in a zig-terminated text field.
fn cstr(buf: &[u8]) -> String {
    let n = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..n]).into_owned()
}

// ---------------------------------------------------------------------------
// HTTP client
// ---------------------------------------------------------------------------

/// Status + body of one `tn_http_request` call.
pub struct HttpResponse {
    /// HTTP status when >= 100; a negative tiny-net error code otherwise.
    pub status: i32,
    /// Response body, truncated to the requested capacity.
    pub body: Vec<u8>,
    /// Full body length the server announced (may exceed `body.len()`).
    pub full_length: i32,
}

impl HttpResponse {
    pub fn truncated(&self) -> bool {
        self.full_length > self.body.len() as i32
    }

    /// Body as lossy UTF-8.
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

/// Reusable HTTP(S) client — one process-lifetime curl handle inside
/// tiny-net, so connections and DNS are reused across calls.
pub struct HttpClient {
    host: String,
    port: u32,
    https: bool,
    timeout_ms: u32,
}

impl HttpClient {
    pub fn new(host: &str, port: u32, https: bool, timeout_ms: u32) -> HttpClient {
        HttpClient {
            host: String::from(host),
            port,
            https,
            timeout_ms,
        }
    }

    /// One request. `headers` is a raw `Name: value\r\n` block (may be
    /// empty). No retries here — callers own that policy (see
    /// [`crate::remote`] for the production wrapper).
    pub fn request(
        &self,
        method: &str,
        path: &str,
        headers: &str,
        body: &[u8],
        out_cap: usize,
    ) -> HttpResponse {
        // curl reads CURLOPT_CUSTOMREQUEST as a C string: pad with a NUL
        // but report the exact length so zig's `eql(method, …)` checks
        // still see the bare method (same contract as tiny-net.js).
        let mut method_buf = Vec::with_capacity(method.len() + 1);
        method_buf.extend_from_slice(method.as_bytes());
        method_buf.push(0);
        let mut out = alloc::vec![0u8; out_cap];
        // SAFETY: every pointer is valid for its length; the out buffer is
        // exclusively owned for the duration of the call.
        let status = unsafe {
            tn_http_request(
                method_buf.as_ptr(),
                method.len(),
                self.https,
                self.host.as_ptr(),
                self.host.len(),
                self.port,
                path.as_ptr(),
                path.len(),
                headers.as_ptr(),
                headers.len(),
                body.as_ptr(),
                body.len(),
                self.timeout_ms,
                out.as_mut_ptr(),
                out.len(),
            )
        };
        if status < 100 {
            return HttpResponse {
                status,
                body: Vec::new(),
                full_length: 0,
            };
        }
        let full = unsafe { tn_http_last_body_len() };
        let n = if full < out_cap as i32 { full } else { out_cap as i32 };
        out.truncate(n.max(0) as usize);
        HttpResponse {
            status,
            body: out,
            full_length: full,
        }
    }

    pub fn get(&self, path: &str) -> HttpResponse {
        self.request("GET", path, "", &[], 64 * 1024)
    }

    pub fn head(&self, path: &str) -> HttpResponse {
        self.request("HEAD", path, "", &[], 1024)
    }

    pub fn post(&self, path: &str, body: &[u8], content_type: &str) -> HttpResponse {
        let headers = format!("Content-Type: {}\r\n", content_type);
        self.request("POST", path, &headers, body, 64 * 1024)
    }
}

// ---------------------------------------------------------------------------
// Tests — run in CI via `cargo test --features std-panic,remote --lib`
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::process;
    use std::thread;
    use std::time::Duration;

    fn tmp(name: &str) -> String {
        std::env::temp_dir()
            .join(format!("tinynet-{}-{}", process::id(), name))
            .to_string_lossy()
            .into_owned()
    }

    #[test]
    fn fs_roundtrip_and_stream_copy() {
        let a = tmp("a.ndjson");
        let b = tmp("b.ndjson");
        let _ = std::fs::remove_file(&a);
        let _ = std::fs::remove_file(&b);

        let mut w = File::open_write(&a).expect("open_write");
        assert!(w.write_all(b"{\"x\":1}\n"));
        drop(w);

        let mut r = File::open_read(&a).expect("open_read");
        assert_eq!(r.read(64), b"{\"x\":1}\n".to_vec());
        drop(r);

        assert!(File::open_read(&tmp("does-not-exist")).is_none());

        assert_eq!(stream_copy(&a, &b), 8);
        let mut copied = File::open_read(&b).expect("copy dst");
        assert_eq!(copied.read(64), b"{\"x\":1}\n".to_vec());

        let _ = std::fs::remove_file(&a);
        let _ = std::fs::remove_file(&b);
    }

    #[test]
    fn server_and_http_client_roundtrip() {
        let port = 18_900 + (process::id() % 500) as u32;
        let server_thread = thread::spawn(move || {
            let server = Server::listen(port).expect("listen");
            let client = server.accept().expect("accept");
            let req = client.recv_request().expect("recv");
            assert_eq!(req.method, "GET");
            assert_eq!(req.path, "/ping");
            assert!(req.query.is_empty(), "query={:?}", req.query);
            let _ = client.respond_typed(200, b"pong\n", "text/plain; charset=utf-8");
            // client + server close on drop
        });

        let http = HttpClient::new("127.0.0.1", port, false, 3_000);
        let mut res = HttpResponse {
            status: 0,
            body: Vec::new(),
            full_length: 0,
        };
        // The listener may come up a beat after we start; retry briefly.
        for _ in 0..100 {
            res = http.get("/ping");
            if res.status == 200 {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(res.status, 200, "http status");
        assert_eq!(res.text(), "pong\n");
        assert!(!res.truncated());

        server_thread.join().expect("server thread");
    }
}
