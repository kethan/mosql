// GET|POST|PUT|PATCH|DELETE /api/v1/{collection}[/{id}] — Feathers /
// uflite-compatible REST over the same engine as POST /query (rust rest.rs).

const text = @import("text.zig");
const Arena = @import("mem.zig").Arena;
const gpa = @import("mem.zig").gpa;
const json = @import("json.zig");
const Val = json.Val;
const codec = @import("codec.zig");
const exec = @import("exec.zig");
const query = @import("query.zig");
const store = @import("store.zig");
const agg = @import("agg.zig");
const schema = @import("schema.zig");
const stdio = @import("stdio.zig");
const sys = @import("sys.zig");

pub const Response = struct {
    status: []const u8, // "200 OK"
    body: []const u8,
    allow: ?[]const u8 = null,
};

/// Feathers pagination (`serve --paginate` / `--paginate-max`).
pub const Pagination = struct {
    default: i64,
    max: ?i64 = null,
};

const HEALTH = "{\"ok\":true,\"service\":\"mosql-file\"}";

fn out(status: []const u8, body: []const u8, allow: ?[]const u8) Response {
    return .{ .status = status, .body = body, .allow = allow };
}

fn fail(a: *Arena, status: []const u8, code: i64, name: []const u8, message: []const u8) Response {
    var buf = Arena.Buf{};
    buf.append(a, "{\"name\":") catch return out(status, "{}", null);
    json.writeString(&buf, a, name) catch return out(status, "{}", null);
    buf.append(a, ",\"message\":") catch return out(status, "{}", null);
    json.writeString(&buf, a, message) catch return out(status, "{}", null);
    buf.append(a, ",\"code\":") catch return out(status, "{}", null);
    buf.appendInt(a, code) catch return out(status, "{}", null);
    buf.appendByte(a, '}') catch return out(status, "{}", null);
    return out(status, buf.slice(), null);
}

fn fail404(a: *Arena) Response {
    return fail(a, "404 Not Found", 404, "NotFound", "not found");
}

fn fail500(a: *Arena, message: []const u8) Response {
    return fail(a, "500 Internal Server Error", 500, "GeneralError", message);
}

fn bad(a: *Arena, message: []const u8) Response {
    return fail(a, "400 Bad Request", 400, "BadRequest", message);
}

fn methodNotAllowed(a: *Arena, allow: []const u8) Response {
    var r = fail(a, "405 Method Not Allowed", 405, "MethodNotAllowed", "method not allowed");
    r.allow = allow;
    return r;
}

/// Coarse error triage (rust engine_err): absence → 404, caller mistakes →
/// 400, everything else → 500.
fn engineErr(a: *Arena, e: []const u8) Response {
    var lc_buf: [512]u8 = undefined;
    const lc_len = @min(e.len, lc_buf.len);
    @memcpy(lc_buf[0..lc_len], e[0..lc_len]);
    for (lc_buf[0..lc_len]) |*c| {
        if (c.* >= 'A' and c.* <= 'Z') c.* = c.* + 32;
    }
    const lc = lc_buf[0..lc_len];
    if (contains(lc, "not found") or contains(lc, "no such file")) {
        return fail(a, "404 Not Found", 404, "NotFound", e);
    }
    const words = [_][]const u8{ "requires", "invalid", "unknown", "refusing", "must ", "malformed", "non-utf-8", "unexpected", "empty parameter", "conflicting" };
    for (words) |w| {
        if (contains(lc, w)) return fail(a, "400 Bad Request", 400, "BadRequest", e);
    }
    return fail(a, "500 Internal Server Error", 500, "GeneralError", e);
}

fn contains(hay: []const u8, needle: []const u8) bool {
    if (needle.len > hay.len) return false;
    var i: usize = 0;
    while (i + needle.len <= hay.len) : (i += 1) {
        if (text.eql(hay[i .. i + needle.len], needle)) return true;
    }
    return false;
}

fn eql(a: []const u8, b: []const u8) bool {
    return text.eql(a, b);
}

// ------------------------------------------------------------------ routes

/// Handle one REST request (verb GET/POST/PUT/PATCH/DELETE, HEAD as GET).
pub fn handle(a: *Arena, la: *Arena, verb: []const u8, path_in: []const u8, raw_query: []const u8, body: []const u8, paginate: ?Pagination) Response {
    // Fragments are never sent by clients; strip defensively.
    const path = if (text.indexOfScalar(path_in, '#')) |i| path_in[0..i] else path_in;
    const after = stripPrefix(path, "/api/v1") orelse return fail404(a);
    if (eql(after, "/health") or eql(after, "/health/")) {
        if (eql(verb, "GET") or eql(verb, "HEAD")) return out("200 OK", HEALTH, null);
        return methodNotAllowed(a, "GET, HEAD");
    }
    var segs: [3][]const u8 = undefined;
    var nsegs: usize = 0;
    var it = SegIter{ .s = trimLeadSlash(after) };
    while (it.next()) |seg| {
        if (nsegs >= 2) return fail404(a); // more than 2 segments
        segs[nsegs] = seg;
        nsegs += 1;
    }
    if (nsegs == 0) return fail404(a);
    const collection_raw = segs[0];
    if (collection_raw.len == 0) return fail404(a);
    const collection = percentDecode(a, collection_raw, false) catch return bad(a, stdio.err_msg);
    checkCollection(collection) catch return bad(a, stdio.err_msg);
    if (nsegs == 1) {
        if (eql(verb, "GET") or eql(verb, "HEAD")) return list(a, la, collection, raw_query, paginate);
        if (eql(verb, "POST")) return create(a, la, collection, body);
        return methodNotAllowed(a, "GET, HEAD, POST");
    }
    const id_raw = segs[1];
    const id = percentDecode(a, id_raw, false) catch return bad(a, stdio.err_msg);
    if (id.len == 0) return bad(a, "id must not be empty");
    if (eql(verb, "GET") or eql(verb, "HEAD")) return get(a, la, collection, id, raw_query);
    if (eql(verb, "PUT")) return replace(a, la, collection, id, raw_query, body);
    if (eql(verb, "PATCH")) return patch(a, la, collection, id, raw_query, body);
    if (eql(verb, "DELETE")) return remove(a, la, collection, id, raw_query);
    return methodNotAllowed(a, "GET, HEAD, PUT, PATCH, DELETE");
}

fn stripPrefix(s: []const u8, p: []const u8) ?[]const u8 {
    if (s.len >= p.len and text.eql(s[0..p.len], p)) return s[p.len..];
    return null;
}

fn trimLeadSlash(s: []const u8) []const u8 {
    var i: usize = 0;
    while (i < s.len and s[i] == '/') : (i += 1) {}
    return s[i..];
}

const SegIter = struct {
    s: []const u8,
    pending_empty: bool = false,
    done: bool = false,
    fn next(self: *SegIter) ?[]const u8 {
        if (self.done) return null;
        if (text.indexOfScalar(self.s, '/')) |at| {
            const seg = self.s[0..at];
            self.s = self.s[at + 1 ..];
            if (self.s.len == 0) self.pending_empty = true;
            return seg;
        }
        if (self.pending_empty) {
            self.pending_empty = false;
            self.done = true;
            return "";
        }
        self.done = true;
        const seg = self.s;
        self.s = "";
        return seg;
    }
};

fn checkCollection(c: []const u8) error{Msg}!void {
    if (c.len == 0) {
        stdio.fail("collection name must not be empty");
        return error.Msg;
    }
    if (eql(c, ".") or eql(c, "..")) {
        stdio.fail("collection must be a single path segment");
        return error.Msg;
    }
    for (c) |ch| {
        if (ch == '/' or ch == '\\' or ch == 0) {
            stdio.fail("collection must be a single path segment");
            return error.Msg;
        }
    }
}

// ------------------------------------------------------------ route ops

fn list(a: *Arena, la: *Arena, collection: []const u8, raw_query: []const u8, paginate: ?Pagination) Response {
    const qs = parseQs(a, raw_query) catch return bad(a, stdio.err_msg);
    if (paginate) |pag| return listPage(a, la, collection, qs, pag);
    var req = stdio.Request{ .op = "find", .file = resolveCollection(a, collection), .query = qs.query };
    if (qs.limit) |l| req.limit = l;
    if (qs.skip) |s| req.skip = s;
    if (qs.sort) |s| req.sort = s;
    if (qs.select) |s| req.select = s;
    return runOp(a, la, req);
}

/// Feathers paginated find: count for the total, find for the page.
fn listPage(a: *Arena, la: *Arena, collection: []const u8, qs: Qs, pag: Pagination) Response {
    var limit = qs.limit orelse pag.default;
    const skip = qs.skip orelse 0;
    if (limit < 0 or skip < 0) return bad(a, "$limit and $skip must not be negative");
    if (pag.max) |m| {
        if (limit > m) limit = m;
    }
    const file = resolveCollection(a, collection);
    // total = matches before the window (no limit/skip/sort).
    const c = stdio.Request{ .op = "count", .file = file, .query = qs.query };
    const total_val = switch (runOpRaw(a, la, c)) {
        .resp => |r| return r,
        .val => |x| x,
    };
    const total = switch (total_val) {
        .int => |i| i,
        .float => |f| @as(i64, @intFromFloat(f.v)),
        else => 0,
    };
    // data = the page itself.
    var o = stdio.Request{ .op = "find", .file = file, .query = qs.query, .limit = limit, .skip = skip };
    if (qs.sort) |s| o.sort = s;
    if (qs.select) |s| o.select = s;
    const data = switch (runOpRaw(a, la, o)) {
        .resp => |r| return r,
        .val => |x| x,
    };
    var buf = Arena.Buf{};
    buf.append(a, "{\"total\":") catch return fail500(a, "out of memory");
    json.writeVal(&buf, a, .{ .int = total }) catch return fail500(a, "out of memory");
    buf.append(a, ",\"limit\":") catch return fail500(a, "out of memory");
    json.writeVal(&buf, a, .{ .int = limit }) catch return fail500(a, "out of memory");
    buf.append(a, ",\"skip\":") catch return fail500(a, "out of memory");
    json.writeVal(&buf, a, .{ .int = skip }) catch return fail500(a, "out of memory");
    buf.append(a, ",\"data\":") catch return fail500(a, "out of memory");
    json.writeVal(&buf, a, data) catch return fail500(a, "out of memory");
    buf.appendByte(a, '}') catch return fail500(a, "out of memory");
    return out("200 OK", buf.slice(), null);
}

fn create(a: *Arena, la: *Arena, collection: []const u8, body: []const u8) Response {
    const v = parseBody(a, body) catch return bad(a, stdio.err_msg);
    const is_single = switch (v) {
        .obj => true,
        .arr => |items| blk: {
            if (items.len == 0) return bad(a, "body array must not be empty");
            break :blk false;
        },
        else => return bad(a, "body must be a JSON object or array"),
    };
    var req = stdio.Request{
        .op = "insert",
        .file = resolveCollection(a, collection),
        .returning = @as(Val, .{ .str = "*" }),
    };
    if (is_single) {
        req.doc = v;
    } else {
        req.docs = v;
    }
    const data = switch (runOpRaw(a, la, req)) {
        .resp => |r| return r,
        .val => |x| x,
    };
    const docs = blk: {
        const obj = switch (data) {
            .obj => |m| m,
            else => break :blk @as([]Val, &.{}),
        };
        for (obj) |m| {
            if (eql(m.key, "documents")) break :blk switch (m.val) {
                .arr => |items| items,
                else => @as([]Val, &.{}),
            };
        }
        break :blk @as([]Val, &.{});
    };
    const payload: Val = if (is_single)
        (if (docs.len > 0) docs[0] else @as(Val, .{ .null = {} }))
    else
        .{ .arr = docs };
    var buf = Arena.Buf{};
    json.writeVal(&buf, a, payload) catch return fail500(a, "out of memory");
    return out("201 Created", buf.slice(), null);
}

fn get(a: *Arena, la: *Arena, collection: []const u8, id: []const u8, raw_query: []const u8) Response {
    const qs = parseQs(a, raw_query) catch return bad(a, stdio.err_msg);
    var q = qs.query;
    q = putQuery(a, q, "_id", coerce(a, id, null));
    var req = stdio.Request{ .op = "find-one", .file = resolveCollection(a, collection), .query = q };
    if (qs.select) |s| req.select = s;
    const v = switch (runOpRaw(a, la, req)) {
        .resp => |r| return r,
        .val => |x| x,
    };
    if (v == .null) return fail404(a);
    var buf = Arena.Buf{};
    json.writeVal(&buf, a, v) catch return fail500(a, "out of memory");
    return out("200 OK", buf.slice(), null);
}

fn replace(a: *Arena, la: *Arena, collection: []const u8, id: []const u8, raw_query: []const u8, body: []const u8) Response {
    const qs = parseQs(a, raw_query) catch return bad(a, stdio.err_msg);
    const body_val = parseBody(a, body) catch return bad(a, stdio.err_msg);
    const body_obj = switch (body_val) {
        .obj => |m| m,
        else => return bad(a, "body must be a JSON object"),
    };
    const file = resolveCollection(a, collection);
    const idv = coerce(a, id, null);
    var q = qs.query;
    q = putQuery(a, q, "_id", idv);
    // One streaming read: proves the row exists (else 404) and names the
    // fields the replace must $unset.
    const existing = switch (runFindOne(a, la, file, q)) {
        .resp => |r| return r,
        .doc => |d| d orelse return fail404(a),
    };
    var set_members: []json.Member = &.{};
    var unset_members: []json.Member = &.{};
    if (existing == .obj) {
        for (existing.obj) |m| {
            if (eql(m.key, "_id")) continue;
            if (getMember(body_obj, m.key) == null) {
                unset_members = putMember(a, unset_members, m.key, @as(Val, .{ .str = "" }));
            }
        }
    }
    for (body_obj) |m| {
        if (eql(m.key, "_id")) continue; // identity comes from the path
        set_members = putMember(a, set_members, m.key, m.val);
    }
    var update_members: []json.Member = &.{};
    update_members = putMember(a, update_members, "$set", .{ .obj = set_members });
    if (unset_members.len > 0) {
        update_members = putMember(a, update_members, "$unset", .{ .obj = unset_members });
    }
    return updateToDoc(a, la, file, q, .{ .obj = update_members });
}

fn patch(a: *Arena, la: *Arena, collection: []const u8, id: []const u8, raw_query: []const u8, body: []const u8) Response {
    const qs = parseQs(a, raw_query) catch return bad(a, stdio.err_msg);
    const body_val = parseBody(a, body) catch return bad(a, stdio.err_msg);
    const body_obj = switch (body_val) {
        .obj => |m| m,
        else => return bad(a, "body must be a JSON object"),
    };
    const file = resolveCollection(a, collection);
    var q = qs.query;
    q = putQuery(a, q, "_id", coerce(a, id, null));
    // Existence probe first: a missing file must answer 404, not an
    // "cannot open" IO error from the update below.
    const probe = switch (runFindOne(a, la, file, q)) {
        .resp => |r| return r,
        .doc => |d| d orelse return fail404(a),
    };
    _ = probe;
    var set_members: []json.Member = &.{};
    for (body_obj) |m| {
        if (eql(m.key, "_id")) continue;
        set_members = putMember(a, set_members, m.key, m.val);
    }
    var update_members: []json.Member = &.{};
    update_members = putMember(a, update_members, "$set", .{ .obj = set_members });
    return updateToDoc(a, la, file, q, .{ .obj = update_members });
}

fn remove(a: *Arena, la: *Arena, collection: []const u8, id: []const u8, raw_query: []const u8) Response {
    const qs = parseQs(a, raw_query) catch return bad(a, stdio.err_msg);
    const file = resolveCollection(a, collection);
    var q = qs.query;
    q = putQuery(a, q, "_id", coerce(a, id, null));
    const probe = switch (runFindOne(a, la, file, q)) {
        .resp => |r| return r,
        .doc => |d| d orelse return fail404(a),
    };
    _ = probe;
    const req = stdio.Request{
        .op = "delete-one",
        .file = file,
        .query = q,
        .returning = @as(Val, .{ .str = "*" }),
    };
    const data = switch (runOpRaw(a, la, req)) {
        .resp => |r| return r,
        .val => |x| x,
    };
    return docFrom(a, data, "deletedCount");
}

// ----------------------------------------------------------- engine glue

const RunResult = union(enum) { val: Val, resp: Response };

/// Execute a request through the stdio executor; engine errors become
/// Feathers-shaped HTTP responses.
fn runOpRaw(a: *Arena, la: *Arena, req: stdio.Request) RunResult {
    const data = stdio.execute(a, la, req, null) catch {
        return .{ .resp = engineErr(a, stdio.err_msg) };
    };
    return .{ .val = data };
}

fn runOp(a: *Arena, la: *Arena, req: stdio.Request) Response {
    return switch (runOpRaw(a, la, req)) {
        .resp => |r| r,
        .val => |v| blk: {
            var buf = Arena.Buf{};
            json.writeVal(&buf, a, v) catch break :blk fail500(a, "out of memory");
            break :blk out("200 OK", buf.slice(), null);
        },
    };
}

const FindOneResult = union(enum) { doc: ?Val, resp: Response };

fn runFindOne(a: *Arena, la: *Arena, file: []const u8, q: Val) FindOneResult {
    const req = stdio.Request{ .op = "find-one", .file = file, .query = q };
    return switch (runOpRaw(a, la, req)) {
        .resp => |r| .{ .resp = r },
        .val => |v| .{ .doc = if (v == .null) null else v },
    };
}

/// Run update-one and unwrap documents[0]; matchedCount == 0 is a 404.
fn updateToDoc(a: *Arena, la: *Arena, file: []const u8, q: Val, update: Val) Response {
    const req = stdio.Request{
        .op = "update-one",
        .file = file,
        .query = q,
        .update = update,
        .returning = @as(Val, .{ .str = "*" }),
    };
    const data = switch (runOpRaw(a, la, req)) {
        .resp => |r| return r,
        .val => |x| x,
    };
    return docFrom(a, data, "matchedCount");
}

/// Unwrap a {matchedCount|deletedCount, documents:[…]} result: zero matches
/// is a 404, otherwise the first document is the response body.
fn docFrom(a: *Arena, data: Val, counter: []const u8) Response {
    const obj = switch (data) {
        .obj => |m| m,
        else => return fail500(a, "engine returned an unexpected result"),
    };
    var n: i64 = 0;
    var docs: []Val = &.{};
    for (obj) |m| {
        if (eql(m.key, counter)) {
            n = switch (m.val) {
                .int => |i| i,
                .float => |f| @intFromFloat(f.v),
                else => 0,
            };
        }
        if (eql(m.key, "documents")) {
            docs = switch (m.val) {
                .arr => |items| items,
                else => &.{},
            };
        }
    }
    if (n == 0) return fail404(a);
    if (docs.len == 0) return fail500(a, "engine did not return the affected document");
    var buf = Arena.Buf{};
    json.writeVal(&buf, a, docs[0]) catch return fail500(a, "out of memory");
    return out("200 OK", buf.slice(), null);
}

fn parseBody(a: *Arena, body: []const u8) error{ Msg, OutOfMemory }!Val {
    return json.parse(a, body) catch {
        stdio.fail("body must be UTF-8 JSON");
        return error.Msg;
    };
}

// ---------------------------------------------------------- collection

/// A known extension is used as-is; otherwise probe RESOLVE_ORDER (+ jsonl),
/// defaulting to `.ndjson` for a brand-new collection (rust source()).
fn resolveCollection(a: *Arena, name: []const u8) []const u8 {
    const ext = extOf(name);
    if (ext.len > 0 and codec.fromExtension(ext) != null) return name;
    const order = [_][]const u8{ "ndjson", "csv", "tsv", "json", "txt" };
    for (order) |fmt_name| {
        const cand = joinExt(a, name, fmt_name) catch return name;
        if (sys_is_file(cand)) return cand;
    }
    const jsonl = joinExt(a, name, "jsonl") catch return name;
    if (sys_is_file(jsonl)) return jsonl;
    return joinExt(a, name, "ndjson") catch return name;
}

fn sys_is_file(path: []const u8) bool {
    return @import("sys.zig").is_file(path);
}

fn extOf(path: []const u8) []const u8 {
    const slash = text.lastIndexOfScalar(path, '/') orelse {
        // no slash: extension of the whole name
        return extOfBase(path);
    };
    return extOfBase(path[slash + 1 ..]);
}

fn extOfBase(base: []const u8) []const u8 {
    const dot = text.lastIndexOfScalar(base, '.') orelse return "";
    if (dot == 0 or dot + 1 >= base.len) return "";
    return base[dot + 1 ..];
}

fn joinExt(a: *Arena, name: []const u8, ext: []const u8) error{OutOfMemory}![]const u8 {
    const s = a.alloc(name.len + ext.len + 1) catch return error.OutOfMemory;
    @memcpy(s[0..name.len], name);
    s[name.len] = '.';
    @memcpy(s[name.len + 1 ..], ext);
    return s;
}

// ----------------------------------------------------------- query string

const Qs = struct {
    query: Val,
    limit: ?i64 = null,
    skip: ?i64 = null,
    sort: ?Val = null,
    select: ?Val = null,
};

fn parseQs(a: *Arena, raw: []const u8) error{ Msg, OutOfMemory }!Qs {
    var root: Val = .{ .obj = &.{} };
    if (raw.len > 0) {
        var it = PairIter{ .s = raw };
        while (it.next()) |pair| {
            if (pair.len == 0) continue;
            const eq = text.indexOfScalar(pair, '=');
            const k_raw = if (eq) |i| pair[0..i] else pair;
            const v_raw = if (eq) |i| pair[i + 1 ..] else "";
            const key = try percentDecodePlus(a, k_raw);
            const val = try percentDecodePlus(a, v_raw);
            const split = try splitKey(a, key);
            if (split.base.len == 0) {
                stdio.fail("empty parameter name");
                return error.Msg;
            }
            const leaf_op: ?[]const u8 = if (split.parts.len > 0) blk: {
                const last = split.parts[split.parts.len - 1];
                break :blk if (last.len > 0 and last[0] == '$') last else null;
            } else null;
            const leaf = coerce(a, val, leaf_op);
            const path_bytes = a.alloc(@sizeOf([]const u8) * (split.parts.len + 1)) catch return error.OutOfMemory;
            const path: [][]const u8 = @ptrCast(@alignCast(path_bytes));
            path[0] = split.base;
            for (split.parts, 0..) |p, i| path[i + 1] = p;
            try setPath(a, &root, path, leaf);
        }
    }
    const root_obj = switch (root) {
        .obj => |m| m,
        else => {
            stdio.fail("conflicting query parameters");
            return error.Msg;
        },
    };
    var qs = Qs{ .query = .{ .obj = &.{} } };
    for (root_obj) |m| {
        if (eql(m.key, "$limit")) {
            qs.limit = asI64(m.val) orelse {
                stdio.fail("$limit must be an integer");
                return error.Msg;
            };
        } else if (eql(m.key, "$skip")) {
            qs.skip = asI64(m.val) orelse {
                stdio.fail("$skip must be an integer");
                return error.Msg;
            };
        } else if (eql(m.key, "$sort")) {
            const is_obj = switch (m.val) {
                .obj => |om| om.len > 0,
                else => false,
            };
            if (!is_obj) {
                stdio.fail("$sort must map fields to 1 or -1");
                return error.Msg;
            }
            qs.sort = m.val;
        } else if (eql(m.key, "$select")) {
            const names: Val = switch (m.val) {
                .str => |s| blk: {
                    const arr_b = a.alloc(@sizeOf(Val) * (1)) catch return error.OutOfMemory;
                    var arr: []Val = @ptrCast(@alignCast(arr_b));
                    arr[0] = .{ .str = s };
                    break :blk .{ .arr = arr };
                },
                .arr => |items| blk: {
                    for (items) |it| {
                        if (it != .str) {
                            stdio.fail("$select must be field names");
                            return error.Msg;
                        }
                    }
                    break :blk m.val;
                },
                else => {
                    stdio.fail("$select must be field names");
                    return error.Msg;
                },
            };
            const n = switch (names) {
                .arr => |items| items.len,
                else => 0,
            };
            if (n == 0) {
                stdio.fail("$select must be field names");
                return error.Msg;
            }
            qs.select = names;
        } else {
            qs.query = putQuery(a, qs.query, m.key, m.val);
        }
    }
    return qs;
}

const PairIter = struct {
    s: []const u8,
    done: bool = false,
    fn next(self: *PairIter) ?[]const u8 {
        if (self.done) return null;
        if (text.indexOfScalar(self.s, '&')) |i| {
            const p = self.s[0..i];
            self.s = self.s[i + 1 ..];
            return p;
        }
        self.done = true;
        const p = self.s;
        self.s = "";
        return p;
    }
};

const Split = struct {
    base: []const u8,
    parts: [][]const u8,
};

/// `key` → base + bracket tokens: `$sort[age]` → ($sort, [age]).
fn splitKey(a: *Arena, key: []const u8) error{ Msg, OutOfMemory }!Split {
    const open = text.indexOfScalar(key, '[') orelse return Split{ .base = key, .parts = &.{} };
    const base = key[0..open];
    var parts: [][]const u8 = &.{};
    var rest = key[open..];
    while (rest.len > 0 and rest[0] == '[') {
        const close = text.indexOfScalar(rest, ']') orelse {
            stdio.fail("malformed parameter (missing ']')");
            return error.Msg;
        };
        const tok = a.dupe(rest[1..close]) catch return error.OutOfMemory;
        const grown_bytes = a.alloc(@sizeOf([]const u8) * (parts.len + 1)) catch return error.OutOfMemory;
        const grown: [][]const u8 = @ptrCast(@alignCast(grown_bytes));
        if (parts.len > 0) @memcpy(grown[0..parts.len], parts);
        grown[parts.len] = tok;
        parts = grown;
        rest = rest[close + 1 ..];
    }
    if (rest.len > 0) {
        stdio.fail("malformed parameter (stray characters after ']')");
        return error.Msg;
    }
    return Split{ .base = base, .parts = parts };
}

/// Insert `leaf` at `path` inside `node`, creating objects/arrays on the way.
fn setPath(a: *Arena, node: *Val, path: [][]const u8, leaf: Val) error{ Msg, OutOfMemory }!void {
    const tok = path[0];
    if (path.len == 1) {
        if (tok.len == 0) {
            // [] append
            switch (node.*) {
                .arr => |items| {
                    const grown_b = a.alloc(@sizeOf(Val) * (items.len + 1)) catch return error.OutOfMemory;
                    const grown: []Val = @ptrCast(@alignCast(grown_b));
                    if (items.len > 0) @memcpy(grown[0..items.len], items);
                    grown[items.len] = leaf;
                    node.* = .{ .arr = grown };
                },
                else => {
                    stdio.fail("[] append target is not an array");
                    return error.Msg;
                },
            }
            return;
        }
        if (isIndex(tok)) {
            try setIndex(a, node, tok, leaf);
            return;
        }
        switch (node.*) {
            .obj => |members| {
                node.* = .{ .obj = setKey(a, members, tok, leaf) };
            },
            else => {
                stdio.fail("conflicting query parameters");
                return error.Msg;
            },
        }
        return;
    }
    const next = path[1];
    const want_arr = next.len == 0 or isIndex(next);
    if (tok.len == 0) {
        stdio.fail("[] append in the middle of a parameter path");
        return error.Msg;
    }
    if (isIndex(tok)) {
        const i = try indexOfTok(tok);
        switch (node.*) {
            .arr => |items| {
                var arr = items;
                while (arr.len <= i) {
                    const grown_b = a.alloc(@sizeOf(Val) * (arr.len + 1)) catch return error.OutOfMemory;
                    const grown: []Val = @ptrCast(@alignCast(grown_b));
                    if (arr.len > 0) @memcpy(grown[0..arr.len], arr);
                    grown[arr.len] = .{ .null = {} };
                    arr = grown;
                }
                if (arr[i] == .null) {
                    arr[i] = if (want_arr) @as(Val, .{ .arr = &.{} }) else @as(Val, .{ .obj = &.{} });
                } else {
                    try ensureKind(arr[i], want_arr);
                }
                const slot = &arr[i];
                try setPath(a, slot, path[1..], leaf);
                node.* = .{ .arr = arr };
            },
            else => {
                stdio.fail("conflicting query parameters");
                return error.Msg;
            },
        }
        return;
    }
    switch (node.*) {
        .obj => |members| {
            var m = members;
            const existing = getMember(m, tok);
            const slot_val: Val = existing orelse (if (want_arr) @as(Val, .{ .arr = &.{} }) else @as(Val, .{ .obj = &.{} }));
            if (existing == null) m = putMember(a, m, tok, slot_val);
            // find the member and recurse into it
            var slot: ?*Val = null;
            for (m, 0..) |mm, idx| {
                if (eql(mm.key, tok)) {
                    slot = @ptrCast(@constCast(&m[idx].val));
                    break;
                }
            }
            if (slot) |sp| {
                try ensureKind(sp.*, want_arr);
                try setPath(a, sp, path[1..], leaf);
            }
            node.* = .{ .obj = m };
        },
        else => {
            stdio.fail("conflicting query parameters");
            return error.Msg;
        },
    }
}

fn setKey(a: *Arena, members: []json.Member, tok: []const u8, leaf: Val) []json.Member {
    for (members, 0..) |m, idx| {
        if (eql(m.key, tok)) {
            switch (m.val) {
                .arr => |items| {
                    const grown_b = a.alloc(@sizeOf(Val) * (items.len + 1)) catch return members;
                    const grown: []Val = @ptrCast(@alignCast(grown_b));
                    if (items.len > 0) @memcpy(grown[0..items.len], items);
                    grown[items.len] = leaf;
                    var mm = members;
                    mm[idx].val = .{ .arr = grown };
                    return mm;
                },
                else => {
                    // old + leaf become a pair array
                    const pair_b = a.alloc(@sizeOf(Val) * (2)) catch return members;
                    const pair: []Val = @ptrCast(@alignCast(pair_b));
                    pair[0] = m.val;
                    pair[1] = leaf;
                    var mm = members;
                    mm[idx].val = .{ .arr = pair };
                    return mm;
                },
            }
        }
    }
    return putMember(a, members, tok, leaf);
}

fn setIndex(a: *Arena, node: *Val, tok: []const u8, leaf: Val) error{ Msg, OutOfMemory }!void {
    const i = try indexOfTok(tok);
    switch (node.*) {
        .arr => |items| {
            var arr = items;
            while (arr.len <= i) {
                const grown_b = a.alloc(@sizeOf(Val) * (arr.len + 1)) catch return error.OutOfMemory;
                const grown: []Val = @ptrCast(@alignCast(grown_b));
                if (arr.len > 0) @memcpy(grown[0..arr.len], arr);
                grown[arr.len] = .{ .null = {} };
                arr = grown;
            }
            arr[i] = leaf;
            node.* = .{ .arr = arr };
        },
        else => {
            stdio.fail("conflicting query parameters");
            return error.Msg;
        },
    }
}

fn ensureKind(slot: Val, want_arr: bool) error{Msg}!void {
    const is_arr = slot == .arr;
    if (want_arr != is_arr) {
        stdio.fail("conflicting query parameters");
        return error.Msg;
    }
}

fn isIndex(tok: []const u8) bool {
    if (tok.len == 0) return false;
    for (tok) |b| {
        if (b < '0' or b > '9') return false;
    }
    return true;
}

/// Numeric bracket token → index, bounded so `$or[999999999]` cannot pad a
/// gigabyte of nulls from a URL.
fn indexOfTok(tok: []const u8) error{Msg}!usize {
    var i: usize = 0;
    for (tok) |b| {
        if (b < '0' or b > '9') {
            stdio.fail("invalid array index");
            return error.Msg;
        }
        i = i * 10 + (b - '0');
        if (i > 1024) {
            stdio.fail("array index too large (max 1024)");
            return error.Msg;
        }
    }
    return i;
}

fn asI64(v: Val) ?i64 {
    return switch (v) {
        .int => |i| i,
        .float => |f| @intFromFloat(f.v),
        else => null,
    };
}

/// REST query values arrive as text; file cells are typed. Coerce the usual
/// literals — except pattern ops ($regex/$type/$options) and leading-zero
/// ids like "007" (rust coerce, via the engine's relaxed json::parse).
fn coerce(a: *Arena, s: []const u8, op: ?[]const u8) Val {
    if (op) |o| {
        if (eql(o, "$regex") or eql(o, "$type") or eql(o, "$options")) return .{ .str = s };
    }
    const digits = if (s.len > 0 and s[0] == '-') s[1..] else s;
    if (s.len == 0) return .{ .str = s };
    if (digits.len > 1 and digits[0] == '0') {
        var all_digits = true;
        for (digits) |b| {
            if (b < '0' or b > '9') {
                all_digits = false;
                break;
            }
        }
        if (all_digits) return .{ .str = s };
    }
    const v = json.parse(a, s) catch return .{ .str = s };
    return switch (v) {
        .int, .float, .boolean, .null => v,
        else => @as(Val, .{ .str = s }),
    };
}

// ------------------------------------------------------------- responses

fn percentDecode(a: *Arena, s: []const u8, plus_as_space: bool) error{ Msg, OutOfMemory }![]const u8 {
    var dbuf = Arena.Buf{};
    var i: usize = 0;
    while (i < s.len) {
        if (s[i] == '%') {
            if (i + 2 >= s.len) {
                stdio.fail("truncated percent-encoding");
                return error.Msg;
            }
            const hi = hexVal(s[i + 1]) catch {
                stdio.fail("invalid percent-encoding");
                return error.Msg;
            };
            const lo = hexVal(s[i + 2]) catch {
                stdio.fail("invalid percent-encoding");
                return error.Msg;
            };
            dbuf.appendByte(a, (hi << 4) | lo) catch return error.OutOfMemory;
            i += 3;
        } else if (s[i] == '+' and plus_as_space) {
            dbuf.appendByte(a, ' ') catch return error.OutOfMemory;
            i += 1;
        } else {
            dbuf.appendByte(a, s[i]) catch return error.OutOfMemory;
            i += 1;
        }
    }
    const bytes = dbuf.slice();
    // must be valid UTF-8
    if (!text.utf8Validate(bytes)) {
        stdio.fail("not valid UTF-8");
        return error.Msg;
    }
    return bytes;
}

fn percentDecodePlus(a: *Arena, s: []const u8) error{ Msg, OutOfMemory }![]const u8 {
    return percentDecode(a, s, true);
}

fn hexVal(b: u8) error{Msg}!u8 {
    if (b >= '0' and b <= '9') return b - '0';
    if (b >= 'a' and b <= 'f') return b - 'a' + 10;
    if (b >= 'A' and b <= 'F') return b - 'A' + 10;
    stdio.fail("invalid percent-encoding");
    return error.Msg;
}

// ------------------------------------------------------------------ utils

fn putQuery(a: *Arena, q: Val, key: []const u8, val: Val) Val {
    return switch (q) {
        .obj => |members| .{ .obj = putMember(a, members, key, val) },
        else => q,
    };
}

fn putMember(a: *Arena, items: []json.Member, key: []const u8, val: Val) []json.Member {
    const bytes = a.alloc(@sizeOf(json.Member) * (items.len + 1)) catch return items;
    const grown: []json.Member = @ptrCast(@alignCast(bytes));
    if (items.len > 0) @memcpy(grown[0..items.len], items);
    grown[items.len] = .{ .key = key, .val = val };
    return grown[0 .. items.len + 1];
}

fn getMember(items: []const json.Member, key: []const u8) ?Val {
    for (items) |m| {
        if (eql(m.key, key)) return m.val;
    }
    return null;
}
