//! The in-process libcurl client.
//!
//! The transport that shells out to `curl` works, and it costs a
//! process per request: the measurement in
//! [`http-benchmark.md`](../../../http-benchmark.md) puts it at 8.3 ms
//! over TLS where the same request through the library, in the same
//! process, is 82 µs. Most of that is the fork and the exec, and none
//! of it is the request.
//!
//! So the library is called directly. The declarations are written here
//! rather than generated, because only the easy interface is needed and
//! that interface has not changed in twenty years; and because the
//! machine that builds this may not have the development headers, only
//! the runtime library that `curl` itself depends on.
//!
//! The connection is kept between requests: the easy handle carries the
//! connection cache, so a handle that is used again reuses the socket.
//!
//! The certificate is verified, the way the child process verifies it:
//! the same environment variables are read, so an operator who points
//! `CURL_CA_BUNDLE` at a bundle gets the same answer from both.

use std::ffi::{c_char, c_long, c_void, CStr, CString};
use std::ptr;
use std::sync::{Mutex, Once};

use super::{ApiResult, HttpClient, HttpRequest, HttpResponse};
use crate::http::ApiError;

// The library is a shared library on the machine. There is no such
// thing in a WebAssembly module, so the build that has no operating
// system must not ask for this.
#[cfg(all(feature = "transport-curl", not(feature = "native")))]
compile_error!("the in-process libcurl transport needs an operating system");

type Handle = *mut c_void;

/// A handle to an easy interface.
///
/// The library's handle is not a Rust type that can be moved between
/// threads, but nothing in it is tied to the thread that made it: a
/// handle is taken out of the pool, used, and put back, and only one
/// thread has it at a time.
#[derive(Debug)]
struct RawHandle(Handle);

unsafe impl Send for RawHandle {}

// The option numbers, from the curl interface. They are part of the
// library's contract: the numbering is fixed, and has been for twenty
// years.
//
// They are written out rather than taken from a header, because the
// machine that builds this may have the runtime library and not the
// development package. That makes the numbers load-bearing: a wrong
// number is not a compile error but a misconfigured library, and
// `CURLOPT_SSL_VERIFYSTATUS` at 232 — OCSP stapling, which fails when
// the server does not staple — is what a wrong number looks like.
const CURLOPT_WRITEDATA: c_long = 10001;
const CURLOPT_URL: c_long = 10002;
const CURLOPT_CAINFO: c_long = 10065;
const CURLOPT_HTTPHEADER: c_long = 10023;
const CURLOPT_POSTFIELDS: c_long = 10015;
const CURLOPT_POSTFIELDSIZE: c_long = 60;
const CURLOPT_HEADERDATA: c_long = 10029;
const CURLOPT_USERAGENT: c_long = 10018;
const CURLOPT_CUSTOMREQUEST: c_long = 10036;
const CURLOPT_SSL_VERIFYPEER: c_long = 64;
const CURLOPT_SSL_VERIFYHOST: c_long = 81;
const CURLOPT_TIMEOUT_MS: c_long = 155;
const CURLOPT_CONNECTTIMEOUT_MS: c_long = 156;
const CURLOPT_NOSIGNAL: c_long = 99;
const CURLOPT_HTTPGET: c_long = 80;
const CURLOPT_WRITEFUNCTION: c_long = 20011;
const CURLOPT_HEADERFUNCTION: c_long = 20079;
const CURLINFO_RESPONSE_CODE: c_long = 0x200000 + 2;

const CURL_GLOBAL_ALL: c_long = 3;

#[allow(improper_ctypes)]
extern "C" {
    fn curl_global_init(flags: c_long) -> c_long;
    fn curl_easy_init() -> Handle;
    fn curl_easy_setopt(handle: Handle, option: c_long, ...) -> c_long;
    fn curl_easy_perform(handle: Handle) -> c_long;
    fn curl_easy_cleanup(handle: Handle);
    fn curl_easy_getinfo(handle: Handle, info: c_long, ...) -> c_long;
    fn curl_easy_strerror(code: c_long) -> *const c_char;
    fn curl_slist_append(list: *mut c_void, line: *const c_char) -> *mut c_void;
    fn curl_slist_free_all(list: *mut c_void);
}

/// Called once, before any handle is made.
fn global_init() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        curl_global_init(CURL_GLOBAL_ALL);
    });
}

/// Where the reply's body is written.
extern "C" fn write_body(
    pointer: *mut c_char,
    size: usize,
    count: usize,
    userdata: *mut c_void,
) -> usize {
    let total = size * count;
    if userdata.is_null() || pointer.is_null() {
        return total;
    }
    let buffer = unsafe { &mut *(userdata as *mut Vec<u8>) };
    let bytes = unsafe { std::slice::from_raw_parts(pointer as *const u8, total) };
    buffer.extend_from_slice(bytes);
    total
}

/// Where the reply's headers are written.
extern "C" fn write_head(
    pointer: *mut c_char,
    size: usize,
    count: usize,
    userdata: *mut c_void,
) -> usize {
    let total = size * count;
    if userdata.is_null() || pointer.is_null() {
        return total;
    }
    let buffer = unsafe { &mut *(userdata as *mut Vec<u8>) };
    let bytes = unsafe { std::slice::from_raw_parts(pointer as *const u8, total) };
    buffer.extend_from_slice(bytes);
    total
}

/// One easy handle, and the buffers its callbacks write into.
#[derive(Debug)]
struct Session {
    handle: RawHandle,
    body: Vec<u8>,
    head: Vec<u8>,
}

impl Session {
    /// A handle that verifies the server's certificate.
    fn new() -> ApiResult<Session> {
        global_init();
        let handle = unsafe { curl_easy_init() };
        if handle.is_null() {
            return Err(ApiError::internal(
                "libcurl would not make a handle".to_string(),
            ));
        }
        unsafe {
            curl_easy_setopt(handle, CURLOPT_TIMEOUT_MS, 20_000 as c_long);
            curl_easy_setopt(handle, CURLOPT_CONNECTTIMEOUT_MS, 10_000 as c_long);
            // The library must not install a signal handler: this crate
            // runs inside a server that has its own.
            curl_easy_setopt(handle, CURLOPT_NOSIGNAL, 1 as c_long);
            curl_easy_setopt(handle, CURLOPT_SSL_VERIFYPEER, 1 as c_long);
            curl_easy_setopt(handle, CURLOPT_SSL_VERIFYHOST, 1 as c_long);
            curl_easy_setopt(
                handle,
                CURLOPT_USERAGENT,
                c"nanobase".as_ptr() as *const c_char,
            );
            // The authority is named explicitly. The child process finds
            // it through the environment; the library is told, so that
            // both clients verify the server the same way.
            for name in ["CURL_CA_BUNDLE", "SSL_CERT_FILE"] {
                if let Ok(path) = std::env::var(name) {
                    if let Ok(path) = CString::new(path) {
                        curl_easy_setopt(handle, CURLOPT_CAINFO, path.as_ptr());
                        break;
                    }
                }
            }
        }
        Ok(Session {
            handle: RawHandle(handle),
            body: Vec::new(),
            head: Vec::new(),
        })
    }

    /// Makes one request, and reads the reply.
    fn perform(&mut self, request: &HttpRequest) -> ApiResult<HttpResponse> {
        let url = CString::new(request.url.as_str()).map_err(|_| ApiError::internal("bad url"))?;
        let method =
            CString::new(request.method.as_str()).map_err(|_| ApiError::internal("bad method"))?;
        self.body.clear();
        self.head.clear();

        // The headers of the request, as a list the library reads.
        let mut list: *mut c_void = ptr::null_mut();
        for (name, value) in &request.headers {
            let line = format!("{name}: {value}");
            let line = CString::new(line).map_err(|_| ApiError::internal("bad header"))?;
            list = unsafe { curl_slist_append(list, line.as_ptr()) };
        }

        let code = unsafe {
            curl_easy_setopt(self.handle.0, CURLOPT_URL, url.as_ptr());
            // Reset the request first: the handle may have carried a
            // body, or a method, from the request before this one.
            curl_easy_setopt(self.handle.0, CURLOPT_HTTPGET, 1 as c_long);
            curl_easy_setopt(self.handle.0, CURLOPT_CUSTOMREQUEST, method.as_ptr());
            curl_easy_setopt(self.handle.0, CURLOPT_HTTPHEADER, list);
            curl_easy_setopt(
                self.handle.0,
                CURLOPT_WRITEFUNCTION,
                write_body as extern "C" fn(*mut c_char, usize, usize, *mut c_void) -> usize,
            );
            curl_easy_setopt(
                self.handle.0,
                CURLOPT_WRITEDATA,
                &mut self.body as *mut Vec<u8> as *mut c_void,
            );
            curl_easy_setopt(
                self.handle.0,
                CURLOPT_HEADERFUNCTION,
                write_head as extern "C" fn(*mut c_char, usize, usize, *mut c_void) -> usize,
            );
            curl_easy_setopt(
                self.handle.0,
                CURLOPT_HEADERDATA,
                &mut self.head as *mut Vec<u8> as *mut c_void,
            );
            if !request.body.is_empty() {
                curl_easy_setopt(
                    self.handle.0,
                    CURLOPT_POSTFIELDS,
                    request.body.as_ptr() as *const c_char,
                );
                curl_easy_setopt(
                    self.handle.0,
                    CURLOPT_POSTFIELDSIZE,
                    request.body.len() as c_long,
                );
            }
            curl_easy_perform(self.handle.0)
        };
        if !list.is_null() {
            unsafe { curl_slist_free_all(list) };
        }
        if code != 0 {
            let message = unsafe { CStr::from_ptr(curl_easy_strerror(code)) }
                .to_string_lossy()
                .to_string();
            return Err(ApiError::internal(format!("curl failed: {message}")));
        }
        let mut status: c_long = 0;
        unsafe {
            curl_easy_getinfo(
                self.handle.0,
                CURLINFO_RESPONSE_CODE,
                &mut status as *mut c_long,
            );
        }
        let headers = parse_head(&self.head);
        Ok(HttpResponse {
            status: status as u16,
            body: self.body.clone(),
            headers,
        })
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        unsafe {
            curl_easy_cleanup(self.handle.0);
        }
    }
}

/// The headers of the reply.
///
/// The library writes the status line and the headers of every block it
/// read, so a reply that came after an interim one is the last block.
fn parse_head(raw: &[u8]) -> Vec<(String, String)> {
    let text = String::from_utf8_lossy(raw);
    let mut headers = Vec::new();
    for block in text.split("\r\n\r\n").filter(|b| !b.trim().is_empty()) {
        headers.clear();
        for line in block.split("\r\n").skip(1) {
            if let Some((name, value)) = line.split_once(':') {
                headers.push((name.trim().to_string(), value.trim().to_string()));
            }
        }
    }
    headers
}

/// An `HttpClient` that speaks through libcurl, in this process.
///
/// The connection is kept between requests, so a client that is used
/// again reuses the socket it opened.
#[derive(Debug)]
pub struct CurlFfiHttpClient {
    sessions: Mutex<Vec<Session>>,
}

impl CurlFfiHttpClient {
    /// A client with no handles yet.
    pub fn new() -> CurlFfiHttpClient {
        CurlFfiHttpClient {
            sessions: Mutex::new(Vec::new()),
        }
    }

    /// Takes a handle out of the pool, if there is one.
    fn take(&self) -> Option<Session> {
        self.sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pop()
    }

    /// Puts a handle back, so that the next request can use it.
    fn give(&self, session: Session) {
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        if sessions.len() < 8 {
            sessions.push(session);
        }
    }
}

impl Default for CurlFfiHttpClient {
    fn default() -> CurlFfiHttpClient {
        CurlFfiHttpClient::new()
    }
}

impl HttpClient for CurlFfiHttpClient {
    fn request(&self, request: &HttpRequest) -> ApiResult<HttpResponse> {
        let mut session = match self.take() {
            Some(session) => session,
            None => Session::new()?,
        };
        let reply = session.perform(request);
        // A handle that failed is not kept: it may be in a state the
        // library does not recover from.
        if reply.is_ok() {
            self.give(session);
        }
        reply
    }
}
