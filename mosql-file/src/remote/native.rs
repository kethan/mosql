//! Native HTTP transport for `--target` remote mode.
//!
//! Ported from `tiny-net/src/tiny_net.zig`'s `httpRequest` — the same
//! three per-platform backends, now plain Rust FFI, so the `remote`
//! feature no longer links the zig object (zig stays for the Node/Bun
//! binding, `tiny-net/tiny-net.js`):
//!
//! * **Linux**   — system libcurl (machine TLS via OpenSSL & friends);
//!                 one process-lifetime easy handle, `curl_easy_reset`
//!                 between calls keeps the connection + DNS caches
//! * **macOS**   — CFNetwork (`CFHTTPMessage` + `CFReadStream`)
//! * **Windows** — WinHTTP
//!
//! Contract (identical to the old `tn_http_request`): returns `>= 100`
//! for an HTTP status, or `-1` init failure, `-2` url too long, `-3`
//! network failure, `-4` status unreadable, `-5` no status, `-6` busy.
//! The body (up to `out.len()`) lands in `out`; the true full length
//! comes back alongside, which is how [`crate::remote`] grows and retries
//! a too-small buffer. Callers are sequential by contract — the busy flag
//! turns a concurrent second caller into `-6` instead of racing shared
//! state.

use alloc::string::{String, ToString};

/// Run one request. See the module docs for the return contract.
pub fn request(
    method: &str,
    https: bool,
    host: &str,
    port: u32,
    path: &str,
    headers: &str,
    body: &[u8],
    timeout_ms: u32,
    out: &mut [u8],
) -> (i32, usize) {
    #[cfg(target_os = "linux")]
    return curl::request(method, https, host, port, path, headers, body, timeout_ms, out);
    #[cfg(target_os = "macos")]
    return mac::request(method, https, host, port, path, headers, body, timeout_ms, out);
    #[cfg(target_os = "windows")]
    return win::request(method, https, host, port, path, headers, body, timeout_ms, out);
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    return (-1, 0);
}

/// `scheme://host[:port]path` — shared by the curl and CFNetwork
/// backends; mirrors the zig URL builder, including the 2048-byte cap.
fn build_url(https: bool, host: &str, port: u32, path: &str) -> Result<String, ()> {
    let mut url = String::with_capacity(host.len() + path.len() + 16);
    url.push_str(if https { "https://" } else { "http://" });
    url.push_str(host);
    let default_port = if https { 443 } else { 80 };
    if port != default_port {
        url.push(':');
        url.push_str(&port.to_string());
    }
    if !path.is_empty() {
        url.push_str(path);
    } else {
        url.push('/');
    }
    // zig: `n + 1 > url.len()` against a 2048-byte buffer → -2
    if url.len() + 1 > 2048 {
        return Err(());
    }
    Ok(url)
}

// ---------------------------------------------------------------------------
// Linux: system libcurl
// ---------------------------------------------------------------------------

#[cfg(target_os = "linux")]
mod curl {
    use super::build_url;
    use alloc::vec::Vec;
    use core::ffi::{c_char, c_int, c_long, c_void};
    use core::ptr;
    use core::sync::atomic::{AtomicBool, AtomicPtr, Ordering};

    extern "C" {
        fn curl_easy_init() -> *mut c_void;
        fn curl_easy_setopt(h: *mut c_void, opt: c_int, ...) -> c_int;
        fn curl_easy_perform(h: *mut c_void) -> c_int;
        fn curl_easy_getinfo(h: *mut c_void, info: c_int, ...) -> c_int;
        fn curl_easy_reset(h: *mut c_void);
        fn curl_slist_append(list: *mut c_void, s: *const c_char) -> *mut c_void;
        fn curl_slist_free_all(list: *mut c_void);
    }

    const CURLE_OK: c_int = 0;
    const CURLOPT_URL: c_int = 10002;
    const CURLOPT_CUSTOMREQUEST: c_int = 10036;
    const CURLOPT_HTTPHEADER: c_int = 10023;
    const CURLOPT_POSTFIELDS: c_int = 10015;
    const CURLOPT_POSTFIELDSIZE: c_int = 60;
    const CURLOPT_WRITEFUNCTION: c_int = 20011;
    const CURLOPT_WRITEDATA: c_int = 10001;
    const CURLOPT_TIMEOUT_MS: c_int = 13;
    const CURLOPT_NOSIGNAL: c_int = 99;
    const CURLOPT_NOBODY: c_int = 44;
    const CURLOPT_FOLLOWLOCATION: c_int = 52;
    const CURLOPT_PATH_AS_IS: c_int = 234;
    const CURLINFO_RESPONSE_CODE: c_int = 0x200002;

    // One easy handle for the process: curl_easy_reset clears the options
    // but keeps the connection and DNS caches, so a repeat request to a
    // live host skips the TCP(+TLS) handshake. The flag turns a
    // concurrent second caller into -6 instead of racing the handle.
    static HANDLE: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
    static BUSY: AtomicBool = AtomicBool::new(false);

    struct BusyGuard;
    impl Drop for BusyGuard {
        fn drop(&mut self) {
            BUSY.store(false, Ordering::Release);
        }
    }

    struct SlistGuard(*mut c_void);
    impl Drop for SlistGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: owned list, freed exactly once.
                unsafe { curl_slist_free_all(self.0) };
            }
        }
    }

    struct WriteCtx {
        out: *mut u8,
        cap: usize,
        total: usize,
    }

    // size_t write_callback(char*, size_t, size_t, void*) — counts every
    // byte (the total is the "full length" even past the cap) but only
    // copies while there is room, exactly like zig's curlWriteFn.
    extern "C" fn write_fn(
        ptr_: *mut c_char,
        size: usize,
        nmemb: usize,
        userdata: *mut c_void,
    ) -> usize {
        let total_in = size * nmemb;
        if userdata.is_null() {
            return total_in;
        }
        // SAFETY: userdata is the WriteCtx we handed out, alive for the
        // duration of curl_easy_perform.
        let ctx = unsafe { &mut *(userdata as *mut WriteCtx) };
        let bytes = unsafe { core::slice::from_raw_parts(ptr_ as *const u8, total_in) };
        for &b in bytes {
            if ctx.total < ctx.cap {
                // SAFETY: total < cap <= allocation size.
                unsafe { *ctx.out.add(ctx.total) = b };
            }
            ctx.total += 1;
        }
        total_in
    }

    fn cstring_trunc(s: &str) -> Vec<u8> {
        // Bytes up to the first NUL, plus the terminator — curl reads C
        // strings, so an interior NUL truncates (same as the zig port).
        let end = s.as_bytes().iter().position(|&b| b == 0).unwrap_or(s.len());
        let mut v = Vec::with_capacity(end + 1);
        v.extend_from_slice(&s.as_bytes()[..end]);
        v.push(0);
        v
    }

    pub(super) fn request(
        method: &str,
        https: bool,
        host: &str,
        port: u32,
        path: &str,
        headers: &str,
        body: &[u8],
        timeout_ms: u32,
        out: &mut [u8],
    ) -> (i32, usize) {
        if BUSY.swap(true, Ordering::AcqRel) {
            return (-6, 0);
        }
        let _busy = BusyGuard;

        let url = match build_url(https, host, port, path) {
            Ok(u) => u,
            Err(()) => return (-2, 0),
        };
        let c_url = cstring_trunc(&url);
        let c_method = cstring_trunc(method);

        // One process-lifetime handle, reset between calls.
        let h = HANDLE.load(Ordering::Acquire);
        let h = if !h.is_null() {
            // SAFETY: live handle owned by this process.
            unsafe { curl_easy_reset(h) };
            h
        } else {
            // SAFETY: plain constructor.
            let init = unsafe { curl_easy_init() };
            if init.is_null() {
                return (-1, 0);
            }
            HANDLE.store(init, Ordering::Release);
            init
        };

        // Split caller headers on \r?\n into an slist (skip empty lines);
        // zig capped each line at 1023 bytes and dropped longer ones.
        let mut list: *mut c_void = ptr::null_mut();
        let mut owned: Vec<Vec<u8>> = Vec::new();
        for line in headers.split('\n') {
            let line = line.strip_suffix('\r').unwrap_or(line);
            if line.is_empty() || line.len() + 1 > 1024 {
                continue;
            }
            let c_line = cstring_trunc(line);
            // SAFETY: c_line is NUL-terminated and outlives the append
            // (curl copies the string into the list node).
            list = unsafe { curl_slist_append(list, c_line.as_ptr() as *const c_char) };
            owned.push(c_line);
        }
        let _list = SlistGuard(list);
        let _owned = owned; // keep the bytes alive until after perform

        let mut wctx = WriteCtx {
            out: out.as_mut_ptr(),
            cap: out.len(),
            total: 0,
        };

        // SAFETY: h is a live easy handle; each option's value type
        // matches what curl expects (pointers, longs, the callback).
        unsafe {
            curl_easy_setopt(h, CURLOPT_URL, c_url.as_ptr() as *const c_char);
            curl_easy_setopt(h, CURLOPT_CUSTOMREQUEST, c_method.as_ptr() as *const c_char);
            curl_easy_setopt(h, CURLOPT_HTTPHEADER, list);
            curl_easy_setopt(
                h,
                CURLOPT_WRITEFUNCTION,
                write_fn as extern "C" fn(*mut c_char, usize, usize, *mut c_void) -> usize,
            );
            curl_easy_setopt(h, CURLOPT_WRITEDATA, &mut wctx as *mut WriteCtx as *mut c_void);
            curl_easy_setopt(h, CURLOPT_TIMEOUT_MS, timeout_ms as c_long);
            curl_easy_setopt(h, CURLOPT_NOSIGNAL, 1 as c_long);
            curl_easy_setopt(h, CURLOPT_FOLLOWLOCATION, 1 as c_long);
            curl_easy_setopt(h, CURLOPT_PATH_AS_IS, 1 as c_long);
            if method == "HEAD" {
                curl_easy_setopt(h, CURLOPT_NOBODY, 1 as c_long);
            }
            if !body.is_empty() || method == "POST" || method == "PUT" || method == "PATCH" {
                curl_easy_setopt(h, CURLOPT_POSTFIELDS, body.as_ptr() as *const c_char);
                curl_easy_setopt(h, CURLOPT_POSTFIELDSIZE, body.len() as c_long);
            }
            if curl_easy_perform(h) != CURLE_OK {
                return (-3, 0);
            }
            let mut status: c_long = 0;
            if curl_easy_getinfo(h, CURLINFO_RESPONSE_CODE, &mut status as *mut c_long) != CURLE_OK
            {
                return (-4, 0);
            }
            if status < 100 {
                return (-5, wctx.total);
            }
            (status as i32, wctx.total)
        }
    }
}

// ---------------------------------------------------------------------------
// macOS: CoreFoundation + CFNetwork
// ---------------------------------------------------------------------------

#[cfg(target_os = "macos")]
mod mac {
    use super::build_url;
    use alloc::vec::Vec;
    use core::ffi::{c_char, c_void};
    use core::ptr;

    extern "C" {
        fn CFAllocatorGetDefault() -> *mut c_void;
        fn CFStringCreateWithBytes(
            alloc: *mut c_void,
            bytes: *const u8,
            count: isize,
            encoding: u32,
            is_ext: u8,
        ) -> *mut c_void;
        fn CFStringCreateWithCString(
            alloc: *mut c_void,
            cstr: *const c_char,
            encoding: u32,
        ) -> *mut c_void;
        fn CFURLCreateWithString(
            alloc: *mut c_void,
            string: *mut c_void,
            base: *mut c_void,
        ) -> *mut c_void;
        fn CFDataCreate(alloc: *mut c_void, bytes: *const u8, count: isize) -> *mut c_void;
        fn CFHTTPMessageCreateRequest(
            alloc: *mut c_void,
            method: *mut c_void,
            url: *mut c_void,
            version: *mut c_void,
        ) -> *mut c_void;
        fn CFHTTPMessageSetBody(msg: *mut c_void, body: *mut c_void);
        fn CFHTTPMessageSetHeaderFieldValue(msg: *mut c_void, name: *mut c_void, value: *mut c_void);
        fn CFReadStreamCreateForHTTPRequest(alloc: *mut c_void, req: *mut c_void) -> *mut c_void;
        fn CFReadStreamOpen(stream: *mut c_void) -> u8;
        fn CFReadStreamRead(stream: *mut c_void, buf: *mut u8, len: isize) -> isize;
        fn CFReadStreamGetStatus(stream: *mut c_void) -> i32;
        fn CFReadStreamClose(stream: *mut c_void);
        fn CFHTTPMessageCreateEmpty(alloc: *mut c_void, is_request: u8) -> *mut c_void;
        fn CFHTTPMessageAppendBytes(msg: *mut c_void, bytes: *const u8, len: isize) -> u8;
        fn CFHTTPMessageIsHeaderComplete(msg: *mut c_void) -> u8;
        fn CFHTTPMessageGetResponseStatusCode(msg: *mut c_void) -> isize;
        fn CFRelease(obj: *mut c_void);
    }

    const K_UTF8: u32 = 0x0800_0100;
    const K_ASCII: u32 = 0x0600;

    /// Releases one CF object on drop — the Rust form of zig's `defer`.
    struct Cf(*mut c_void);
    impl Drop for Cf {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: owned reference from a Create rule.
                unsafe { CFRelease(self.0) };
            }
        }
    }

    fn cf_str(s: &[u8]) -> Option<Cf> {
        // SAFETY: bytes are valid for count; Create rule gives us a ref.
        let p = unsafe {
            CFStringCreateWithBytes(
                CFAllocatorGetDefault(),
                s.as_ptr(),
                s.len() as isize,
                K_UTF8,
                0,
            )
        };
        if p.is_null() {
            None
        } else {
            Some(Cf(p))
        }
    }

    pub(super) fn request(
        method: &str,
        https: bool,
        host: &str,
        port: u32,
        path: &str,
        headers: &str,
        body: &[u8],
        timeout_ms: u32,
        out: &mut [u8],
    ) -> (i32, usize) {
        let _ = timeout_ms; // set via stream property in a future revision (as in zig)

        let url = match build_url(https, host, port, path) {
            Ok(u) => u,
            Err(()) => return (-2, 0),
        };
        let url_s = match cf_str(url.as_bytes()) {
            Some(s) => s,
            None => return (-1, 0),
        };
        let ver_s = match cf_str(b"HTTP/1.1") {
            Some(s) => s,
            None => return (-1, 0),
        };

        // Verb as an ASCII C string (zig used a NUL-terminated stack buf).
        let mut verb_buf: Vec<u8> = method.as_bytes().to_vec();
        verb_buf.push(0);
        // SAFETY: NUL-terminated ASCII.
        let verb_s = unsafe {
            CFStringCreateWithCString(ptr::null_mut(), verb_buf.as_ptr() as *const c_char, K_ASCII)
        };
        if verb_s.is_null() {
            return (-1, 0);
        }
        let verb_s = Cf(verb_s);

        // SAFETY: all inputs are live CF objects.
        let req = unsafe {
            CFHTTPMessageCreateRequest(
                CFAllocatorGetDefault(),
                verb_s.0,
                url_s.0,
                ver_s.0,
            )
        };
        if req.is_null() {
            return (-1, 0);
        }
        let req = Cf(req);

        if !body.is_empty() {
            // SAFETY: body bytes valid for count.
            let data = unsafe { CFDataCreate(ptr::null_mut(), body.as_ptr(), body.len() as isize) };
            if data.is_null() {
                return (-1, 0);
            }
            let data = Cf(data);
            unsafe { CFHTTPMessageSetBody(req.0, data.0) };
        }

        // Split headers on \r?\n and set each `Name: value` field.
        for line in headers.split('\n') {
            let line = line.strip_suffix('\r').unwrap_or(line);
            if line.is_empty() {
                continue;
            }
            let colon = match line.find(':') {
                Some(c) if c > 0 => c,
                _ => continue,
            };
            let k = match cf_str(&line.as_bytes()[..colon]) {
                Some(s) => s,
                None => return (-1, 0),
            };
            let value_start = line[colon + 1..]
                .find(|c: char| c != ' ' && c != '\t')
                .map(|i| colon + 1 + i)
                .unwrap_or(line.len());
            let v = match cf_str(&line.as_bytes()[value_start..]) {
                Some(s) => s,
                None => return (-1, 0),
            };
            unsafe { CFHTTPMessageSetHeaderFieldValue(req.0, k.0, v.0) };
        }

        // SAFETY: request is live.
        let stream = unsafe { CFReadStreamCreateForHTTPRequest(CFAllocatorGetDefault(), req.0) };
        if stream.is_null() {
            return (-1, 0);
        }
        let stream = Cf(stream);
        if unsafe { CFReadStreamOpen(stream.0) } == 0 {
            return (-1, 0);
        }

        // SAFETY: stream is open.
        let resp = unsafe { CFHTTPMessageCreateEmpty(ptr::null_mut(), 0) };
        if resp.is_null() {
            return (-1, 0);
        }
        let resp = Cf(resp);

        let mut chunk = [0u8; 16 * 1024];
        let mut total: usize = 0;
        loop {
            // SAFETY: chunk is writable for its length.
            let got = unsafe { CFReadStreamRead(stream.0, chunk.as_mut_ptr(), chunk.len() as isize) };
            if got <= 0 {
                break;
            }
            let got = got as usize;
            unsafe {
                CFHTTPMessageAppendBytes(resp.0, chunk.as_ptr(), got as isize);
            }
            for &b in &chunk[..got] {
                if total < out.len() {
                    out[total] = b;
                }
                total += 1;
            }
            let head_done = unsafe { CFHTTPMessageIsHeaderComplete(resp.0) } != 0;
            let at_end = unsafe { CFReadStreamGetStatus(stream.0) } == 0;
            if head_done && at_end {
                break;
            }
        }
        unsafe { CFReadStreamClose(stream.0) };

        // SAFETY: resp is live.
        let status = unsafe { CFHTTPMessageGetResponseStatusCode(resp.0) };
        if status < 100 {
            return (-5, total);
        }
        (status as i32, total)
    }
}

// ---------------------------------------------------------------------------
// Windows: WinHTTP (UTF-16 strings)
// ---------------------------------------------------------------------------

#[cfg(target_os = "windows")]
mod win {
    use alloc::vec::Vec;
    use core::ffi::c_void;
    use core::ptr;
    use core::sync::atomic::{AtomicBool, Ordering};

    extern "system" {
        fn WSAStartup(version: u16, data: *mut u8) -> i32;
        fn WinHttpOpen(
            agent: *const u16,
            access: u32,
            proxy: *const u16,
            proxy_bypass: *const u16,
            flags: u32,
        ) -> *mut c_void;
        fn WinHttpSetTimeouts(
            h: *mut c_void,
            resolve: i32,
            connect: i32,
            send: i32,
            receive: i32,
        ) -> i32;
        fn WinHttpConnect(
            session: *mut c_void,
            host: *const u16,
            port: u16,
            reserved: u32,
        ) -> *mut c_void;
        fn WinHttpOpenRequest(
            conn: *mut c_void,
            verb: *const u16,
            path: *const u16,
            version: *const u16,
            referrer: *const u16,
            accept_types: *const *const u16,
            flags: u32,
        ) -> *mut c_void;
        fn WinHttpSendRequest(
            req: *mut c_void,
            headers: *const u16,
            headers_len: u32,
            body: *const c_void,
            body_len: u32,
            total_len: u32,
            ctx: usize,
        ) -> i32;
        fn WinHttpReceiveResponse(req: *mut c_void, ctx: *mut c_void) -> i32;
        fn WinHttpQueryHeaders(
            req: *mut c_void,
            level: u32,
            name: *const u16,
            buf: *mut c_void,
            len: *mut u32,
            index: *mut u32,
        ) -> i32;
        fn WinHttpReadData(req: *mut c_void, buf: *mut c_void, len: u32, read: *mut u32) -> i32;
        fn WinHttpCloseHandle(h: *mut c_void) -> i32;
    }

    static WSA_READY: AtomicBool = AtomicBool::new(false);

    /// Winsock 2.2 startup, once per process (WSAStartup is ref-counted;
    /// zig also guarded it with a flag).
    fn net_startup() {
        if !WSA_READY.swap(true, Ordering::SeqCst) {
            let mut data = [0u8; 1024]; // oversized on purpose: > any WSAData
            // SAFETY: data is writable for at least sizeof(WSADATA).
            unsafe {
                WSAStartup(0x0202, data.as_mut_ptr());
            }
        }
    }

    /// UTF-8 → NUL-terminated UTF-16, bounded like zig's fixed buffers.
    fn utf16(src: &str, cap: usize) -> Option<Vec<u16>> {
        let mut v: Vec<u16> = src.encode_utf16().collect();
        if v.len() + 1 > cap {
            return None;
        }
        v.push(0);
        Some(v)
    }

    /// Closes one WinHTTP handle on drop (defer-equivalent).
    struct Handle(*mut c_void);
    impl Drop for Handle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: owned WinHTTP handle.
                unsafe {
                    WinHttpCloseHandle(self.0);
                }
            }
        }
    }

    pub(super) fn request(
        method: &str,
        https: bool,
        host: &str,
        port: u32,
        path: &str,
        headers: &str,
        body: &[u8],
        timeout_ms: u32,
        out: &mut [u8],
    ) -> (i32, usize) {
        net_startup();

        let agent = match utf16("tiny_net/1.0", 16) {
            Some(v) => v,
            None => return (-1, 0),
        };
        // SAFETY: NUL-terminated agent string.
        let session = unsafe { Handle(WinHttpOpen(agent.as_ptr(), 0, ptr::null(), ptr::null(), 0)) };
        if session.0.is_null() {
            return (-1, 0);
        }

        let to = timeout_ms as i32;
        unsafe {
            WinHttpSetTimeouts(session.0, to, to, to, to);
        }

        let host_u = match utf16(host, 256) {
            Some(v) => v,
            None => return (-1, 0),
        };
        // SAFETY: session is live; host is NUL-terminated.
        let conn = unsafe { Handle(WinHttpConnect(session.0, host_u.as_ptr(), (port & 0xffff) as u16, 0)) };
        if conn.0.is_null() {
            return (-1, 0);
        }

        let verb_u = match utf16(method, 16) {
            Some(v) => v,
            None => return (-1, 0),
        };
        let path_u = match utf16(if path.is_empty() { "/" } else { path }, 2048) {
            Some(v) => v,
            None => return (-1, 0),
        };

        let flags: u32 = if https { 0x0000_0800 } else { 0 }; // WINHTTP_FLAG_SECURE
        // SAFETY: conn is live; verb/path NUL-terminated.
        let req = unsafe {
            Handle(WinHttpOpenRequest(
                conn.0,
                verb_u.as_ptr(),
                path_u.as_ptr(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                flags,
            ))
        };
        if req.0.is_null() {
            return (-1, 0);
        }

        // Header block: strip a leading \r\n, keep the rest as UTF-16.
        let hdr_src = headers
            .strip_prefix("\r\n")
            .unwrap_or(headers);
        let mut hdr_u: Vec<u16> = Vec::new();
        if !hdr_src.is_empty() {
            hdr_u = match utf16(hdr_src, 8192) {
                Some(v) => v,
                None => return (-1, 0),
            };
        }
        let hdr_len = if hdr_u.is_empty() {
            0
        } else {
            (hdr_u.len() - 1) as u32 // characters, excluding the NUL
        };

        let body_ptr = if body.is_empty() {
            ptr::null()
        } else {
            body.as_ptr() as *const c_void
        };
        let body_len = body.len() as u32;
        // SAFETY: req is live; strings NUL-terminated; lengths match.
        let ok = unsafe {
            WinHttpSendRequest(
                req.0,
                if hdr_u.is_empty() { ptr::null() } else { hdr_u.as_ptr() },
                hdr_len,
                body_ptr,
                body_len,
                body_len,
                0,
            )
        };
        if ok == 0 {
            return (-1, 0);
        }
        // SAFETY: request sent; waiting for the response.
        if unsafe { WinHttpReceiveResponse(req.0, ptr::null_mut()) } == 0 {
            return (-1, 0);
        }

        let mut status: u32 = 0;
        let mut sz: u32 = 4;
        let mut idx: u32 = 0;
        // SAFETY: status is a u32 out-param, as WinHTTP expects.
        let ok = unsafe {
            WinHttpQueryHeaders(
                req.0,
                19, // WINHTTP_QUERY_STATUS_CODE
                ptr::null(),
                &mut status as *mut u32 as *mut c_void,
                &mut sz,
                &mut idx,
            )
        };
        if ok == 0 {
            return (-1, 0);
        }

        let mut total: usize = 0;
        while total < out.len() {
            let mut got: u32 = 0;
            let want = (out.len() - total) as u32;
            // SAFETY: out has room for `want` bytes from offset total.
            let ok = unsafe {
                WinHttpReadData(
                    req.0,
                    out.as_mut_ptr().add(total) as *mut c_void,
                    want,
                    &mut got,
                )
            };
            if ok == 0 || got == 0 {
                break;
            }
            total += got as usize;
        }

        if status < 100 {
            return (-5, total);
        }
        (status as i32, total)
    }
}
