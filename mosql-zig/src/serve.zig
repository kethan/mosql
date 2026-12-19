// `mosql-file serve` — HTTP/1.1 front door (rust serve.rs): sequential
// accept, POST /query in-process, /health, embedded dashboard, static dir
// jail, /api/v1 REST, CORS. No TLS here (M5).

const text = @import("text.zig");
const Arena = @import("mem.zig").Arena;
const json = @import("json.zig");
const sys = @import("sys.zig");
const stdio = @import("stdio.zig");
const rest = @import("rest.zig");

const HEADER_CAP: usize = 8 * 1024;
const BODY_CAP: usize = 1024 * 1024;
const FIRST_HEADER_TIMEOUT_MS: i32 = 15_000;
const IDLE_TIMEOUT_MS: i32 = 300;
const MAX_REQUESTS_PER_CONN: usize = 100;
const READ_CHUNK: usize = 4096;

/// The dashboard page, compiled into the binary (<16 KB, rust pins this
/// with a unit test — kept identical here).
const DASHBOARD = @embedFile("dashboard.html");

pub fn run(addr: []const u8, static_dir: ?[]const u8, paginate: ?rest.Pagination, remote_target: ?[]const u8) void {
    const ap = parseAddr(addr) catch {
        writeErr(lastErr());
        sys.exit(1);
    };
    const root: ?[]const u8 = if (static_dir) |d| realpathAlloc(d) catch null else null;
    const lfd = sys.socket();
    if (lfd < 0) {
        writeErr("cannot create socket");
        sys.exit(1);
    }
    const sa = sys.sockaddrIn(ap.ip, ap.port);
    if (!sys.bind(lfd, &sa)) {
        writeErr("cannot bind address");
        sys.exit(1);
    }
    if (!sys.listen(lfd, 64)) {
        writeErr("cannot listen");
        sys.exit(1);
    }
    // banner: mosql-serve: http://ADDR/query [+ static root]
    var banner_buf: [512]u8 = undefined;
    var bl: usize = 0;
    const p1 = "mosql-serve: http://";
    @memcpy(banner_buf[0..p1.len], p1);
    bl = p1.len;
    @memcpy(banner_buf[bl..][0..addr.len], addr[0..@min(addr.len, banner_buf.len - bl - 8)]);
    bl += @min(addr.len, banner_buf.len - bl - 8);
    const p2 = "/query";
    @memcpy(banner_buf[bl..][0..p2.len], p2);
    bl += p2.len;
    if (root) |r| {
        const p3 = " + static ";
        if (bl + p3.len + r.len + 1 < banner_buf.len) {
            @memcpy(banner_buf[bl..][0..p3.len], p3);
            bl += p3.len;
            @memcpy(banner_buf[bl..][0..r.len], r);
            bl += r.len;
        }
    }
    banner_buf[bl] = '\n';
    bl += 1;
    _ = sys.write(sys.STDERR, banner_buf[0..bl]);

    // Sequential accept loop (rust: same deliberate scope — one at a time).
    while (true) {
        const cfd = sys.accept(lfd);
        if (cfd < 0) continue;
        serveConn(cfd, root, paginate, remote_target);
    }
}

fn writeErr(msg: []const u8) void {
    var buf: [256]u8 = undefined;
    var len: usize = 0;
    const p = "mosql-serve: ";
    @memcpy(buf[0..p.len], p);
    len = p.len;
    const n = @min(msg.len, buf.len - len - 1);
    @memcpy(buf[len..][0..n], msg[0..n]);
    len += n;
    buf[len] = '\n';
    _ = sys.write(sys.STDERR, buf[0 .. len + 1]);
}

// ------------------------------------------------------------ address

const Addr = struct { ip: [4]u8, port: u16 };

/// `"127.0.0.1:8787"` → ip+port. IPv4 literal only (rust parse_addr).
fn parseAddr(s: []const u8) error{Msg}!Addr {
    const at = text.lastIndexOfScalar(s, ':') orelse {
        failBuf(&.{ "--addr needs [ip]:port, e.g. 127.0.0.1:8787" });
        return error.Msg;
    };
    const host = s[0..at];
    const port_s = s[at + 1 ..];
    // rust formats the offending host into the message.
    const setHostMsg = struct {
        fn call(h: []const u8) void {
            var len: usize = 0;
            const p1 = "--addr '";
            const p2 = h;
            const p3 = "' is not an IPv4 literal like 127.0.0.1";
            @memcpy(err_buf[0..p1.len], p1);
            len = p1.len;
            const n2 = @min(p2.len, err_buf.len - len - p3.len - 1);
            @memcpy(err_buf[len..][0..n2], p2[0..n2]);
            len += n2;
            @memcpy(err_buf[len..][0..p3.len], p3);
            len += p3.len;
            err_buf[len] = '\n';
            err_len = len + 1;
        }
    }.call;
    const port = parseU16(port_s) orelse {
        var buf: [128]u8 = undefined;
        var len: usize = 0;
        const p1 = "--addr port '";
        const p2 = port_s;
        const p3 = "' is not a number";
        if (p1.len + p2.len + p3.len <= buf.len) {
            @memcpy(buf[0..p1.len], p1);
            len = p1.len;
            @memcpy(buf[len..][0..p2.len], p2);
            len += p2.len;
            @memcpy(buf[len..][0..p3.len], p3);
            len += p3.len;
            failBuf(&.{buf[0..len]});
        } else {
            failBuf(&.{"--addr port is not a number"});
        }
        return error.Msg;
    };
    if (port == 0) {
        failBuf(&.{"--addr port must be 1-65535"});
        return error.Msg;
    }
    var ip: [4]u8 = undefined;
    var pit = DotIter{ .s = host };
    var slot: usize = 0;
    while (pit.next()) |part| {
        if (slot >= 4) {
            setHostMsg(host);
            return error.Msg;
        }
        const b = parseU8(part) orelse {
            setHostMsg(host);
            return error.Msg;
        };
        ip[slot] = b;
        slot += 1;
    }
    if (slot != 4) {
        setHostMsg(host);
        return error.Msg;
    }
    return .{ .ip = ip, .port = port };
}

const DotIter = struct {
    s: []const u8,
    done: bool = false,
    fn next(self: *DotIter) ?[]const u8 {
        if (self.done) return null;
        if (text.indexOfScalar(self.s, '.')) |i| {
            const part = self.s[0..i];
            self.s = self.s[i + 1 ..];
            return part;
        }
        self.done = true;
        const part = self.s;
        self.s = "";
        return part;
    }
};

fn parseU16(s: []const u8) ?u16 {
    if (s.len == 0 or s.len > 5) return null;
    var v: u32 = 0;
    for (s) |b| {
        if (b < '0' or b > '9') return null;
        v = v * 10 + (b - '0');
        if (v > 65535) return null;
    }
    return @intCast(v);
}

fn parseU8(s: []const u8) ?u8 {
    if (s.len == 0 or s.len > 3) return null;
    var v: u16 = 0;
    for (s) |b| {
        if (b < '0' or b > '9') return null;
        v = v * 10 + (b - '0');
        if (v > 255) return null;
    }
    return @intCast(v);
}

var err_buf: [256]u8 = undefined;
var err_len: usize = 0;

fn failBuf(parts: anytype) void {
    var len: usize = 0;
    inline for (parts) |p| {
        const n = @min(p.len, err_buf.len - len);
        @memcpy(err_buf[len..][0..n], p[0..n]);
        len += n;
    }
    err_buf[len] = '\n';
    err_len = len + 1;
}

fn lastErr() []const u8 {
    return err_buf[0 .. err_len - 1];
}

// ------------------------------------------------------------ head parsing

const Method = enum { get, head, post, put, patch, delete, options, other };

const Head = struct {
    method: Method,
    target: []const u8,
    minor: u8,
    content_length: u64 = 0,
    connection_close: bool = false,
    keep_alive_request: bool = false,
    chunked: bool = false,
};

fn findSub(hay: []const u8, needle: []const u8) ?usize {
    if (hay.len < needle.len) return null;
    var i: usize = 0;
    while (i + needle.len <= hay.len) : (i += 1) {
        if (text.eql(hay[i .. i + needle.len], needle)) return i;
    }
    return null;
}

fn ciEq(a: []const u8, b: []const u8) bool {
    if (a.len != b.len) return false;
    for (a, b) |x, y| {
        const lx = if (x >= 'A' and x <= 'Z') x + 32 else x;
        const ly = if (y >= 'A' and y <= 'Z') y + 32 else y;
        if (lx != ly) return false;
    }
    return true;
}

fn parseHead(head: []const u8) error{Msg}!Head {
    if (!text.utf8Validate(head)) {
        failBuf(&.{"non-UTF-8 request head"});
        return error.Msg;
    }
    var lines = CrlfIter{ .s = head };
    const request_line = lines.next() orelse "";
    var parts = SpaceIter{ .s = request_line };
    const method_s = parts.next() orelse "";
    const target = parts.next() orelse "";
    const version = parts.next() orelse "";
    if (target.len == 0 or parts.next() != null or version.len == 0) {
        failBuf(&.{"malformed request line"});
        return error.Msg;
    }
    const method: Method = if (eqlS(method_s, "GET"))
        .get
    else if (eqlS(method_s, "HEAD"))
        .head
    else if (eqlS(method_s, "POST"))
        .post
    else if (eqlS(method_s, "PUT"))
        .put
    else if (eqlS(method_s, "PATCH"))
        .patch
    else if (eqlS(method_s, "DELETE"))
        .delete
    else if (eqlS(method_s, "OPTIONS"))
        .options
    else
        .other;
    const minor: u8 = if (eqlS(version, "HTTP/1.1"))
        1
    else if (eqlS(version, "HTTP/1.0"))
        0
    else {
        var buf: [128]u8 = undefined;
        const p1 = "unsupported version '";
        const p2 = version;
        const p3 = "'";
        if (p1.len + p2.len + p3.len <= buf.len) {
            @memcpy(buf[0..p1.len], p1);
            @memcpy(buf[p1.len..][0..p2.len], p2);
            @memcpy(buf[p1.len + p2.len ..][0..p3.len], p3);
            failBuf(&.{buf[0 .. p1.len + p2.len + p3.len]});
        } else {
            failBuf(&.{"unsupported version"});
        }
        return error.Msg;
    };
    var h = Head{ .method = method, .target = target, .minor = minor };
    var content_length: ?u64 = null;
    while (lines.next()) |line| {
        if (line.len == 0) break;
        const colon = text.indexOfScalar(line, ':') orelse continue;
        const name = line[0..colon];
        var vs = line[colon + 1 ..];
        // trim
        while (vs.len > 0 and (vs[0] == ' ' or vs[0] == '\t')) vs = vs[1..];
        while (vs.len > 0 and (vs[vs.len - 1] == ' ' or vs[vs.len - 1] == '\t')) vs = vs[0 .. vs.len - 1];
        if (ciEq(name, "content-length")) {
            const n = parseU64(vs) orelse {
                failBuf(&.{"invalid Content-Length"});
                return error.Msg;
            };
            if (content_length) |prev| {
                if (prev != n) {
                    failBuf(&.{"conflicting Content-Length"});
                    return error.Msg;
                }
            }
            content_length = n;
        } else if (ciEq(name, "connection")) {
            if (ciEq(vs, "close")) h.connection_close = true else if (ciEq(vs, "keep-alive")) h.keep_alive_request = true;
        } else if (ciEq(name, "transfer-encoding")) {
            h.chunked = true;
        }
    }
    if (content_length) |n| h.content_length = n;
    return h;
}

fn parseU64(s: []const u8) ?u64 {
    if (s.len == 0 or s.len > 20) return null;
    var v: u64 = 0;
    for (s) |b| {
        if (b < '0' or b > '9') return null;
        v = v * 10 + (b - '0');
    }
    return v;
}

fn eqlS(a: []const u8, b: []const u8) bool {
    return text.eql(a, b);
}

const CrlfIter = struct {
    s: []const u8,
    done: bool = false,
    fn next(self: *CrlfIter) ?[]const u8 {
        if (self.done) return null;
        if (findSub(self.s, "\r\n")) |i| {
            const line = self.s[0..i];
            self.s = self.s[i + 2 ..];
            return line;
        }
        self.done = true;
        const line = self.s;
        self.s = "";
        return line;
    }
};

const SpaceIter = struct {
    s: []const u8,
    done: bool = false,
    fn next(self: *SpaceIter) ?[]const u8 {
        if (self.done) return null;
        if (text.indexOfScalar(self.s, ' ')) |i| {
            const part = self.s[0..i];
            self.s = self.s[i + 1 ..];
            return part;
        }
        self.done = true;
        const part = self.s;
        self.s = "";
        return part;
    }
};

/// Keep-alive per RFC 7230: 1.1 defaults on, 1.0 defaults off.
fn keepAlive(h: Head) bool {
    if (h.connection_close) return false;
    if (h.minor >= 1) return true;
    return h.keep_alive_request;
}

// ------------------------------------------------------------- responses

fn respond(fd: i32, status: []const u8, content_type: ?[]const u8, extra: []const [2][]const u8, body: []const u8, keep: bool, head_only: bool) bool {
    var buf: [1024]u8 = undefined;
    var len: usize = 0;
    const append = struct {
        fn s(b: []u8, l: *usize, part: []const u8) void {
            const n = @min(part.len, b.len - l.*);
            @memcpy(b[l.*..][0..n], part[0..n]);
            l.* += n;
        }
    };
    append.s(&buf, &len, "HTTP/1.1 ");
    append.s(&buf, &len, status);
    append.s(&buf, &len, "\r\ncontent-length: ");
    var numbuf: [24]u8 = undefined;
    const num = text.bufPrintInt(&numbuf, body.len) orelse "0";
    append.s(&buf, &len, num);
    append.s(&buf, &len, "\r\nconnection: ");
    append.s(&buf, &len, if (keep) "keep-alive" else "close");
    if (content_type) |ct| {
        append.s(&buf, &len, "\r\ncontent-type: ");
        append.s(&buf, &len, ct);
    }
    for (extra) |kv| {
        append.s(&buf, &len, "\r\n");
        append.s(&buf, &len, kv[0]);
        append.s(&buf, &len, ": ");
        append.s(&buf, &len, kv[1]);
    }
    append.s(&buf, &len, "\r\n\r\n");
    if (sys.write(fd, buf[0..len]) < 0) return false;
    if (!head_only and body.len > 0) {
        if (sys.write(fd, body) < 0) return false;
    }
    return true;
}

const CORS = [_][2][]const u8{
    .{ "access-control-allow-origin", "*" },
    .{ "access-control-allow-methods", "GET, HEAD, POST, OPTIONS" },
    .{ "access-control-allow-headers", "content-type" },
};

fn respondJson(fd: i32, status: []const u8, body: []const u8, keep: bool, head_only: bool, cors: bool) bool {
    const extra: []const [2][]const u8 = if (cors) &CORS else &.{};
    return respond(fd, status, "application/json", extra, body, keep, head_only);
}

// -------------------------------------------------------------- static

fn targetPath(target: []const u8) []const u8 {
    for (target, 0..) |c, i| {
        if (c == '?' or c == '#') return target[0..i];
    }
    return target;
}

/// Percent-decode a path; rejects bad escapes, NUL, and backslashes.
fn decodePath(path: []const u8, a: *Arena) error{ Msg, OutOfMemory }![]const u8 {
    var out = Arena.Buf{};
    var i: usize = 0;
    while (i < path.len) {
        const c = path[i];
        if (c == '%') {
            if (i + 2 >= path.len) {
                failBuf(&.{"truncated % escape"});
                return error.Msg;
            }
            const hi = hexVal(path[i + 1]) orelse {
                failBuf(&.{"invalid % escape"});
                return error.Msg;
            };
            const lo = hexVal(path[i + 2]) orelse {
                failBuf(&.{"invalid % escape"});
                return error.Msg;
            };
            const v = (hi << 4) | lo;
            if (v == 0 or v == '\\') {
                failBuf(&.{"forbidden byte in path"});
                return error.Msg;
            }
            out.appendByte(a, v) catch return error.OutOfMemory;
            i += 3;
        } else {
            if (c == 0 or c == '\\') {
                failBuf(&.{"forbidden byte in path"});
                return error.Msg;
            }
            out.appendByte(a, c) catch return error.OutOfMemory;
            i += 1;
        }
    }
    return out.slice();
}

fn hexVal(b: u8) ?u8 {
    if (b >= '0' and b <= '9') return b - '0';
    if (b >= 'a' and b <= 'f') return b - 'a' + 10;
    if (b >= 'A' and b <= 'F') return b - 'A' + 10;
    return null;
}

/// Decoded path → safe relative path: no `.`/`..`, `index.html` for
/// directories. Err on any traversal attempt (rust safe_rel_path).
fn safeRelPath(a: *Arena, decoded: []const u8) error{ Msg, OutOfMemory }![]const u8 {
    if (!text.utf8Validate(decoded)) {
        failBuf(&.{"path is not UTF-8"});
        return error.Msg;
    }
    var path = decoded;
    while (path.len > 0 and path[0] == '/') path = path[1..];
    var full = Arena.Buf{};
    full.append(a, path) catch return error.OutOfMemory;
    if (full.slice().len == 0 or path[path.len - 1] == '/') {
        full = Arena.Buf{};
        full.append(a, "index.html") catch return error.OutOfMemory;
    }
    // clean segments
    var cleaned = Arena.Buf{};
    var first = true;
    var it = SlashIter{ .s = full.slice() };
    while (it.next()) |seg| {
        if (seg.len == 0 or eqlS(seg, ".")) continue;
        if (eqlS(seg, "..")) {
            failBuf(&.{"path traversal"});
            return error.Msg;
        }
        if (!first) cleaned.appendByte(a, '/') catch return error.OutOfMemory;
        cleaned.append(a, seg) catch return error.OutOfMemory;
        first = false;
    }
    if (cleaned.slice().len == 0) {
        failBuf(&.{"empty path"});
        return error.Msg;
    }
    return cleaned.slice();
}

const SlashIter = struct {
    s: []const u8,
    done: bool = false,
    fn next(self: *SlashIter) ?[]const u8 {
        if (self.done) return null;
        if (text.indexOfScalar(self.s, '/')) |i| {
            const seg = self.s[0..i];
            self.s = self.s[i + 1 ..];
            return seg;
        }
        self.done = true;
        const seg = self.s;
        self.s = "";
        return seg;
    }
};

/// Canonical-prefix check: `path` is `root` or lives under it (rust
/// under_root, ASCII case-insensitive).
fn underRoot(root: []const u8, path: []const u8) bool {
    var r = root;
    while (r.len > 1 and r[r.len - 1] == '/') r = r[0 .. r.len - 1];
    if (path.len < r.len) return false;
    for (path[0..r.len], r) |x, y| {
        const lx = if (x >= 'A' and x <= 'Z') x + 32 else x;
        const ly = if (y >= 'A' and y <= 'Z') y + 32 else y;
        if (lx != ly) return false;
    }
    if (path.len == r.len) return true;
    const sep: u8 = if (text.indexOfScalar(path, '/') != null) '/' else '\\';
    return path[r.len] == sep or (r.len == 1 and r[0] == '/');
}

fn mimeOf(path: []const u8) []const u8 {
    const ext = blk: {
        const at = text.lastIndexOfScalar(path, '.') orelse break :blk "";
        const slash = text.lastIndexOfScalar(path, '/');
        if (slash) |sl| {
            if (at < sl) break :blk "";
        }
        break :blk path[at + 1 ..];
    };
    if (ext.len == 0) return "application/octet-stream";
    if (ciEq(ext, "html") or ciEq(ext, "htm")) return "text/html; charset=utf-8";
    if (ciEq(ext, "css")) return "text/css; charset=utf-8";
    if (ciEq(ext, "js") or ciEq(ext, "mjs")) return "text/javascript; charset=utf-8";
    if (ciEq(ext, "json") or ciEq(ext, "map")) return "application/json";
    if (ciEq(ext, "svg")) return "image/svg+xml";
    if (ciEq(ext, "png")) return "image/png";
    if (ciEq(ext, "jpg") or ciEq(ext, "jpeg")) return "image/jpeg";
    if (ciEq(ext, "gif")) return "image/gif";
    if (ciEq(ext, "ico")) return "image/x-icon";
    if (ciEq(ext, "webp")) return "image/webp";
    if (ciEq(ext, "woff")) return "font/woff";
    if (ciEq(ext, "woff2")) return "font/woff2";
    if (ciEq(ext, "txt")) return "text/plain; charset=utf-8";
    if (ciEq(ext, "wasm")) return "application/wasm";
    return "application/octet-stream";
}

const NOT_FOUND = "{\"ok\":false,\"error\":\"not found\"}";

fn serveStatic(fd: i32, a: *Arena, root: []const u8, target: []const u8, head_only: bool, keep: bool) bool {
    const decoded = decodePath(targetPath(target), a) catch {
        return respondJson(fd, "404 Not Found", NOT_FOUND, keep, head_only, false);
    };
    const rel = safeRelPath(a, decoded) catch {
        return respondJson(fd, "404 Not Found", NOT_FOUND, keep, head_only, false);
    };
    // join root/rel
    var joined_buf: [4096]u8 = undefined;
    var jl: usize = 0;
    var root_trim = root;
    while (root_trim.len > 1 and root_trim[root_trim.len - 1] == '/') root_trim = root_trim[0 .. root_trim.len - 1];
    if (root_trim.len + 1 + rel.len > joined_buf.len) {
        return respondJson(fd, "404 Not Found", NOT_FOUND, keep, head_only, false);
    }
    @memcpy(joined_buf[0..root_trim.len], root_trim);
    jl = root_trim.len;
    joined_buf[jl] = '/';
    jl += 1;
    @memcpy(joined_buf[jl..][0..rel.len], rel);
    jl += rel.len;
    // open + realpath via /proc/self/fd: missing → 404; symlink outside the
    // root → resolved path fails the prefix check → 404.
    const ofd = sys.open(joined_buf[0..jl], sys.O_RDONLY, 0);
    if (ofd < 0) {
        return respondJson(fd, "404 Not Found", NOT_FOUND, keep, head_only, false);
    }
    defer _ = sys.close(@intCast(ofd));
    var link_buf: [4096]u8 = undefined;
    var nbuf: [64]u8 = undefined;
    const nstr = text.bufPrintInt(&nbuf, ofd) orelse {
        return respondJson(fd, "404 Not Found", NOT_FOUND, keep, head_only, false);
    };
    var pf: [80]u8 = undefined;
    const p1 = "/proc/self/fd/";
    @memcpy(pf[0..p1.len], p1);
    @memcpy(pf[p1.len .. p1.len + nstr.len], nstr);
    const pfd = pf[0 .. p1.len + nstr.len];
    const rl = sys.readlink(pfd, &link_buf);
    if (rl < 0) {
        return respondJson(fd, "404 Not Found", NOT_FOUND, keep, head_only, false);
    }
    const resolved = link_buf[0..@intCast(rl)];
    if (!underRoot(root, resolved)) {
        return respondJson(fd, "404 Not Found", NOT_FOUND, keep, head_only, false);
    }
    // read the file
    var contents = Arena.Buf{};
    var chunk: [8192]u8 = undefined;
    while (true) {
        const n = sys.read(@intCast(ofd), &chunk);
        if (n < 0) {
            return respondJson(fd, "404 Not Found", NOT_FOUND, keep, head_only, false);
        }
        if (n == 0) break;
        contents.append(a, chunk[0..@intCast(n)]) catch {
            return respondJson(fd, "404 Not Found", NOT_FOUND, keep, head_only, false);
        };
    }
    return respond(fd, "200 OK", mimeOf(resolved), &.{}, contents.slice(), keep, head_only);
}

// --------------------------------------------------------------- routing

fn restReply(fd: i32, a: *Arena, la: *Arena, method: Method, http_target: []const u8, body: []const u8, keep: bool, head_only: bool, paginate: ?rest.Pagination) bool {
    const path, const query_str = if (text.indexOfScalar(http_target, '?')) |i|
        .{ http_target[0..i], http_target[i + 1 ..] }
    else
        .{ http_target, "" };
    const verb: []const u8 = switch (method) {
        .get, .head => "GET",
        .post => "POST",
        .put => "PUT",
        .patch => "PATCH",
        .delete => "DELETE",
        else => "GET",
    };
    const resp = rest.handle(a, la, verb, path, query_str, body, paginate);
    var extra_buf: [4][2][]const u8 = undefined;
    var extra_n: usize = 0;
    for (CORS) |kv| {
        extra_buf[extra_n] = kv;
        extra_n += 1;
    }
    if (resp.allow) |al| {
        if (extra_n < extra_buf.len) {
            extra_buf[extra_n] = .{ "allow", al };
            extra_n += 1;
        }
    }
    return respond(fd, resp.status, "application/json; charset=utf-8", extra_buf[0..extra_n], resp.body, keep, head_only);
}

// -------------------------------------------------------- connection loop

// One connection buffer at a time (sequential accept) — 1 MB off-stack.
var conn_buf: [HEADER_CAP + BODY_CAP]u8 = undefined;

fn serveConn(cfd: i32, root: ?[]const u8, paginate: ?rest.Pagination, remote_target: ?[]const u8) void {
    defer _ = sys.close(cfd);
    _ = sys.setRcvTimeout(cfd, FIRST_HEADER_TIMEOUT_MS);
    const rbuf: []u8 = conn_buf[0..];
    var rlen: usize = 0;
    var pos: usize = 0;
    var requests: usize = 0;
    var conn_arena = Arena{};
    defer conn_arena.reset();
    // exec resets the line arena per record — it must NOT share storage
    // with the request/response arena (that corrupted live documents).
    var line_arena = Arena{};
    defer line_arena.reset();

    while (requests < MAX_REQUESTS_PER_CONN) {
        const timeout = if (requests == 0) FIRST_HEADER_TIMEOUT_MS else IDLE_TIMEOUT_MS;
        // --- head ---
        const head_end = blk: {
            while (true) {
                if (findSub(rbuf[pos..rlen], "\r\n\r\n")) |i| break :blk pos + i + 4;
                if (rlen - pos > HEADER_CAP) {
                    _ = respondJson(cfd, "431 Request Header Fields Too Large", "{\"ok\":false,\"error\":\"headers too large\"}", false, false, false);
                    return;
                }
                if (rlen == rbuf.len) {
                    _ = respondJson(cfd, "431 Request Header Fields Too Large", "{\"ok\":false,\"error\":\"headers too large\"}", false, false, false);
                    return;
                }
                if (!sys.waitReadable(cfd, timeout)) return; // idle/EINTR close
                const n = sys.read(cfd, rbuf[rlen..]);
                if (n <= 0) return;
                rlen += @intCast(n);
            }
        };
        const head_slice = rbuf[pos..head_end];
        conn_arena.reset();
        const head = parseHead(head_slice) catch {
            var buf: [320]u8 = undefined;
            const msg = lastErr();
            const p1 = "{\"ok\":false,\"error\":\"";
            const p2 = msg;
            const p3 = "\"}";
            if (p1.len + p2.len + p3.len <= buf.len) {
                @memcpy(buf[0..p1.len], p1);
                @memcpy(buf[p1.len..][0..p2.len], p2);
                @memcpy(buf[p1.len + p2.len ..][0..p3.len], p3);
                _ = respondJson(cfd, "400 Bad Request", buf[0 .. p1.len + p2.len + p3.len], false, false, false);
            } else {
                _ = respondJson(cfd, "400 Bad Request", "{\"ok\":false,\"error\":\"bad request\"}", false, false, false);
            }
            return;
        };
        pos = head_end;
        line_arena.reset();
        const keep = keepAlive(head);
        const method = head.method;
        const target_s = head.target; // slice of rbuf — valid while buffer alive
        const need: usize = @intCast(head.content_length);

        if (head.chunked) {
            _ = respondJson(cfd, "501 Not Implemented", "{\"ok\":false,\"error\":\"chunked request bodies are not supported\"}", false, false, false);
            return;
        }
        if (head.content_length > BODY_CAP) {
            _ = respondJson(cfd, "413 Payload Too Large", "{\"ok\":false,\"error\":\"body too large\"}", false, false, false);
            return;
        }

        // --- body ---
        while (rlen - pos < need) {
            if (!sys.waitReadable(cfd, FIRST_HEADER_TIMEOUT_MS)) return;
            const n = sys.read(cfd, rbuf[rlen..]);
            if (n <= 0) return;
            rlen += @intCast(n);
        }
        const body = rbuf[pos .. pos + need];
        pos += need;

        // --- route ---
        const path = targetPath(target_s);
        const head_only = method == .head;
        const outcome = route(cfd, &conn_arena, &line_arena, method, target_s, path, body, keep, head_only, root, paginate, remote_target);
        if (!outcome) return; // peer gone mid-write
        if (!keep) return;
        requests += 1;
        // compact the consumed prefix
        if (pos > 0) {
            text.copyForwards(rbuf[0 .. rlen - pos], rbuf[pos..rlen]);
            rlen -= pos;
            pos = 0;
        }
    }
}

fn route(
    fd: i32,
    a: *Arena,
    la: *Arena,
    method: Method,
    target_s: []const u8,
    path: []const u8,
    body: []const u8,
    keep: bool,
    head_only: bool,
    root: ?[]const u8,
    paginate: ?rest.Pagination,
    remote_target: ?[]const u8,
) bool {
    switch (method) {
        .options => return respond(fd, "204 No Content", null, &CORS, "", keep, false),
        .get, .head => {
            if (startsWith(path, "/api/v1")) return restReply(fd, a, la, method, target_s, body, keep, head_only, paginate);
            if (eqlS(path, "/health")) {
                return respondJson(fd, "200 OK", "{\"ok\":true,\"service\":\"mosql-file\"}", keep, head_only, false);
            }
            if (eqlS(path, "/dashboard")) {
                return respond(fd, "200 OK", "text/html; charset=utf-8", &CORS, DASHBOARD, keep, head_only);
            }
            if (root) |r| return serveStatic(fd, a, r, target_s, head_only, keep);
            if (eqlS(path, "/")) {
                // No --static: the embedded dashboard is the landing page.
                return respond(fd, "200 OK", "text/html; charset=utf-8", &CORS, DASHBOARD, keep, head_only);
            }
            return respondJson(fd, "404 Not Found", "{\"ok\":false,\"error\":\"not found (no --static dir configured)\"}", keep, head_only, false);
        },
        .post, .put, .patch, .delete => {
            if (startsWith(path, "/api/v1")) return restReply(fd, a, la, method, target_s, body, keep, head_only, paginate);
            if (method == .post and eqlS(path, "/query")) {
                // The whole point: the stdio engine, in-process.
                const response = stdio.handleLine(a, la, body, remote_target);
                if (response.len == 0) {
                    return respondJson(fd, "200 OK", "", keep, false, true);
                }
                return respondJson(fd, "200 OK", response, keep, false, true);
            }
            if (method == .post) {
                return respondJson(fd, "404 Not Found", "{\"ok\":false,\"error\":\"not found\"}", keep, false, false);
            }
            // PUT/PATCH/DELETE outside /api/v1: recognized verbs with
            // nowhere to go, so say which paths would accept them.
            return respond(
                fd,
                "405 Method Not Allowed",
                "application/json; charset=utf-8",
                &.{.{ "allow", "GET, HEAD, POST, PUT, PATCH, DELETE, OPTIONS" }},
                "{\"name\":\"MethodNotAllowed\",\"message\":\"method not allowed\",\"code\":405}",
                keep,
                false,
            );
        },
        .other => {
            return respond(
                fd,
                "405 Method Not Allowed",
                "application/json",
                &.{.{ "allow", "GET, HEAD, POST, PUT, PATCH, DELETE, OPTIONS" }},
                "{\"ok\":false,\"error\":\"method not allowed\"}",
                keep,
                false,
            );
        },
    }
}

fn startsWith(s: []const u8, p: []const u8) bool {
    return s.len >= p.len and text.eql(s[0..p.len], p);
}

/// realpath for the --static root: open the dir and readlink its fd (the
/// canonical path, symlinks resolved) — same jail semantics as rust.
var root_path_buf: [4096]u8 = undefined;

fn realpathAlloc(path: []const u8) error{Msg}![]const u8 {
    const fd = sys.open(path, sys.O_RDONLY | sys.O_DIRECTORY, 0);
    if (fd < 0) {
        var buf: [320]u8 = undefined;
        const p1 = "--static '";
        const p2 = path;
        const p3 = "' cannot be opened";
        if (p1.len + p2.len + p3.len <= buf.len) {
            @memcpy(buf[0..p1.len], p1);
            @memcpy(buf[p1.len..][0..p2.len], p2);
            @memcpy(buf[p1.len + p2.len ..][0..p3.len], p3);
            failBuf(&.{buf[0 .. p1.len + p2.len + p3.len]});
        } else {
            failBuf(&.{"--static dir cannot be opened"});
        }
        return error.Msg;
    }
    defer _ = sys.close(@intCast(fd));
    var nbuf: [64]u8 = undefined;
    const nstr = text.bufPrintInt(&nbuf, fd) orelse return error.Msg;
    var pf: [80]u8 = undefined;
    const p1 = "/proc/self/fd/";
    @memcpy(pf[0..p1.len], p1);
    @memcpy(pf[p1.len .. p1.len + nstr.len], nstr);
    var link_buf: [4096]u8 = undefined;
    const rl = sys.readlink(pf[0 .. p1.len + nstr.len], &link_buf);
    if (rl < 0) {
        failBuf(&.{"--static dir realpath failed"});
        return error.Msg;
    }
    const n = @min(@as(usize, @intCast(rl)), root_path_buf.len);
    text.copyForwards(root_path_buf[0..n], link_buf[0..n]);
    return root_path_buf[0..n];
}
