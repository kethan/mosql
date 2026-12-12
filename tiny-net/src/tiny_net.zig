// tiny_net.zig — dual-mode networking core for Zig 0.17.1 + scriptc FFI.
//
// Rules (kept deliberately):
//   * No @cImport, no std.net, no std.Io, no std.fmt, no error unions (!T).
//   * All OS entry points are declared extern with callconv(.c) / (.winapi).
//   * Fixed stack buffers only on the hot path; caller supplies out buffers.
//   * Every C-ABI export matches a scriptc FFI manifest ABI class:
//       string        -> (const uint8_t *, size_t)
//       bytes         -> (const uint8_t *, size_t)
//       mutable-bytes -> (uint8_t *, size_t)   [writable borrow]
//       i64 / pointer -> 64-bit (ffi_format 7, TS bigint)
//
// Build objects:
//   zig build-obj src/tiny_net.zig -target x86_64-linux-gnu   -lc -O ReleaseSmall -fstrip
//   zig build-obj src/tiny_net.zig -target x86_64-windows-gnu    -O ReleaseSmall -fstrip
//   zig build-obj src/tiny_net.zig -target aarch64-macos      -lc -O ReleaseSmall -fstrip

const builtin = @import("builtin");
const is_win = builtin.os.tag == .windows;
const is_mac = builtin.os.tag == .macos;

// The mingw-built object references `___chkstk_ms` (LLVM emits a stack probe
// for >4 KB frames), which normally comes from libgcc — but the Windows
// release links with MSVC's link.exe, which has no libgcc. Export it here:
// probe-only, SP unchanged on return, ported verbatim from zig's compiler_rt
// `win_probe_stack_only` (x86_64). Windows-only — every other target
// dead-code-eliminates this, so the linux/mac objects stay byte-identical.
comptime {
    if (is_win) @export(&___chkstk_ms, .{ .name = "___chkstk_ms", .linkage = .strong });
}

fn ___chkstk_ms() callconv(.naked) void {
    asm volatile (
        \\ pushq %%rcx
        \\ pushq %%rax
        \\ cmpq $0x1000, %%rax
        \\ leaq 24(%%rsp), %%rcx
        \\ jb 1f
        \\ 2:
        \\ subq $0x1000, %%rcx
        \\ testq %%rcx, (%%rcx)
        \\ subq $0x1000, %%rax
        \\ cmpq $0x1000, %%rax
        \\ ja 2b
        \\ 1:
        \\ subq %%rax, %%rcx
        \\ testq %%rcx, (%%rcx)
        \\ popq %%rax
        \\ popq %%rcx
        \\ retq
    );
}

// ---------------------------------------------------------------------------
// Small byte helpers (no std.fmt / no std.mem on purpose)
// ---------------------------------------------------------------------------

fn eql(a: []const u8, b: []const u8) bool {
    if (a.len != b.len) return false;
    var i: usize = 0;
    while (i < a.len) : (i += 1) if (a[i] != b[i]) return false;
    return true;
}

fn eqlCI(a: []const u8, b: []const u8) bool {
    if (a.len != b.len) return false;
    var i: usize = 0;
    while (i < a.len) : (i += 1) {
        var x: u8 = a[i];
        var y: u8 = b[i];
        if (x >= 'A' and x <= 'Z') x = x + 32;
        if (y >= 'A' and y <= 'Z') y = y + 32;
        if (x != y) return false;
    }
    return true;
}

fn endsWithCI(s: []const u8, suffix: []const u8) bool {
    if (s.len < suffix.len) return false;
    return eqlCI(s[s.len - suffix.len ..], suffix);
}

fn indexOf(hay: []const u8, needle: []const u8) ?usize {
    if (needle.len == 0 or hay.len < needle.len) return null;
    var i: usize = 0;
    while (i + needle.len <= hay.len) : (i += 1) {
        if (eql(hay[i .. i + needle.len], needle)) return i;
    }
    return null;
}

/// "42" style decimal rendering into buf; returns the written slice.
fn writeDec(buf: []u8, value: u64) []const u8 {
    if (buf.len == 0) return "";
    if (value == 0) {
        buf[0] = '0';
        return buf[0..1];
    }
    var v: u64 = value;
    var digits: [20]u8 = undefined;
    var n: usize = 0;
    while (v > 0) : (v /= 10) {
        digits[n] = @intCast(v % 10 + '0');
        n += 1;
    }
    var i: usize = 0;
    while (i < n) : (i += 1) buf[i] = digits[n - 1 - i];
    return buf[0..n];
}

fn copyInto(dst: []u8, src: []const u8) usize {
    const n = if (src.len < dst.len) src.len else dst.len;
    var i: usize = 0;
    while (i < n) : (i += 1) dst[i] = src[i];
    return n;
}

// ---------------------------------------------------------------------------
// FileStream — OS file API with zero Zig-std dependencies
// ---------------------------------------------------------------------------

const HANDLE = ?*anyopaque;
const INVALID_HANDLE: HANDLE = @ptrFromInt(~@as(usize, 0));

extern "kernel32" fn CreateFileA(name: [*:0]const u8, access: u32, share: u32, sec: ?*anyopaque, disp: u32, flags: u32, tmpl: HANDLE) callconv(.winapi) HANDLE;
extern "kernel32" fn ReadFile(h: HANDLE, buf: [*]u8, len: u32, read: *u32, ov: ?*anyopaque) callconv(.winapi) i32;
extern "kernel32" fn WriteFile(h: HANDLE, buf: [*]const u8, len: u32, written: *u32, ov: ?*anyopaque) callconv(.winapi) i32;
extern "kernel32" fn CloseHandle(h: HANDLE) callconv(.winapi) i32;
extern "kernel32" fn GetFileSizeEx(h: HANDLE, sz: *i64) callconv(.winapi) i32;

extern "c" fn open(path: [*:0]const u8, flags: i32, ...) i32;
extern "c" fn read(fd: i32, buf: [*]u8, count: usize) isize;
extern "c" fn write(fd: i32, buf: [*]const u8, count: usize) isize;
extern "c" fn close(fd: i32) i32;
extern "c" fn lseek(fd: i32, off: i64, whence: i32) i64;

pub const FileStream = struct {
    handle: usize,

    pub fn openRead(path: [*:0]const u8) ?FileStream {
        if (comptime is_win) {
            const h = CreateFileA(path, 0x80000000, 1, null, 3, 0x08000000, null);
            if (h == null or h == INVALID_HANDLE) return null;
            return .{ .handle = @intFromPtr(h) };
        } else {
            const fd = open(path, 0); // O_RDONLY
            if (fd < 0) return null;
            return .{ .handle = @intCast(fd) };
        }
    }

    pub fn openWrite(path: [*:0]const u8) ?FileStream {
        if (comptime is_win) {
            const h = CreateFileA(path, 0x40000000, 0, null, 2, 0x08000000, null);
            if (h == null or h == INVALID_HANDLE) return null;
            return .{ .handle = @intFromPtr(h) };
        } else {
            // O_WRONLY | O_CREAT | O_TRUNC (0x241 Linux, 0x601 macOS)
            const flags: i32 = if (is_mac) 0x601 else 0x241;
            const fd = open(path, flags, @as(u32, 0o644));
            if (fd < 0) return null;
            return .{ .handle = @intCast(fd) };
        }
    }

    pub fn readChunk(self: FileStream, buf: []u8) i32 {
        if (comptime is_win) {
            var n: u32 = 0;
            if (ReadFile(@ptrFromInt(self.handle), buf.ptr, @intCast(buf.len), &n, null) == 0) return -1;
            return @intCast(n);
        } else {
            const n = read(@intCast(self.handle), buf.ptr, buf.len);
            if (n < 0) return -1;
            return @intCast(n);
        }
    }

    pub fn writeAll(self: FileStream, data: []const u8) bool {
        var sent: usize = 0;
        while (sent < data.len) {
            if (comptime is_win) {
                var wr: u32 = 0;
                if (WriteFile(@ptrFromInt(self.handle), data.ptr + sent, @intCast(data.len - sent), &wr, null) == 0 or wr == 0) return false;
                sent += wr;
            } else {
                const wn = write(@intCast(self.handle), data.ptr + sent, data.len - sent);
                if (wn <= 0) return false;
                sent += @intCast(wn);
            }
        }
        return true;
    }

    pub fn closeStream(self: FileStream) void {
        if (comptime is_win) {
            _ = CloseHandle(@ptrFromInt(self.handle));
        } else {
            _ = close(@intCast(self.handle));
        }
    }
};

/// Copy src -> dst through a 128 KB sequential buffer; returns bytes copied or a negative code.
pub fn streamCopy(src_path: [*:0]const u8, dst_path: [*:0]const u8) i64 {
    const in_f = FileStream.openRead(src_path) orelse return -1;
    defer in_f.closeStream();
    const out_f = FileStream.openWrite(dst_path) orelse return -2;
    defer out_f.closeStream();

    var buf: [128 * 1024]u8 = undefined;
    var total: i64 = 0;
    while (true) {
        const n = in_f.readChunk(&buf);
        if (n < 0) return -3;
        if (n == 0) break;
        if (!out_f.writeAll(buf[0..@intCast(n)])) return -4;
        total += n;
    }
    return total;
}

// NUL-terminated stack copy for OS APIs that want C strings.
fn withCString(path: []const u8, buf: *[1024]u8, out: *[*:0]const u8) bool {
    if (path.len + 1 > buf.len) return false;
    var i: usize = 0;
    while (i < path.len) : (i += 1) buf[i] = path[i];
    buf[path.len] = 0;
    out.* = @ptrCast(buf);
    return true;
}

// ---------------------------------------------------------------------------
// Sockets — POSIX vs Winsock behind one tiny surface
// ---------------------------------------------------------------------------

const c = struct {
    extern "c" fn socket(family: i32, typ: i32, proto: i32) i32;
    extern "c" fn bind(fd: i32, addr: [*]const u8, len: u32) i32;
    extern "c" fn listen(fd: i32, backlog: i32) i32;
    extern "c" fn accept(fd: i32, addr: ?[*]u8, len: ?[*]u32) i32;
    extern "c" fn recv(fd: i32, buf: [*]u8, len: usize, flags: i32) isize;
    extern "c" fn send(fd: i32, buf: [*]const u8, len: usize, flags: i32) isize;
    extern "c" fn close(fd: i32) i32;
};

const w = struct {
    extern "ws2_32" fn WSAStartup(ver: u16, data: [*]u8) i32;
    extern "ws2_32" fn WSACleanup() i32;
    extern "ws2_32" fn socket(family: i32, typ: i32, proto: i32) usize;
    extern "ws2_32" fn bind(s: usize, addr: [*]const u8, len: i32) i32;
    extern "ws2_32" fn listen(s: usize, backlog: i32) i32;
    extern "ws2_32" fn accept(s: usize, addr: ?[*]u8, len: ?[*]i32) usize;
    extern "ws2_32" fn recv(s: usize, buf: [*]u8, len: i32, flags: i32) i32;
    extern "ws2_32" fn send(s: usize, buf: [*]const u8, len: i32, flags: i32) i32;
    extern "ws2_32" fn closesocket(s: usize) i32;
};

var wsa_ready: bool = false;

fn netStartup() void {
    if (comptime is_win) {
        if (!wsa_ready) {
            var data: [512]u8 = undefined;
            _ = w.WSAStartup(0x0202, &data); // Winsock 2.2
            wsa_ready = true;
        }
    }
}

/// Create a listening TCP socket on 0.0.0.0:port; returns handle or -1.
pub fn netListen(port: u32) i64 {
    netStartup();
    var sa: [16]u8 = undefined;
    @memset(&sa, 0);
    const p: u16 = @intCast(port);
    if (comptime is_mac) {
        sa[0] = 16; // sin_len (BSD)
        sa[1] = 2; // AF_INET
        sa[2] = @intCast(p >> 8);
        sa[3] = @intCast(p & 0xff);
    } else {
        sa[0] = 2; // AF_INET (little-endian hosts)
        sa[1] = 0;
        sa[2] = @intCast(p >> 8);
        sa[3] = @intCast(p & 0xff);
    }
    if (comptime is_win) {
        const s = w.socket(2, 1, 0); // AF_INET, SOCK_STREAM
        if (s == ~@as(usize, 0)) return -1;
        if (w.bind(s, &sa, 16) != 0) {
            _ = w.closesocket(s);
            return -1;
        }
        if (w.listen(s, 16) != 0) {
            _ = w.closesocket(s);
            return -1;
        }
        return @bitCast(s);
    } else {
        const s = c.socket(2, 1, 0);
        if (s < 0) return -1;
        if (c.bind(s, &sa, 16) != 0) {
            _ = c.close(s);
            return -1;
        }
        if (c.listen(s, 16) != 0) {
            _ = c.close(s);
            return -1;
        }
        return s;
    }
}

/// Blocking accept; returns client handle or -1.
pub fn netAccept(listen_handle: i64) i64 {
    if (comptime is_win) {
        const s: usize = @bitCast(listen_handle);
        const a = w.accept(s, null, null);
        if (a == ~@as(usize, 0)) return -1;
        return @bitCast(a);
    } else {
        const a = c.accept(@intCast(listen_handle), null, null);
        if (a < 0) return -1;
        return a;
    }
}

pub fn netRecv(handle: i64, buf: []u8) i32 {
    if (comptime is_win) {
        const n = w.recv(@bitCast(handle), buf.ptr, @intCast(buf.len), 0);
        if (n < 0) return -1;
        return n;
    } else {
        const n = c.recv(@intCast(handle), buf.ptr, buf.len, 0);
        if (n < 0) return -1;
        return @intCast(n);
    }
}

pub fn netSend(handle: i64, data: []const u8) i32 {
    var sent: usize = 0;
    while (sent < data.len) {
        if (comptime is_win) {
            const n = w.send(@bitCast(handle), data.ptr + sent, @intCast(data.len - sent), 0);
            if (n <= 0) return -1;
            sent += @intCast(n);
        } else {
            const n = c.send(@intCast(handle), data.ptr + sent, data.len - sent, 0);
            if (n <= 0) return -1;
            sent += @intCast(n);
        }
    }
    return @intCast(sent);
}

pub fn netClose(handle: i64) void {
    if (handle < 0) return;
    if (comptime is_win) {
        _ = w.closesocket(@bitCast(handle));
    } else {
        _ = c.close(@intCast(handle));
    }
}

// ---------------------------------------------------------------------------
// HTTP server: zero-alloc request parsing from a 16 KB stack buffer
// ---------------------------------------------------------------------------

fn reasonPhrase(status: u32) []const u8 {
    return switch (status) {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        301 => "Moved Permanently",
        302 => "Found",
        304 => "Not Modified",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Payload Too Large",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        else => "Unknown",
    };
}

fn mimeType(path: []const u8) []const u8 {
    if (endsWithCI(path, ".html") or endsWithCI(path, ".htm")) return "text/html; charset=utf-8";
    if (endsWithCI(path, ".css")) return "text/css; charset=utf-8";
    if (endsWithCI(path, ".js")) return "text/javascript; charset=utf-8";
    if (endsWithCI(path, ".json")) return "application/json; charset=utf-8";
    if (endsWithCI(path, ".svg")) return "image/svg+xml";
    if (endsWithCI(path, ".png")) return "image/png";
    if (endsWithCI(path, ".jpg") or endsWithCI(path, ".jpeg")) return "image/jpeg";
    if (endsWithCI(path, ".webp")) return "image/webp";
    if (endsWithCI(path, ".wasm")) return "application/wasm";
    if (endsWithCI(path, ".ico")) return "image/x-icon";
    if (endsWithCI(path, ".txt")) return "text/plain; charset=utf-8";
    return "application/octet-stream";
}

fn sendStatusLine(client: i64, status: u32) bool {
    var head: [128]u8 = undefined;
    var n: usize = 0;
    n += copyInto(head[n..], "HTTP/1.1 ");
    n += copyInto(head[n..], writeDec(head[n..], status));
    n += copyInto(head[n..], " ");
    n += copyInto(head[n..], reasonPhrase(status));
    n += copyInto(head[n..], "\r\n");
    return netSend(client, head[0..n]) >= 0;
}

const RecvResult = struct {
    rc: i32, // 0 ok, -1 malformed, -2 body too large, -3 connection error
    method_len: usize,
    path_len: usize,
    query_len: usize,
    body_len: usize,
};

/// Read one request from the wire into the caller's fixed buffers.
fn recvRequestCore(
    client: i64,
    method_out: []u8,
    path_out: []u8,
    query_out: []u8,
    body_out: []u8,
) RecvResult {
    var buf: [16 * 1024]u8 = undefined;
    var have: usize = 0;

    // Read until the header terminator.
    var hdr_end: usize = 0;
    while (have < buf.len) {
        if (have >= 4) {
            var i: usize = 4;
            while (i <= have) : (i += 1) {
                if (buf[i - 4] == '\r' and buf[i - 3] == '\n' and buf[i - 2] == '\r' and buf[i - 1] == '\n') {
                    hdr_end = i;
                    break;
                }
            }
            if (hdr_end != 0) break;
        }
        const n = netRecv(client, buf[have..]);
        if (n < 0) return .{ .rc = -3, .method_len = 0, .path_len = 0, .query_len = 0, .body_len = 0 };
        if (n == 0) return .{ .rc = -3, .method_len = 0, .path_len = 0, .query_len = 0, .body_len = 0 };
        have += @intCast(n);
    }
    if (hdr_end == 0) return .{ .rc = -1, .method_len = 0, .path_len = 0, .query_len = 0, .body_len = 0 };

    // Request line: METHOD SP PATH[?QUERY] SP VERSION
    var line_end: usize = 0;
    while (line_end + 1 < hdr_end) : (line_end += 1) {
        if (buf[line_end] == '\r' and buf[line_end + 1] == '\n') break;
    }
    if (line_end + 1 >= hdr_end) return .{ .rc = -1, .method_len = 0, .path_len = 0, .query_len = 0, .body_len = 0 };
    const req_line = buf[0..line_end];

    var sp1: usize = 0;
    while (sp1 < req_line.len and req_line[sp1] != ' ') : (sp1 += 1) {}
    if (sp1 == 0 or sp1 >= req_line.len) return .{ .rc = -1, .method_len = 0, .path_len = 0, .query_len = 0, .body_len = 0 };
    var sp2: usize = sp1 + 1;
    while (sp2 < req_line.len and req_line[sp2] != ' ') : (sp2 += 1) {}
    if (sp2 <= sp1 + 1 or sp2 >= req_line.len) return .{ .rc = -1, .method_len = 0, .path_len = 0, .query_len = 0, .body_len = 0 };

    const m_len = copyInto(method_out, req_line[0..sp1]);
    if (m_len != sp1) return .{ .rc = -1, .method_len = 0, .path_len = 0, .query_len = 0, .body_len = 0 };

    const target = req_line[sp1 + 1 .. sp2];
    const qmark = indexOf(target, "?");
    const raw_path = if (qmark) |q| target[0..q] else target;
    const raw_query = if (qmark) |q| target[q + 1 ..] else "";
    const p_len = copyInto(path_out, raw_path);
    if (p_len != raw_path.len) return .{ .rc = -1, .method_len = 0, .path_len = 0, .query_len = 0, .body_len = 0 };
    const q_len = copyInto(query_out, raw_query);
    if (q_len != raw_query.len) return .{ .rc = -1, .method_len = 0, .path_len = 0, .query_len = 0, .body_len = 0 };

    // Content-Length (case-insensitive).
    var body_len: usize = 0;
    var pos: usize = line_end + 2;
    while (pos + 2 < hdr_end) {
        var eol: usize = pos;
        while (eol + 1 < hdr_end) : (eol += 1) {
            if (buf[eol] == '\r' and buf[eol + 1] == '\n') break;
        }
        if (eol + 1 >= hdr_end) break;
        const field = buf[pos..eol];
        if (field.len > 15 and eqlCI(field[0..15], "content-length:")) {
            var i: usize = 15;
            while (i < field.len and (field[i] == ' ' or field[i] == '\t')) : (i += 1) {}
            var v: usize = 0;
            var any_digit: bool = false;
            while (i < field.len) : (i += 1) {
                const ch = field[i];
                if (ch < '0' or ch > '9') break;
                v = v * 10 + (ch - '0');
                any_digit = true;
            }
            if (any_digit) body_len = v;
        }
        if (eol == pos) break; // empty line (end of headers)
        pos = eol + 2;
    }
    if (body_len > body_out.len) return .{ .rc = -2, .method_len = m_len, .path_len = p_len, .query_len = q_len, .body_len = 0 };

    // Read the remainder of the body (some may already sit in buf).
    var got: usize = 0;
    const in_buf = have - hdr_end;
    if (in_buf > 0) {
        const take = if (in_buf < body_len) in_buf else body_len;
        _ = copyInto(body_out[0..take], buf[hdr_end .. hdr_end + take]);
        got = take;
    }
    while (got < body_len) {
        const n = netRecv(client, body_out[got..body_len]);
        if (n < 0) return .{ .rc = -3, .method_len = m_len, .path_len = p_len, .query_len = q_len, .body_len = got };
        if (n == 0) return .{ .rc = -3, .method_len = m_len, .path_len = p_len, .query_len = q_len, .body_len = got };
        got += @intCast(n);
    }
    return .{ .rc = 0, .method_len = m_len, .path_len = p_len, .query_len = q_len, .body_len = body_len };
}

/// C-facing reader: NUL-terminates the text fields and returns the body
/// length (>= 0) on success or a negative error code.
pub fn serverRecvRequest(
    client: i64,
    method_out: []u8,
    path_out: []u8,
    query_out: []u8,
    body_out: []u8,
) i32 {
    const r = recvRequestCore(client, method_out, path_out, query_out, body_out);
    if (r.rc < 0) return r.rc;
    if (r.method_len < method_out.len) method_out[r.method_len] = 0 else return -1;
    if (r.path_len < path_out.len) path_out[r.path_len] = 0 else return -1;
    if (r.query_len < query_out.len) query_out[r.query_len] = 0 else return -1;
    return @intCast(r.body_len);
}

fn respondHead(client: i64, status: u32, content_len: usize, content_type: []const u8) bool {
    var head: [512]u8 = undefined;
    var n: usize = 0;
    n += copyInto(head[n..], "HTTP/1.1 ");
    n += copyInto(head[n..], writeDec(head[n..], status));
    n += copyInto(head[n..], " ");
    n += copyInto(head[n..], reasonPhrase(status));
    n += copyInto(head[n..], "\r\nContent-Length: ");
    n += copyInto(head[n..], writeDec(head[n..], @intCast(content_len)));
    n += copyInto(head[n..], "\r\nConnection: close\r\n");
    if (content_type.len > 0) {
        n += copyInto(head[n..], "Content-Type: ");
        n += copyInto(head[n..], content_type);
        n += copyInto(head[n..], "\r\n");
    }
    n += copyInto(head[n..], "\r\n");
    return netSend(client, head[0..n]) >= 0;
}

/// Full HTTP response with an in-memory body (no content type).
pub fn serverRespond(client: i64, status: u32, body: []const u8) i32 {
    if (!respondHead(client, status, body.len, "")) return -1;
    if (body.len > 0 and netSend(client, body) < 0) return -1;
    return 0;
}

/// Full HTTP response with an explicit content type (JSON, text, ...).
pub fn serverRespondTyped(client: i64, status: u32, body: []const u8, content_type: []const u8) i32 {
    if (!respondHead(client, status, body.len, content_type)) return -1;
    if (body.len > 0 and netSend(client, body) < 0) return -1;
    return 0;
}

/// Static file serving: `/` -> /index.html, `..` segments -> 403, missing -> 404.
/// Streams through a 32 KB stack buffer; supports GET and HEAD.
pub fn serverSendFile(client: i64, root: []const u8, req_path: []const u8, is_head: bool) i32 {
    // Reject traversal before touching the filesystem.
    var i: usize = 0;
    var seg_start: usize = 0;
    while (i <= req_path.len) : (i += 1) {
        const at_end = i == req_path.len;
        if (at_end or req_path[i] == '/' or req_path[i] == '\\') {
            const seg = req_path[seg_start..i];
            if (eql(seg, "..")) {
                _ = serverRespond(client, 403, "forbidden\n");
                return 403;
            }
            seg_start = i + 1;
        }
    }

    // Build root + relative path on the stack.
    var full: [1024]u8 = undefined;
    var n: usize = 0;
    n += copyInto(full[n..], root);
    while (n > 0 and full[n - 1] == '/') n -= 1;
    if (req_path.len == 0 or eql(req_path, "/")) {
        n += copyInto(full[n..], "/index.html");
    } else {
        n += copyInto(full[n..], req_path);
    }
    full[n] = 0;
    var cpath: [*:0]const u8 = undefined;
    if (!withCString(full[0..n], &full, &cpath)) {
        _ = serverRespond(client, 404, "not found\n");
        return 404;
    }

    const f = FileStream.openRead(cpath) orelse {
        _ = serverRespond(client, 404, "not found\n");
        return 404;
    };
    defer f.closeStream();

    // Size via lseek (POSIX) / GetFileSizeEx (Windows).
    var size: u64 = 0;
    if (comptime is_win) {
        var sz: i64 = 0;
        if (GetFileSizeEx(@ptrFromInt(f.handle), &sz) != 0 and sz >= 0) size = @intCast(sz);
    } else {
        const end = lseek(@intCast(f.handle), 0, 2); // SEEK_END
        if (end > 0) size = @intCast(end);
        _ = lseek(@intCast(f.handle), 0, 0); // SEEK_SET
    }

    if (!respondHead(client, 200, @intCast(size), mimeType(req_path))) return -1;
    if (is_head) return 0;

    var buf: [32 * 1024]u8 = undefined;
    while (true) {
        const r = f.readChunk(&buf);
        if (r < 0) return -1;
        if (r == 0) break;
        if (netSend(client, buf[0..@intCast(r)]) < 0) return -1;
    }
    return 200;
}

/// Pure-Zig handler context (used by listenAndServe).
pub const Context = struct {
    client: i64,
    method: []const u8,
    path: []const u8,
    query: []const u8,
    body: []const u8,
    root: []const u8,

    pub fn text(self: *Context, status: u32, body: []const u8) void {
        _ = serverRespondTyped(self.client, status, body, "text/plain; charset=utf-8");
    }

    pub fn json(self: *Context, status: u32, body: []const u8) void {
        _ = serverRespondTyped(self.client, status, body, "application/json; charset=utf-8");
    }

    pub fn serveStatic(self: *Context) void {
        _ = serverSendFile(self.client, self.root, self.path, eql(self.method, "HEAD"));
    }
};

/// Blocking accept loop with a per-connection handler (pure Zig API).
pub fn listenAndServe(port: u16, public_dir: []const u8, handler: *const fn (*Context) void) i32 {
    const lfd = netListen(port);
    if (lfd < 0) return -1;
    defer netClose(lfd);

    var method: [16]u8 = undefined;
    var path: [2048]u8 = undefined;
    var query: [1024]u8 = undefined;
    var body: [64 * 1024]u8 = undefined;

    while (true) {
        const client = netAccept(lfd);
        if (client < 0) return -2;
        defer netClose(client);

        const r = recvRequestCore(client, &method, &path, &query, &body);
        if (r.rc != 0) {
            _ = serverRespond(client, 400, "bad request\n");
            continue;
        }
        var ctx = Context{
            .client = client,
            .method = method[0..r.method_len],
            .path = path[0..r.path_len],
            .query = query[0..r.query_len],
            .body = body[0..r.body_len],
            .root = public_dir,
        };
        handler(&ctx);
    }
}

// ---------------------------------------------------------------------------
// HTTP client
// ---------------------------------------------------------------------------

var last_body_len: i32 = 0;

/// Bytes the last tn_http_request produced (may exceed the out buffer cap).
export fn tn_http_last_body_len() callconv(.c) i32 {
    return last_body_len;
}

const WriteCtx = struct {
    out: [*]u8,
    cap: usize,
    total: usize,
};

fn curlWriteFn(ptr: [*]const u8, size: usize, nmemb: usize, userdata: ?*anyopaque) callconv(.c) usize {
    const total_in = size * nmemb;
    if (userdata == null) return total_in;
    const ctx: *WriteCtx = @ptrCast(@alignCast(userdata.?));
    var i: usize = 0;
    while (i < total_in) : (i += 1) {
        if (ctx.total < ctx.cap) {
            ctx.out[ctx.total] = ptr[i];
        }
        ctx.total += 1;
    }
    return total_in;
}

// ---- Linux: system libcurl -------------------------------------------------

const curl = struct {
    extern "curl" fn curl_easy_init() ?*anyopaque;
    extern "curl" fn curl_easy_setopt(h: ?*anyopaque, opt: i32, ...) i32;
    extern "curl" fn curl_easy_perform(h: ?*anyopaque) i32;
    extern "curl" fn curl_easy_getinfo(h: ?*anyopaque, info: i32, ...) i32;
    extern "curl" fn curl_easy_cleanup(h: ?*anyopaque) void;
    extern "curl" fn curl_easy_reset(h: ?*anyopaque) void;
    extern "curl" fn curl_slist_append(list: ?*anyopaque, s: [*:0]const u8) ?*anyopaque;
    extern "curl" fn curl_slist_free_all(list: ?*anyopaque) void;
};

const CURLE_OK: i32 = 0;
const CURLOPT_URL: i32 = 10002;
const CURLOPT_CUSTOMREQUEST: i32 = 10036;
const CURLOPT_HTTPHEADER: i32 = 10023;
const CURLOPT_POSTFIELDS: i32 = 10015;
const CURLOPT_POSTFIELDSIZE: i32 = 60;
const CURLOPT_WRITEFUNCTION: i32 = 20011;
const CURLOPT_WRITEDATA: i32 = 10001;
const CURLOPT_TIMEOUT_MS: i32 = 13;
const CURLOPT_NOSIGNAL: i32 = 99;
const CURLOPT_NOBODY: i32 = 44;
const CURLOPT_FOLLOWLOCATION: i32 = 52;
const CURLOPT_PATH_AS_IS: i32 = 234;
const CURLINFO_RESPONSE_CODE: i32 = 0x200002;

// One easy handle for the process: curl_easy_reset clears the options but
// keeps the connection and DNS caches, so a repeat request to a live host
// skips the TCP(+TLS) handshake. The flag turns a concurrent second caller
// into -6 instead of racing the handle — callers are sequential by contract
// (CLI and the single-threaded serve loop).
var http_handle: ?*anyopaque = null;
var http_busy: bool = false;

fn requestCurl(
    method: []const u8,
    is_https: bool,
    host: []const u8,
    port: u32,
    path: []const u8,
    headers: []const u8,
    body: []const u8,
    timeout_ms: u32,
    out: []u8,
) i32 {
    if (@atomicRmw(bool, &http_busy, .Xchg, true, .acq_rel) != false) return -6;
    defer @atomicStore(bool, &http_busy, false, .release);
    last_body_len = 0;
    const h = if (http_handle) |hh| blk: {
        curl.curl_easy_reset(hh);
        break :blk hh;
    } else blk: {
        const init = curl.curl_easy_init();
        if (init == null) return -1;
        http_handle = init;
        break :blk init.?;
    };

    // URL: scheme://host[:port]path
    var url: [2048]u8 = undefined;
    var n: usize = 0;
    n += copyInto(url[n..], if (is_https) "https://" else "http://");
    n += copyInto(url[n..], host);
    const default_port: u32 = if (is_https) 443 else 80;
    if (port != default_port) {
        n += copyInto(url[n..], ":");
        n += copyInto(url[n..], writeDec(url[n..], port));
    }
    n += copyInto(url[n..], if (path.len > 0) path else "/");
    if (n + 1 > url.len) {
        return -2;
    }
    url[n] = 0;

    var list: ?*anyopaque = null;
    // Split caller headers on \r\n into an slist (skip empty lines).
    var i: usize = 0;
    while (i < headers.len) {
        var eol = i;
        while (eol < headers.len and headers[eol] != '\n') : (eol += 1) {}
        var end = eol;
        if (end > i and headers[end - 1] == '\r') end -= 1;
        const line = headers[i..end];
        if (line.len > 0) {
            var scratch: [1024]u8 = undefined;
            if (line.len + 1 <= scratch.len) {
                var k: usize = 0;
                while (k < line.len) : (k += 1) scratch[k] = line[k];
                scratch[line.len] = 0;
                list = curl.curl_slist_append(list, @ptrCast(&scratch));
            }
        }
        i = if (eol < headers.len) eol + 1 else eol;
    }

    var wctx = WriteCtx{ .out = out.ptr, .cap = out.len, .total = 0 };

    _ = curl.curl_easy_setopt(h, CURLOPT_URL, &url);
    _ = curl.curl_easy_setopt(h, CURLOPT_CUSTOMREQUEST, method.ptr);
    _ = curl.curl_easy_setopt(h, CURLOPT_HTTPHEADER, list);
    _ = curl.curl_easy_setopt(h, CURLOPT_WRITEFUNCTION, curlWriteFn);
    _ = curl.curl_easy_setopt(h, CURLOPT_WRITEDATA, &wctx);
    _ = curl.curl_easy_setopt(h, CURLOPT_TIMEOUT_MS, timeout_ms);
    _ = curl.curl_easy_setopt(h, CURLOPT_NOSIGNAL, @as(i32, 1));
    _ = curl.curl_easy_setopt(h, CURLOPT_FOLLOWLOCATION, @as(i32, 1));
    _ = curl.curl_easy_setopt(h, CURLOPT_PATH_AS_IS, @as(i32, 1));
    if (eql(method, "HEAD")) {
        _ = curl.curl_easy_setopt(h, CURLOPT_NOBODY, @as(i32, 1));
    }
    if (body.len > 0 or eql(method, "POST") or eql(method, "PUT") or eql(method, "PATCH")) {
        _ = curl.curl_easy_setopt(h, CURLOPT_POSTFIELDS, body.ptr);
        _ = curl.curl_easy_setopt(h, CURLOPT_POSTFIELDSIZE, @as(i64, @intCast(body.len)));
    }

    const rc = curl.curl_easy_perform(h);
    if (list != null) curl.curl_slist_free_all(list);
    if (rc != CURLE_OK) {
        return -3;
    }
    var status: i64 = 0;
    if (curl.curl_easy_getinfo(h, CURLINFO_RESPONSE_CODE, &status) != CURLE_OK) {
        return -4;
    }
    last_body_len = @intCast(wctx.total);
    if (status < 100) return -5;
    return @intCast(status);
}

// ---- Windows: WinHTTP (UTF-16 strings) ------------------------------------

fn utf8ToUtf16(src: []const u8, dst: []u16, written: *usize) bool {
    var di: usize = 0;
    var si: usize = 0;
    while (si < src.len) {
        var cp: u32 = 0;
        const b0 = src[si];
        if (b0 < 0x80) {
            cp = b0;
            si += 1;
        } else if (b0 >= 0xc2 and b0 < 0xe0 and si + 1 < src.len) {
            cp = (@as(u32, b0 & 0x1f) << 6) | (src[si + 1] & 0x3f);
            si += 2;
        } else if (b0 >= 0xe0 and b0 < 0xf0 and si + 2 < src.len) {
            cp = (@as(u32, b0 & 0x0f) << 12) | (@as(u32, src[si + 1] & 0x3f) << 6) | (src[si + 2] & 0x3f);
            si += 3;
        } else if (b0 >= 0xf0 and si + 3 < src.len) {
            cp = (@as(u32, b0 & 0x07) << 18) | (@as(u32, src[si + 1] & 0x3f) << 12) | (@as(u32, src[si + 2] & 0x3f) << 6) | (src[si + 3] & 0x3f);
            si += 4;
        } else {
            cp = 0xfffd;
            si += 1;
        }
        if (cp >= 0x10000) {
            cp -= 0x10000;
            if (di + 2 > dst.len) return false;
            dst[di] = @intCast(0xd800 + (cp >> 10));
            dst[di + 1] = @intCast(0xdc00 + (cp & 0x3ff));
            di += 2;
        } else {
            if (di + 1 > dst.len) return false;
            dst[di] = @intCast(cp);
            di += 1;
        }
    }
    if (di + 1 > dst.len) return false;
    dst[di] = 0;
    written.* = di;
    return true;
}

const winhttp = struct {
    extern "winhttp" fn WinHttpOpen(agent: [*:0]const u16, access: u32, proxy: ?[*:0]const u16, proxy_bypass: ?[*:0]const u16, flags: u32) ?*anyopaque;
    extern "winhttp" fn WinHttpSetTimeouts(h: ?*anyopaque, resolve: i32, connect: i32, send: i32, receive: i32) i32;
    extern "winhttp" fn WinHttpConnect(session: ?*anyopaque, host: [*:0]const u16, port: u16, reserved: u32) ?*anyopaque;
    extern "winhttp" fn WinHttpOpenRequest(connect: ?*anyopaque, verb: [*:0]const u16, path: [*:0]const u16, version: ?[*:0]const u16, referrer: ?[*:0]const u16, accept_types: ?*anyopaque, flags: u32) ?*anyopaque;
    extern "winhttp" fn WinHttpSendRequest(req: ?*anyopaque, headers: ?[*:0]const u16, headers_len: u32, body: ?*const anyopaque, body_len: u32, total_len: u32, ctx: usize) i32;
    extern "winhttp" fn WinHttpReceiveResponse(req: ?*anyopaque, ctx: ?*anyopaque) i32;
    extern "winhttp" fn WinHttpQueryHeaders(req: ?*anyopaque, level: u32, name: ?[*:0]const u16, buf: ?*anyopaque, len: *u32, index: *u32) i32;
    extern "winhttp" fn WinHttpReadData(req: ?*anyopaque, buf: ?*anyopaque, len: u32, read: *u32) i32;
    extern "winhttp" fn WinHttpCloseHandle(h: ?*anyopaque) i32;
};

fn requestWin(
    method: []const u8,
    is_https: bool,
    host: []const u8,
    port: u32,
    path: []const u8,
    headers: []const u8,
    body: []const u8,
    timeout_ms: u32,
    out: []u8,
) i32 {
    last_body_len = 0;
    netStartup();

    var agent_u: [16]u16 = undefined;
    var agent_len: usize = 0;
    if (!utf8ToUtf16("tiny_net/1.0", &agent_u, &agent_len)) return -1;
    const session = winhttp.WinHttpOpen(@ptrCast(&agent_u), 0, null, null, 0); // NO_PROXY-ish default
    if (session == null) return -1;
    defer _ = winhttp.WinHttpCloseHandle(session);

    const to: i32 = @intCast(timeout_ms);
    _ = winhttp.WinHttpSetTimeouts(session, to, to, to, to);

    var host_u: [256]u16 = undefined;
    var host_len: usize = 0;
    if (!utf8ToUtf16(host, &host_u, &host_len)) return -1;
    const conn = winhttp.WinHttpConnect(session, @ptrCast(&host_u), @intCast(port & 0xffff), 0);
    if (conn == null) return -1;
    defer _ = winhttp.WinHttpCloseHandle(conn);

    const verb: []const u8 = method;
    var verb_u: [16]u16 = undefined;
    var verb_len: usize = 0;
    if (!utf8ToUtf16(verb, &verb_u, &verb_len)) return -1;

    var path_u: [2048]u16 = undefined;
    var path_len: usize = 0;
    if (!utf8ToUtf16(if (path.len > 0) path else "/", &path_u, &path_len)) return -1;

    const flags: u32 = if (is_https) 0x00000800 else 0; // WINHTTP_FLAG_SECURE
    const req = winhttp.WinHttpOpenRequest(conn, @ptrCast(&verb_u), @ptrCast(&path_u), null, null, null, flags);
    if (req == null) return -1;
    defer _ = winhttp.WinHttpCloseHandle(req);

    // Header block: strip a leading \r\n, keep the rest as one UTF-16 buffer.
    var hdr_src = headers;
    if (hdr_src.len >= 2 and hdr_src[0] == '\r' and hdr_src[1] == '\n') hdr_src = hdr_src[2..];
    var hdr_u: [8192]u16 = undefined;
    var hdr_out: usize = 0;
    if (hdr_src.len > 0) {
        if (!utf8ToUtf16(hdr_src, &hdr_u, &hdr_out)) return -1;
    }

    const body_ptr: ?*const anyopaque = if (body.len > 0) body.ptr else null;
    if (winhttp.WinHttpSendRequest(req, if (hdr_src.len > 0) @ptrCast(&hdr_u) else null, @intCast(hdr_out), body_ptr, @intCast(body.len), @intCast(body.len), 0) == 0) return -1;
    if (winhttp.WinHttpReceiveResponse(req, null) == 0) return -1;

    var status: u32 = 0;
    var sz: u32 = 4;
    var idx: u32 = 0;
    if (winhttp.WinHttpQueryHeaders(req, 19, null, &status, &sz, &idx) == 0) return -1; // STATUS_CODE

    var total: usize = 0;
    while (true) {
        if (total >= out.len) break;
        var got: u32 = 0;
        const want: u32 = @intCast(out.len - total);
        if (winhttp.WinHttpReadData(req, out.ptr + total, want, &got) == 0) break;
        if (got == 0) break;
        total += got;
    }
    last_body_len = @intCast(total);
    if (status < 100) return -5;
    return @intCast(status);
}

// ---- macOS: CoreFoundation + CFNetwork -------------------------------------

const cf = struct {
    extern "CF" fn CFAllocatorGetDefault() ?*anyopaque;
    extern "CF" fn CFStringCreateWithBytes(alloc: ?*anyopaque, bytes: [*]const u8, count: isize, encoding: u32, is_ext: u8) ?*anyopaque;
    extern "CF" fn CFStringCreateWithCString(alloc: ?*anyopaque, cstr: [*:0]const u8, encoding: u32) ?*anyopaque;
    extern "CF" fn CFURLCreateWithString(alloc: ?*anyopaque, str: ?*anyopaque, base: ?*anyopaque) ?*anyopaque;
    extern "CF" fn CFDataCreate(alloc: ?*anyopaque, bytes: [*]const u8, count: isize) ?*anyopaque;
    extern "CF" fn CFHTTPMessageCreateRequest(alloc: ?*anyopaque, method: ?*anyopaque, url: ?*anyopaque, version: ?*anyopaque) ?*anyopaque;
    extern "CF" fn CFHTTPMessageSetBody(msg: ?*anyopaque, body: ?*anyopaque) void;
    extern "CF" fn CFHTTPMessageSetHeaderFieldValue(msg: ?*anyopaque, name: ?*anyopaque, value: ?*anyopaque) void;
    extern "CF" fn CFReadStreamCreateForHTTPRequest(alloc: ?*anyopaque, req: ?*anyopaque) ?*anyopaque;
    extern "CF" fn CFReadStreamOpen(stream: ?*anyopaque) u8;
    extern "CF" fn CFReadStreamRead(stream: ?*anyopaque, buf: [*]u8, len: isize) isize;
    extern "CF" fn CFReadStreamGetStatus(stream: ?*anyopaque) i32;
    extern "CF" fn CFReadStreamClose(stream: ?*anyopaque) void;
    extern "CF" fn CFHTTPMessageCreateEmpty(alloc: ?*anyopaque, is_request: u8) ?*anyopaque;
    extern "CF" fn CFHTTPMessageAppendBytes(msg: ?*anyopaque, bytes: [*]const u8, len: isize) u8;
    extern "CF" fn CFHTTPMessageIsHeaderComplete(msg: ?*anyopaque) u8;
    extern "CF" fn CFHTTPMessageGetResponseStatusCode(msg: ?*anyopaque) isize;
    extern "CF" fn CFRelease(obj: ?*anyopaque) void;
    extern "CF" fn CFStringGetCString(str: ?*anyopaque, buf: [*]u8, size: isize, encoding: u32) u8;
};

const K_CF_STRING_ENCODING_UTF8: u32 = 0x08000100;
const K_CF_STRING_ENCODING_ASCII: u32 = 0x0600;
const K_CF_HTTP_VERSION_1_1: [*:0]const u8 = "HTTP/1.1";

fn cfStr(s: []const u8) ?*anyopaque {
    return cf.CFStringCreateWithBytes(cf.CFAllocatorGetDefault(), s.ptr, @intCast(s.len), K_CF_STRING_ENCODING_UTF8, 0);
}

fn requestMac(
    method: []const u8,
    is_https: bool,
    host: []const u8,
    port: u32,
    path: []const u8,
    headers: []const u8,
    body: []const u8,
    timeout_ms: u32,
    out: []u8,
) i32 {
    last_body_len = 0;
    _ = timeout_ms; // set via stream property in a future revision

    var url: [2048]u8 = undefined;
    var n: usize = 0;
    n += copyInto(url[n..], if (is_https) "https://" else "http://");
    n += copyInto(url[n..], host);
    const default_port: u32 = if (is_https) 443 else 80;
    if (port != default_port) {
        n += copyInto(url[n..], ":");
        n += copyInto(url[n..], writeDec(url[n..], port));
    }
    n += copyInto(url[n..], if (path.len > 0) path else "/");
    if (n + 1 > url.len) return -2;
    url[n] = 0;

    const url_s = cfStr(url[0..n]) orelse return -1;
    defer cf.CFRelease(url_s);
    const ver_s = cfStr("HTTP/1.1") orelse return -1;
    defer cf.CFRelease(ver_s);

    var verb_buf: [16]u8 = undefined;
    var vn: usize = 0;
    vn += copyInto(verb_buf[vn..], method);
    verb_buf[vn] = 0;
    const verb_s = cf.CFStringCreateWithCString(null, @ptrCast(&verb_buf), K_CF_STRING_ENCODING_ASCII) orelse return -1;
    defer cf.CFRelease(verb_s);

    const req = cf.CFHTTPMessageCreateRequest(cf.CFAllocatorGetDefault(), verb_s, url_s, ver_s) orelse return -1;
    defer cf.CFRelease(req);

    if (body.len > 0) {
        const data = cf.CFDataCreate(null, body.ptr, @intCast(body.len)) orelse return -1;
        defer cf.CFRelease(data);
        cf.CFHTTPMessageSetBody(req, data);
    }

    // Split headers on \r\n and set each field.
    var i: usize = 0;
    while (i < headers.len) {
        var eol = i;
        while (eol < headers.len and headers[eol] != '\n') : (eol += 1) {}
        var end = eol;
        if (end > i and headers[end - 1] == '\r') end -= 1;
        const line = headers[i..end];
        if (line.len > 0) {
            var colon: usize = 0;
            while (colon < line.len and line[colon] != ':') : (colon += 1) {}
            if (colon > 0 and colon < line.len) {
                const k = cfStr(line[0..colon]) orelse return -1;
                defer cf.CFRelease(k);
                var v_start = colon + 1;
                while (v_start < line.len and (line[v_start] == ' ' or line[v_start] == '\t')) v_start += 1;
                const v = cfStr(line[v_start..]) orelse return -1;
                defer cf.CFRelease(v);
                cf.CFHTTPMessageSetHeaderFieldValue(req, k, v);
            }
        }
        i = if (eol < headers.len) eol + 1 else eol;
    }

    const stream = cf.CFReadStreamCreateForHTTPRequest(cf.CFAllocatorGetDefault(), req) orelse return -1;
    defer cf.CFReadStreamClose(stream);
    defer cf.CFRelease(stream);
    if (cf.CFReadStreamOpen(stream) == 0) return -1;

    const resp = cf.CFHTTPMessageCreateEmpty(null, 0) orelse return -1;
    defer cf.CFRelease(resp);

    var chunk: [16 * 1024]u8 = undefined;
    var total: usize = 0;
    while (true) {
        const got = cf.CFReadStreamRead(stream, &chunk, chunk.len);
        if (got < 0) break;
        if (got == 0) break;
        _ = cf.CFHTTPMessageAppendBytes(resp, &chunk, got);
        var j: usize = 0;
        while (j < @as(usize, @intCast(got))) : (j += 1) {
            if (total < out.len) out[total] = chunk[j];
            total += 1;
        }
        if (cf.CFHTTPMessageIsHeaderComplete(resp) != 0 and cf.CFReadStreamGetStatus(stream) == 0) break; // atEnd
    }

    const status = cf.CFHTTPMessageGetResponseStatusCode(resp);
    last_body_len = @intCast(total);
    if (status < 100) return -5;
    return @intCast(status);
}

/// OS-native HTTP(S) request. Returns >=100 status or a negative error code;
/// the body (up to out.len) lands in `out`, full length via tn_http_last_body_len().
pub fn httpRequest(
    method: []const u8,
    is_https: bool,
    host: []const u8,
    port: u32,
    path: []const u8,
    headers: []const u8,
    body: []const u8,
    timeout_ms: u32,
    out: []u8,
) i32 {
    if (comptime is_win) return requestWin(method, is_https, host, port, path, headers, body, timeout_ms, out);
    if (comptime is_mac) return requestMac(method, is_https, host, port, path, headers, body, timeout_ms, out);
    return requestCurl(method, is_https, host, port, path, headers, body, timeout_ms, out);
}

// ---------------------------------------------------------------------------
// C-ABI exports for scriptc TypeScript FFI
// (params map 1:1 to manifest ABI classes: string/bytes = ptr+len pairs)
// ---------------------------------------------------------------------------

export fn tn_fs_open_read(path_ptr: [*]const u8, path_len: usize) callconv(.c) i64 {
    var buf: [1024]u8 = undefined;
    var cp: [*:0]const u8 = undefined;
    if (!withCString(path_ptr[0..path_len], &buf, &cp)) return -1;
    const f = FileStream.openRead(cp) orelse return -1;
    return @intCast(f.handle);
}

export fn tn_fs_open_write(path_ptr: [*]const u8, path_len: usize) callconv(.c) i64 {
    var buf: [1024]u8 = undefined;
    var cp: [*:0]const u8 = undefined;
    if (!withCString(path_ptr[0..path_len], &buf, &cp)) return -1;
    const f = FileStream.openWrite(cp) orelse return -1;
    return @intCast(f.handle);
}

export fn tn_fs_read(handle: i64, buf: [*]u8, cap: usize) callconv(.c) i32 {
    if (handle < 0 or cap == 0) return -1;
    return (FileStream{ .handle = @intCast(handle) }).readChunk(buf[0..cap]);
}

export fn tn_fs_write(handle: i64, data: [*]const u8, len: usize) callconv(.c) i32 {
    if (handle < 0) return -1;
    const ok = (FileStream{ .handle = @intCast(handle) }).writeAll(data[0..len]);
    return if (ok) @intCast(len) else -1;
}

export fn tn_fs_close(handle: i64) callconv(.c) void {
    if (handle >= 0) (FileStream{ .handle = @intCast(handle) }).closeStream();
}

export fn tn_fs_stream_copy(src_ptr: [*]const u8, src_len: usize, dst_ptr: [*]const u8, dst_len: usize) callconv(.c) i64 {
    var sbuf: [1024]u8 = undefined;
    var sc: [*:0]const u8 = undefined;
    if (!withCString(src_ptr[0..src_len], &sbuf, &sc)) return -1;
    var dbuf: [1024]u8 = undefined;
    var dc: [*:0]const u8 = undefined;
    if (!withCString(dst_ptr[0..dst_len], &dbuf, &dc)) return -1;
    return streamCopy(sc, dc);
}

export fn tn_http_request(
    method_ptr: [*]const u8, method_len: usize,
    is_https: bool,
    host_ptr: [*]const u8, host_len: usize,
    port: u32,
    path_ptr: [*]const u8, path_len: usize,
    headers_ptr: [*]const u8, headers_len: usize,
    body_ptr: [*]const u8, body_len: usize,
    timeout_ms: u32,
    out_ptr: [*]u8, out_cap: usize,
) callconv(.c) i32 {
    return httpRequest(
        method_ptr[0..method_len],
        is_https,
        host_ptr[0..host_len],
        port,
        path_ptr[0..path_len],
        headers_ptr[0..headers_len],
        body_ptr[0..body_len],
        timeout_ms,
        out_ptr[0..out_cap],
    );
}

export fn tn_server_listen(port: u32) callconv(.c) i64 {
    return netListen(port);
}

export fn tn_server_accept(listen_handle: i64) callconv(.c) i64 {
    return netAccept(listen_handle);
}

export fn tn_server_recv_request(
    client: i64,
    method_ptr: [*]u8, method_cap: usize,
    path_ptr: [*]u8, path_cap: usize,
    query_ptr: [*]u8, query_cap: usize,
    body_ptr: [*]u8, body_cap: usize,
) callconv(.c) i32 {
    return serverRecvRequest(
        client,
        method_ptr[0..method_cap],
        path_ptr[0..path_cap],
        query_ptr[0..query_cap],
        body_ptr[0..body_cap],
    );
}

export fn tn_server_respond(client: i64, status: u32, body_ptr: [*]const u8, body_len: usize) callconv(.c) i32 {
    return serverRespond(client, status, body_ptr[0..body_len]);
}

export fn tn_server_respond_typed(client: i64, status: u32, body_ptr: [*]const u8, body_len: usize, ct_ptr: [*]const u8, ct_len: usize) callconv(.c) i32 {
    return serverRespondTyped(client, status, body_ptr[0..body_len], ct_ptr[0..ct_len]);
}

export fn tn_server_send_file(client: i64, root_ptr: [*]const u8, root_len: usize, path_ptr: [*]const u8, path_len: usize, is_head: bool) callconv(.c) i32 {
    return serverSendFile(client, root_ptr[0..root_len], path_ptr[0..path_len], is_head);
}

export fn tn_server_close(handle: i64) callconv(.c) void {
    netClose(handle);
}
