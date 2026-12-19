// remote.zig — `--target` remote mode: mosql-targets.json connections,
// dialect SQL generation, and five HTTPS providers, all through
// tiny-net's `tn_http_request` (per-OS TLS: system libcurl on Linux,
// CFNetwork on macOS, WinHTTP on Windows).
//
// Port of mosql-file/src/remote/*.rs (mod + turso + d1 + neon +
// planetscale + layerbase). No @import("std").

const std = @import("std");
const Arena = @import("mem.zig").Arena;
const json = @import("json.zig");
const text = @import("text.zig");
const sys = @import("sys.zig");
const stdio = @import("stdio.zig");
const store = @import("store.zig");
const exec = @import("exec.zig");
const query = @import("query.zig");
const List = @import("mem.zig").List;

const AError = memError();
fn memError() type {
    return @import("mem.zig").AError;
}

// tiny-net's C ABI — compiled in by build.zig (tiny-net is its own
// package; the no-std ban applies to mosql-zig's src/ only).
extern fn tn_http_request(
    method_ptr: [*]const u8,
    method_len: usize,
    is_https: bool,
    host_ptr: [*]const u8,
    host_len: usize,
    port: u32,
    path_ptr: [*]const u8,
    path_len: usize,
    headers_ptr: [*]const u8,
    headers_len: usize,
    body_ptr: [*]const u8,
    body_len: usize,
    timeout_ms: u32,
    out_ptr: [*]u8,
    out_cap: usize,
) callconv(.c) i32;
extern fn tn_http_last_body_len() callconv(.c) i32;

const HTTP_TIMEOUT_MS: u32 = 30_000;
const RESPONSE_CAP: usize = 8 * 1024 * 1024;

// ---------------------------------------------------------------------
// URL parsing
// ---------------------------------------------------------------------

const UrlParts = struct {
    https: bool,
    host: []const u8,
    port: u32,
    path: []const u8,
};

fn parseUrl(a: *Arena, s: []const u8) error{Msg, OutOfMemory}!UrlParts {
    const sc = text.indexOfScalar(s, ':') orelse {
        stdio.fail("url must start with http:// or https://");
        return error.Msg;
    };
    if (sc + 2 >= s.len or s[sc + 1] != '/' or s[sc + 2] != '/') {
        stdio.fail("url must start with http:// or https://");
        return error.Msg;
    }
    const scheme = s[0..sc];
    const https = if (text.eql(scheme, "https"))
        true
    else if (text.eql(scheme, "http"))
        false
    else {
        var e: [200]u8 = undefined;
        var n: usize = 0;
        n += copyStr(&e, n, "unsupported url scheme '");
        n += copyStr(&e, n, scheme);
        n += copyStr(&e, n, "'");
        failDyn(a, e[0..n]);
        return error.Msg;
    };
    const rest = s[sc + 3 ..];
    const slash = text.indexOfScalar(rest, '/');
    const authority = if (slash) |i| rest[0..i] else rest;
    const path = if (slash) |i| rest[i..] else "/";
    if (text.indexOfScalar(authority, '[') != null) {
        stdio.fail("ipv6 hosts are not supported in target urls yet");
        return error.Msg;
    }
    const rcolon = lastIndexOfScalar(authority, ':');
    var host: []const u8 = undefined;
    var port: u32 = if (https) 443 else 80;
    if (rcolon) |at| {
        host = authority[0..at];
        const ps = authority[at + 1 ..];
        const p = text.parseNum(ps, u32) catch null orelse {
            var e: [160]u8 = undefined;
            var n: usize = 0;
            n += copyStr(&e, n, "bad port '");
            n += copyStr(&e, n, ps);
            n += copyStr(&e, n, "' url='");
            n += copyStr(&e, n, s);
            n += copyStr(&e, n, "' in url");
            failDyn(a, e[0..n]);
            return error.Msg;
        };
        port = p;
    } else {
        host = authority;
    }
    if (host.len == 0) {
        stdio.fail("url has no host");
        return error.Msg;
    }
    return UrlParts{ .https = https, .host = try a.dupe(host), .port = port, .path = try a.dupe(path) };
}

fn lastIndexOfScalar(s: []const u8, c: u8) ?usize {
    var i: usize = s.len;
    while (i > 0) {
        i -= 1;
        if (s[i] == c) return i;
    }
    return null;
}

// ---------------------------------------------------------------------
// HTTP POST through tiny-net
// ---------------------------------------------------------------------

const HttpResult = struct { status: i32, body: []const u8 };

/// POST `body` to `url` with raw headers. Reads retry on network errors
/// (retry_safe) and grow the buffer; mutations never retry.
fn httpPost(
    a: *Arena,
    la: *Arena,
    url: []const u8,
    headers: []const u8,
    body: []const u8,
    retry_safe: bool,
) error{Msg, OutOfMemory}!HttpResult {
    const u = try parseUrl(la, url);
    var cap: usize = 256 * 1024;
    var net_retries: u32 = if (retry_safe) 2 else 0;
    while (true) {
        const buf = try la.alloc(cap);
    const st = tn_http_request(
            "POST".ptr,
            4,
            u.https,
            u.host.ptr,
            u.host.len,
            u.port,
            u.path.ptr,
            u.path.len,
            headers.ptr,
            headers.len,
            body.ptr,
            body.len,
            HTTP_TIMEOUT_MS,
            buf.ptr,
            buf.len,
        );
        if (st < 0) {
            if (st == -3 and net_retries > 0) {
                net_retries -= 1;
                continue;
            }
            const why: []const u8 = switch (st) {
                -1 => "http client init failed",
                -2 => "url too long",
                -3 => "network request failed",
                -4 => "could not read http status",
                -6 => "http client busy (concurrent request)",
                else => "no http status",
            };
            var e: [220]u8 = undefined;
            var n: usize = 0;
            n += copyStr(&e, n, why);
            n += copyStr(&e, n, " (http code ");
            n += copyNum(&e, n, st);
            n += copyStr(&e, n, ")");
            failDyn(a, e[0..n]);
            return error.Msg;
        }
        const full = tn_http_last_body_len();
        if (full > cap) {
            if (!retry_safe or cap >= RESPONSE_CAP) {
                var e: [200]u8 = undefined;
                const s = fmtInt(full);
                const pre = "response too large (";
                const suf = " bytes)";
                var n: usize = 0;
                n += copyStr(&e, n, pre);
                n += copyNum(&e, n, full);
                n += copyStr(&e, n, suf);
                failDyn(a, e[0..n]);
                _ = s;
                return error.Msg;
            }
            var nc: usize = 1;
            while (nc < full) nc *= 2;
            cap = @min(nc, RESPONSE_CAP);
            continue;
        }
        const body_out = try la.dupe(buf[0..@min(@as(usize, @intCast(full)), cap)]);
        return HttpResult{ .status = st, .body = body_out };
    }
}

fn copyStr(dst: []u8, off: usize, s: []const u8) usize {
    const n = @min(s.len, dst.len -| off);
    @memcpy(dst[off..][0..n], s[0..n]);
    return n;
}
fn copyNum(dst: []u8, off: usize, v: anytype) usize {
    const s = fmtInt(v);
    return copyStr(dst, off, s);
}
fn fmtInt(v: anytype) []const u8 {
    var buf: [24]u8 = undefined;
    return text.bufPrintInt(&buf, v) orelse "?";
}

// ---------------------------------------------------------------------
// Connection / targets config
// ---------------------------------------------------------------------

const Provider = enum { turso, neon, d1, planetscale, layerbase };
const DialectKind = enum { sqlite, postgres, mysql };

const Dialect = struct {
    kind: DialectKind,

    fn quoteChar(d: Dialect) u8 {
        return if (d.kind == .mysql) '`' else '"';
    }
    fn limitAll(d: Dialect) []const u8 {
        return switch (d.kind) {
            .sqlite => "-1",
            .postgres => "ALL",
            .mysql => "18446744073709551615",
        };
    }
    fn boolLit(d: Dialect, b: bool) []const u8 {
        return switch (d.kind) {
            .postgres => if (b) "TRUE" else "FALSE",
            .mysql => if (b) "1" else "0",
            .sqlite => if (b) "1" else "0",
        };
    }
    /// Empty-document insert (MySQL rejects `DEFAULT VALUES`).
    fn insertDefault(d: Dialect, table: []const u8) []const u8 {
        _ = table;
        if (d.kind == .mysql) return "INSERT INTO ? () VALUES ()"; // rendered with qi below
        return "INSERT INTO ? DEFAULT VALUES";
    }
};

const Conn = struct {
    provider: Provider,
    base: []const u8,
    token: []const u8,
    user: []const u8,
    password: []const u8,
    dialect: Dialect,
};

fn bearerHeaders(a: *Arena, token: []const u8) error{OutOfMemory}![]const u8 {
    var b = Arena.Buf{};
    try b.append(a, "Authorization: Bearer ");
    try b.append(a, token);
    try b.append(a, "\r\nContent-Type: application/json\r\n");
    return b.slice();
}

/// A secret with CR/LF could forge headers.
fn cleanSecret(a: *Arena, s: []const u8) error{OutOfMemory}![]const u8 {
    var b = Arena.Buf{};
    for (s) |c| {
        if (c != '\r' and c != '\n') try b.appendByte(a, c);
    }
    return b.slice();
}

/// Strip `user:pass@` from the authority; returns (cleaned, user, pass).
const UserInfo = struct { url: []const u8, user: []const u8, pass: []const u8 };
fn splitUserinfo(a: *Arena, url: []const u8) error{OutOfMemory}!UserInfo {
    const sc = text.indexOf(url, "://") orelse {
        return UserInfo{ .url = url, .user = "", .pass = "" };
    };
    const start = sc + 3;
    const after = url[start..];
    const slash = text.indexOfScalar(after, '/');
    const end = start + (slash orelse after.len);
    const authority = url[start..end];
    const at = lastIndexOfScalar(authority, '@') orelse {
        return UserInfo{ .url = url, .user = "", .pass = "" };
    };
    const ui = authority[0..at];
    const colon = text.indexOfScalar(ui, ':');
    const u = if (colon) |c| ui[0..c] else ui;
    const p = if (colon) |c| ui[c + 1 ..] else "";
    var b = Arena.Buf{};
    try b.append(a, url[0..start]);
    try b.append(a, url[start + at + 1 ..]);
    return UserInfo{ .url = b.slice(), .user = try a.dupe(u), .pass = try a.dupe(p) };
}

/// Whole-file read via raw syscalls (no std.fs).
fn readWhole(a: *Arena, path: []const u8) ?[]const u8 {
    const fd = sys.open(path, 0, 0); // O_RDONLY
    if (fd < 0) return null;
    defer _ = sys.close(@intCast(fd));
    const size = sys.file_size(path);
    if (size < 0 or size > 64 * 1024 * 1024) return null;
    const buf = a.alloc(@intCast(size)) catch return null;
    var off: usize = 0;
    while (off < buf.len) {
        const n = sys.read(@intCast(fd), buf[off..]);
        if (n <= 0) break;
        off += @intCast(n);
    }
    return buf[0..off];
}

fn loadConn(a: *Arena, la: *Arena, name: []const u8) error{Msg, OutOfMemory}!Conn {
    _ = la;
    const path = "mosql-targets.json";
    const text_bytes = readWhole(a, path) orelse {
        var e: [420]u8 = undefined;
        var n: usize = 0;
        n += copyStr(&e, n, "cannot read ./mosql-targets.json — create it with {\"");
        n += copyStr(&e, n, name);
        n += copyStr(&e, n, "\":{\"type\":\"turso\",\"url\":\"https://…\",\"token\":\"…\"}}");
        failDyn(a, e[0..n]);
        return error.Msg;
    };
    const v = json.parse(a, text_bytes) catch {
        stdio.fail("mosql-targets.json: invalid JSON");
        return error.Msg;
    };
    const root = if (v == .obj) v.obj else {
        stdio.fail("mosql-targets.json must be a JSON object");
        return error.Msg;
    };
    const entry = rootGet(root, name) orelse {
        var e: [180]u8 = undefined;
        var n: usize = 0;
        n += copyStr(&e, n, "target '");
        n += copyStr(&e, n, name);
        n += copyStr(&e, n, "' not found in ./mosql-targets.json");
        failDyn(a, e[0..n]);
        return error.Msg;
    };
    const eo = if (entry == .obj) entry.obj else {
        stdio.fail("target '<name>' must be an object"); // msg built below for name
        return error.Msg;
    };
    const kind_v = rootGet(eo, "type") orelse json.Val{ .str = "turso" };
    const kind = if (kind_v == .str) kind_v.str else {
        stdio.fail("target type must be a string");
        return error.Msg;
    };
    const provider: Provider = if (text.eql(kind, "turso"))
        .turso
    else if (text.eql(kind, "neon"))
        .neon
    else if (text.eql(kind, "d1"))
        .d1
    else if (text.eql(kind, "planetscale"))
        .planetscale
    else if (text.eql(kind, "layerbase"))
        .layerbase
    else {
        stdio.fail("target type '<x>' is not supported yet (supported: turso, neon, d1, planetscale, layerbase)");
        return error.Msg;
    };
    const url_v = rootGet(eo, "url") orelse {
        stdio.fail("target '<x>' needs a url");
        return error.Msg;
    };
    const url0 = if (url_v == .str) url_v.str else {
        stdio.fail("target '<x>' needs a url");
        return error.Msg;
    };
    if (!(startsWith(url0, "http://") or startsWith(url0, "https://"))) {
        stdio.fail("target '<x>' url must start with http:// or https://");
        return error.Msg;
    }
    const ui = try splitUserinfo(a, url0);
    const tok_v = rootGet(eo, "token");
    var token: []const u8 = "";
    if (tok_v) |t| {
        if (t == .str) token = t.str;
    }
    var user = ui.user;
    if (rootGet(eo, "user")) |uv| {
        if (uv == .str) user = uv.str;
    }
    var pass = ui.pass;
    if (rootGet(eo, "password")) |pv| {
        if (pv == .str) pass = pv.str;
    }
    if (provider == .planetscale) {
        if (user.len == 0 or pass.len == 0) {
            stdio.fail("target '<x>' needs user and password (or user:pass@ in the url)");
            return error.Msg;
        }
    } else if (token.len == 0) {
        stdio.fail("target '<x>' needs a token");
        return error.Msg;
    }
    var dialect = Dialect{ .kind = .postgres };
    switch (provider) {
        .turso, .d1 => dialect = Dialect{ .kind = .sqlite },
        .neon => dialect = Dialect{ .kind = .postgres },
        .planetscale => dialect = Dialect{ .kind = .mysql },
        .layerbase => {
            if (rootGet(eo, "dialect")) |dv| {
                const d = if (dv == .str) dv.str else "";
                if (text.eql(d, "mysql") or text.eql(d, "mariadb")) {
                    dialect = Dialect{ .kind = .mysql };
                } else if (text.eql(d, "sqlite") or text.eql(d, "libsql") or text.eql(d, "sqlite3")) {
                    dialect = Dialect{ .kind = .sqlite };
                } else if (text.eql(d, "postgres") or text.eql(d, "postgresql") or text.eql(d, "pg")) {
                    dialect = Dialect{ .kind = .postgres };
                } else {
                    stdio.fail("target dialect '<x>' is not supported (use postgres, mysql, or sqlite)");
                    return error.Msg;
                }
            }
        },
    }
    // trim trailing slashes from base
    var base = ui.url;
    while (base.len > 0 and base[base.len - 1] == '/') base = base[0 .. base.len - 1];
    return Conn{
        .provider = provider,
        .base = base,
        .token = try cleanSecret(a, token),
        .user = try cleanSecret(a, user),
        .password = try cleanSecret(a, pass),
        .dialect = dialect,
    };
}

fn rootGet(m: []json.Member, k: []const u8) ?json.Val {
    for (m) |kv| {
        if (text.eql(kv.key, k)) return kv.val;
    }
    return null;
}
fn startsWith(s: []const u8, p: []const u8) bool {
    return s.len >= p.len and text.eql(s[0..p.len], p);
}

// ---------------------------------------------------------------------
// SQL building — parameterised only, never interpolated
// ---------------------------------------------------------------------

fn qi(a: *Arena, d: Dialect, name: []const u8) error{OutOfMemory}![]const u8 {
    const q = d.quoteChar();
    var b = Arena.Buf{};
    try b.appendByte(a, q);
    for (name) |c| {
        if (c == q) {
            try b.appendByte(a, q);
            try b.appendByte(a, q);
        } else try b.appendByte(a, c);
    }
    try b.appendByte(a, q);
    return b.slice();
}

const ArgList = json.Arr;

fn whereClause(a: *Arena, la: *Arena, d: Dialect, q: json.Val, args: *json.Arr) error{Msg, OutOfMemory}![]const u8 {
    if (q != .obj) {
        stdio.fail("query must be a JSON object");
        return error.Msg;
    }
    if (q.obj.len == 0) return "";
    var parts = Arena.Buf{};
        var first = true;
    for (q.obj) |kv| {
        if (!first) try parts.append(a, " AND ");
        first = false;
        if (kv.key.len > 0 and kv.key[0] == '$') {
            if (text.eql(kv.key, "$and") or text.eql(kv.key, "$or")) {
                if (kv.val != .arr) {
                    var e: [80]u8 = undefined;
                    const n = fmtJoin(&e, kv.key, " expects an array");
                    failDyn(a, e[0..n]);
                    return error.Msg;
                }
                const arr = kv.val.arr;
                if (arr.len == 0) {
                    try parts.append(a, if (text.eql(kv.key, "$and")) "1" else "0");
                    continue;
                }
                try parts.appendByte(a, '(');
                var j: usize = 0;
                while (j < arr.len) : (j += 1) {
                    if (j > 0) try parts.append(a, if (text.eql(kv.key, "$and")) " AND " else " OR ");
                    const inner = try whereClause(a, la, d, arr[j], args);
                    try parts.append(a, inner);
                }
                try parts.appendByte(a, ')');
            } else {
                var e: [160]u8 = undefined;
                const n = fmtJoin(&e, "query operator '", "");
                _ = n;
                var n2: usize = 0;
                n2 += copyStr(&e, n2, "query operator '");
                n2 += copyStr(&e, n2, kv.key);
                n2 += copyStr(&e, n2, "' is not supported with --target yet");
                failDyn(a, e[0..n2]);
                return error.Msg;
            }
            continue;
        }
        const cond = try fieldCond(a, la, d, kv.key, kv.val, args);
        try parts.append(a, cond);
    }
    return parts.slice();
}

fn fieldCond(
    a: *Arena,
    la: *Arena,
    d: Dialect,
    field: []const u8,
    cond: json.Val,
    args: *json.Arr,
) error{Msg, OutOfMemory}![]const u8 {
    _ = la;
    const col = try qi(a, d, field);
    if (cond == .obj) {
        var has_dollar = false;
        for (cond.obj) |kv| {
            if (kv.key.len > 0 and kv.key[0] == '$') {
                has_dollar = true;
                break;
            }
        }
        if (has_dollar) {
            var parts = Arena.Buf{};
                        var first = true;
            for (cond.obj) |kv| {
                if (!first) try parts.append(a, " AND ");
                first = false;
                const op = kv.key;
                if (text.eql(op, "$exists")) {
                    const want = if (kv.val == .boolean) kv.val.boolean else {
                        stdio.fail("$exists expects true or false");
                        return error.Msg;
                    };
                    try parts.append(a, col);
                    try parts.append(a, if (want) " IS NOT NULL" else " IS NULL");
                    continue;
                }
                if (text.eql(op, "$in") or text.eql(op, "$nin")) {
                    if (kv.val != .arr) {
                        var e: [64]u8 = undefined;
                        const n = fmtJoin(&e, op, " expects an array");
                        failDyn(a, e[0..n]);
                        return error.Msg;
                    }
                    const arr = kv.val.arr;
                    if (arr.len == 0) {
                        try parts.append(a, if (text.eql(op, "$in")) "0" else "1");
                        continue;
                    }
                    try parts.append(a, col);
                    try parts.append(a, if (text.eql(op, "$in")) " IN (" else " NOT IN (");
                    var j: usize = 0;
                    while (j < arr.len) : (j += 1) {
                        if (j > 0) try parts.append(a, ", ");
                        try args.push(arr[j]);
                        try parts.append(a, "?");
                    }
                    try parts.appendByte(a, ')');
                    continue;
                }
                const rel: []const u8 = if (text.eql(op, "$eq"))
                    " = ?"
                else if (text.eql(op, "$ne"))
                    " <> ?"
                else if (text.eql(op, "$gt"))
                    " > ?"
                else if (text.eql(op, "$gte"))
                    " >= ?"
                else if (text.eql(op, "$lt"))
                    " < ?"
                else if (text.eql(op, "$lte"))
                    " <= ?"
                else {
                    var e: [160]u8 = undefined;
                    var n2: usize = 0;
                    n2 += copyStr(&e, n2, "query operator '");
                    n2 += copyStr(&e, n2, op);
                    n2 += copyStr(&e, n2, "' is not supported with --target yet");
                    failDyn(a, e[0..n2]);
                    return error.Msg;
                };
                try args.push(kv.val);
                try parts.append(a, col);
                try parts.append(a, rel);
            }
            var out = Arena.Buf{};
            try out.appendByte(a, '(');
            try out.append(a, parts.slice());
            try out.appendByte(a, ')');
            return out.slice();
        }
    }
    if (cond == .null) {
        var out = Arena.Buf{};
        try out.append(a, col);
        try out.append(a, " IS NULL");
        return out.slice();
    }
    try args.push(cond);
    var out = Arena.Buf{};
    try out.append(a, col);
    try out.append(a, " = ?");
    return out.slice();
}

fn orderClause(a: *Arena, d: Dialect, sort: ?json.Val) error{Msg, OutOfMemory}![]const u8 {
    const spec = sort orelse return "";
    if (spec != .obj) {
        stdio.fail("--sort must be a JSON object");
        return error.Msg;
    }
    if (spec.obj.len == 0) return "";
    var b = Arena.Buf{};
    try b.append(a, " ORDER BY ");
        var first = true;
    for (spec.obj) |kv| {
        if (!first) try b.append(a, ", ");
        first = false;
        try b.append(a, try qi(a, d, kv.key));
        const desc = switch (kv.val) {
            .int => |n| n < 0,
            .float => |f| f.v < 0,
            else => false,
        };
        try b.append(a, if (desc) " DESC" else " ASC");
    }
    return b.slice();
}

/// `?` → f(0), f(1), … skipping quoted regions (single, double, backtick).
fn mapPlaceholders(a: *Arena, sql: []const u8, rep: fn (ctx: *anyopaque, i: usize) []const u8, ctx: *anyopaque) error{Msg, OutOfMemory}!PhResult {
    var out = Arena.Buf{};
    var count: usize = 0;
    var quote: ?u8 = null;
    var i: usize = 0;
    while (i < sql.len) : (i += 1) {
        const c = sql[i];
        if (quote) |q| {
            try out.appendByte(a, c);
            if (c == q) {
                if (i + 1 < sql.len and sql[i + 1] == q) {
                    try out.appendByte(a, sql[i + 1]);
                    i += 1;
                } else quote = null;
            }
        } else switch (c) {
            '"', '\'', '`' => {
                quote = c;
                try out.appendByte(a, c);
            },
            '?' => {
                try out.append(a, rep(ctx, count));
                count += 1;
            },
            else => try out.appendByte(a, c),
        }
    }
    return .{ .sql = out.slice(), .count = count };
}

const InlineCtx = struct {
    a: *Arena,
    d: Dialect,
    args: []const json.Val,
    bad: bool = false,
};
fn inlineRep(ctx: *anyopaque, i: usize) []const u8 {
    const c: *InlineCtx = @ptrCast(@alignCast(ctx));
    if (i >= c.args.len) {
        c.bad = true;
        return "?";
    }
    return sqlLiteral(c.a, c.d, c.args[i]) catch {
        c.bad = true;
        return "?";
    };
}

/// Render a statement for providers whose wire takes a complete SQL string
/// (planetscale, layerbase): every `?` becomes an escaped literal.
fn inlineStmt(a: *Arena, d: Dialect, sql: []const u8, args: []const json.Val) error{Msg, OutOfMemory}![]const u8 {
    var ctx = InlineCtx{ .a = a, .d = d, .args = args };
    const r = try mapPlaceholders(a, sql, inlineRep, &ctx);
    if (ctx.bad or r.count != args.len) {
        stdio.fail("internal: statement placeholder/argument mismatch");
        return error.Msg;
    }
    return r.sql;
}

/// Integer-valued f64 within i64 → plain integer text; else shortest
/// round-trip float form (json.writeNumber).
fn numText(a: *Arena, n: f64) error{OutOfMemory}![]const u8 {
    if (n == @trunc(n) and n >= -9.223372036854776e18 and n < 9.223372036854776e18) {
        return text.bufPrintIntOwned(a, @as(i64, @intFromFloat(n)));
    }
    var b = Arena.Buf{};
    json.writeNumber(&b, a, n) catch return b.slice();
    return b.slice();
}

fn sqlLiteral(a: *Arena, d: Dialect, v: json.Val) error{OutOfMemory}![]const u8 {
    switch (v) {
        .null => return "NULL",
        .boolean => return d.boolLit(v.boolean),
        .int => |n| return text.bufPrintIntOwned(a, n),
        .float => |f| {
            if (f.v != f.v) return "NULL"; // NaN
            return numText(a, f.v);
        },
        .str => return quoteStr(a, d, v.str),
        else => {
            var b = Arena.Buf{};
            json.writeVal(&b, a, v) catch return b.slice();
            return quoteStr(a, d, b.slice());
        },
    }
}

fn quoteStr(a: *Arena, d: Dialect, s: []const u8) error{OutOfMemory}![]const u8 {
    var b = Arena.Buf{};
    try b.appendByte(a, '\'');
    for (s) |c| {
        if (c == '\'') {
            try b.append(a, "''");
        } else if (c == '\\' and d.kind == .mysql) {
            try b.append(a, "\\\\");
        } else try b.appendByte(a, c);
    }
    try b.appendByte(a, '\'');
    return b.slice();
}

/// Standard base64 with padding (Basic auth, Vitess row payloads).
fn b64Encode(a: *Arena, s: []const u8) error{OutOfMemory}![]const u8 {
    const T = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    var b = Arena.Buf{};
    var i: usize = 0;
    while (i + 2 < s.len) : (i += 3) {
        const n = @as(u32, s[i]) << 16 | @as(u32, s[i + 1]) << 8 | s[i + 2];
        try b.appendByte(a, T[(n >> 18) & 63]);
        try b.appendByte(a, T[(n >> 12) & 63]);
        try b.appendByte(a, T[(n >> 6) & 63]);
        try b.appendByte(a, T[n & 63]);
    }
    const rem = s.len - i;
    if (rem == 1) {
        const n = @as(u32, s[i]) << 16;
        try b.appendByte(a, T[(n >> 18) & 63]);
        try b.appendByte(a, T[(n >> 12) & 63]);
        try b.append(a, "=");
        try b.append(a, "=");
    } else if (rem == 2) {
        const n = @as(u32, s[i]) << 16 | @as(u32, s[i + 1]) << 8;
        try b.appendByte(a, T[(n >> 18) & 63]);
        try b.appendByte(a, T[(n >> 12) & 63]);
        try b.appendByte(a, T[(n >> 6) & 63]);
        try b.append(a, "=");
    }
    return b.slice();
}

fn b64Val(c: u8) ?u32 {
    if (c >= 'A' and c <= 'Z') return c - 'A';
    if (c >= 'a' and c <= 'z') return c - 'a' + 26;
    if (c >= '0' and c <= '9') return c - '0' + 52;
    if (c == '+') return 62;
    if (c == '/') return 63;
    return null;
}
fn b64Decode(a: *Arena, s: []const u8) error{Msg, OutOfMemory}![]const u8 {
    var b = Arena.Buf{};
    var acc: u32 = 0;
    var bits: u5 = 0;
    for (s) |c| {
        if (c == '=' or c == '\n' or c == '\r' or c == ' ') continue;
        const v = b64Val(c) orelse {
            stdio.fail("invalid base64 in response");
            return error.Msg;
        };
        acc = (acc << 6) | v;
        bits += 6;
        if (bits >= 8) {
            bits -= 8;
            try b.appendByte(a, @truncate((acc >> bits) & 0xff));
        }
    }
    return b.slice();
}

fn fmtJoin(dst: []u8, a: []const u8, b: []const u8) usize {
    var n = copyStr(dst, 0, a);
    n += copyStr(dst, n, b);
    return n;
}

/// Dynamic failure text must outlive the stack frame — err_msg is read
/// after these functions return, so the bytes live in the request arena.
fn failDyn(a: *Arena, buf: []const u8) void {
    const owned = a.dupe(buf) catch {
        stdio.fail("out of memory");
        return;
    };
    stdio.fail(owned);
}

fn headMsg(a: *Arena, s: []const u8, n: usize) error{OutOfMemory}![]const u8 {
    if (s.len <= n) return s;
    return try a.dupe(s[0..n]);
}

fn numI64(v: json.Val) ?i64 {
    switch (v) {
        .int => |n| return n,
        .float => |f| {
            if (f.v != f.v or f.v < -9.223372036854776e18 or f.v >= 9.223372036854776e18) return null;
            return @intFromFloat(f.v);
        },
        .str => |s| {
            const t = text.parseNum(s, i64) catch return null;
            return t;
        },
        else => return null,
    }
}

// ---------------------------------------------------------------------
// Steps + provider dispatch
// ---------------------------------------------------------------------

const Step = struct {
    cols: [][]const u8,
    rows: []const []const json.Val,
    affected: i64,
};

fn isReadSql(sql: []const u8) bool {
    const t = text.trimStart(sql);
    return startsWith(t, "SELECT") or startsWith(t, "PRAGMA");
}
fn allRead(stmts: []const Stmt) bool {
    for (stmts) |s| {
        if (!isReadSql(s.sql)) return false;
    }
    return true;
}

const Stmt = struct { sql: []const u8, args: []const json.Val };

fn execStmts(a: *Arena, la: *Arena, conn: Conn, stmts: []const Stmt) error{Msg, OutOfMemory}![]Step {
    if (stmts.len == 0) {
        stdio.fail("no statements to execute");
        return error.Msg;
    }
    switch (conn.provider) {
        .turso => return tursoExec(a, la, conn, stmts),
        .neon => return neonExec(a, la, conn, stmts),
        .d1 => return d1Exec(a, la, conn, stmts),
        .planetscale => return planetscaleExec(a, la, conn, stmts),
        .layerbase => return layerbaseExec(a, la, conn, stmts),
    }
}

// ---------------------------------------------------------------------
// Turso (libSQL) — /v2/pipeline with typed {type,value} args
// ---------------------------------------------------------------------

fn tursoToArg(a: *Arena, v: json.Val) error{OutOfMemory}!json.Val {
    var o = try objBuilder(a);
    switch (v) {
        .null => {
            try o.set(a, "type", json.Val{ .str = "null" });
            try o.set(a, "value", json.Val.null);
        },
        .boolean => {
            try o.set(a, "type", json.Val{ .str = "integer" });
            try o.set(a, "value", json.Val{ .str = if (v.boolean) "1" else "0" });
        },
        .int => |n| {
            try o.set(a, "type", json.Val{ .str = "integer" });
            try o.set(a, "value", json.Val{ .str = try numText(a, @floatFromInt(n)) });
        },
        .float => {
            const n = v.float.v;
            if (n != n) {
                try o.set(a, "type", json.Val{ .str = "null" });
                try o.set(a, "value", json.Val.null);
            } else if (n == @trunc(n) and n >= -9.223372036854776e18 and n < 9.223372036854776e18) {
                try o.set(a, "type", json.Val{ .str = "integer" });
                try o.set(a, "value", json.Val{ .str = try numText(a, n) });
            } else {
                try o.set(a, "type", json.Val{ .str = "float" });
                try o.set(a, "value", json.Val{ .str = try numText(a, n) });
            }
        },
        .str => {
            try o.set(a, "type", json.Val{ .str = "text" });
            try o.set(a, "value", json.Val{ .str = v.str });
        },
        else => {
            try o.set(a, "type", json.Val{ .str = "text" });
            var b = Arena.Buf{};
            json.writeVal(&b, a, v) catch {};
            try o.set(a, "value", json.Val{ .str = b.slice() });
        },
    }
    return json.Val{ .obj = o.toOwned() };
}

fn buildPipeline(a: *Arena, stmts: []const Stmt) error{OutOfMemory}![]const u8 {
    var b = Arena.Buf{};
    try b.append(a, "{\"requests\":[");
    var i: usize = 0;
    while (i < stmts.len) : (i += 1) {
        if (i > 0) try b.append(a, ",");
        try b.append(a, "{\"type\":\"execute\",\"stmt\":{\"sql\":");
        {
            var sb = Arena.Buf{};
            json.writeVal(&sb, a, json.Val{ .str = stmts[i].sql }) catch {};
            try b.append(a, sb.slice());
        }
        try b.append(a, ",\"args\":[");
        var j: usize = 0;
        while (j < stmts[i].args.len) : (j += 1) {
            if (j > 0) try b.append(a, ",");
            const arg = try tursoToArg(a, stmts[i].args[j]);
            var ab = Arena.Buf{};
            json.writeVal(&ab, a, arg) catch {};
            try b.append(a, ab.slice());
        }
        try b.append(a, "]}}");
    }
    try b.append(a, ",{\"type\":\"close\"}]}");
    return b.slice();
}

fn tursoNormalizeCell(a: *Arena, la: *Arena, v: json.Val) error{OutOfMemory}!json.Val {
    _ = a;
    if (v == .obj) {
        if (rootGet(v.obj, "type")) |t| {
            const raw = rootGet(v.obj, "value") orelse json.Val.null;
            const ts = if (t == .str) t.str else "";
            if (std.mem.eql(u8, ts, "null")) return json.Val.null;
            if (std.mem.eql(u8, ts, "integer") or std.mem.eql(u8, ts, "float")) {
                if (raw == .int or raw == .float) return raw;
                if (raw == .str) {
                    const n = text.parseNum(raw.str, f64) catch return json.Val{ .str = raw.str };
                    return numVal(n);
                }
                return raw;
            }
            return raw;
        }
        if (rootGet(v.obj, "value")) |val| return val;
    }
    _ = la;
    return v;
}

fn tursoColsOf(a: *Arena, v: ?json.Val) error{OutOfMemory}![][]const u8 {
    var list = try List([]const u8).initCapacity(a, 4);
    if (v) |vv| {
        if (vv == .arr) {
            for (vv.arr) |c| {
                switch (c) {
                    .str => |s| try list.append(s),
                    .obj => |o| {
                        if (rootGet(o, "name")) |n| {
                            if (n == .str) try list.append(n.str);
                        }
                    },
                    else => {
                        var b = Arena.Buf{};
                        json.writeVal(&b, a, c) catch {};
                        try list.append(b.slice());
                    },
                }
            }
        }
    }
    return list.toOwned();
}

fn tursoParse(a: *Arena, la: *Arena, body: []const u8) error{Msg, OutOfMemory}![]Step {
    const v = json.parse(la, body) catch {
        var e: [240]u8 = undefined;
        const hm = try headMsg(la, body, 200);
        var n: usize = 0;
        n += copyStr(&e, n, "unexpected turso response: ");
        n += copyStr(&e, n, hm);
        failDyn(a, e[0..n]);
        return error.Msg;
    };
    if (v != .obj) {
        stdio.fail("unexpected turso response");
        return error.Msg;
    }
    const results = rootGet(v.obj, "results") orelse {
        stdio.fail("unexpected turso response (no results)");
        return error.Msg;
    };
    if (results != .arr) {
        stdio.fail("unexpected turso response (no results)");
        return error.Msg;
    }
    var steps = try List(Step).initCapacity(a, 4);
    for (results.arr) |item| {
        if (item != .obj) continue;
        const typ_s = rootGet(item.obj, "type");
        const typ = if (typ_s) |t| (if (t == .str) t.str else "") else "";
        if (std.mem.eql(u8, typ, "error")) {
            var msg: []const u8 = null_msg: {
                if (rootGet(item.obj, "message")) |m| break :null_msg valStr(la, m);
                if (rootGet(item.obj, "error")) |m| break :null_msg valStr(la, m);
                if (rootGet(item.obj, "error_name")) |m| break :null_msg valStr(la, m);
                break :null_msg try headMsg(la, body, 200);
            };
            var e: [512]u8 = undefined;
            var n: usize = 0;
            n += copyStr(&e, n, "turso error: ");
            n += copyStr(&e, n, msg[0..@min(msg.len, 400)]);
            failDyn(a, e[0..n]);
            return error.Msg;
        }
        if (!std.mem.eql(u8, typ, "ok")) continue;
        const resp_v = rootGet(item.obj, "response") orelse continue;
        if (resp_v != .obj) continue;
        const rt = rootGet(resp_v.obj, "type");
        const rts = if (rt) |t| (if (t == .str) t.str else "") else "";
        if (!std.mem.eql(u8, rts, "execute")) continue;
        const res_v = rootGet(resp_v.obj, "result") orelse continue;
        if (res_v != .obj) continue;
        const cols = try tursoColsOf(a, rootGet(res_v.obj, "cols"));
        var rows = try List([]const json.Val).initCapacity(a, 4);
        if (rootGet(res_v.obj, "rows")) |rr| {
            if (rr == .arr) {
                for (rr.arr) |row| {
                    if (row == .arr) {
                        var cells = try List(json.Val).initCapacity(a, row.arr.len);
                        for (row.arr) |cell| {
                            try cells.append(try tursoNormalizeCell(a, la, cell));
                        }
                        try rows.append(cells.toOwned());
                    }
                }
            }
        }
        const affected: i64 = if (rootGet(res_v.obj, "affected_row_count")) |ac| (numI64(ac) orelse 0) else 0;
        try steps.append(Step{ .cols = cols, .rows = rows.toOwned(), .affected = affected });
    }
    return steps.toOwned();
}

fn valStr(a: *Arena, v: json.Val) []const u8 {
    switch (v) {
        .str => |s| return s,
        else => {
            var b = Arena.Buf{};
            json.writeVal(&b, a, v) catch {};
            return b.slice();
        },
    }
}

fn tursoExec(a: *Arena, la: *Arena, conn: Conn, stmts: []const Stmt) error{Msg, OutOfMemory}![]Step {
    const payload = try buildPipeline(la, stmts);
    var urlb = Arena.Buf{};
    try urlb.append(la, conn.base);
    try urlb.append(la, "/v2/pipeline");
    const res = try httpPost(a, la, urlb.slice(), try bearerHeaders(la, conn.token), payload, allRead(stmts));
    if (res.status < 200 or res.status >= 300) {
        var e: [300]u8 = undefined;
        var n: usize = 0;
        n += copyStr(&e, n, "turso http ");
        n += copyNum(&e, n, res.status);
        n += copyStr(&e, n, ": ");
        const hm = try headMsg(la, res.body, 200);
        n += copyStr(&e, n, hm[0..@min(hm.len, e.len - n - 1)]);
        failDyn(a, e[0..n]);
        return error.Msg;
    }
    return tursoParse(a, la, res.body);
}

// ---------------------------------------------------------------------
// Cloudflare D1 — POST …/query {sql,params} or {batch:[…]}
// ---------------------------------------------------------------------

fn d1ParamsJson(a: *Arena, args: []const json.Val) error{OutOfMemory}![]const u8 {
    var b = Arena.Buf{};
    try b.append(a, "[");
    var i: usize = 0;
    while (i < args.len) : (i += 1) {
        if (i > 0) try b.append(a, ",");
        const s: json.Val = switch (args[i]) {
            .null => {
                try b.append(a, "null");
                continue;
            },
            .boolean => |bv| json.Val{ .str = if (bv) "1" else "0" },
            .int => |n| json.Val{ .str = try text.bufPrintIntOwned(a, n) },
            .float => |f| json.Val{ .str = try numText(a, f.v) },
            .str => |sv| json.Val{ .str = sv },
            else => blk: {
                var ob = Arena.Buf{};
                json.writeVal(&ob, a, args[i]) catch {};
                break :blk json.Val{ .str = ob.slice() };
            },
        };
        var sb = Arena.Buf{};
        json.writeVal(&sb, a, s) catch {};
        try b.append(a, sb.slice());
    }
    try b.append(a, "]");
    return b.slice();
}

fn stepFromObjects(a: *Arena, items: []const json.Val, affected: i64) error{OutOfMemory}!Step {
    var cols = try List([]const u8).initCapacity(a, 4);
    if (items.len > 0 and items[0] == .obj) {
                for (items[0].obj) |kv| try cols.append(kv.key);
    }
    var rows = try List([]const json.Val).initCapacity(a, items.len);
    for (items) |it_v| {
        var cells = try List(json.Val).initCapacity(a, cols.len);
        for (cols.toOwned()) |c| {
            var v: json.Val = .null;
            if (it_v == .obj) {
                if (rootGet(it_v.obj, c)) |x| v = x;
            }
            try cells.append(v);
        }
        try rows.append(cells.toOwned());
    }
    return Step{ .cols = cols.toOwned(), .rows = rows.toOwned(), .affected = affected };
}

fn d1Parse(a: *Arena, la: *Arena, status: i32, body: []const u8, n_stmts: usize) error{Msg, OutOfMemory}![]Step {
    const v = json.parse(la, body) catch {
        var e: [240]u8 = undefined;
        const hm = try headMsg(la, body, 200);
        var n: usize = 0;
        n += copyStr(&e, n, "unexpected d1 response: ");
        n += copyStr(&e, n, hm[0..@min(hm.len, 200)]);
        failDyn(a, e[0..n]);
        return error.Msg;
    };
    if (v != .obj) {
        stdio.fail("unexpected d1 response");
        return error.Msg;
    }
    if (rootGet(v.obj, "errors")) |errs| {
        if (errs == .arr and errs.arr.len > 0) {
            var e: [400]u8 = undefined;
            var n: usize = 0;
            n += copyStr(&e, n, "d1 error: ");
            var first = true;
            for (errs.arr) |err_v| {
                var msg: ?[]const u8 = null;
                if (err_v == .obj) {
                    if (rootGet(err_v.obj, "message")) |m| msg = valStr(la, m);
                } else if (err_v == .str) msg = err_v.str;
                if (msg) |m| {
                    if (!first) n += copyStr(&e, n, "; ");
                    first = false;
                    n += copyStr(&e, n, m[0..@min(m.len, e.len - n - 1)]);
                }
            }
            if (!first) {
                failDyn(a, e[0..n]);
                return error.Msg;
            }
        }
    }
    if (rootGet(v.obj, "success")) |suc| {
        if (suc == .boolean and !suc.boolean) {
            var e: [240]u8 = undefined;
            const hm = try headMsg(la, body, 200);
            var n: usize = 0;
            n += copyStr(&e, n, "d1 error: ");
            n += copyStr(&e, n, hm[0..@min(hm.len, 200)]);
            failDyn(a, e[0..n]);
            return error.Msg;
        }
    }
    const items_v = rootGet(v.obj, "result") orelse {
        if (status < 200 or status >= 300) {
            var e: [240]u8 = undefined;
            const hm = try headMsg(la, body, 200);
            var n: usize = 0;
            n += copyStr(&e, n, "d1 http ");
            n += copyNum(&e, n, status);
            n += copyStr(&e, n, ": ");
            n += copyStr(&e, n, hm[0..@min(hm.len, 180)]);
            failDyn(a, e[0..n]);
            return error.Msg;
        }
        stdio.fail("unexpected d1 response (no result)");
        return error.Msg;
    };
    if (items_v != .arr) {
        stdio.fail("unexpected d1 response (no result)");
        return error.Msg;
    }
    if (items_v.arr.len != n_stmts) {
        var e: [160]u8 = undefined;
        var n: usize = 0;
        n += copyStr(&e, n, "d1 returned ");
        n += copyNum(&e, n, items_v.arr.len);
        n += copyStr(&e, n, " results for ");
        n += copyNum(&e, n, n_stmts);
        n += copyStr(&e, n, " statements");
        failDyn(a, e[0..n]);
        return error.Msg;
    }
    var steps = try List(Step).initCapacity(a, n_stmts);
    for (items_v.arr) |item| {
        if (item != .obj) {
            stdio.fail("unexpected d1 response entry");
            return error.Msg;
        }
        if (rootGet(item.obj, "success")) |suc| {
            if (suc == .boolean and !suc.boolean) {
                stdio.fail("d1 error");
                return error.Msg;
            }
        }
        const affected: i64 = blk: {
            if (rootGet(item.obj, "meta")) |m| {
                if (m == .obj) {
                    if (rootGet(m.obj, "changes")) |ch| break :blk (numI64(ch) orelse 0);
                }
            }
            break :blk 0;
        };
        const rows_v: []const json.Val = blk: {
            if (rootGet(item.obj, "results")) |r| {
                if (r == .arr) break :blk r.arr;
            }
            break :blk &[_]json.Val{};
        };
        try steps.append(try stepFromObjects(a, rows_v, affected));
    }
    return steps.toOwned();
}

fn d1Exec(a: *Arena, la: *Arena, conn: Conn, stmts: []const Stmt) error{Msg, OutOfMemory}![]Step {
    var urlb = Arena.Buf{};
    try urlb.append(la, conn.base);
    if (!endsWith(conn.base, "/query")) try urlb.append(la, "/query");
    const body = try d1Body(la, stmts);
    const res = try httpPost(a, la, urlb.slice(), try bearerHeaders(la, conn.token), body, allRead(stmts));
    return d1Parse(a, la, res.status, res.body, stmts.len);
}

fn d1Body(a: *Arena, stmts: []const Stmt) error{OutOfMemory}![]const u8 {
    var b = Arena.Buf{};
    if (stmts.len == 1) {
        try b.append(a, "{\"sql\":");
        var sb = Arena.Buf{};
        json.writeVal(&sb, a, json.Val{ .str = stmts[0].sql }) catch {};
        try b.append(a, sb.slice());
        try b.append(a, ",\"params\":");
        try b.append(a, try d1ParamsJson(a, stmts[0].args));
        try b.append(a, "}");
    } else {
        try b.append(a, "{\"batch\":[");
        var i: usize = 0;
        while (i < stmts.len) : (i += 1) {
            if (i > 0) try b.append(a, ",");
            try b.append(a, "{\"sql\":");
            var sb = Arena.Buf{};
            json.writeVal(&sb, a, json.Val{ .str = stmts[i].sql }) catch {};
            try b.append(a, sb.slice());
            try b.append(a, ",\"params\":");
            try b.append(a, try d1ParamsJson(a, stmts[i].args));
            try b.append(a, "}");
        }
        try b.append(a, "]}");
    }
    return b.slice();
}

fn endsWith(s: []const u8, p: []const u8) bool {
    return s.len >= p.len and std.mem.eql(u8, s[s.len - p.len ..], p);
}

// ---------------------------------------------------------------------
// Neon — HTTP /sql {query,params} / $n placeholders, array+raw-text mode
// ---------------------------------------------------------------------

fn neonHeaders(a: *Arena, conn: Conn) error{OutOfMemory}![]const u8 {
    var b = Arena.Buf{};
    try b.append(a, "Content-Type: application/json\r\n");
    if (startsWith(conn.token, "postgres://") or startsWith(conn.token, "postgresql://")) {
        try b.append(a, "Neon-Connection-String: ");
        try b.append(a, conn.token);
        try b.append(a, "\r\n");
    } else {
        try b.append(a, "Authorization: Bearer ");
        try b.append(a, conn.token);
        try b.append(a, "\r\n");
    }
    try b.append(a, "Neon-Array-Mode: true\r\n");
    try b.append(a, "Neon-Raw-Text-Output: true\r\n");
    return b.slice();
}

const PgRepCtx = struct { a: *Arena, buf: [8]u8 };
fn pgRep(ctx: *anyopaque, i: usize) []const u8 {
    const c: *PgRepCtx = @ptrCast(@alignCast(ctx));
    const s = text.bufPrintInt(&c.buf, i + 1) orelse return "?";
    var out = c.a.dupe(s) catch return "?";
    // prefix '$'
    var b = Arena.Buf{};
    b.appendByte(c.a, '$') catch return "?";
    b.append(c.a, out) catch return "?";
    out = b.slice();
    return out;
}

const PhResult = struct { sql: []const u8, count: usize };

fn neonPgSql(a: *Arena, sql: []const u8) error{Msg, OutOfMemory}!PhResult {
    var ctx = PgRepCtx{ .a = a, .buf = undefined };
    return mapPlaceholders(a, sql, pgRep, &ctx);
}

fn neonSingleBody(a: *Arena, sql: []const u8, args: []const json.Val) error{Msg, OutOfMemory}![]const u8 {
    const r = try neonPgSql(a, sql);
    if (r.count != args.len) {
        var e: [140]u8 = undefined;
        var n: usize = 0;
        n += copyStr(&e, n, "internal: statement has ");
        n += copyNum(&e, n, r.count);
        n += copyStr(&e, n, " placeholders but ");
        n += copyNum(&e, n, args.len);
        n += copyStr(&e, n, " arguments");
        failDyn(a, e[0..n]);
        return error.Msg;
    }
    var b = Arena.Buf{};
    try b.append(a, "{\"query\":");
    var sb = Arena.Buf{};
    json.writeVal(&sb, a, json.Val{ .str = r.sql }) catch {};
    try b.append(a, sb.slice());
    try b.append(a, ",\"params\":[");
    var i: usize = 0;
    while (i < args.len) : (i += 1) {
        if (i > 0) try b.append(a, ",");
        var ab = Arena.Buf{};
        json.writeVal(&ab, a, args[i]) catch {};
        try b.append(a, ab.slice());
    }
    try b.append(a, "]}");
    return b.slice();
}

fn castPg(a: *Arena, la: *Arena, oid: i64, v: json.Val) error{OutOfMemory}!json.Val {
    _ = la;
    if (v != .str) return v;
    const s = v.str;
    return switch (oid) {
        16 => json.Val{ .boolean = text.eql(s, "t") or text.eql(s, "true") or text.eql(s, "y") or text.eql(s, "yes") or text.eql(s, "on") or text.eql(s, "1") },
        20, 21, 23, 26 => blk: {
            const n = text.parseNum(s, i64) catch break :blk json.Val{ .str = s };
            break :blk numVal(@floatFromInt(n));
        },
        700, 701, 1700 => blk: {
            const n = text.parseNum(s, f64) catch break :blk json.Val{ .str = s };
            break :blk numVal(n);
        },
        114, 3802 => json.parse(a, s) catch json.Val{ .str = s },
        else => json.Val{ .str = s },
    };
}

fn neonStep(a: *Arena, la: *Arena, item: json.Val) error{Msg, OutOfMemory}!Step {
    if (item != .obj) {
        stdio.fail("unexpected neon result entry");
        return error.Msg;
    }
    var cols = try List([]const u8).initCapacity(a, 4);
    var oids = try List(i64).initCapacity(a, 4);
    if (rootGet(item.obj, "fields")) |fields_v| {
        if (fields_v == .arr) {
            for (fields_v.arr) |f| {
                if (f == .obj) {
                    const nm = rootGet(f.obj, "name");
                    try cols.append(if (nm) |n| (if (n == .str) n.str else "") else "");
                    const od = rootGet(f.obj, "dataTypeID");
                    try oids.append(if (od) |o| (numI64(o) orelse 0) else 0);
                }
            }
        }
    }
    var rows = try List([]const json.Val).initCapacity(a, 4);
    if (rootGet(item.obj, "rows")) |rr| {
        if (rr == .arr) {
            for (rr.arr) |r| {
                switch (r) {
                    .arr => |cells| {
                        var row = try List(json.Val).initCapacity(a, cols.len);
                        var j: usize = 0;
                        while (j < cells.len) : (j += 1) {
                            const oid = if (j < oids.len) oids.toOwned()[j] else 0;
                            try row.append(try castPg(a, la, oid, cells[j]));
                        }
                        try rows.append(row.toOwned());
                    },
                    .obj => |map| {
                        var row = try List(json.Val).initCapacity(a, cols.len);
                        for (cols.toOwned()) |c| {
                            var v: json.Val = .null;
                            if (rootGet(map, c)) |x| v = x;
                            try row.append(v);
                        }
                        try rows.append(row.toOwned());
                    },
                    else => {},
                }
            }
        }
    }
    const affected: i64 = if (rootGet(item.obj, "rowCount")) |rc| (numI64(rc) orelse @intCast(rows.len)) else @intCast(rows.len);
    return Step{ .cols = cols.toOwned(), .rows = rows.toOwned(), .affected = affected };
}

fn neonParse(a: *Arena, la: *Arena, status: i32, body: []const u8, n_stmts: usize) error{Msg, OutOfMemory}![]Step {
    if (status == 400) {
        var msg: ?[]const u8 = null;
        if (json.parse(la, body)) |v| {
            if (v == .obj) {
                if (rootGet(v.obj, "message")) |m| msg = valStr(la, m);
            }
        } else |_| {}
        var e: [300]u8 = undefined;
        const m = msg orelse (try headMsg(la, body, 200));
        var n: usize = 0;
        n += copyStr(&e, n, "neon error: ");
        n += copyStr(&e, n, m[0..@min(m.len, 250)]);
        failDyn(a, e[0..n]);
        return error.Msg;
    }
    if (status < 200 or status >= 300) {
        var e: [240]u8 = undefined;
        const hm = try headMsg(la, body, 200);
        var n: usize = 0;
        n += copyStr(&e, n, "neon http ");
        n += copyNum(&e, n, status);
        n += copyStr(&e, n, ": ");
        n += copyStr(&e, n, hm[0..@min(hm.len, 180)]);
        failDyn(a, e[0..n]);
        return error.Msg;
    }
    const v = json.parse(la, body) catch {
        stdio.fail("unexpected neon response");
        return error.Msg;
    };
    if (v != .obj) {
        stdio.fail("unexpected neon response");
        return error.Msg;
    }
    var items: []const json.Val = undefined;
    if (rootGet(v.obj, "results")) |r| {
        if (r == .arr) items = r.arr else items = @as([]const json.Val, &.{v});
    } else items = @as([]const json.Val, &.{v});
    if (items.len != n_stmts) {
        var e: [160]u8 = undefined;
        var n: usize = 0;
        n += copyStr(&e, n, "neon returned ");
        n += copyNum(&e, n, items.len);
        n += copyStr(&e, n, " results for ");
        n += copyNum(&e, n, n_stmts);
        n += copyStr(&e, n, " statements");
        failDyn(a, e[0..n]);
        return error.Msg;
    }
    var steps = try List(Step).initCapacity(a, items.len);
    for (items) |item| try steps.append(try neonStep(a, la, item));
    return steps.toOwned();
}

fn neonExec(a: *Arena, la: *Arena, conn: Conn, stmts: []const Stmt) error{Msg, OutOfMemory}![]Step {
    var urlb = Arena.Buf{};
    try urlb.append(la, conn.base);
    if (!endsWith(conn.base, "/sql")) try urlb.append(la, "/sql");
    var body = Arena.Buf{};
    if (stmts.len == 1) {
        try body.append(la, try neonSingleBody(la, stmts[0].sql, stmts[0].args));
    } else {
        try body.append(la, "{\"queries\":[");
        var i: usize = 0;
        while (i < stmts.len) : (i += 1) {
            if (i > 0) try body.append(la, ",");
            try body.append(la, try neonSingleBody(la, stmts[i].sql, stmts[i].args));
        }
        try body.append(la, "]}");
    }
    const res = try httpPost(a, la, urlb.slice(), try neonHeaders(la, conn), body.slice(), allRead(stmts));
    return neonParse(a, la, res.status, res.body, stmts.len);
}

// ---------------------------------------------------------------------
// PlanetScale — Connect-RPC Execute, Basic auth, Vitess text protocol
// ---------------------------------------------------------------------

fn planetscaleExec(a: *Arena, la: *Arena, conn: Conn, stmts: []const Stmt) error{Msg, OutOfMemory}![]Step {
    var urlb = Arena.Buf{};
    if (text.indexOf(conn.base, "psdb.v1alpha1") != null) {
        try urlb.append(la, conn.base);
    } else {
        try urlb.append(la, conn.base);
        try urlb.append(la, "/psdb.v1alpha1.Database/Execute");
    }
    const basic = try b64Encode(la, try joinColon(la, conn.user, conn.password));
    var hb = Arena.Buf{};
    try hb.append(la, "Authorization: Basic ");
    try hb.append(la, basic);
    try hb.append(la, "\r\nContent-Type: application/json\r\n");
    const res_hdr = hb.slice();
    const retry_safe = allRead(stmts);
    var steps = try List(Step).initCapacity(a, stmts.len);
    for (stmts) |st| {
        const inlined = try inlineStmt(la, conn.dialect, st.sql, st.args);
        var bb = Arena.Buf{};
        try bb.append(la, "{\"query\":");
        var sb = Arena.Buf{};
        json.writeVal(&sb, la, json.Val{ .str = inlined }) catch {};
        try bb.append(la, sb.slice());
        try bb.append(la, ",\"session\":null}");
        const res = try httpPost(a, la, urlb.slice(), res_hdr, bb.slice(), retry_safe);
        try steps.append(try planetscaleParse(a, la, res.status, res.body));
    }
    return steps.toOwned();
}

fn joinColon(a: *Arena, u: []const u8, p: []const u8) error{OutOfMemory}![]const u8 {
    var b = Arena.Buf{};
    try b.append(a, u);
    try b.appendByte(a, ':');
    try b.append(a, p);
    return b.slice();
}

fn emptyStep() Step {
    return Step{ .cols = &.{}, .rows = &.{}, .affected = 0 };
}

fn castPs(a: *Arena, type_name: []const u8, s: []const u8) error{OutOfMemory}!json.Val {
    if (std.mem.eql(u8, type_name, "INT64") or std.mem.eql(u8, type_name, "UINT64") or
        std.mem.eql(u8, type_name, "DECIMAL") or std.mem.eql(u8, type_name, "DATETIME") or
        std.mem.eql(u8, type_name, "DATE") or std.mem.eql(u8, type_name, "TIMESTAMP") or
        std.mem.eql(u8, type_name, "TIME"))
    {
        return json.Val{ .str = try a.dupe(s) };
    }
    if (std.mem.eql(u8, type_name, "INT8") or std.mem.eql(u8, type_name, "INT16") or
        std.mem.eql(u8, type_name, "INT24") or std.mem.eql(u8, type_name, "INT32") or
        std.mem.eql(u8, type_name, "UINT8") or std.mem.eql(u8, type_name, "UINT16") or
        std.mem.eql(u8, type_name, "UINT24") or std.mem.eql(u8, type_name, "UINT32") or
        std.mem.eql(u8, type_name, "YEAR"))
    {
        const n = text.parseNum(s, i64) catch return json.Val{ .str = s };
        return numVal(@floatFromInt(n));
    }
    if (std.mem.eql(u8, type_name, "FLOAT32") or std.mem.eql(u8, type_name, "FLOAT64")) {
        const n = text.parseNum(s, f64) catch return json.Val{ .str = s };
        return numVal(n);
    }
    if (std.mem.eql(u8, type_name, "JSON")) {
        return json.parse(a, s) catch json.Val{ .str = s };
    }
    return json.Val{ .str = s };
}

fn decodePsRows(a: *Arena, la: *Arena, result: []json.Member, types: []const []const u8) error{Msg, OutOfMemory}![][]const json.Val {
    var rows = try List([]const json.Val).initCapacity(a, 4);
    const raw_v = rootGet(result, "rows") orelse return rows.toOwned();
    if (raw_v != .arr) return rows.toOwned();
    for (raw_v.arr) |r| {
        if (r != .obj) continue;
        var lengths = try List(i64).initCapacity(a, 4);
        if (rootGet(r.obj, "lengths")) |ll| {
            if (ll == .arr) {
                                for (ll.arr) |w| try lengths.append(numI64(w) orelse -1);
            }
        }
        const bytes: []const u8 = blk: {
            if (rootGet(r.obj, "values")) |vs| {
                if (vs == .str) break :blk try b64Decode(la, vs.str);
            }
            break :blk &[_]u8{};
        };
        var off: usize = 0;
        var row = try List(json.Val).initCapacity(a, lengths.len);
        for (lengths.toOwned()) |w| {
            if (w < 0) {
                try row.append(.null);
                continue;
            }
            const wu: usize = @intCast(w);
            if (off + wu > bytes.len) {
                stdio.fail("planetscale row payload shorter than lengths");
                return error.Msg;
            }
            const cell = bytes[off .. off + wu];
            off += wu;
            const tname: []const u8 = if (row.len < types.len) types[row.len] else "";
            try row.append(try castPs(a, tname, cell));
        }
        try rows.append(row.toOwned());
    }
    return rows.toOwned();
}

fn planetscaleParse(a: *Arena, la: *Arena, status: i32, body: []const u8) error{Msg, OutOfMemory}!Step {
    const v = json.parse(la, body) catch {
        stdio.fail("unexpected planetscale response");
        return error.Msg;
    };
    if (v != .obj) {
        stdio.fail("unexpected planetscale response");
        return error.Msg;
    }
    if (rootGet(v.obj, "error")) |err| {
        var msg: []const u8 = undefined;
        if (err == .obj) {
            msg = if (rootGet(err.obj, "message")) |m| valStr(la, m) else (try headMsg(la, body, 200));
        } else msg = valStr(la, err);
        var e: [300]u8 = undefined;
        var n: usize = 0;
        n += copyStr(&e, n, "planetscale error: ");
        n += copyStr(&e, n, msg[0..@min(msg.len, 250)]);
        failDyn(a, e[0..n]);
        return error.Msg;
    }
    if (status < 200 or status >= 300) {
        var e: [240]u8 = undefined;
        const hm = try headMsg(la, body, 200);
        var n: usize = 0;
        n += copyStr(&e, n, "planetscale http ");
        n += copyNum(&e, n, status);
        n += copyStr(&e, n, ": ");
        n += copyStr(&e, n, hm[0..@min(hm.len, 170)]);
        failDyn(a, e[0..n]);
        return error.Msg;
    }
    const result_v = rootGet(v.obj, "result") orelse return emptyStep();
    if (result_v != .obj) return emptyStep();
    var cols = try List([]const u8).initCapacity(a, 4);
    var types = try List([]const u8).initCapacity(a, 4);
    if (rootGet(result_v.obj, "fields")) |fields_v| {
        if (fields_v == .arr) {
            for (fields_v.arr) |f| {
                if (f == .obj) {
                    const nm = rootGet(f.obj, "name");
                    try cols.append(if (nm) |n| (if (n == .str) n.str else "") else "");
                    const ty = rootGet(f.obj, "type");
                    try types.append(if (ty) |t| (if (t == .str) t.str else "") else "");
                }
            }
        }
    }
    const rows = try decodePsRows(a, la, result_v.obj, types.toOwned());
    const affected: i64 = if (rootGet(result_v.obj, "rowsAffected")) |ra| (numI64(ra) orelse 0) else 0;
    return Step{ .cols = cols.toOwned(), .rows = rows, .affected = affected };
}

// ---------------------------------------------------------------------
// Layerbase — POST …/query {"query":"<inlined sql>"}, 10240 char cap
// ---------------------------------------------------------------------

const LAYERBASE_QUERY_CAP: usize = 10240;

fn layerbaseExec(a: *Arena, la: *Arena, conn: Conn, stmts: []const Stmt) error{Msg, OutOfMemory}![]Step {
    var urlb = Arena.Buf{};
    try urlb.append(la, conn.base);
    if (!endsWith(conn.base, "/query")) try urlb.append(la, "/query");
    const headers = try bearerHeaders(la, conn.token);
    const retry_safe = allRead(stmts);
    var steps = try List(Step).initCapacity(a, stmts.len);
    for (stmts) |st| {
        const inlined = try inlineStmt(la, conn.dialect, st.sql, st.args);
        const clen = text.countChars(inlined);
        if (clen > LAYERBASE_QUERY_CAP) {
            var e: [160]u8 = undefined;
            var n: usize = 0;
            n += copyStr(&e, n, "layerbase query is ");
            n += copyNum(&e, n, clen);
            n += copyStr(&e, n, " characters; the service caps queries at ");
            n += copyNum(&e, n, LAYERBASE_QUERY_CAP);
            failDyn(a, e[0..n]);
            return error.Msg;
        }
        var bb = Arena.Buf{};
        try bb.append(la, "{\"query\":");
        var sb = Arena.Buf{};
        json.writeVal(&sb, la, json.Val{ .str = inlined }) catch {};
        try bb.append(la, sb.slice());
        try bb.append(la, "}");
        const res = try httpPost(a, la, urlb.slice(), headers, bb.slice(), retry_safe);
        try steps.append(try layerbaseParse(a, la, res.status, res.body));
    }
    return steps.toOwned();
}

fn layerbaseParse(a: *Arena, la: *Arena, status: i32, body: []const u8) error{Msg, OutOfMemory}!Step {
    const v = json.parse(la, body) catch {
        stdio.fail("unexpected layerbase response");
        return error.Msg;
    };
    if (v != .obj) {
        stdio.fail("unexpected layerbase response");
        return error.Msg;
    }
    if (rootGet(v.obj, "error")) |err| {
        const msg = valStr(la, err);
        var e: [300]u8 = undefined;
        var n: usize = 0;
        n += copyStr(&e, n, "layerbase error: ");
        n += copyStr(&e, n, msg[0..@min(msg.len, 250)]);
        failDyn(a, e[0..n]);
        return error.Msg;
    }
    if (status < 200 or status >= 300) {
        var e: [240]u8 = undefined;
        const hm = try headMsg(la, body, 200);
        var n: usize = 0;
        n += copyStr(&e, n, "layerbase http ");
        n += copyNum(&e, n, status);
        n += copyStr(&e, n, ": ");
        n += copyStr(&e, n, hm[0..@min(hm.len, 170)]);
        failDyn(a, e[0..n]);
        return error.Msg;
    }
    var cols = try List([]const u8).initCapacity(a, 4);
    if (rootGet(v.obj, "columns")) |cc| {
        if (cc == .arr) {
            for (cc.arr) |c| {
                if (c == .str) try cols.append(c.str);
            }
        }
    }
    var rows = try List([]const json.Val).initCapacity(a, 4);
    if (rootGet(v.obj, "rows")) |rr| {
        if (rr == .arr) {
            for (rr.arr) |r| {
                if (r == .arr) try rows.append(r.arr);
            }
        }
    }
    const affected: i64 = if (rootGet(v.obj, "rowCount")) |rc| (numI64(rc) orelse @intCast(rows.len)) else @intCast(rows.len);
    return Step{ .cols = cols.toOwned(), .rows = rows.toOwned(), .affected = affected };
}

/// f64 → Val: integral within i64 → .int (keeps exact integers exact),
/// else .float with empty raw (shortest form printed by writeVal).
fn numVal(n: f64) json.Val {
    if (n == @trunc(n) and n >= -9.223372036854776e18 and n < 9.223372036854776e18) {
        return json.Val{ .int = @intFromFloat(n) };
    }
    return json.Val{ .float = .{ .v = n, .raw = "" } };
}

/// Object builder over []json.Member (json exposes no mutable Obj).
const ObjBuilder = struct {
    a: *Arena,
    list: List(json.Member),

    fn init(a: *Arena) error{OutOfMemory}!ObjBuilder {
        return .{ .a = a, .list = try List(json.Member).initCapacity(a, 4) };
    }
    fn set(self: *ObjBuilder, a: *Arena, k: []const u8, v: json.Val) error{OutOfMemory}!void {
        _ = a;
        // replace if present
        for (self.list.toOwned()) |*m| {
            if (text.eql(m.key, k)) {
                m.* = .{ .key = k, .val = v };
                return;
            }
        }
        try self.list.append(.{ .key = k, .val = v });
    }
    fn toOwned(self: *ObjBuilder) []json.Member {
        return self.list.toOwned();
    }
};
fn objBuilder(a: *Arena) error{OutOfMemory}!ObjBuilder {
    return ObjBuilder.init(a);
}

// ---------------------------------------------------------------------
// Entry point (cli --target / stdio --target / serve --target)
// ---------------------------------------------------------------------

pub fn execute(
    a: *Arena,
    la: *Arena,
    req: stdio.Request,
    target_name: []const u8,
) error{Msg, OutOfMemory}!json.Val {
    const table = req.file orelse {
        stdio.fail("remote targets need a table name: mosql-file <table> --target <name> <command>");
        return error.Msg;
    };
    if (table.len == 0) {
        stdio.fail("remote targets need a table name: mosql-file <table> --target <name> <command>");
        return error.Msg;
    }
    const conn = try loadConn(a, la, target_name);
    return execConn(a, la, conn, table, req);
}

fn execConn(a: *Arena, la: *Arena, conn: Conn, table: []const u8, req: stdio.Request) error{Msg, OutOfMemory}!json.Val {
    const op = req.op;
    if (text.eql(op, "find") or text.eql(op, "find-one")) return cmdFind(a, la, conn, table, req);
    if (text.eql(op, "count")) return cmdCount(a, la, conn, table, req);
    if (text.eql(op, "insert") or text.eql(op, "insert-one") or text.eql(op, "insert-many")) return cmdInsert(a, la, conn, table, req);
    if (text.eql(op, "update")) return cmdUpdate(a, la, conn, table, req, false);
    if (text.eql(op, "update-one")) return cmdUpdate(a, la, conn, table, req, true);
    if (text.eql(op, "delete")) return cmdDelete(a, la, conn, table, req, false);
    if (text.eql(op, "delete-one")) return cmdDelete(a, la, conn, table, req, true);
    var e: [200]u8 = undefined;
    var n: usize = 0;
    n += copyStr(&e, n, "command '");
    n += copyStr(&e, n, op);
    n += copyStr(&e, n, "' is not supported with --target yet");
    failDyn(a, e[0..n]);
    return error.Msg;
}

// ---------------------------------------------------------------------
// Local plans + commands (rust remote mod.rs)
// ---------------------------------------------------------------------

const UpdatePlan = struct {
    matched: usize = 0,
    modified: usize = 0,
    upserted: usize = 0,
    affected: []json.Val = &.{},
    changed: []const struct { id: json.Val, next: json.Val } = &.{},
    upsert_doc: ?json.Val = null,
};

fn ensureRemoteId(a: *Arena, opts: stdio.Request, doc: *json.Val) error{Msg, OutOfMemory}!void {
    if (opts.no_id) return;
    const has_id = if (doc.* == .obj) blk: {
        for (doc.obj) |m| {
            if (text.eql(m.key, "_id")) break :blk true;
        }
        break :blk false;
    } else false;
    if (opts.auto_id or !has_id) {
        if (doc.* == .obj) {
            const id = store.genId(a) catch {
                stdio.fail("cannot generate id");
                return error.Msg;
            };
            // replace or append
            for (doc.obj) |*m| {
                if (text.eql(m.key, "_id")) {
                    m.val = json.Val{ .str = id };
                    return;
                }
            }
            const bytes = try a.alloc((doc.obj.len + 1) * @sizeOf(json.Member));
            const grown: []json.Member = @ptrCast(@alignCast(bytes));
            @memcpy(grown[0..doc.obj.len], doc.obj);
            grown[doc.obj.len] = .{ .key = "_id", .val = json.Val{ .str = id } };
            doc.* = json.Val{ .obj = grown };
        }
    }
}

fn isSingleOp(op: []const u8) bool {
    return text.eql(op, "find-one") or text.eql(op, "update-one") or text.eql(op, "delete-one");
}

/// SELECT * FROM table WHERE … ORDER BY … LIMIT/OFFSET push-down.
fn fetchDocs(a: *Arena, la: *Arena, conn: Conn, table: []const u8, req: stdio.Request, one: bool) error{Msg, OutOfMemory}![]json.Val {
    var args = json.Arr.init(a);
    var sqlb = Arena.Buf{};
    try sqlb.append(a, "SELECT * FROM ");
    try sqlb.append(a, try qi(a, conn.dialect, table));
    const w = try whereClause(a, la, conn.dialect, req.query, &args);
    if (w.len > 0) {
        try sqlb.append(a, " WHERE ");
        try sqlb.append(a, w);
    }
    try sqlb.append(a, try orderClause(a, conn.dialect, req.sort));
    const distinct = req.distinct;
    if (one and !distinct) {
        try sqlb.append(a, " LIMIT 1");
        if (req.skip > 0) {
            try sqlb.append(a, " OFFSET ");
            try sqlb.append(a, try text.bufPrintIntOwned(a, req.skip));
        }
    }
    if (!distinct and !one) {
        const skip = req.skip;
        if (req.limit) |l| {
            if (l >= 0) {
                try sqlb.append(a, " LIMIT ");
                try sqlb.append(a, try text.bufPrintIntOwned(a, l));
                if (skip > 0) {
                    try sqlb.append(a, " OFFSET ");
                    try sqlb.append(a, try text.bufPrintIntOwned(a, skip));
                }
            }
        } else if (skip > 0) {
            try sqlb.append(a, " LIMIT ");
            try sqlb.append(a, conn.dialect.limitAll());
            try sqlb.append(a, " OFFSET ");
            try sqlb.append(a, try text.bufPrintIntOwned(a, skip));
        }
    }
    const stmts = &[_]Stmt{.{ .sql = sqlb.slice(), .args = args.items }};
    const steps = try execStmts(a, la, conn, stmts);
    const step = try oneStep(la, steps);
    var docs = try List(json.Val).initCapacity(a, step.rows.len);
    for (step.rows) |row| try docs.append(try rowToDoc(a, step, row));
    var out = docs.toOwned();
    if (distinct) {
        out = try dedupeVals(a, out);
        const skip: usize = if (req.skip > 0) @intCast(req.skip) else 0;
        if (skip > 0) {
            const n = @min(skip, out.len);
            out = out[n..];
        }
        if (one) {
            out = out[0..@min(1, out.len)];
        } else if (req.limit) |l| {
            if (l >= 0) out = out[0..@min(@as(usize, @intCast(l)), out.len)];
        }
    }
    if (req.select) |sel_v| {
        const sel = try selectOfOrFail(a, sel_v);
        var projected = try List(json.Val).initCapacity(a, out.len);
        for (out) |d| {
            const p = exec.applySelect(a, d, sel);
            try projected.append(p);
        }
        out = projected.toOwned();
    }
    return out;
}

fn oneStep(la: *Arena, steps: []Step) error{Msg, OutOfMemory}!Step {
    if (steps.len == 0) {
        stdio.fail("empty response from target");
        return error.Msg;
    }
    _ = la;
    return steps[0];
}

fn rowToDoc(a: *Arena, step: Step, row: []const json.Val) error{OutOfMemory}!json.Val {
    var members = try List(json.Member).initCapacity(a, step.cols.len);
    for (step.cols, 0..) |name, i| {
        if (i < row.len) try members.append(.{ .key = name, .val = row[i] });
    }
    return json.Val{ .obj = members.toOwned() };
}

/// Structural dedupe preserving first occurrence (store::applyWindow's
/// BTreeSet semantics — sorted-canonical keys).
fn dedupeVals(a: *Arena, docs: []json.Val) error{OutOfMemory}![]json.Val {
    var out = try List(json.Val).initCapacity(a, docs.len);
    var seen = try List([]const u8).initCapacity(a, docs.len);
    for (docs) |d| {
        var kb = Arena.Buf{};
        json.writeVal(&kb, a, d) catch continue;
        const key = kb.slice();
        var dup = false;
        for (seen.toOwned()) |s| {
            if (text.eql(s, key)) {
                dup = true;
                break;
            }
        }
        if (!dup) {
            try seen.append(key);
            try out.append(d);
        }
    }
    return out.toOwned();
}

fn cmdFind(a: *Arena, la: *Arena, conn: Conn, table: []const u8, req: stdio.Request) error{Msg, OutOfMemory}!json.Val {
    const one = text.eql(req.op, "find-one");
    const docs = try fetchDocs(a, la, conn, table, req, one);
    if (one) {
        if (docs.len == 0) return .null;
        return docs[0];
    }
    return json.Val{ .arr = docs };
}

fn cmdCount(a: *Arena, la: *Arena, conn: Conn, table: []const u8, req: stdio.Request) error{Msg, OutOfMemory}!json.Val {
    if (req.distinct) {
        stdio.fail("count --distinct is not supported with --target yet");
        return error.Msg;
    }
    var args = json.Arr.init(a);
    var sqlb = Arena.Buf{};
    try sqlb.append(a, "SELECT COUNT(*) AS n FROM ");
    try sqlb.append(a, try qi(a, conn.dialect, table));
    const w = try whereClause(a, la, conn.dialect, req.query, &args);
    if (w.len > 0) {
        try sqlb.append(a, " WHERE ");
        try sqlb.append(a, w);
    }
    const stmts = &[_]Stmt{.{ .sql = sqlb.slice(), .args = args.items }};
    const steps = try execStmts(a, la, conn, stmts);
    const step = try oneStep(la, steps);
    var n: i64 = 0;
    if (step.rows.len > 0 and step.rows[0].len > 0) {
        n = numI64(step.rows[0][0]) orelse 0;
    }
    if (req.skip > 0) n = @max(n - req.skip, 0);
    if (req.limit) |l| {
        if (l >= 0 and n > l) n = l;
    }
    return json.Val{ .int = n };
}

fn cmdInsert(a: *Arena, la: *Arena, conn: Conn, table: []const u8, req: stdio.Request) error{Msg, OutOfMemory}!json.Val {
    var docs = try List(json.Val).initCapacity(a, 4);
    if (req.doc) |d| try pushDocs(&docs, d);
    if (req.docs) |d| try pushDocs(&docs, d);
    if (docs.len == 0) {
        stdio.fail("insert requires a document or an array of documents");
        return error.Msg;
    }
    for (docs.toOwned()) |*d| try ensureRemoteId(a, req, d);
    const key = try schemaKey(la, conn, table);
    var retried = false;
    var stmts = try buildInserts(a, la, conn, table, docs.toOwned(), key, &retried);
    var ids = try List(json.Val).initCapacity(a, docs.len);
    for (docs.toOwned()) |d| {
        var id: json.Val = .null;
        if (d == .obj) {
            for (d.obj) |m| {
                if (text.eql(m.key, "_id")) {
                    id = m.val;
                    break;
                }
            }
        }
        try ids.append(id);
    }
    var result = try ObjBuilder.init(a);
    try result.set(a, "insertedCount", .{ .int = @intCast(ids.len) });
    try result.set(a, "insertedIds", .{ .arr = ids.toOwned() });
    if (req.returning) |proj| {
        const sel = try selectOfOrFail(a, proj);
        var inserted = try List(json.Val).initCapacity(a, docs.len);
        for (docs.toOwned()) |d| {
            const p = exec.applySelect(a, d, sel);
            try inserted.append(p);
        }
        try result.set(a, "documents", .{ .arr = inserted.toOwned() });
    }
    if (req.dry_run) {
        try result.set(a, "dryRun", .{ .boolean = true });
        return json.Val{ .obj = result.toOwned() };
    }
    if (execStmts(a, la, conn, stmts)) |_| {} else |e| {
        if (!retried and stmts.len == 1) {
            schemaBust(la, key);
            stmts = try buildInserts(a, la, conn, table, docs.toOwned(), key, &retried);
            _ = try execStmts(a, la, conn, stmts);
        } else return e;
    }
    return json.Val{ .obj = result.toOwned() };
}

fn pushDocs(list: *List(json.Val), v: json.Val) error{OutOfMemory}!void {
    if (v == .arr) {
        for (v.arr) |x| try list.append(x);
    } else try list.append(v);
}

fn selectOfOrFail(a: *Arena, proj: json.Val) error{Msg, OutOfMemory}!exec.Select {
    const opt = try stdio.selectOfVal(a, proj);
    if (opt) |sel| return sel;
    stdio.fail("select needs at least one field");
    return error.Msg;
}

// schema cache (single-threaded: fixed array is enough)
var schema_cache_n: usize = 0;
var schema_cache_keys: [64][]const u8 = undefined;
var schema_cache_cols: [64][][]const u8 = undefined;

fn schemaKey(la: *Arena, conn: Conn, table: []const u8) error{OutOfMemory}![]const u8 {
    var b = Arena.Buf{};
    try b.append(la, conn.base);
    try b.appendByte(la, 0);
    try b.append(la, table);
    return b.slice();
}
fn schemaCached(key: []const u8) ?[][]const u8 {
    var i: usize = 0;
    while (i < schema_cache_n) : (i += 1) {
        if (text.eql(schema_cache_keys[i], key)) return schema_cache_cols[i];
    }
    return null;
}
fn schemaStore(key: []const u8, cols: [][]const u8) void {
    var i: usize = 0;
    while (i < schema_cache_n) : (i += 1) {
        if (text.eql(schema_cache_keys[i], key)) {
            schema_cache_cols[i] = cols;
            return;
        }
    }
    if (schema_cache_n >= 64) return; // rust evicts oldest; fine at cap
    schema_cache_keys[schema_cache_n] = key;
    schema_cache_cols[schema_cache_n] = cols;
    schema_cache_n += 1;
}
fn schemaBust(la: *Arena, key: []const u8) void {
    _ = la;
    var i: usize = 0;
    while (i < schema_cache_n) : (i += 1) {
        if (text.eql(schema_cache_keys[i], key)) {
            var j = i;
            while (j + 1 < schema_cache_n) : (j += 1) {
                schema_cache_keys[j] = schema_cache_keys[j + 1];
                schema_cache_cols[j] = schema_cache_cols[j + 1];
            }
            schema_cache_n -= 1;
            return;
        }
    }
}

fn schemaSmells(msg: []const u8) bool {
    const needles = [_][]const u8{
        "no such column", "does not exist", "unknown column",
        "has no column named", "is not a column of table",
    };
    for (needles) |w| {
        if (indexOfLower(msg, w)) return true;
    }
    return false;
}
fn indexOfLower(hay: []const u8, needle: []const u8) bool {
    if (needle.len > hay.len) return false;
    var i: usize = 0;
    while (i + needle.len <= hay.len) : (i += 1) {
        var ok = true;
        var j: usize = 0;
        while (j < needle.len) : (j += 1) {
            var hc = hay[i + j];
            var nc = needle[j];
            if (hc >= 'A' and hc <= 'Z') hc += 32;
            if (nc >= 'A' and nc <= 'Z') nc += 32;
            if (hc != nc) {
                ok = false;
                break;
            }
        }
        if (ok) return true;
    }
    return false;
}

fn tableColumns(a: *Arena, la: *Arena, conn: Conn, table: []const u8) error{Msg, OutOfMemory}![][]const u8 {
    const key = try schemaKey(la, conn, table);
    if (schemaCached(key)) |cols| return cols;
    const stmt = try columnsStmt(a, conn.dialect, table);
    const steps = try execStmts(a, la, conn, &[_]Stmt{stmt});
    const step = try oneStep(la, steps);
    // PRAGMA rows carry `name` at index 1; information_schema returns
    // just the column name (position 0).
    var idx: ?usize = null;
    for (step.cols, 0..) |c, i| {
        if (text.eql(c, "name")) {
            idx = i;
            break;
        }
    }
    const idxf = idx orelse (if (step.cols.len > 0) 0 else {
        var e: [120]u8 = undefined;
        var n: usize = 0;
        n += copyStr(&e, n, "table '");
        n += copyStr(&e, n, table);
        n += copyStr(&e, n, "' not found in target");
        failDyn(a, e[0..n]);
        return error.Msg;
    });
    var cols = try List([]const u8).initCapacity(a, 8);
    for (step.rows) |row| {
        if (idxf < row.len) {
            if (row[idxf] == .str) try cols.append(row[idxf].str);
        }
    }
    if (cols.len == 0) {
        var e: [120]u8 = undefined;
        var n: usize = 0;
        n += copyStr(&e, n, "table '");
        n += copyStr(&e, n, table);
        n += copyStr(&e, n, "' not found in target");
        failDyn(a, e[0..n]);
        return error.Msg;
    }
    const owned = cols.toOwned();
    schemaStore(key, owned);
    return owned;
}

fn columnsStmt(a: *Arena, d: Dialect, table: []const u8) error{OutOfMemory}!Stmt {
    switch (d.kind) {
        .sqlite => {
            var b = Arena.Buf{};
            try b.append(a, "PRAGMA table_info(");
            try b.append(a, try qi(a, d, table));
            try b.appendByte(a, ')');
            return .{ .sql = b.slice(), .args = &.{} };
        },
        .postgres => {
            var b = Arena.Buf{};
            try b.append(a, "SELECT column_name FROM information_schema.columns WHERE table_schema = 'public' AND table_name = ? ORDER BY ordinal_position");
            return .{ .sql = b.slice(), .args = &[_]json.Val{.{ .str = table }} };
        },
        .mysql => {
            var b = Arena.Buf{};
            try b.append(a, "SELECT column_name FROM information_schema.columns WHERE table_schema = DATABASE() AND table_name = ? ORDER BY ordinal_position");
            return .{ .sql = b.slice(), .args = &[_]json.Val{.{ .str = table }} };
        },
    }
}

fn insertStmt(a: *Arena, d: Dialect, table: []const u8, doc: json.Val, cols: []const []const u8) error{Msg, OutOfMemory}!Stmt {
    if (doc != .obj) {
        stdio.fail("insert requires documents (JSON objects)");
        return error.Msg;
    }
    if (doc.obj.len == 0) {
        var b = Arena.Buf{};
        try b.append(a, "INSERT INTO ");
        try b.append(a, try qi(a, d, table));
        if (d.kind == .mysql) try b.append(a, " () VALUES ()") else try b.append(a, " DEFAULT VALUES");
        return .{ .sql = b.slice(), .args = &.{} };
    }
    var b = Arena.Buf{};
    try b.append(a, "INSERT INTO ");
    try b.append(a, try qi(a, d, table));
    try b.append(a, " (");
    var argl = json.Arr.init(a);
    var first = true;
    for (doc.obj) |m| {
        var is_col = false;
        for (cols) |c| {
            if (text.eql(c, m.key)) {
                is_col = true;
                break;
            }
        }
        if (!is_col) {
            var e: [200]u8 = undefined;
            var n: usize = 0;
            n += copyStr(&e, n, "document key '");
            n += copyStr(&e, n, m.key);
            n += copyStr(&e, n, "' is not a column of table '");
            n += copyStr(&e, n, table);
            n += copyStr(&e, n, "'");
            failDyn(a, e[0..n]);
            return error.Msg;
        }
        if (!first) try b.append(a, ", ");
        first = false;
        try b.append(a, try qi(a, d, m.key));
        try argl.push(m.val);
    }
    try b.append(a, ") VALUES (");
    var i: usize = 0;
    while (i < argl.items.len) : (i += 1) {
        if (i > 0) try b.append(a, ", ");
        try b.append(a, "?");
    }
    try b.appendByte(a, ')');
    return .{ .sql = b.slice(), .args = argl.items };
}

fn buildInserts(
    a: *Arena,
    la: *Arena,
    conn: Conn,
    table: []const u8,
    docs: []const json.Val,
    key: []const u8,
    retried: *bool,
) error{Msg, OutOfMemory}![]Stmt {
    var stmts = try List(Stmt).initCapacity(a, docs.len);
    var attempts: usize = 0;
    while (true) : (attempts += 1) {
        const cols = try tableColumns(a, la, conn, table);
        stmts = List(Stmt).initCapacity(a, docs.len) catch return error.OutOfMemory;
        var build_ok = true;
        for (docs) |d| {
            const st = insertStmt(a, conn.dialect, table, d, cols) catch |e| {
                if (e == error.Msg and !retried.* and attempts == 0) {
                    // schema-shaped failure handled by caller via bust
                    build_ok = false;
                    break;
                }
                return e;
            };
            stmts.append(st) catch return error.OutOfMemory;
        }
        if (build_ok) return stmts.toOwned();
        schemaBust(la, key);
        retried.* = true;
        if (attempts > 1) {
            return error.Msg; // message already set by stmt builder (rust parity)
        }
    }
    unreachable;
}

fn cmdUpdate(a: *Arena, la: *Arena, conn: Conn, table: []const u8, req: stdio.Request, single: bool) error{Msg, OutOfMemory}!json.Val {
    const update_v = req.update orelse {
        stdio.fail("update requires an update document");
        return error.Msg;
    };
    const docs = try fetchDocs(a, la, conn, table, req, single);
    const plan = try planUpdate(a, la, docs, req, update_v, single);
    var result = try ObjBuilder.init(a);
    try result.set(a, "matchedCount", .{ .int = @intCast(plan.matched) });
    try result.set(a, "modifiedCount", .{ .int = @intCast(plan.modified) });
    try result.set(a, "upsertedCount", .{ .int = @intCast(plan.upserted) });
    if (req.returning != null) {
        try result.set(a, "documents", .{ .arr = plan.affected });
    }
    if (req.dry_run) {
        try result.set(a, "dryRun", .{ .boolean = true });
        return json.Val{ .obj = result.toOwned() };
    }
    if (plan.changed.len > 0 or plan.upsert_doc != null) {
        const key = try schemaKey(la, conn, table);
        var retried = false;
        var stmts = try buildUpdates(a, la, conn, table, plan, key, &retried);
        if (stmts.len > 0) {
            if (execStmts(a, la, conn, stmts)) |_| {} else |e| {
                if (!retried and stmts.len == 1) {
                    schemaBust(la, key);
                    stmts = try buildUpdates(a, la, conn, table, plan, key, &retried);
                    _ = try execStmts(a, la, conn, stmts);
                } else return e;
            }
        }
    }
    return json.Val{ .obj = result.toOwned() };
}

const Changed = struct { id: json.Val, next: json.Val };

const PlanFull = struct {
    matched: usize,
    modified: usize,
    upserted: usize,
    affected: []json.Val,
    changed: []const Changed,
    upsert_doc: ?json.Val,
};

fn planUpdate(
    a: *Arena,
    la: *Arena,
    docs: []const json.Val,
    req: stdio.Request,
    update: json.Val,
    single: bool,
) error{Msg, OutOfMemory}!PlanFull {
    var matched: usize = 0;
    var modified: usize = 0;
    var upserted: usize = 0;
    var affected = try List(json.Val).initCapacity(a, docs.len);
    var changed = try List(Changed).initCapacity(a, docs.len);
    var upsert_doc: ?json.Val = null;
    for (docs) |doc| {
        matched += 1;
        if (single and matched > 1) {
            matched -= 1;
            break;
        }
        const row_id = getId(doc) orelse {
            stdio.fail("row without an _id cannot be updated with --target");
            return error.Msg;
        };
        var next = doc;
        const did = try applyUpdateMut(a, &next, update);
        if (did) {
            modified += 1;
            try changed.append(.{ .id = row_id, .next = next });
        }
        if (req.returning) |proj| {
            const sel = try selectOfOrFail(a, proj);
            const p = exec.applySelect(a, next, sel);
            try affected.append(p);
        } else try affected.append(next);
    }
    if (matched == 0 and req.upsert) {
        var new_doc = try buildUpsertDoc(a, la, req.query, update);
        try ensureRemoteId(a, req, &new_doc);
        if (req.returning) |proj| {
            const sel = try selectOfOrFail(a, proj);
            const p = exec.applySelect(a, new_doc, sel);
            try affected.append(p);
        } else try affected.append(new_doc);
        upsert_doc = new_doc;
        upserted = 1;
    }
    return .{
        .matched = matched,
        .modified = modified,
        .upserted = upserted,
        .affected = affected.toOwned(),
        .changed = changed.toOwned(),
        .upsert_doc = upsert_doc,
    };
}

fn getId(doc: json.Val) ?json.Val {
    if (doc != .obj) return null;
    for (doc.obj) |m| {
        if (text.eql(m.key, "_id")) return m.val;
    }
    return null;
}

fn applyUpdateMut(a: *Arena, doc: *json.Val, update: json.Val) error{Msg, OutOfMemory}!bool {
    return store.applyUpdate(a, doc, update) catch |e| werr(e);
}

fn buildUpsertDoc(a: *Arena, la: *Arena, query_v: json.Val, update: json.Val) error{Msg, OutOfMemory}!json.Val {
    _ = la;
    return store.buildUpsertDoc(a, query_v, update) catch |e| werr(e);
}

/// store.WError → Msg (with store.why) / OutOfMemory.
fn werr(e: anyerror) error{Msg, OutOfMemory} {
    return switch (e) {
        error.OutOfMemory => error.OutOfMemory,
        error.Reject => {
            stdio.fail(store.why);
            return error.Msg;
        },
        else => {
            stdio.fail("operation failed");
            return error.Msg;
        },
    };
}

fn buildUpdates(
    a: *Arena,
    la: *Arena,
    conn: Conn,
    table: []const u8,
    plan: PlanFull,
    key: []const u8,
    retried: *bool,
) error{Msg, OutOfMemory}![]Stmt {
    var attempts: usize = 0;
    while (true) : (attempts += 1) {
        const cols = try tableColumns(a, la, conn, table);
        var has_id = false;
        for (cols) |c| {
            if (text.eql(c, "_id")) {
                has_id = true;
                break;
            }
        }
        if (!has_id) {
            var e: [160]u8 = undefined;
            var n: usize = 0;
            n += copyStr(&e, n, "table '");
            n += copyStr(&e, n, table);
            n += copyStr(&e, n, "' needs an _id column for update with --target");
            failDyn(a, e[0..n]);
            return error.Msg;
        }
        var stmts = try List(Stmt).initCapacity(a, plan.changed.len + 1);
        var ok = true;
        for (plan.changed) |ch| {
            const st = updateStmt(a, conn.dialect, table, ch.id, ch.next, cols) catch {
                ok = false;
                break;
            };
            if (st.sql.len > 0) stmts.append(st) catch return error.OutOfMemory;
        }
        if (ok) {
            if (plan.upsert_doc) |nd| {
                const st = insertStmt(a, conn.dialect, table, nd, cols) catch {
                    ok = false;
                    break;
                };
                stmts.append(st) catch return error.OutOfMemory;
            }
            return stmts.toOwned();
        }
        schemaBust(la, key);
        retried.* = true;
        if (attempts > 1) {
            return error.Msg; // message already set by stmt builder (rust parity)
        }
    }
    unreachable;
}

/// SET covers *every* column except `_id` (missing keys become NULL) so
/// the row mirrors file-mode replace semantics, including `$unset`.
fn updateStmt(
    a: *Arena,
    d: Dialect,
    table: []const u8,
    row_id: json.Val,
    next: json.Val,
    cols: []const []const u8,
) error{Msg, OutOfMemory}!Stmt {
    if (next != .obj) {
        stdio.fail("update produced a non-object document");
        return error.Msg;
    }
    for (next.obj) |m| {
        if (text.eql(m.key, "_id")) continue;
        var is_col = false;
        for (cols) |c| {
            if (text.eql(c, m.key)) {
                is_col = true;
                break;
            }
        }
        if (!is_col) {
            var e: [200]u8 = undefined;
            var n: usize = 0;
            n += copyStr(&e, n, "document key '");
            n += copyStr(&e, n, m.key);
            n += copyStr(&e, n, "' is not a column of table '");
            n += copyStr(&e, n, table);
            n += copyStr(&e, n, "'");
            failDyn(a, e[0..n]);
            return error.Msg;
        }
    }
    var b = Arena.Buf{};
    var argl = json.Arr.init(a);
    var first = true;
    for (cols) |c| {
        if (text.eql(c, "_id")) continue;
        if (!first) try b.append(a, ", ");
        first = false;
        try b.append(a, try qi(a, d, c));
        try b.append(a, " = ?");
        var v: json.Val = .null;
        for (next.obj) |m| {
            if (text.eql(m.key, c)) {
                v = m.val;
                break;
            }
        }
        try argl.push(v);
    }
    if (first) return .{ .sql = "", .args = &.{} }; // nothing to write
    try argl.push(row_id);
    var out = Arena.Buf{};
    try out.append(a, "UPDATE ");
    try out.append(a, try qi(a, d, table));
    try out.append(a, " SET ");
    try out.append(a, b.slice());
    try out.append(a, " WHERE ");
    try out.append(a, try qi(a, d, "_id"));
    try out.append(a, " = ?");
    return .{ .sql = out.slice(), .args = argl.items };
}

fn cmdDelete(a: *Arena, la: *Arena, conn: Conn, table: []const u8, req: stdio.Request, single: bool) error{Msg, OutOfMemory}!json.Val {
    if (req.query == .obj and req.query.obj.len == 0 and !req.allow_delete_all) {
        stdio.fail("refusing to delete with an empty query — pass --allow-delete-all to confirm");
        return error.Msg;
    }
    const docs = try fetchDocs(a, la, conn, table, req, single);
    var removed: []json.Val = docs;
    if (req.returning) |proj| {
        const sel = try selectOfOrFail(a, proj);
        var out = try List(json.Val).initCapacity(a, docs.len);
        for (docs) |d| {
            const p = exec.applySelect(a, d, sel);
            try out.append(p);
        }
        removed = out.toOwned();
    }
    const deleted = docs.len;
    var result = try ObjBuilder.init(a);
    try result.set(a, "deletedCount", .{ .int = @intCast(deleted) });
    if (req.returning != null) {
        try result.set(a, "documents", .{ .arr = removed });
    }
    if (req.dry_run) {
        try result.set(a, "dryRun", .{ .boolean = true });
        return json.Val{ .obj = result.toOwned() };
    }
    if (deleted > 0) {
        if (single) {
            const id = getId(docs[0]) orelse {
                var e: [160]u8 = undefined;
                var n: usize = 0;
                n += copyStr(&e, n, "row without an _id cannot be deleted with --target (table '");
                n += copyStr(&e, n, table);
                n += copyStr(&e, n, "')");
                failDyn(a, e[0..n]);
                return error.Msg;
            };
            var b = Arena.Buf{};
            try b.append(a, "DELETE FROM ");
            try b.append(a, try qi(a, conn.dialect, table));
            try b.append(a, " WHERE ");
            try b.append(a, try qi(a, conn.dialect, "_id"));
            try b.append(a, " = ?");
            var argl = json.Arr.init(a);
            try argl.push(id);
            _ = try execStmts(a, la, conn, &[_]Stmt{.{ .sql = b.slice(), .args = argl.items }});
        } else {
            var args = json.Arr.init(a);
            const w = try whereClause(a, la, conn.dialect, req.query, &args);
            var b = Arena.Buf{};
            try b.append(a, "DELETE FROM ");
            try b.append(a, try qi(a, conn.dialect, table));
            if (w.len > 0) {
                try b.append(a, " WHERE ");
                try b.append(a, w);
            }
            _ = try execStmts(a, la, conn, &[_]Stmt{.{ .sql = b.slice(), .args = args.items }});
        }
    }
    return json.Val{ .obj = result.toOwned() };
}
