//! The in-process libcurl backend.
//!
//! This is the shape `nyquest-backend-curl` has, measured without the
//! facade: the same shared library, called the same way, but without a
//! process-global registration deciding which one it is.
//!
//! The declarations are written here rather than generated, because the
//! only thing needed from libcurl is the easy interface, and that
//! interface has not changed in twenty years. The library itself brings
//! the TLS, which is the point: this client speaks `https://` with no
//! extra dependency of its own.

use std::ffi::{c_char, c_long, c_void, CStr, CString};
use std::sync::Once;

use super::{Backend, Reply};

type Handle = *mut c_void;

const CURLOPT_URL: c_long = 10002;
const CURLOPT_WRITEFUNCTION: c_long = 20011;
const CURLOPT_WRITEDATA: c_long = 10001;
const CURLOPT_HTTPGET: c_long = 80;
const CURLOPT_TIMEOUT_MS: c_long = 155;
const CURLOPT_CONNECTTIMEOUT_MS: c_long = 156;
const CURLOPT_NOSIGNAL: c_long = 99;
const CURLOPT_FOLLOWLOCATION: c_long = 52;
const CURLOPT_SSL_VERIFYPEER: c_long = 64;
const CURLOPT_SSL_VERIFYHOST: c_long = 81;
const CURLOPT_TCP_KEEPALIVE: c_long = 213;
const CURLOPT_MAXCONNECTS: c_long = 16;
const CURLOPT_CAINFO: c_long = 10065;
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
    fn curl_version() -> *const c_char;
}

/// The version of the library that was linked.
pub fn version() -> String {
    unsafe { CStr::from_ptr(curl_version()).to_string_lossy().to_string() }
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

/// A client that keeps its connection between requests.
pub struct Client {
    handle: Handle,
    body: Vec<u8>,
}

impl Client {
    /// A client that verifies the certificate of the server it talks to.
    pub fn new() -> Result<Client, String> {
        Client::with_verification(true)
    }

    /// A client that accepts any certificate. Only for a test server
    /// with a certificate this process made.
    pub fn insecure() -> Result<Client, String> {
        Client::with_verification(false)
    }

    fn with_verification(verify: bool) -> Result<Client, String> {
        global_init();
        let handle = unsafe { curl_easy_init() };
        if handle.is_null() {
            return Err("libcurl would not make a handle".to_string());
        }
        let body = Vec::new();
        unsafe {
            curl_easy_setopt(
                handle,
                CURLOPT_WRITEFUNCTION,
                write_body as extern "C" fn(*mut c_char, usize, usize, *mut c_void) -> usize,
            );
            curl_easy_setopt(handle, CURLOPT_HTTPGET, 1 as c_long);
            curl_easy_setopt(handle, CURLOPT_TIMEOUT_MS, 20_000 as c_long);
            curl_easy_setopt(handle, CURLOPT_CONNECTTIMEOUT_MS, 10_000 as c_long);
            curl_easy_setopt(handle, CURLOPT_NOSIGNAL, 1 as c_long);
            curl_easy_setopt(handle, CURLOPT_FOLLOWLOCATION, 1 as c_long);
            curl_easy_setopt(handle, CURLOPT_TCP_KEEPALIVE, 1 as c_long);
            curl_easy_setopt(handle, CURLOPT_MAXCONNECTS, 8 as c_long);
            curl_easy_setopt(handle, CURLOPT_SSL_VERIFYPEER, verify as c_long);
            curl_easy_setopt(handle, CURLOPT_SSL_VERIFYHOST, verify as c_long);
            // The authority is named explicitly. The child process finds
            // it through the environment; the library is told, so that
            // both clients verify the server the same way.
            if let Ok(bundle) = std::env::var("CURL_CA_BUNDLE") {
                if let Ok(path) = CString::new(bundle) {
                    curl_easy_setopt(handle, CURLOPT_CAINFO, path.as_ptr());
                }
            }
        }
        Ok(Client { handle, body })
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        unsafe {
            curl_easy_cleanup(self.handle);
        }
    }
}

impl Backend for Client {
    fn name(&self) -> &str {
        "libcurl in-process (nyquest-backend-curl shape)"
    }

    fn has_tls(&self) -> bool {
        true
    }

    fn get(&mut self, url: &str) -> Result<Reply, String> {
        let url = CString::new(url).map_err(|_| "a URL with a zero byte in it".to_string())?;
        self.body.clear();
        unsafe {
            // The pointer to the buffer is set before every request:
            // the client is moved into the box it is measured in, so a
            // pointer set when the handle was made would point at the
            // place the buffer used to be.
            curl_easy_setopt(
                self.handle,
                CURLOPT_WRITEDATA,
                &mut self.body as *mut Vec<u8> as *mut c_void,
            );
            curl_easy_setopt(self.handle, CURLOPT_URL, url.as_ptr());
            let code = curl_easy_perform(self.handle);
            if code != 0 {
                let message = CStr::from_ptr(curl_easy_strerror(code))
                    .to_string_lossy()
                    .to_string();
                return Err(format!("curl: {message}"));
            }
            let mut status: c_long = 0;
            curl_easy_getinfo(
                self.handle,
                CURLINFO_RESPONSE_CODE,
                &mut status as *mut c_long,
            );
            Ok(Reply {
                status: status as u16,
                body: self.body.clone(),
            })
        }
    }
}
