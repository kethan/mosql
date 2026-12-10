//! Tiny cross-platform OS layer for `mosql-file`.
//!
//! The crate is `#![no_std]` (alloc only) so the release binary can stay far
//! below 365 KB — `std` alone drags in ~290 KB of panic/backtrace machinery on
//! Linux. Everything the CLI actually needs (argv, file I/O, stdio, a clock and
//! the process id) is implemented here with a handful of direct FFI calls.
//!
//! Supported targets:
//!   * unix (Linux / macOS)  — libc symbols from the C runtime
//!   * windows (msvc / gnu)  — kernel32 + shell32 wide-char APIs
//!
//! In `cargo test` builds (`cfg(test)`) the few environment-dependent helpers
//! fall back to `std` so unit tests behave like a normal Rust library.

// `read`, `write`, `open`, `close`, `malloc`, `free`, `abort` and friends are
// declared here exactly as libc defines them, because this module *is* the C
// runtime seam for a `no_std` crate. rustc 1.90+ warns that these names clash
// with symbols the Rust runtime may also define
// (`suspicious_runtime_symbol_definitions`); the clash is intended and the
// signatures are the real ones, so the lint is noise for this file.
#![allow(unknown_lints)]
#![allow(suspicious_runtime_symbol_definitions)]
// rustc 1.100 denies declarations whose *link name* matches a symbol the Rust
// runtime may emit (`read`, `write`, `open`, `close`, `malloc`, `free`, …).
// This module exists precisely to declare those, with their real C signatures,
// so the diagnostic is expected rather than a bug. `deny`-by-default is still
// overridable by `allow` (it is not `forbid`).
#![allow(invalid_runtime_symbol_definitions)]

use alloc::string::String;
use alloc::vec::Vec;

// The crate never links `std`, so rustc emits `-nodefaultlibs` with no implied
// native libraries. These two directives pull in the C runtime (malloc, open,
// rename, …) and the unwinder used by the precompiled `alloc` rlib.
// Release builds ship a custom panic handler and C entry point. Test builds
// (unit tests *and* integration tests in `tests/`) link `std`, which brings its
// own handler, so the block is compiled out for the whole `cfg(test)` family.
#[cfg(all(not(any(test, doctest)), not(feature = "std-panic"), any(unix, windows)))]
mod runtime {

    #[cfg(unix)]
    #[link(name = "c")]
    extern "C" {}

    // libgcc_s carries the unwinder `alloc`'s prebuilt objects reference, but
    // not every Unix ships it as a linkable archive:
    //   * macOS puts the unwinder in libSystem, which is linked anyway.
    //   * musl bundles it in libc and ships no `libgcc_s.a`, so requesting it
    //     fails the link with `cannot find -lgcc_s`.
    // gcc_s is pointless on musl anyway: that build is static, and the symbol
    // is only needed for the dynamic glibc link.
    #[cfg(all(unix, not(target_os = "macos"), not(target_env = "musl")))]
    #[link(name = "gcc_s")]
    extern "C" {}

    /// `alloc`'s precompiled object files reference the Itanium unwinder
    /// personality routine even under `panic = "abort"`. Provide the symbol so
    /// the linker is satisfied; with aborting panics it is never invoked.
    #[cfg(unix)]
    #[no_mangle]
    pub extern "C" fn rust_eh_personality() {}

    /// musl ships no `libgcc_s.a`, so nothing supplies `_Unwind_Resume` there
    /// and the link fails on `alloc::fmt::format` -- the one place `alloc`'s
    /// prebuilt objects still reference it. With aborting panics it can never
    /// be reached: every `core::panicking` call aborts, and no frame is
    /// unwound.
    ///
    /// `-> !` rather than `()` because a resume never returns; the abort is
    /// what lets that be honest rather than a lie to the optimizer.
    #[cfg(all(unix, target_env = "musl"))]
    #[no_mangle]
    pub extern "C" fn _Unwind_Resume(_exception: *mut u8) -> ! {
        super::abort_process()
    }

    #[cfg(unix)]
    /// Deliberately minimal: formatting `PanicInfo` (file, line, message) pulls
    /// in the location machinery and costs ~32 KB of binary. Callers should
    /// return `Err(String)` instead of panicking for user-facing failures.
    #[panic_handler]
    fn panic(_info: &core::panic::PanicInfo) -> ! {
        super::stderr_write(b"mosql-file: internal error\n");
        super::abort_process()
    }

    #[cfg(windows)]
    #[panic_handler]
    fn panic(_info: &core::panic::PanicInfo) -> ! {
        super::stderr_write(b"mosql-file: internal error\n");
        super::abort_process()
    }
}


// ---------------------------------------------------------------------------
// Allocation (no_std needs a global allocator; it simply forwards to the OS)
// ---------------------------------------------------------------------------

#[cfg(all(not(test), unix))]
mod alloc_impl {
    use core::alloc::{GlobalAlloc, Layout};

    extern "C" {
        #[link_name = "malloc"]
        fn c_malloc(size: usize) -> *mut u8;
        #[link_name = "realloc"]
        fn c_realloc(ptr: *mut u8, size: usize) -> *mut u8;
        #[link_name = "free"]
        fn c_free(ptr: *mut u8);
        fn posix_memalign(out: *mut *mut u8, align: usize, size: usize) -> i32;
    }

    /// Allocator backed by the C runtime's `malloc`. Never recurses: libc
    /// allocations do not go through Rust's `GlobalAlloc` trait.
    pub struct CAlloc;

    unsafe impl GlobalAlloc for CAlloc {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            unsafe {
                if layout.align() <= 16 {
                    c_malloc(layout.size())
                } else {
                    let mut out: *mut u8 = core::ptr::null_mut();
                    if posix_memalign(&mut out, layout.align(), layout.size()) == 0 {
                        out
                    } else {
                        core::ptr::null_mut()
                    }
                }
            }
        }

        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            // `calloc` would save us a memset but is not worth another import.
            unsafe {
                let p = self.alloc(layout);
                if !p.is_null() {
                    core::ptr::write_bytes(p, 0, layout.size());
                }
                p
            }
        }

        unsafe fn dealloc(&self, ptr: *mut u8, _layout: Layout) {
            unsafe { c_free(ptr) }
        }

        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
            unsafe {
                if layout.align() <= 16 {
                    c_realloc(ptr, new_size)
                } else {
                    // Over-aligned buffers are rare; allocate + copy + free.
                    let new_layout = Layout::from_size_align_unchecked(new_size, layout.align());
                    let out = self.alloc(new_layout);
                    if !out.is_null() {
                        core::ptr::copy_nonoverlapping(ptr, out, core::cmp::min(layout.size(), new_size));
                        self.dealloc(ptr, layout);
                    }
                    out
                }
            }
        }
    }
}

#[cfg(all(not(test), unix))]
#[global_allocator]
static GLOBAL: alloc_impl::CAlloc = alloc_impl::CAlloc;

#[cfg(all(not(test), windows))]
mod alloc_impl {
    use core::alloc::{GlobalAlloc, Layout};

    #[link(name = "kernel32")]
    extern "system" {
        fn GetProcessHeap() -> isize;
        fn HeapAlloc(heap: isize, flags: u32, bytes: usize) -> *mut u8;
        fn HeapReAlloc(heap: isize, flags: u32, mem: *mut u8, bytes: usize) -> *mut u8;
        fn HeapFree(heap: isize, flags: u32, mem: *mut u8) -> i32;
    }

    const HEAP_ZERO_MEMORY: u32 = 0x0000_0008;

    pub struct WinHeap;

    unsafe impl GlobalAlloc for WinHeap {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            // HeapAlloc returns 16-byte aligned memory, which covers every
            // layout the tool can produce (max scalar/struct alignment is 8).
            unsafe { HeapAlloc(GetProcessHeap(), 0, layout.size()) }
        }

        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            unsafe { HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, layout.size()) }
        }

        unsafe fn dealloc(&self, ptr: *mut u8, _layout: Layout) {
            unsafe {
                HeapFree(GetProcessHeap(), 0, ptr);
            }
        }

        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
            unsafe { HeapReAlloc(GetProcessHeap(), 0, ptr, new_size) }
        }
    }
}

#[cfg(all(not(test), windows))]
#[global_allocator]
static GLOBAL: alloc_impl::WinHeap = alloc_impl::WinHeap;

// ---------------------------------------------------------------------------
// Panic handling & process exit
// ---------------------------------------------------------------------------

// Only reachable from the release `#[panic_handler]`, which is compiled out of
// test builds — hence "never used" there.
#[cfg(all(not(test), unix))]
#[allow(dead_code)]
fn abort_process() -> ! {
    extern "C" {
        #[link_name = "abort"]
        fn c_abort() -> !;
    }
    unsafe { c_abort() }
}

#[cfg(all(not(test), windows))]
fn abort_process() -> ! {
    #[link(name = "kernel32")]
    extern "system" {
        fn ExitProcess(code: u32) -> !;
    }
    unsafe { ExitProcess(3) }
}

/// Terminate the process with `code` (used by the CLI entry point).
pub fn exit(code: i32) -> ! {
    #[cfg(unix)]
    {
        extern "C" {
            #[link_name = "exit"]
            fn c_exit(code: i32) -> !;
        }
        unsafe { c_exit(code) }
    }
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn ExitProcess(code: u32) -> !;
        }
        unsafe { ExitProcess(code as u32) }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = code;
        loop {
            core::hint::spin_loop();
        }
    }
}

// ---------------------------------------------------------------------------
// argv
// ---------------------------------------------------------------------------

#[cfg(all(not(test), unix))]
static mut ARGV: *const *const u8 = core::ptr::null();
#[cfg(all(not(test), unix))]
static mut ARGC: i32 = 0;

/// Record `argc`/`argv` captured by the C runtime entry point.
#[cfg(all(not(test), unix))]
pub fn set_args(argc: i32, argv: *const *const u8) {
    unsafe {
        ARGC = argc;
        ARGV = argv;
    }
}

/// Program arguments as UTF-8 strings (argv[0] included).
pub fn args() -> Vec<String> {
    #[cfg(test)]
    {
        std::env::args().collect()
    }
    #[cfg(all(not(test), unix))]
    {
        let (argc, argv) = unsafe { (ARGC, ARGV) };
        let mut out = Vec::with_capacity(argc.max(0) as usize);
        if argv.is_null() {
            return out;
        }
        for i in 0..argc.max(0) as usize {
            let p = unsafe { *argv.add(i) };
            if p.is_null() {
                continue;
            }
            let mut len = 0usize;
            while unsafe { *p.add(len) } != 0 {
                len += 1;
            }
            let bytes = unsafe { core::slice::from_raw_parts(p, len) };
            out.push(String::from_utf8_lossy(bytes).into_owned());
        }
        out
    }
    #[cfg(all(not(test), windows))]
    {
        windows::args()
    }
}

// ---------------------------------------------------------------------------
// Clock & pid (used for `_id` generation and `$currentDate`)
// ---------------------------------------------------------------------------

/// Milliseconds since the Unix epoch.
pub fn now_millis() -> u64 {
    #[cfg(unix)]
    {
        #[repr(C)]
        struct Timespec {
            tv_sec: i64,
            tv_nsec: i64,
        }
        extern "C" {
            fn clock_gettime(clk: i32, out: *mut Timespec) -> i32;
        }
        const CLOCK_REALTIME: i32 = 0;
        let mut ts = Timespec { tv_sec: 0, tv_nsec: 0 };
        let rc = unsafe { clock_gettime(CLOCK_REALTIME, &mut ts) };
        if rc == 0 {
            return (ts.tv_sec as u64) * 1000 + (ts.tv_nsec as u64) / 1_000_000;
        }
        // Fall back to the monotonic clock (still strictly increasing).
        const CLOCK_MONOTONIC: i32 = if cfg!(target_os = "macos") { 6 } else { 1 };
        let mut mono = Timespec { tv_sec: 0, tv_nsec: 0 };
        let rc = unsafe { clock_gettime(CLOCK_MONOTONIC, &mut mono) };
        if rc == 0 {
            return (mono.tv_sec as u64) * 1000 + (mono.tv_nsec as u64) / 1_000_000;
        }
        0
    }
    #[cfg(windows)]
    {
        windows::now_millis()
    }
    #[cfg(not(any(unix, windows)))]
    {
        0
    }
}

/// Current process id (used to name atomic-write temp files).
pub fn pid() -> u32 {
    #[cfg(unix)]
    {
        extern "C" {
            fn getpid() -> i32;
        }
        unsafe { getpid() as u32 }
    }
    #[cfg(windows)]
    {
        windows::pid()
    }
    #[cfg(not(any(unix, windows)))]
    {
        0
    }
}

// ---------------------------------------------------------------------------
// Files
// ---------------------------------------------------------------------------

/// Buffered line source used by the streaming scan path.
pub struct LineStream {
    inner: LineSource,
}

enum LineSource {
    #[cfg(unix)]
    Unix { fd: i32, buf: Vec<u8>, pos: usize, len: usize },
    #[cfg(windows)]
    Windows { handle: isize, buf: Vec<u8>, pos: usize, len: usize },
    Memory { data: Vec<u8>, pos: usize },
}

// Without this the descriptor/handle opened by `open_lines` is never
// released. On Unix a leaked descriptor is invisible, but on Windows an open
// handle blocks MoveFileExW and DeleteFileW on that file -- and the atomic
// save replaces its target by renaming over it, so every write of a file that
// had just been read failed with "cannot rename ....tmp.0 -> ....csv".
impl Drop for LineStream {
    fn drop(&mut self) {
        match &self.inner {
            #[cfg(unix)]
            LineSource::Unix { fd, .. } => unix::close_fd(*fd),
            #[cfg(windows)]
            LineSource::Windows { handle, .. } => windows::close_handle(*handle),
            LineSource::Memory { .. } => {}
        }
    }
}

impl LineStream {
    pub fn new(source: FileSource) -> LineStream {
        match source {
            #[cfg(unix)]
            FileSource::Fd(fd) => LineStream {
                inner: LineSource::Unix { fd, buf: alloc::vec![0u8; 64 * 1024], pos: 0, len: 0 },
            },
            #[cfg(windows)]
            FileSource::Handle(handle) => LineStream {
                inner: LineSource::Windows { handle, buf: alloc::vec![0u8; 64 * 1024], pos: 0, len: 0 },
            },
            FileSource::Memory(data) => LineStream { inner: LineSource::Memory { data, pos: 0 } },
        }
    }

    /// Append the next line (without `\n`) to `out`. Returns `false` at EOF.
    pub fn read_line(&mut self, out: &mut String) -> Result<bool, String> {
        out.clear();
        match &mut self.inner {
            #[cfg(unix)]
            LineSource::Unix { fd, buf, pos, len } => read_line_buffered(buf, pos, len, out, |buf, cap| unix::line_read(*fd, buf, cap)),
            #[cfg(windows)]
            LineSource::Windows { handle, buf, pos, len } => {
                read_line_buffered(buf, pos, len, out, |buf, cap| windows::line_read(*handle, buf, cap))
            }
            LineSource::Memory { data, pos } => {
                if *pos >= data.len() {
                    return Ok(false);
                }
                let start = *pos;
                let end = match data[start..].iter().position(|b| *b == b'\n') {
                    Some(i) => start + i,
                    None => data.len(),
                };
                out.push_str(&String::from_utf8_lossy(&data[start..end]));
                *pos = if end < data.len() { end + 1 } else { end };
                Ok(true)
            }
        }
    }
}

impl LineStream {
    /// Read the next line as raw bytes.
    ///
    /// Returns a slice into the reader's buffer, valid until the next call. This
    /// is the hot path for NDJSON: it avoids copying every line into a `String`
    /// (and the UTF-8 scan `from_utf8_lossy` performs) before the parser copies
    /// the fields it actually keeps.
    pub fn next_line(&mut self) -> Result<Option<&[u8]>, String> {
        loop {
            match &mut self.inner {
                #[cfg(unix)]
                LineSource::Unix { fd, buf, pos, len } => {
                    return next_line_buffered(buf, pos, len, |b, c| unix::line_read(*fd, b, c));
                }
                #[cfg(windows)]
                LineSource::Windows { handle, buf, pos, len } => {
                    return next_line_buffered(buf, pos, len, |b, c| windows::line_read(*handle, b, c));
                }
                LineSource::Memory { data, pos } => {
                    if *pos >= data.len() {
                        return Ok(None);
                    }
                    let start = *pos;
                    let end = match data[start..].iter().position(|b| *b == b'\n') {
                        Some(i) => start + i,
                        None => data.len(),
                    };
                    *pos = if end < data.len() { end + 1 } else { end };
                    return Ok(Some(&data[start..end]));
                }
            }
        }
    }
}

/// Split the next line out of `buf`, refilling it as needed.
///
/// Invariants: `pos <= len`, bytes `buf[0..len]` hold the unconsumed data and
/// `buf[pos..len]` is the not-yet-returned remainder of the current line.
fn next_line_buffered<'a, F>(
    buf: &'a mut Vec<u8>,
    pos: &mut usize,
    len: &mut usize,
    mut fetch: F,
) -> Result<Option<&'a [u8]>, String>
where
    F: FnMut(&mut [u8], usize) -> Result<usize, String>,
{
    loop {
        if *pos < *len {
            if let Some(i) = buf[*pos..*len].iter().position(|b| *b == b'\n') {
                let start = *pos;
                let end = start + i;
                *pos = end + 1;
                return Ok(Some(&buf[start..end]));
            }
        }
        // No newline in the buffer: move the partial line to the front so the
        // refill can append after it.
        if *pos > 0 {
            buf.copy_within(*pos..*len, 0);
            *len -= *pos;
            *pos = 0;
        }
        if *len == buf.len() {
            let extra = buf.len().max(4096);
            buf.resize(buf.len() + extra, 0);
        }
        let cap = buf.len() - *len;
        let n = fetch(&mut buf[*len..], cap)?;
        if n == 0 {
            if *pos >= *len {
                return Ok(None);
            }
            // Final line without a trailing newline: hand it out and mark the
            // buffer empty so the next call reports EOF.
            let start = *pos;
            let end = *len;
            *pos = 0;
            *len = 0;
            return Ok(Some(&buf[start..end]));
        }
        *len += n;
    }
}

const LINE_CHUNK: usize = 64 * 1024;

/// Shared buffered line extractor: `fetch` fills `buf` and returns the count.
fn read_line_buffered<F>(
    buf: &mut Vec<u8>,
    pos: &mut usize,
    len: &mut usize,
    out: &mut String,
    mut fetch: F,
) -> Result<bool, String>
where
    F: FnMut(&mut [u8], usize) -> Result<usize, String>,
{
    loop {
        if let Some(i) = buf[*pos..*len].iter().position(|b| *b == b'\n') {
            let end = *pos + i;
            out.push_str(&String::from_utf8_lossy(&buf[*pos..end]));
            *pos = end + 1;
            return Ok(true);
        }
        if *len > *pos {
            out.push_str(&String::from_utf8_lossy(&buf[*pos..*len]));
        }
        // The buffered bytes are now in `out`; mark them consumed *before* the
        // refill. Without this, a last line with no trailing newline is handed
        // out again on every call -- `pos`/`len` still point at it, `fetch`
        // keeps returning 0, and the caller loops forever. That is exactly what
        // hung the suite for 32 minutes on a file ending in "1,2" with no
        // newline.
        *pos = *len;
        // refill
        buf.resize(LINE_CHUNK, 0);
        match fetch(buf, LINE_CHUNK) {
            Ok(0) => return if out.is_empty() { Ok(false) } else { Ok(true) },
            Ok(n) => {
                *pos = 0;
                *len = n;
            }
            Err(e) => return Err(e),
        }
    }
}

/// Read at most `limit` bytes from the front of a file.
pub fn read_file_prefix(path: &str, limit: usize) -> Result<Vec<u8>, String> {
    #[cfg(unix)]
    {
        return unix::read_prefix(path, limit);
    }
    #[cfg(windows)]
    {
        return windows::read_prefix(path, limit);
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (path, limit);
        Err(String::from(unsupported()))
    }
}

/// Open a file for line-oriented reading.
pub fn open_lines(path: &str) -> Result<FileSource, String> {
    #[cfg(unix)]
    {
        unix::open_lines(path)
    }
    #[cfg(windows)]
    {
        windows::open_lines(path)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = path;
        Err(String::from("unsupported platform"))
    }
}

/// Handle to a file opened for streaming reads.
pub enum FileSource {
    #[cfg(unix)]
    Fd(i32),
    #[cfg(windows)]
    Handle(isize),
    #[allow(dead_code)]
    Memory(Vec<u8>),
}

/// Read an entire file into memory.
pub fn read_file(path: &str) -> Result<Vec<u8>, String> {
    #[cfg(unix)]
    {
        unix::read_file(path)
    }
    #[cfg(windows)]
    {
        windows::read_file(path)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = path;
        Err(String::from("unsupported platform"))
    }
}

/// Create/truncate `path` and write `data` completely.
pub fn write_file(path: &str, data: &[u8]) -> Result<(), String> {
    #[cfg(unix)]
    {
        unix::write_file(path, data)
    }
    #[cfg(windows)]
    {
        windows::write_file(path, data)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (path, data);
        Err(String::from("unsupported platform"))
    }
}

/// Flush the directory entry for `path` (unix best-effort).
///
/// `write_file` already fsyncs the file's bytes; after a rename the parent
/// directory must also be flushed or the new name itself may not survive
/// power loss. Filesystems that cannot sync directories return EINVAL, which
/// is ignored — the data is on disk either way. Windows metadata is journaled
/// and has no directory-flush equivalent, so this is a no-op there.
pub fn fsync_dir(path: &str) {
    #[cfg(unix)]
    unix::fsync_dir(path);
    #[cfg(not(unix))]
    let _ = path;
}

/// Append `data` to `path`, creating it when absent.
pub fn append_file(path: &str, data: &[u8]) -> Result<(), String> {
    #[cfg(test)]
    {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .map_err(|e| alloc::format!("cannot open for append: {}", e))?;
        f.write_all(data).map_err(|e| alloc::format!("cannot append: {}", e))
    }
    #[cfg(all(not(test), unix))]
    {
        unix::append_file(path, data)
    }
    #[cfg(all(not(test), windows))]
    {
        windows::append_file(path, data)
    }
    #[cfg(all(not(test), not(any(unix, windows))))]
    {
        let _ = (path, data);
        Err(String::from("unsupported platform"))
    }
}

/// The final byte of `path`, or `None` when the file is empty or unreadable.
///
/// An append must know whether the file ends with a newline: NDJSON and
/// delimited records are newline-terminated, so appending a record to a file
/// that lacks the final newline would weld two records onto one line
/// (`{"a":1}{"a":2}`), which reads back as a single corrupt row.
pub fn tail_byte(path: &str) -> Option<u8> {
    #[cfg(test)]
    {
        use std::io::{Read, Seek, SeekFrom};
        let mut f = std::fs::File::open(path).ok()?;
        let len = f.metadata().ok()?.len();
        if len == 0 {
            return None;
        }
        f.seek(SeekFrom::End(-1)).ok()?;
        let mut b = [0u8; 1];
        f.read_exact(&mut b).ok()?;
        Some(b[0])
    }
    #[cfg(all(not(test), unix))]
    {
        unix::tail_byte(path)
    }
    #[cfg(all(not(test), windows))]
    {
        windows::tail_byte(path)
    }
    #[cfg(all(not(test), not(any(unix, windows))))]
    {
        let _ = path;
        None
    }
}

/// Size in bytes, or 0 when the file is absent or unreadable.
pub fn file_size(path: &str) -> u64 {
    #[cfg(test)]
    {
        std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
    }
    #[cfg(all(not(test), unix))]
    {
        unix::file_size(path)
    }
    #[cfg(all(not(test), windows))]
    {
        windows::file_size(path)
    }
    #[cfg(all(not(test), not(any(unix, windows))))]
    {
        let _ = path;
        0
    }
}

/// Atomically replace `to` with `from`.
pub fn rename_file(from: &str, to: &str) -> Result<(), String> {
    #[cfg(unix)]
    {
        unix::rename_file(from, to)
    }
    #[cfg(windows)]
    {
        windows::rename_file(from, to)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (from, to);
        Err(String::from("unsupported platform"))
    }
}

/// Remove a regular file.
pub fn remove_file(path: &str) -> Result<(), String> {
    #[cfg(unix)]
    {
        unix::remove_file(path)
    }
    #[cfg(windows)]
    {
        windows::remove_file(path)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = path;
        Err(String::from("unsupported platform"))
    }
}

/// Create one directory (parent must exist).
pub fn create_dir(path: &str) -> Result<(), String> {
    #[cfg(unix)]
    {
        unix::create_dir(path)
    }
    #[cfg(windows)]
    {
        windows::create_dir(path)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = path;
        Err(String::from("unsupported platform"))
    }
}

/// `mkdir -p`: create `path` and any missing parents.
pub fn create_dir_all(path: &str) -> Result<(), String> {
    if path.is_empty() || path == "." || path == "/" {
        return Ok(());
    }
    if is_dir(path) {
        return Ok(());
    }
    // Build parents iteratively, respecting both `/` and `\` separators.
    let bytes = path.as_bytes();
    let mut idx = 1usize;
    while idx <= bytes.len() {
        let at_end = idx == bytes.len();
        let ch = if at_end { b'/' } else { bytes[idx - 1] };
        if ch == b'/' || ch == b'\\' {
            let prefix = &path[..if at_end { idx } else { idx - 1 }];
            if !prefix.is_empty() && !prefix.ends_with(':') && !is_dir(prefix) {
                create_dir(prefix)?;
            }
        }
        idx += 1;
    }
    Ok(())
}

/// File names (not paths) inside `dir`, unsorted.
pub fn list_dir(dir: &str) -> Result<Vec<String>, String> {
    #[cfg(unix)]
    {
        unix::list_dir(dir)
    }
    #[cfg(windows)]
    {
        windows::list_dir(dir)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = dir;
        Err(String::from("unsupported platform"))
    }
}

/// True when `path` exists and is a directory.
pub fn is_dir(path: &str) -> bool {
    #[cfg(unix)]
    {
        unix::is_dir(path)
    }
    #[cfg(windows)]
    {
        windows::is_dir(path)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = path;
        false
    }
}

/// True when `path` exists and is a regular file.
pub fn is_file(path: &str) -> bool {
    #[cfg(unix)]
    {
        unix::is_file(path)
    }
    #[cfg(windows)]
    {
        windows::is_file(path)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = path;
        false
    }
}

/// True when `path` exists at all.
pub fn exists(path: &str) -> bool {
    is_file(path) || is_dir(path)
}

/// Join two path fragments with the platform separator when needed.
pub fn join(dir: &str, name: &str) -> String {
    let mut out = String::from(dir);
    if !out.is_empty() && !out.ends_with('/') && !out.ends_with('\\') {
        out.push(if cfg!(windows) { '\\' } else { '/' });
    }
    out.push_str(name);
    out
}

/// Lower-cased extension of a path ("" when there is none).
pub fn extension(path: &str) -> String {
    let name_start = path
        .rfind(['/', '\\'])
        .map(|i| i + 1)
        .unwrap_or(0);
    let name = &path[name_start..];
    match name.rfind('.') {
        Some(i) if i > 0 && i + 1 < name.len() => name[i + 1..].to_ascii_lowercase(),
        _ => String::new(),
    }
}

/// Path without its final extension.
pub fn strip_extension(path: &str) -> String {
    let name_start = path
        .rfind(['/', '\\'])
        .map(|i| i + 1)
        .unwrap_or(0);
    match path.rfind('.') {
        Some(i) if i > name_start => path[..i].into(),
        _ => String::from(path),
    }
}

/// Final path component.
pub fn file_name(path: &str) -> String {
    let name_start = path
        .rfind(['/', '\\'])
        .map(|i| i + 1)
        .unwrap_or(0);
    String::from(&path[name_start..])
}

/// Process-wide mutable slot guarded by a spin lock.
///
/// The CLI and the `--stdio` loop are single-threaded, but the lock keeps the
/// type sound when the library is exercised by multi-threaded test harnesses.
pub struct GlobalSlot<T: 'static> {
    locked: core::sync::atomic::AtomicBool,
    cell: core::cell::UnsafeCell<T>,
}

// Safety: every access goes through the spin lock in `with_slot`.
unsafe impl<T: 'static> Sync for GlobalSlot<T> {}

impl<T: 'static> GlobalSlot<T> {
    pub const fn new(value: T) -> Self {
        GlobalSlot { locked: core::sync::atomic::AtomicBool::new(false), cell: core::cell::UnsafeCell::new(value) }
    }
}

/// Access a [`GlobalSlot`] mutably.
pub fn with_slot<T: 'static, R>(slot: &GlobalSlot<T>, f: impl FnOnce(&mut T) -> R) -> R {
    use core::sync::atomic::Ordering;
    while slot
        .locked
        .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
        .is_err()
    {
        core::hint::spin_loop();
    }
    // Safety: the spin lock is held for the duration of `f`.
    let value = unsafe { &mut *slot.cell.get() };
    let out = f(value);
    slot.locked.store(false, Ordering::Release);
    out
}

/// Append a small unsigned integer (avoids `format!` where it matters).
pub fn push_u64(out: &mut String, mut n: u64) {
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    out.push_str(core::str::from_utf8(&buf[i..]).unwrap_or("0"));
}

// ---------------------------------------------------------------------------
// stdin / stdout / stderr
// ---------------------------------------------------------------------------

/// Read all of stdin as UTF-8 (lossy on invalid sequences).
pub fn read_stdin_to_string() -> Result<String, String> {
    let mut all: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 16 * 1024];
    loop {
        match read_stdin(&mut chunk) {
            Ok(0) => break,
            Ok(n) => all.extend_from_slice(&chunk[..n]),
            Err(e) => return Err(e),
        }
    }
    Ok(String::from_utf8_lossy(&all).into_owned())
}

/// Blocking line reader for `--stdio` mode (stdin, one command per line).
pub struct LineReader {
    buf: Vec<u8>,
    pos: usize,
    eof: bool,
}

impl Default for LineReader {
    fn default() -> Self {
        Self::new()
    }
}

impl LineReader {
    pub fn new() -> Self {
        LineReader { buf: Vec::new(), pos: 0, eof: false }
    }

    /// Read the next line (without the trailing newline). `None` at EOF.
    pub fn next_line(&mut self) -> Option<String> {
        loop {
            if let Some(rel) = self.buf[self.pos..].iter().position(|&b| b == b'\n') {
                let end = self.pos + rel;
                let line = String::from_utf8_lossy(&self.buf[self.pos..end]).into_owned();
                self.pos = end + 1;
                return Some(line);
            }
            if self.eof {
                if self.pos < self.buf.len() {
                    let line = String::from_utf8_lossy(&self.buf[self.pos..]).into_owned();
                    self.pos = self.buf.len();
                    return Some(line);
                }
                return None;
            }
            let mut chunk = [0u8; 8192];
            match read_stdin(&mut chunk) {
                Ok(0) => self.eof = true,
                Ok(n) => self.buf.extend_from_slice(&chunk[..n]),
                Err(_) => self.eof = true,
            }
            if self.pos > 0 && self.pos == self.buf.len() {
                self.buf.clear();
                self.pos = 0;
            }
        }
    }
}

#[cfg(test)]
fn read_stdin(_chunk: &mut [u8]) -> Result<usize, String> {
    use std::io::Read;
    std::io::stdin().read(_chunk).map_err(|e| alloc::format!("{}", e))
}

#[cfg(all(not(test), unix))]
fn read_stdin(chunk: &mut [u8]) -> Result<usize, String> {
    unix::read_fd(0, chunk)
}

#[cfg(all(not(test), windows))]
fn read_stdin(chunk: &mut [u8]) -> Result<usize, String> {
    windows::read_stdin(chunk)
}

/// Write raw bytes to stdout.
/// Switch the attached Windows console to UTF-8 (code page 65001) for the
/// duration of the run; pair with [`restore_utf8_console`].
///
/// Output bytes are always UTF-8, but a console *renders* them with whatever
/// code page it was born with. On a default OEM install that is CP437, which
/// turns `…` (E2 80 A6) into `ΓÇª` — byte E2 is Γ, 80 is Ç, A6 is ª.
/// cmd.exe and Windows PowerShell decode with the same page, so every
/// non-ASCII byte is mojibake until the page says UTF-8. With no console
/// attached (pipes, files, CI) this is a no-op, and redirected output is
/// byte-identical either way.
#[cfg(windows)]
pub fn enable_utf8_console() {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetConsoleOutputCP() -> u32;
        fn SetConsoleOutputCP(code_page: u32) -> i32;
    }
    // SAFETY: both calls take no pointers. A failure (no console attached)
    // returns zero and changes nothing, which is exactly the pipe case.
    unsafe {
        let previous = GetConsoleOutputCP();
        if previous == 0 {
            return;
        }
        SAVED_OUTPUT_CP.store(previous, core::sync::atomic::Ordering::Relaxed);
        SetConsoleOutputCP(65001);
    }
}

/// Restore the console code page saved by [`enable_utf8_console`].
///
/// The page is global to the console window, so leaving it at 65001 would
/// make the *next* legacy program in the same window render as mojibake.
#[cfg(windows)]
pub fn restore_utf8_console() {
    #[link(name = "kernel32")]
    extern "system" {
        fn SetConsoleOutputCP(code_page: u32) -> i32;
    }
    let previous = SAVED_OUTPUT_CP.swap(0, core::sync::atomic::Ordering::Relaxed);
    if previous != 0 {
        // SAFETY: same call as above; worst case it fails and the window
        // keeps the UTF-8 page, which is the pre-fix behaviour anyway.
        unsafe { SetConsoleOutputCP(previous) };
    }
}

#[cfg(windows)]
static SAVED_OUTPUT_CP: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

/// Other platforms' consoles are UTF-8 already; see the Windows version.
#[cfg(not(windows))]
pub fn enable_utf8_console() {}

/// See [`enable_utf8_console`].
#[cfg(not(windows))]
pub fn restore_utf8_console() {}

pub fn stdout_write(bytes: &[u8]) {
    #[cfg(unix)]
    {
        let _ = unix::write_fd(1, bytes);
    }
    #[cfg(windows)]
    {
        windows::write_stdout(bytes);
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = bytes;
    }
}

/// Write raw bytes to stderr.
pub fn stderr_write(bytes: &[u8]) {
    #[cfg(unix)]
    {
        let _ = unix::write_fd(2, bytes);
    }
    #[cfg(windows)]
    {
        windows::write_stderr(bytes);
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = bytes;
    }
}

// ---------------------------------------------------------------------------
// TCP (for `serve`) — libc sockets on unix, ws2_32 on windows
// ---------------------------------------------------------------------------

/// A listening TCP socket.
pub struct TcpListener {
    #[cfg(unix)]
    fd: i32,
    #[cfg(windows)]
    sock: usize,
}

/// One accepted connection. Closing happens on drop.
pub struct TcpStream {
    #[cfg(unix)]
    fd: i32,
    #[cfg(windows)]
    sock: usize,
}

/// One-time network setup for this process: ignore `SIGPIPE` (unix) /
/// `WSAStartup` (windows). Call before [`tcp_listen`].
pub fn net_startup() -> Result<(), String> {
    #[cfg(unix)]
    {
        return unix::net_startup();
    }
    #[cfg(windows)]
    {
        return windows::net_startup();
    }
    #[cfg(not(any(unix, windows)))]
    Err(String::from("unsupported platform"))
}

/// Bind and listen on `ip:port` (callers default to loopback).
pub fn tcp_listen(ip: [u8; 4], port: u16) -> Result<TcpListener, String> {
    #[cfg(unix)]
    {
        return unix::tcp_listen(ip, port).map(|fd| TcpListener { fd });
    }
    #[cfg(windows)]
    {
        return windows::tcp_listen(ip, port).map(|sock| TcpListener { sock });
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (ip, port);
        Err(String::from("unsupported platform"))
    }
}

impl TcpListener {
    /// Block until a connection arrives.
    pub fn accept(&self) -> Result<TcpStream, String> {
        #[cfg(unix)]
        {
            return unix::accept_fd(self.fd).map(|fd| TcpStream { fd });
        }
        #[cfg(windows)]
        {
            return windows::accept_fd(self.sock).map(|sock| TcpStream { sock });
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = self;
            Err(String::from("unsupported platform"))
        }
    }
}

impl TcpStream {
    /// Read up to `buf.len()` bytes. `Ok(0)` is an orderly EOF.
    pub fn read(&mut self, buf: &mut [u8]) -> Result<usize, String> {
        #[cfg(unix)]
        {
            return unix::read_fd(self.fd, buf);
        }
        #[cfg(windows)]
        {
            return windows::read_fd(self.sock, buf);
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = (self, buf);
            Err(String::from("unsupported platform"))
        }
    }

    pub fn write_all(&mut self, buf: &[u8]) -> Result<(), String> {
        #[cfg(unix)]
        {
            return unix::write_fd(self.fd, buf);
        }
        #[cfg(windows)]
        {
            return windows::write_fd(self.sock, buf);
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = (self, buf);
            Err(String::from("unsupported platform"))
        }
    }

    /// Wait until readable. `Ok(false)` on timeout.
    pub fn wait_readable(&self, timeout_ms: i32) -> Result<bool, String> {
        #[cfg(unix)]
        {
            return unix::wait_readable(self.fd, timeout_ms);
        }
        #[cfg(windows)]
        {
            return windows::wait_readable(self.sock, timeout_ms);
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = (self, timeout_ms);
            Err(String::from("unsupported platform"))
        }
    }
}

impl Drop for TcpStream {
    fn drop(&mut self) {
        #[cfg(unix)]
        unix::close_fd(self.fd);
        #[cfg(windows)]
        windows::close_fd(self.sock);
    }
}

/// Canonical absolute path, symlinks resolved — the static-file jail.
pub fn realpath(path: &str) -> Result<String, String> {
    #[cfg(unix)]
    {
        return unix::realpath_of(path);
    }
    #[cfg(windows)]
    {
        return windows::realpath_of(path);
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = path;
        Err(String::from("unsupported platform"))
    }
}

// ---------------------------------------------------------------------------
// unix backend
// ---------------------------------------------------------------------------

#[cfg(unix)]
mod unix {
    use alloc::string::String;
    use alloc::vec::Vec;

    extern "C" {
        // Fixed-arity on purpose: declaring `open` variadic breaks the no_std
        // release build, and the mode argument is a hint (0o666 is masked by
        // the umask) rather than something the call depends on.
        #[link_name = "open"]
        fn c_open(path: *const u8, flags: i32, mode: u32) -> i32;
        // `creat(p, mode)` is exactly `open(p, O_CREAT|O_WRONLY|O_TRUNC, mode)`
        // and, unlike `open`, it is NOT variadic. That matters on arm64 Darwin,
        // where variadic arguments go on the stack: declaring `open` with a
        // fixed mode parameter made libc read garbage and create the file
        // unreadable, which broke every write test on macOS. Declaring `open`
        // variadic instead breaks the no_std release build, so the create path
        // goes through `creat` and the read path through plain `open`.
        #[link_name = "creat"]
        fn c_creat(path: *const u8, mode: u32) -> i32;
        #[link_name = "close"]
        fn c_close(fd: i32) -> i32;
        #[link_name = "read"]
        fn c_read(fd: i32, buf: *mut u8, count: usize) -> isize;
        #[link_name = "write"]
        fn c_write(fd: i32, buf: *const u8, count: usize) -> isize;
        // The durability step: flush a file's bytes to stable storage before
        // a write reports success (called as `c_fsync` below).
        #[link_name = "fsync"]
        fn c_fsync(fd: i32) -> i32;
        fn lseek(fd: i32, offset: i64, whence: i32) -> i64;
        fn rename(from: *const u8, to: *const u8) -> i32;
        fn unlink(path: *const u8) -> i32;
        fn mkdir(path: *const u8, mode: u32) -> i32;
        fn opendir(path: *const u8) -> *mut core::ffi::c_void;
        fn readdir(dir: *mut core::ffi::c_void) -> *const Dirent;
        fn closedir(dir: *mut core::ffi::c_void) -> i32;
        // Where the C library keeps `errno` differs by platform: glibc exposes
        // `__errno_location()`, while Darwin/macOS exposes `__error()`.
        #[cfg(target_os = "linux")]
        fn __errno_location() -> *mut i32;
        #[cfg(not(target_os = "linux"))]
        fn __error() -> *mut i32;
    }

    #[cfg(target_os = "linux")]
    #[repr(C)]
    struct Dirent {
        d_ino: u64,
        d_off: i64,
        d_reclen: u16,
        d_type: u8,
        d_name: [u8; 256],
    }

    #[cfg(not(target_os = "linux"))]
    #[repr(C)]
    struct Dirent {
        d_ino: u64,
        d_seekoff: u64,
        d_reclen: u16,
        d_namlen: u16,
        d_type: u8,
        d_name: [u8; 1024],
    }

    // Only O_RDONLY is still needed: creating goes through creat(), whose
    // flags are implied. O_CREAT/O_TRUNC differ between Linux and the BSDs and
    // were the only platform-specific constants left, so dropping them also
    // removes a place those tables could drift.
    const O_RDONLY: i32 = 0;

    const EINTR: i32 = 4;
    const SEEK_SET: i32 = 0;
    const SEEK_END: i32 = 2;

    fn errno() -> i32 {
        #[cfg(target_os = "linux")]
        unsafe {
            *__errno_location()
        }
        #[cfg(not(target_os = "linux"))]
        unsafe {
            *__error()
        }
    }

    fn cstr(path: &str) -> Result<Vec<u8>, String> {
        if path.as_bytes().contains(&0) {
            return Err(format_no_std("path contains NUL byte"));
        }
        let mut v = Vec::with_capacity(path.len() + 1);
        v.extend_from_slice(path.as_bytes());
        v.push(0);
        Ok(v)
    }

    pub fn read_fd(fd: i32, chunk: &mut [u8]) -> Result<usize, String> {
        loop {
            let n = unsafe { c_read(fd, chunk.as_mut_ptr(), chunk.len()) };
            if n < 0 {
                if errno() == EINTR {
                    continue;
                }
                return Err(format_no_std("read failed"));
            }
            return Ok(n as usize);
        }
    }

    pub fn write_fd(fd: i32, mut data: &[u8]) -> Result<(), String> {
        while !data.is_empty() {
            let n = unsafe { c_write(fd, data.as_ptr(), data.len()) };
            if n < 0 {
                if errno() == EINTR {
                    continue;
                }
                return Err(format_no_std("write failed"));
            }
            if n == 0 {
                return Err(format_no_std("write returned 0"));
            }
            data = &data[n as usize..];
        }
        Ok(())
    }

    fn open_read(path: &str) -> Result<i32, String> {
        let c = cstr(path)?;
        loop {
            let fd = unsafe { c_open(c.as_ptr(), O_RDONLY, 0) };
            if fd < 0 {
                if errno() == EINTR {
                    continue;
                }
                return Err(format_no_std("cannot open file"));
            }
            return Ok(fd);
        }
    }

    pub fn read_prefix(path: &str, limit: usize) -> Result<Vec<u8>, String> {
        let fd = open_read(path)?;
        let mut out: Vec<u8> = Vec::with_capacity(limit.min(64 * 1024));
        let mut chunk = [0u8; 16 * 1024];
        while out.len() < limit {
            let want = (limit - out.len()).min(chunk.len());
            match read_fd(fd, &mut chunk[..want]) {
                Ok(0) => break,
                Ok(n) => out.extend_from_slice(&chunk[..n]),
                Err(e) => {
                    unsafe { c_close(fd) };
                    return Err(e);
                }
            }
        }
        unsafe { c_close(fd) };
        Ok(out)
    }

    pub fn read_file(path: &str) -> Result<Vec<u8>, String> {
        let fd = open_read(path)?;
        let size = unsafe { lseek(fd, 0, SEEK_END) };
        let mut out = Vec::new();
        if size > 0 {
            unsafe {
                if lseek(fd, 0, SEEK_SET) < 0 {
                    c_close(fd);
                    return Err(format_no_std("seek failed"));
                }
            }
            out.reserve(size as usize + 1);
            let mut chunk = [0u8; 16 * 1024];
            loop {
                match read_fd(fd, &mut chunk) {
                    Ok(0) => break,
                    Ok(n) => out.extend_from_slice(&chunk[..n]),
                    Err(e) => {
                        unsafe {
                            c_close(fd);
                        }
                        return Err(e);
                    }
                }
            }
        }
        unsafe {
            c_close(fd);
        }
        Ok(out)
    }

    pub fn open_lines(path: &str) -> Result<crate::sys::FileSource, String> {
        open_read(path).map(crate::sys::FileSource::Fd)
    }

    pub fn line_read(fd: i32, buf: &mut [u8], cap: usize) -> Result<usize, String> {
        let n = unsafe { c_read(fd, buf.as_mut_ptr(), cap) };
        if n < 0 {
            return Err(format_no_std("read failed"));
        }
        Ok(n as usize)
    }

    pub fn write_file(path: &str, data: &[u8]) -> Result<(), String> {
        let c = cstr(path)?;
        // creat() rather than open(O_CREAT, ...): see the declaration above.
        let fd = unsafe { c_creat(c.as_ptr(), 0o666) };
        if fd < 0 {
            return Err(format_no_std("cannot create file"));
        }
        let res = write_fd(fd, data).and_then(|()| {
            // Durability: the bytes must be on the disk before the caller
            // renames this file into place (save_atomic) or reports success —
            // otherwise a power cut can leave an empty or truncated target.
            if unsafe { c_fsync(fd) } != 0 {
                Err(format_no_std("fsync failed"))
            } else {
                Ok(())
            }
        });
        unsafe {
            c_close(fd);
        }
        res
    }

    /// Append `data` to `path`, creating it when absent.
    ///
    /// Writes fail loudly rather than silently truncating; the file is created
    /// when absent. See the comment inside for why the seek is explicit.
    pub fn append_file(path: &str, data: &[u8]) -> Result<(), String> {
        let c = cstr(path)?;
        // `mode` is only consumed when O_CREAT is set, and on arm64 Darwin a
        // fixed-arity declaration of the *variadic* `open` makes libc read that
        // argument from the wrong place (see the `creat` note above: it created
        // files unreadable on macOS). So never pass O_CREAT here:
        //
        //   * zero-byte or absent  -> `creat`, which is not variadic and whose
        //     truncation is a no-op on an empty file;
        //   * existing with data   -> `open(O_WRONLY)` with no mode argument,
        //     which needs none, then an explicit seek to EOF.
        //
        // O_APPEND is deliberately not used: its value differs by platform and
        // 0x400 is O_TRUNC on Darwin, so a single constant cannot be right
        // everywhere.
        let fd = if file_size(path) == 0 {
            unsafe { c_creat(c.as_ptr(), 0o666) }
        } else {
            unsafe { c_open(c.as_ptr(), 1, 0) }
        };
        if fd < 0 {
            return Err(format_no_std("cannot open for append"));
        }
        // SEEK_END, offset 0: position the descriptor at end-of-file.
        let at = unsafe { lseek(fd, 0, 2) };
        if at < 0 {
            unsafe {
                c_close(fd);
            }
            return Err(format_no_std("cannot seek to end of file"));
        }
        let res = write_fd(fd, data).and_then(|()| {
            // Same durability rule as write_file: an insert that reports
            // success must survive power loss, not just a clean exit.
            if unsafe { c_fsync(fd) } != 0 {
                Err(format_no_std("fsync failed"))
            } else {
                Ok(())
            }
        });
        unsafe {
            c_close(fd);
        }
        res
    }

    /// Flush the parent directory of `path` — see the public `fsync_dir`.
    pub fn fsync_dir(path: &str) {
        let dir = match path.rfind('/') {
            Some(0) => "/",
            Some(i) => &path[..i],
            None => ".",
        };
        let Ok(c) = cstr(dir) else { return; };
        // O_RDONLY on a directory is POSIX-legal; no O_CREAT, so the
        // fixed-arity `open` declaration is used exactly as the read path
        // uses it (the arm64 Darwin variadic hazard does not apply).
        let fd = unsafe { c_open(c.as_ptr(), 0, 0) };
        if fd < 0 {
            return;
        }
        unsafe {
            let _ = c_fsync(fd);
            c_close(fd);
        }
    }

    /// The final byte, or `None` when empty/unreadable.
    pub fn tail_byte(path: &str) -> Option<u8> {
        let c = cstr(path).ok()?;
        // No O_CREAT: the file must already exist, and passing a mode with a
        // fixed-arity `open` is the arm64 Darwin hazard documented above.
        let fd = unsafe { c_open(c.as_ptr(), 0, 0) };
        if fd < 0 {
            return None;
        }
        let end = unsafe { lseek(fd, 0, 2) };
        if end <= 0 {
            unsafe {
                c_close(fd);
            }
            return None;
        }
        let at = unsafe { lseek(fd, end - 1, 0) };
        if at < 0 {
            unsafe {
                c_close(fd);
            }
            return None;
        }
        let mut b = [0u8; 1];
        let n = unsafe { c_read(fd, b.as_mut_ptr(), 1) };
        unsafe {
            c_close(fd);
        }
        if n == 1 {
            Some(b[0])
        } else {
            None
        }
    }

    /// Size in bytes, or 0 when the file is absent or unreadable.
    pub fn file_size(path: &str) -> u64 {
        let Ok(c) = cstr(path) else { return 0 };
        let fd = unsafe { c_open(c.as_ptr(), 0, 0) };
        if fd < 0 {
            return 0;
        }
        // SEEK_END with offset 0 yields the size on both Linux and Darwin.
        let n = unsafe { lseek(fd, 0, 2) };
        unsafe {
            c_close(fd);
        }
        if n < 0 {
            0
        } else {
            n as u64
        }
    }

    /// Release a descriptor opened by `open_lines`.
    pub fn close_fd(fd: i32) {
        unsafe {
            c_close(fd);
        }
    }

    pub fn rename_file(from: &str, to: &str) -> Result<(), String> {
        let a = cstr(from)?;
        let b = cstr(to)?;
        let rc = unsafe { rename(a.as_ptr(), b.as_ptr()) };
        if rc == 0 {
            Ok(())
        } else {
            Err(format_no_std("rename failed"))
        }
    }

    pub fn remove_file(path: &str) -> Result<(), String> {
        let c = cstr(path)?;
        let rc = unsafe { unlink(c.as_ptr()) };
        if rc == 0 {
            Ok(())
        } else {
            Err(format_no_std("remove failed"))
        }
    }

    pub fn create_dir(path: &str) -> Result<(), String> {
        let c = cstr(path)?;
        let rc = unsafe { mkdir(c.as_ptr(), 0o777) };
        if rc == 0 {
            Ok(())
        } else {
            Err(format_no_std("mkdir failed"))
        }
    }

    pub fn is_dir(path: &str) -> bool {
        let c = match cstr(path) {
            Ok(c) => c,
            Err(_) => return false,
        };
        let dir = unsafe { opendir(c.as_ptr()) };
        if dir.is_null() {
            return false;
        }
        unsafe {
            closedir(dir);
        }
        true
    }

    pub fn is_file(path: &str) -> bool {
        // Opening for read succeeds for a file and fails for a directory.
        match open_read(path) {
            Ok(fd) => {
                unsafe { c_close(fd) };
                true
            }
            Err(_) => false,
        }
    }

    pub fn list_dir(path: &str) -> Result<Vec<String>, String> {
        let c = cstr(path)?;
        let dir = unsafe { opendir(c.as_ptr()) };
        if dir.is_null() {
            return Err(format_no_std("cannot open directory"));
        }
        let mut out = Vec::new();
        loop {
            let ent = unsafe { readdir(dir) };
            if ent.is_null() {
                break;
            }
            // `readdir` returns a buffer only `d_reclen` bytes long, so
            // `&*ent` claims the full 1048-byte Dirent -- UB that arm64 LLVM
            // may act on. Read the name through raw pointers instead.
            let name = unsafe { dirent_name(ent) };
            if name == "." || name == ".." {
                continue;
            }
            out.push(name);
        }
        unsafe {
            closedir(dir);
        }
        Ok(out)
    }

    // Never forms a reference to the whole (over-sized) `Dirent`: `d_reclen`
    // bounds what the kernel actually wrote, and `d_name` is only an upper
    // bound. `d_name` sits at 19 on Linux (2+2+1 header after the 16-byte
    // inode/offset pair) and 21 on Darwin, which also carries d_seekoff.
    fn dirent_name(ent: *const Dirent) -> String {
        unsafe {
            #[cfg(target_os = "linux")]
            let name_off: usize = 19;
            #[cfg(not(target_os = "linux"))]
            let name_off: usize = 21;

            let base = ent as *const u8;
            let max = core::mem::size_of::<Dirent>() - name_off;

            #[cfg(not(target_os = "linux"))]
            let len = (core::ptr::read_unaligned(core::ptr::addr_of!((*ent).d_namlen)) as usize).min(max);

            #[cfg(target_os = "linux")]
            let len = {
                let mut i = 0usize;
                while i < max && core::ptr::read(base.add(name_off + i)) != 0 {
                    i += 1;
                }
                i
            };

            let bytes = core::slice::from_raw_parts(base.add(name_off), len);
            String::from_utf8_lossy(bytes).into_owned()
        }
    }

    fn format_no_std(msg: &str) -> String {
        String::from(msg)
    }

    // ---- TCP (for `serve`) ------------------------------------------------

    #[repr(C)]
    struct SockAddrIn {
        // Linux opens with sin_family (u16); BSD/Darwin open with sin_len
        // (u8) followed by an 8-bit sin_family. A u16 family written at
        // offset 0 reads as sin_family = 0 (AF_UNSPEC) on macOS, and bind()
        // refuses the address.
        #[cfg(target_os = "linux")]
        family: u16,
        #[cfg(not(target_os = "linux"))]
        sin_len: u8,
        #[cfg(not(target_os = "linux"))]
        sin_family: u8,
        port: u16,
        addr: [u8; 4],
        _pad: [u8; 8],
    }

    #[repr(C)]
    struct PollFd {
        fd: i32,
        events: i16,
        revents: i16,
    }

    extern "C" {
        fn socket(domain: i32, ty: i32, protocol: i32) -> i32;
        fn bind(fd: i32, addr: *const SockAddrIn, len: u32) -> i32;
        fn listen(fd: i32, backlog: i32) -> i32;
        fn accept(fd: i32, addr: *mut core::ffi::c_void, len: *mut u32) -> i32;
        fn setsockopt(
            fd: i32,
            level: i32,
            name: i32,
            value: *const core::ffi::c_void,
            len: u32,
        ) -> i32;
        fn htons(value: u16) -> u16;
        #[link_name = "signal"]
        fn c_signal(sig: i32, handler: usize) -> usize;
        // nfds_t: unsigned long on linux, unsigned int on macOS.
        #[cfg(target_os = "linux")]
        fn poll(fds: *mut PollFd, nfds: u64, timeout: i32) -> i32;
        #[cfg(not(target_os = "linux"))]
        fn poll(fds: *mut PollFd, nfds: u32, timeout: i32) -> i32;
        fn realpath(path: *const u8, resolved: *mut u8) -> *mut u8;
    }

    const AF_INET: i32 = 2;
    const SOCK_STREAM: i32 = 1;
    // Linux: SOL_SOCKET = 1; BSD/Darwin/Solaris: 0xffff. A wrong level makes
    // every setsockopt fail with EINVAL — on macOS that is `serve` dying at
    // startup with `setsockopt: errno 22` before it can bind.
    #[cfg(target_os = "linux")]
    const SOL_SOCKET: i32 = 1;
    #[cfg(not(target_os = "linux"))]
    const SOL_SOCKET: i32 = 0xffff;
    #[cfg(target_os = "linux")]
    const SO_REUSEADDR: i32 = 2;
    #[cfg(not(target_os = "linux"))]
    const SO_REUSEADDR: i32 = 4;
    const IPPROTO_TCP: i32 = 6;
    // TCP_NODELAY is 1 on Linux and on BSD/Darwin alike (Apple's
    // netinet/tcp.h defines it 0x01); the old cfg handed Darwin 0x101,
    // which the kernel rejects — and macOS serve died right after the
    // SOL_SOCKET fix would have let it past the first setsockopt.
    const TCP_NODELAY: i32 = 1;
    const POLLIN: i16 = 1;
    const SIGPIPE: i32 = 13;
    const SIG_IGN: usize = 1;

    fn os_error(op: &str) -> String {
        alloc::format!("{}: errno {}", op, errno())
    }

    pub(super) fn net_startup() -> Result<(), String> {
        // A write to a closed peer must surface as an error, never as the
        // default SIGPIPE killing the whole server.
        let _ = unsafe { c_signal(SIGPIPE, SIG_IGN) };
        Ok(())
    }

    pub(super) fn tcp_listen(ip: [u8; 4], port: u16) -> Result<i32, String> {
        let fd = unsafe { socket(AF_INET, SOCK_STREAM, 0) };
        if fd < 0 {
            return Err(os_error("socket"));
        }
        let on: i32 = 1;
        let rc = unsafe {
            setsockopt(
                fd,
                SOL_SOCKET,
                SO_REUSEADDR,
                &on as *const i32 as *const core::ffi::c_void,
                4,
            )
        };
        if rc != 0 {
            let e = os_error("setsockopt");
            unsafe { c_close(fd) };
            return Err(e);
        }
        // Small responses (headers, then a short body) must leave immediately:
        // without TCP_NODELAY the second write waits for an ACK and pays the
        // receiver's delayed-ACK timer (~40 ms) — the market benchmark
        // measured exactly that (9 req/s on a36-byte payload).
        let rc = unsafe {
            setsockopt(
                fd,
                IPPROTO_TCP,
                TCP_NODELAY,
                &on as *const i32 as *const core::ffi::c_void,
                4,
            )
        };
        if rc != 0 {
            let e = os_error("setsockopt TCP_NODELAY");
            unsafe { c_close(fd) };
            return Err(e);
        }
        #[cfg(target_os = "linux")]
        let addr = SockAddrIn {
            family: AF_INET as u16,
            port: port.to_be(),
            addr: ip,
            _pad: [0; 8],
        };
        #[cfg(not(target_os = "linux"))]
        let addr = SockAddrIn {
            sin_len: 16, // sizeof(struct sockaddr_in)
            sin_family: AF_INET as u8,
            port: port.to_be(),
            addr: ip,
            _pad: [0; 8],
        };
        if unsafe { bind(fd, &addr, 16) } != 0 {
            let e = os_error("bind");
            unsafe { c_close(fd) };
            return Err(e);
        }
        if unsafe { listen(fd, 64) } != 0 {
            let e = os_error("listen");
            unsafe { c_close(fd) };
            return Err(e);
        }
        Ok(fd)
    }

    pub(super) fn accept_fd(fd: i32) -> Result<i32, String> {
        loop {
            let c = unsafe { accept(fd, core::ptr::null_mut(), core::ptr::null_mut()) };
            if c >= 0 {
                return Ok(c);
            }
            if errno() == EINTR {
                continue;
            }
            return Err(os_error("accept"));
        }
    }

    pub(super) fn wait_readable(fd: i32, timeout_ms: i32) -> Result<bool, String> {
        let mut pfd = PollFd {
            fd,
            events: POLLIN,
            revents: 0,
        };
        loop {
            let r = unsafe { poll(&mut pfd, 1, timeout_ms) };
            if r > 0 {
                return Ok(true);
            }
            if r == 0 {
                return Ok(false);
            }
            if errno() == EINTR {
                continue;
            }
            return Err(os_error("poll"));
        }
    }

    pub(super) fn realpath_of(path: &str) -> Result<String, String> {
        let mut cpath = Vec::with_capacity(path.len() + 1);
        cpath.extend_from_slice(path.as_bytes());
        cpath.push(0);
        let mut buf = [0u8; 4096];
        let r = unsafe { realpath(cpath.as_ptr(), buf.as_mut_ptr()) };
        if r.is_null() {
            return Err(os_error("realpath"));
        }
        let len = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        Ok(String::from_utf8_lossy(&buf[..len]).into_owned())
    }
}

// ---------------------------------------------------------------------------
// windows backend
// ---------------------------------------------------------------------------

#[cfg(windows)]
mod windows {
    use alloc::format;
    use alloc::string::String;
    use alloc::vec::Vec;

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateFileW(
            name: *const u16,
            access: u32,
            share: u32,
            security: *const core::ffi::c_void,
            disposition: u32,
            flags: u32,
            template: isize,
        ) -> isize;
        fn ReadFile(handle: isize, buf: *mut u8, to_read: u32, read: *mut u32, overlapped: *const core::ffi::c_void) -> i32;
        fn WriteFile(handle: isize, buf: *const u8, to_write: u32, written: *mut u32, overlapped: *const core::ffi::c_void) -> i32;
        fn CloseHandle(handle: isize) -> i32;
        fn FlushFileBuffers(handle: isize) -> i32;
        fn DeleteFileW(name: *const u16) -> i32;
        fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
        fn CreateDirectoryW(name: *const u16, security: *const core::ffi::c_void) -> i32;
        fn GetFileAttributesW(name: *const u16) -> u32;
        fn GetFileSizeEx(handle: isize, size: *mut i64) -> i32;
        fn SetFilePointerEx(handle: isize, distance: i64, new_pos: *mut i64, method: u32) -> i32;
        fn GetStdHandle(which: u32) -> isize;
        fn GetProcessId() -> u32;
        fn GetSystemTimeAsFileTime(out: *mut u64);
        fn FindFirstFileW(pattern: *const u16, data: *mut FindData) -> isize;
        fn FindNextFileW(handle: isize, data: *mut FindData) -> i32;
        fn FindClose(handle: isize) -> i32;
        fn MultiByteToWideChar(code_page: u32, flags: u32, src: *const u8, src_len: i32, dst: *mut u16, dst_len: i32) -> i32;
        fn WideCharToMultiByte(code_page: u32, flags: u32, src: *const u16, src_len: i32, dst: *mut u8, dst_len: i32, def: *const u8, used: *mut i32) -> i32;
    }

    #[link(name = "shell32")]
    extern "system" {
        fn CommandLineToArgvW(cmd: *const u16, argc: *mut i32) -> *mut *mut u16;
    }

    // WIN32_FIND_DATAW. The FILETIME fields are two DWORDs each, NOT a u64:
    // they sit at 4-byte alignment, so declaring them u64 makes Rust align them
    // to 8 and pushes `name` from offset 44 to 72. Windows then writes the file
    // name at 44 while we read from 72, and list_dir() returns empty strings --
    // which is exactly what the CI diagnostic showed: Ok(["", "", "", ""]).
    #[repr(C)]
    struct FindData {
        attributes: u32,
        creation: [u32; 2],
        access: [u32; 2],
        write: [u32; 2],
        size_high: u32,
        size_low: u32,
        reserved: u32,
        reserved2: u32,
        name: [u16; 260],
        alt_name: [u16; 14],
    }

    // Pins the layout: WIN32_FIND_DATAW is 592 bytes with cFileName at 44.
    // Without this the mistake above is silent -- list_dir just returns blanks.
    const _: () = assert!(core::mem::size_of::<FindData>() == 592);

    const GENERIC_READ: u32 = 0x8000_0000;
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const FILE_SHARE_READ: u32 = 1;
    const FILE_SHARE_WRITE: u32 = 2;
    // Without this, any handle we hold (or another process holds) blocks
    // MoveFileExW and DeleteFileW on the file -- and atomic save *replaces*
    // the target by renaming over it, so every write failed on Windows with
    // "cannot rename ....tmp.0 -> ....csv".
    const FILE_SHARE_DELETE: u32 = 4;
    const OPEN_EXISTING: u32 = 3;
    const CREATE_ALWAYS: u32 = 2;
    const FILE_ATTRIBUTE_NORMAL: u32 = 0x80;
    const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
    const INVALID_HANDLE: isize = -1;
    const MOVEFILE_REPLACE_EXISTING: u32 = 1;
    const CP_UTF8: u32 = 65001;
    const UTF8_CP_FLAGS: u32 = 0;
    const INVALID_HANDLE_VALUE: isize = -1;
    const FILE_BEGIN: u32 = 0;

    fn wide(s: &str) -> Vec<u16> {
        let mut out: Vec<u16> = Vec::with_capacity(s.len() + 1);
        let bytes = s.as_bytes();
        let need = unsafe { MultiByteToWideChar(CP_UTF8, UTF8_CP_FLAGS, bytes.as_ptr(), bytes.len() as i32, core::ptr::null_mut(), 0) };
        if need > 0 {
            out.resize(need as usize, 0);
            unsafe {
                MultiByteToWideChar(CP_UTF8, UTF8_CP_FLAGS, bytes.as_ptr(), bytes.len() as i32, out.as_mut_ptr(), need);
            }
        }
        out.push(0);
        out
    }

    fn from_wide(s: &[u16]) -> String {
        let n = unsafe { WideCharToMultiByte(CP_UTF8, UTF8_CP_FLAGS, s.as_ptr(), s.len() as i32, core::ptr::null_mut(), 0, core::ptr::null(), core::ptr::null_mut()) };
        if n <= 0 {
            return String::new();
        }
        let mut buf = alloc::vec![0u8; n as usize];
        unsafe {
            WideCharToMultiByte(CP_UTF8, UTF8_CP_FLAGS, s.as_ptr(), s.len() as i32, buf.as_mut_ptr(), n, core::ptr::null(), core::ptr::null_mut());
        }
        String::from_utf8_lossy(&buf).into_owned()
    }

    fn open_file(path: &str, access: u32, disposition: u32) -> Result<isize, String> {
        let w = wide(path);
        let h = unsafe { CreateFileW(w.as_ptr(), access, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, core::ptr::null(), disposition, FILE_ATTRIBUTE_NORMAL, 0) };
        if h == INVALID_HANDLE {
            Err(format!("cannot open {}", path))
        } else {
            Ok(h)
        }
    }

    pub fn read_prefix(path: &str, limit: usize) -> Result<Vec<u8>, String> {
        let h = open_file(path, GENERIC_READ, OPEN_EXISTING)?;
        let mut out: Vec<u8> = Vec::with_capacity(limit.min(64 * 1024));
        let mut chunk = [0u8; 16 * 1024];
        while out.len() < limit {
            let want = (limit - out.len()).min(chunk.len());
            let mut got: u32 = 0;
            let ok = unsafe { ReadFile(h, chunk.as_mut_ptr(), want as u32, &mut got, core::ptr::null()) };
            if ok == 0 || got == 0 {
                break;
            }
            out.extend_from_slice(&chunk[..got as usize]);
        }
        unsafe { CloseHandle(h) };
        Ok(out)
    }

    pub fn read_file(path: &str) -> Result<Vec<u8>, String> {
        let h = open_file(path, GENERIC_READ, OPEN_EXISTING)?;
        let mut size: i64 = 0;
        unsafe {
            GetFileSizeEx(h, &mut size);
        }
        let mut out = Vec::with_capacity(size.max(0) as usize);
        let mut chunk = [0u8; 16 * 1024];
        loop {
            let mut got: u32 = 0;
            let ok = unsafe { ReadFile(h, chunk.as_mut_ptr(), chunk.len() as u32, &mut got, core::ptr::null()) };
            if ok == 0 || got == 0 {
                break;
            }
            out.extend_from_slice(&chunk[..got as usize]);
        }
        unsafe {
            CloseHandle(h);
        }
        Ok(out)
    }

    pub fn open_lines(path: &str) -> Result<crate::sys::FileSource, String> {
        let h = open_file(path, GENERIC_READ, OPEN_EXISTING)?;
        Ok(crate::sys::FileSource::Handle(h))
    }

    pub fn line_read(handle: isize, buf: &mut [u8], cap: usize) -> Result<usize, String> {
        let mut got: u32 = 0;
        let ok = unsafe { ReadFile(handle, buf.as_mut_ptr(), cap as u32, &mut got, core::ptr::null()) };
        if ok == 0 {
            return Err(String::from("read failed"));
        }
        Ok(got as usize)
    }

    pub fn write_file(path: &str, data: &[u8]) -> Result<(), String> {
        let h = open_file(path, GENERIC_WRITE, CREATE_ALWAYS)?;
        let mut pos = 0usize;
        let mut ok = true;
        while pos < data.len() {
            let mut wrote: u32 = 0;
            let rc = unsafe { WriteFile(h, data[pos..].as_ptr(), (data.len() - pos) as u32, &mut wrote, core::ptr::null()) };
            if rc == 0 || wrote == 0 {
                ok = false;
                break;
            }
            pos += wrote as usize;
        }
        if ok {
            // Durability before close: a power cut must not lose the write.
            let synced = unsafe { FlushFileBuffers(h) };
            if synced == 0 {
                ok = false;
            }
        }
        unsafe {
            CloseHandle(h);
        }
        if ok {
            Ok(())
        } else {
            Err(format!("cannot write {}", path))
        }
    }

    /// Append `data` to `path`, creating it when absent.
    ///
    /// `FILE_APPEND_DATA` is the Win32 equivalent of `O_APPEND`: the kernel
    /// writes at end-of-file without the caller tracking the offset.
    pub fn append_file(path: &str, data: &[u8]) -> Result<(), String> {
        const FILE_APPEND_DATA: u32 = 0x0004;
        const OPEN_ALWAYS: u32 = 4;
        let h = open_file(path, FILE_APPEND_DATA, OPEN_ALWAYS)?;
        let mut pos = 0usize;
        let mut ok = true;
        while pos < data.len() {
            let mut wrote: u32 = 0;
            let rc = unsafe { WriteFile(h, data[pos..].as_ptr(), (data.len() - pos) as u32, &mut wrote, core::ptr::null()) };
            if rc == 0 || wrote == 0 {
                ok = false;
                break;
            }
            pos += wrote as usize;
        }
        if ok {
            // Durability before close: an insert that reports success must
            // survive power loss, not just a clean exit.
            let synced = unsafe { FlushFileBuffers(h) };
            if synced == 0 {
                ok = false;
            }
        }
        unsafe {
            CloseHandle(h);
        }
        if ok {
            Ok(())
        } else {
            Err(format!("cannot append {}", path))
        }
    }

    /// The final byte, or `None` when empty/unreadable.
    pub fn tail_byte(path: &str) -> Option<u8> {
        let h = open_file(path, GENERIC_READ, OPEN_EXISTING).ok()?;
        let mut size: i64 = 0;
        unsafe {
            GetFileSizeEx(h, &mut size);
        }
        if size <= 0 {
            unsafe {
                CloseHandle(h);
            }
            return None;
        }
        unsafe {
            SetFilePointerEx(h, size - 1, core::ptr::null_mut(), FILE_BEGIN);
        }
        let mut b = [0u8; 1];
        let mut got: u32 = 0;
        let rc = unsafe { ReadFile(h, b.as_mut_ptr(), 1, &mut got, core::ptr::null()) };
        unsafe {
            CloseHandle(h);
        }
        if rc != 0 && got == 1 {
            Some(b[0])
        } else {
            None
        }
    }

    /// Size in bytes, or 0 when the file is absent or unreadable.
    pub fn file_size(path: &str) -> u64 {
        let Ok(h) = open_file(path, GENERIC_READ, OPEN_EXISTING) else {
            return 0;
        };
        let mut size: i64 = 0;
        unsafe {
            GetFileSizeEx(h, &mut size);
            CloseHandle(h);
        }
        if size < 0 {
            0
        } else {
            size as u64
        }
    }

    /// Release a handle opened by `open_lines`.
    pub fn close_handle(handle: isize) {
        unsafe {
            CloseHandle(handle);
        }
    }

    pub fn rename_file(from: &str, to: &str) -> Result<(), String> {
        let a = wide(from);
        let b = wide(to);
        let rc = unsafe { MoveFileExW(a.as_ptr(), b.as_ptr(), MOVEFILE_REPLACE_EXISTING) };
        if rc != 0 {
            Ok(())
        } else {
            Err(format!("cannot rename {} -> {}", from, to))
        }
    }

    pub fn remove_file(path: &str) -> Result<(), String> {
        let w = wide(path);
        let rc = unsafe { DeleteFileW(w.as_ptr()) };
        if rc != 0 {
            Ok(())
        } else {
            Err(format!("cannot delete {}", path))
        }
    }

    pub fn create_dir(path: &str) -> Result<(), String> {
        let w = wide(path);
        let rc = unsafe { CreateDirectoryW(w.as_ptr(), core::ptr::null()) };
        if rc != 0 {
            Ok(())
        } else {
            Err(format!("cannot create directory {}", path))
        }
    }

    pub fn is_dir(path: &str) -> bool {
        let w = wide(path);
        let attrs = unsafe { GetFileAttributesW(w.as_ptr()) };
        attrs != u32::MAX && attrs & FILE_ATTRIBUTE_DIRECTORY != 0
    }

    pub fn is_file(path: &str) -> bool {
        let w = wide(path);
        let attrs = unsafe { GetFileAttributesW(w.as_ptr()) };
        attrs != u32::MAX && attrs & FILE_ATTRIBUTE_DIRECTORY == 0
    }

    pub fn list_dir(dir: &str) -> Result<Vec<String>, String> {
        let pattern = super::join(dir, "*");
        let w = wide(&pattern);
        let mut data: FindData = unsafe { core::mem::zeroed() };
        let h = unsafe { FindFirstFileW(w.as_ptr(), &mut data) };
        if h == INVALID_HANDLE_VALUE {
            return Err(format!("cannot list {}", dir));
        }
        let mut out = Vec::new();
        loop {
            let n = data.name.iter().position(|&c| c == 0).unwrap_or(data.name.len());
            let name = from_wide(&data.name[..n]);
            if name != "." && name != ".." {
                out.push(name);
            }
            if unsafe { FindNextFileW(h, &mut data) } == 0 {
                break;
            }
        }
        unsafe {
            FindClose(h);
        }
        Ok(out)
    }

    pub fn read_stdin(chunk: &mut [u8]) -> Result<usize, String> {
        let h = unsafe { GetStdHandle(0xFFFF_FFF6) }; // STD_INPUT_HANDLE
        let mut got: u32 = 0;
        let ok = unsafe { ReadFile(h, chunk.as_mut_ptr(), chunk.len() as u32, &mut got, core::ptr::null()) };
        if ok == 0 {
            return Ok(0);
        }
        Ok(got as usize)
    }

    pub fn write_stdout(bytes: &[u8]) {
        let h = unsafe { GetStdHandle(0xFFFF_FFF5) }; // STD_OUTPUT_HANDLE
        write_handle(h, bytes);
    }

    pub fn write_stderr(bytes: &[u8]) {
        let h = unsafe { GetStdHandle(0xFFFF_FFF4) }; // STD_ERROR_HANDLE
        write_handle(h, bytes);
    }

    fn write_handle(h: isize, mut bytes: &[u8]) {
        while !bytes.is_empty() {
            let mut wrote: u32 = 0;
            let rc = unsafe { WriteFile(h, bytes.as_ptr(), bytes.len() as u32, &mut wrote, core::ptr::null()) };
            if rc == 0 || wrote == 0 {
                return;
            }
            bytes = &bytes[wrote as usize..];
        }
    }

    pub fn pid() -> u32 {
        unsafe { GetProcessId() }
    }

    pub fn now_millis() -> u64 {
        let mut ft: u64 = 0;
        unsafe {
            GetSystemTimeAsFileTime(&mut ft);
        }
        // 100ns intervals since 1601-01-01 → ms since 1970-01-01.
        const EPOCH_DIFF_MS: u64 = 11_644_473_600_000;
        ft / 10_000 - EPOCH_DIFF_MS
    }

    pub fn args() -> Vec<String> {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetCommandLineW() -> *const u16;
        }
        let mut argc: i32 = 0;
        let line = unsafe { GetCommandLineW() };
        let argv = unsafe { CommandLineToArgvW(line, &mut argc) };
        let mut out = Vec::new();
        if argv.is_null() {
            return out;
        }
        for i in 0..argc.max(0) as usize {
            let p = unsafe { *argv.add(i) };
            let mut len = 0usize;
            while unsafe { *p.add(len) } != 0 {
                len += 1;
            }
            let slice = unsafe { core::slice::from_raw_parts(p, len) };
            out.push(from_wide(slice));
        }
        // CommandLineToArgvW allocates with LocalAlloc; leaking a few hundred
        // bytes once per process is fine for a short-lived CLI.
        out
    }

    // ---- TCP (for `serve`) ------------------------------------------------

    #[repr(C)]
    struct WsaData {
        data: [u8; 512],
    }

    #[repr(C)]
    struct SockAddrIn {
        family: u16,
        port: u16,
        addr: [u8; 4],
        _pad: [u8; 8],
    }

    #[repr(C)]
    struct PollFd {
        sock: usize,
        events: i16,
        revents: i16,
    }

    #[link(name = "ws2_32")]
    extern "system" {
        fn WSAStartup(version: u16, data: *mut WsaData) -> i32;
        fn socket(domain: i32, ty: i32, protocol: i32) -> usize;
        fn bind(sock: usize, addr: *const SockAddrIn, len: i32) -> i32;
        fn listen(sock: usize, backlog: i32) -> i32;
        fn accept(sock: usize, addr: *mut core::ffi::c_void, len: *mut i32) -> usize;
        fn closesocket(sock: usize) -> i32;
        fn recv(sock: usize, buf: *mut u8, len: i32, flags: i32) -> i32;
        fn send(sock: usize, buf: *const u8, len: i32, flags: i32) -> i32;
        fn WSAPoll(fds: *mut PollFd, count: u32, timeout: i32) -> i32;
        fn setsockopt(
            sock: usize,
            level: i32,
            name: i32,
            value: *const core::ffi::c_void,
            len: i32,
        ) -> i32;
        fn htons(value: u16) -> u16;
        fn WSAGetLastError() -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetFullPathNameW(
            src: *const u16,
            len: u32,
            out: *mut u16,
            file_part: *mut *mut u16,
        ) -> u32;
    }

    const AF_INET: i32 = 2;
    const SOCK_STREAM: i32 = 1;
    const SOL_SOCKET: i32 = 0xFFFF;
    const SO_REUSEADDR: i32 = 4;
    const POLLRDNORM: i16 = 0x0100;
    const WSAEINTR: i32 = 10004;
    const IPPROTO_TCP: i32 = 6;
    const TCP_NODELAY: i32 = 1;

    fn wsa_error(op: &str) -> String {
        let code = unsafe { WSAGetLastError() };
        format!("{}: winsock {}", op, code)
    }

    pub(super) fn net_startup() -> Result<(), String> {
        let mut data = WsaData { data: [0; 512] };
        let rc = unsafe { WSAStartup(0x0202, &mut data) };
        if rc != 0 {
            return Err(format!("WSAStartup failed: {}", rc));
        }
        Ok(())
    }

    pub(super) fn tcp_listen(ip: [u8; 4], port: u16) -> Result<usize, String> {
        let sock = unsafe { socket(AF_INET, SOCK_STREAM, 0) };
        if sock == usize::MAX {
            return Err(wsa_error("socket"));
        }
        let on: i32 = 1;
        let rc = unsafe {
            setsockopt(
                sock,
                SOL_SOCKET,
                SO_REUSEADDR,
                &on as *const i32 as *const core::ffi::c_void,
                4,
            )
        };
        if rc != 0 {
            let e = wsa_error("setsockopt");
            unsafe { closesocket(sock) };
            return Err(e);
        }
        // Same delayed-ACK stall as unix: turn Nagle off (see unix tcp_listen).
        let rc = unsafe {
            setsockopt(
                sock,
                IPPROTO_TCP,
                TCP_NODELAY,
                &on as *const i32 as *const core::ffi::c_void,
                4,
            )
        };
        if rc != 0 {
            let e = wsa_error("setsockopt TCP_NODELAY");
            unsafe { closesocket(sock) };
            return Err(e);
        }
        let addr = SockAddrIn {
            family: AF_INET as u16,
            port: port.to_be(),
            addr: ip,
            _pad: [0; 8],
        };
        if unsafe { bind(sock, &addr, 16) } != 0 {
            let e = wsa_error("bind");
            unsafe { closesocket(sock) };
            return Err(e);
        }
        if unsafe { listen(sock, 64) } != 0 {
            let e = wsa_error("listen");
            unsafe { closesocket(sock) };
            return Err(e);
        }
        Ok(sock)
    }

    pub(super) fn accept_fd(sock: usize) -> Result<usize, String> {
        loop {
            let c = unsafe { accept(sock, core::ptr::null_mut(), core::ptr::null_mut()) };
            if c != usize::MAX {
                return Ok(c);
            }
            let code = unsafe { WSAGetLastError() };
            if code == WSAEINTR {
                continue;
            }
            return Err(format!("accept: winsock {}", code));
        }
    }

    pub(super) fn read_fd(sock: usize, buf: &mut [u8]) -> Result<usize, String> {
        loop {
            let n = unsafe { recv(sock, buf.as_mut_ptr(), buf.len() as i32, 0) };
            if n > 0 {
                return Ok(n as usize);
            }
            if n == 0 {
                return Ok(0); // orderly EOF
            }
            let code = unsafe { WSAGetLastError() };
            if code == WSAEINTR {
                continue;
            }
            return Err(format!("recv: winsock {}", code));
        }
    }

    pub(super) fn write_fd(sock: usize, mut buf: &[u8]) -> Result<(), String> {
        while !buf.is_empty() {
            let n = unsafe { send(sock, buf.as_ptr(), buf.len() as i32, 0) };
            if n > 0 {
                buf = &buf[n as usize..];
                continue;
            }
            if n == 0 {
                return Err(String::from("send: connection closed"));
            }
            let code = unsafe { WSAGetLastError() };
            if code == WSAEINTR {
                continue;
            }
            return Err(format!("send: winsock {}", code));
        }
        Ok(())
    }

    pub(super) fn wait_readable(sock: usize, timeout_ms: i32) -> Result<bool, String> {
        let mut pfd = PollFd {
            sock,
            events: POLLRDNORM,
            revents: 0,
        };
        loop {
            let r = unsafe { WSAPoll(&mut pfd, 1, timeout_ms) };
            if r > 0 {
                return Ok(true);
            }
            if r == 0 {
                return Ok(false);
            }
            let code = unsafe { WSAGetLastError() };
            if code == WSAEINTR {
                continue;
            }
            return Err(format!("WSAPoll: winsock {}", code));
        }
    }

    pub(super) fn close_fd(sock: usize) {
        unsafe {
            closesocket(sock);
        }
    }

    pub(super) fn realpath_of(path: &str) -> Result<String, String> {
        let mut w: Vec<u16> = path.encode_utf16().collect();
        w.push(0);
        let mut buf = [0u16; 4096];
        let n = unsafe {
            GetFullPathNameW(w.as_ptr(), 4096, buf.as_mut_ptr(), core::ptr::null_mut())
        };
        if n == 0 || n >= 4096 {
            return Err(format!("GetFullPathNameW failed for '{}'", path));
        }
        Ok(String::from_utf16_lossy(&buf[..n as usize]))
    }
}
