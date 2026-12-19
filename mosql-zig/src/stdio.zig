// POST /query protocol (rust stdio.rs): one JSON request per line →
// {id, ok, data|error}. Same op grammar the dashboard and uflite clients
// send; executed in-process against the local store.

const text = @import("text.zig");
const Arena = @import("mem.zig").Arena;
const json = @import("json.zig");
const Val = json.Val;
const codec = @import("codec.zig");
const exec = @import("exec.zig");
const remote = @import("remote.zig");
const query = @import("query.zig");
const store = @import("store.zig");
const agg = @import("agg.zig");
const schema = @import("schema.zig");

pub var err_msg: []const u8 = "";

pub fn fail(m: []const u8) void {
    err_msg = m;
}


fn eql(a: []const u8, b: []const u8) bool {
    return text.eql(a, b);
}

/// The parsed request: a target plus the op's parameters (rust Request).
pub const Request = struct {
    op: []const u8,
    dir: ?[]const u8 = null,
    coll: []const u8 = "",
    file: ?[]const u8 = null,
    query: Val = .{ .obj = &.{} },
    update: ?Val = null,
    doc: ?Val = null,
    docs: ?Val = null,
    pipeline: ?Val = null,
    field: []const u8 = "",
    // options
    select: ?Val = null,
    sort: ?Val = null,
    skip: i64 = 0,
    limit: ?i64 = null,
    distinct: bool = false,
    upsert: bool = false,
    allow_delete_all: bool = false,
    returning: ?Val = null,
    raw: bool = false,
    no_header: bool = false,
    auto_id: bool = false,
    no_id: bool = false,
    dry_run: bool = false,
    delimiter: ?u8 = null,
    sample: i64 = schema.DEFAULT_SAMPLE,
    in_fmt: ?codec.Format = null,
    create_fmt: ?codec.Format = null,
};

fn flag(obj: []const json.Member, key: []const u8) bool {
    for (obj) |m| {
        if (eql(m.key, key)) {
            return switch (m.val) {
                .boolean => |b| b,
                .int => |i| i != 0,
                .float => |f| f.v != 0,
                .str => |s| eql(s, "true") or eql(s, "1"),
                else => false,
            };
        }
    }
    return false;
}

fn get(obj: []const json.Member, key: []const u8) ?Val {
    for (obj) |m| {
        if (eql(m.key, key)) return m.val;
    }
    return null;
}

fn getStr(obj: []const json.Member, key: []const u8) ?[]const u8 {
    const v = get(obj, key) orelse return null;
    return switch (v) {
        .str => |s| s,
        else => null,
    };
}

fn getInt(obj: []const json.Member, key: []const u8) ?i64 {
    const v = get(obj, key) orelse return null;
    return switch (v) {
        .int => |i| i,
        .float => |f| @intFromFloat(f.v),
        else => null,
    };
}

fn fmtFromName(name: []const u8) ?codec.Format {
    if (eql(name, "ndjson")) return .ndjson;
    if (eql(name, "json")) return .json;
    if (eql(name, "csv")) return .csv;
    if (eql(name, "tsv")) return .tsv;
    if (eql(name, "txt")) return .txt;
    return null;
}

fn extOf(path: []const u8) []const u8 {
    const slash = text.lastIndexOfScalar(path, '/') orelse return "";
    const base = path[slash + 1 ..];
    const dot = text.lastIndexOfScalar(base, '.') orelse return "";
    if (dot == 0) return "";
    return base[dot + 1 ..];
}

/// Translate one JSON object into a Request (rust stdio::build_request).
pub fn buildRequest(v: Val) error{Msg, OutOfMemory}!Request {
    const obj = switch (v) {
        .obj => |m| m,
        else => return blk: {
            fail("request must be a JSON object");
            break :blk error.Msg;
        },
    };
    const op = getStr(obj, "op") orelse getStr(obj, "command") orelse {
        fail("request requires \"op\"");
        return error.Msg;
    };
    const dir_level = eql(op, "collections") or eql(op, "drop");
    var req = Request{ .op = op };
    if (getStr(obj, "file")) |f| {
        req.file = f;
    } else {
        const dir = getStr(obj, "db") orelse {
            fail("request requires \"db\" + \"collection\" or \"file\"");
            return error.Msg;
        };
        req.dir = dir;
        if (getStr(obj, "collection")) |c| {
            req.coll = c;
        } else if (dir_level) {
            req.coll = "";
        } else {
            fail("request requires \"collection\" when \"db\" is set");
            return error.Msg;
        }
    }
    if (get(obj, "query")) |q| req.query = q;
    req.update = get(obj, "update");
    req.doc = get(obj, "doc");
    req.docs = get(obj, "docs");
    req.pipeline = get(obj, "pipeline");
    req.field = getStr(obj, "field") orelse "";
    req.select = get(obj, "select");
    req.sort = get(obj, "sort");
    req.skip = getInt(obj, "skip") orelse 0;
    req.limit = getInt(obj, "limit");
    req.distinct = flag(obj, "distinct");
    req.upsert = flag(obj, "upsert");
    req.allow_delete_all = flag(obj, "allowDeleteAll") or flag(obj, "allow_delete_all");
    req.returning = get(obj, "returning");
    req.raw = flag(obj, "raw");
    req.no_header = flag(obj, "noHeader") or flag(obj, "no_header");
    req.auto_id = flag(obj, "autoId") or flag(obj, "auto_id");
    req.no_id = flag(obj, "noId") or flag(obj, "no_id");
    req.dry_run = flag(obj, "dryRun") or flag(obj, "dry_run");
    if (getStr(obj, "delimiter")) |d| {
        if (d.len > 0) req.delimiter = d[0];
    }
    req.sample = getInt(obj, "sample") orelse schema.DEFAULT_SAMPLE;
    req.in_fmt = if (getStr(obj, "in")) |n| fmtFromName(n) else null;
    req.create_fmt = blk: {
        if (getStr(obj, "format")) |n| {
            const f = fmtFromName(n) orelse {
                var buf: [160]u8 = undefined;
                var len: usize = 0;
                const p1 = "unknown format '";
                const p2 = n;
                const p3 = "'";
                @memcpy(buf[0..p1.len], p1);
                len = p1.len;
                @memcpy(buf[len..][0..p2.len], p2);
                len += p2.len;
                @memcpy(buf[len..][0..p3.len], p3);
                len += 1;
                fail(buf[0..len]);
                return error.Msg;
            };
            break :blk f;
        }
        // Derive from a file target extension so inserts into `x.csv` work.
        if (req.file) |f| {
            const e = extOf(f);
            if (e.len > 0) break :blk fmtFromName(e);
        }
        break :blk null;
    };
    return req;
}

/// One response: {"id":…,"ok":true,"data":…} or {"id":…,"ok":false,"error":…}.
fn success(a: *Arena, id: Val, data: Val) []const u8 {
    var out = Arena.Buf{};
    out.append(a, "{\"id\":") catch return "out of memory";
    json.writeVal(&out, a, id) catch return "out of memory";
    out.append(a, ",\"ok\":true,\"data\":") catch return "out of memory";
    json.writeVal(&out, a, data) catch return "out of memory";
    out.appendByte(a, '}') catch return "out of memory";
    return out.slice();
}

fn errorResp(a: *Arena, id: Val, message: []const u8) []const u8 {
    var out = Arena.Buf{};
    out.append(a, "{\"id\":") catch return "out of memory";
    json.writeVal(&out, a, id) catch return "out of memory";
    out.append(a, ",\"ok\":false,\"error\":") catch return "out of memory";
    json.writeString(&out, a, message) catch return "out of memory";
    out.appendByte(a, '}') catch return "out of memory";
    return out.slice();
}

/// Handle one protocol line (rust stdio::handle_line_target).
pub fn handleLine(a: *Arena, la: *Arena, line: []const u8, target: ?[]const u8) []const u8 {
    // target threads into execute (remote --target).
    const trimmed = trim(line);
    if (trimmed.len == 0) return "";
    const parsed = json.parse(a, trimmed) catch |e| {
        var buf: [160]u8 = undefined;
        const p = "invalid JSON request: ";
        if (p.len + @errorName(e).len <= buf.len) {
            @memcpy(buf[0..p.len], p);
            @memcpy(buf[p.len..][0..@errorName(e).len], @errorName(e));
            return errorResp(a, .{ .null = {} }, buf[0 .. p.len + @errorName(e).len]);
        }
        return errorResp(a, .{ .null = {} }, "invalid JSON request");
    };
    const id = blk: {
        const obj = switch (parsed) {
            .obj => |m| m,
            else => break :blk @as(Val, .{ .null = {} }),
        };
        break :blk get(obj, "id") orelse @as(Val, .{ .null = {} });
    };
    const req = buildRequest(parsed) catch |e| switch (e) {
        error.Msg => return errorResp(a, id, err_msg),
        error.OutOfMemory => return errorResp(a, id, "out of memory"),
    };
    const data = execute(a, la, req, target) catch |e| switch (e) {
        error.Msg => return errorResp(a, id, err_msg),
        error.OutOfMemory => return errorResp(a, id, "out of memory"),
    };
    return success(a, id, data);
}

fn trim(s: []const u8) []const u8 {
    var start: usize = 0;
    var end: usize = s.len;
    while (start < end and (s[start] == ' ' or s[start] == '\t' or s[start] == '\r' or s[start] == '\n')) : (start += 1) {}
    while (end > start and (s[end - 1] == ' ' or s[end - 1] == '\t' or s[end - 1] == '\r' or s[end - 1] == '\n')) : (end -= 1) {}
    return s[start..end];
}

// ------------------------------------------------------------------ execute

const ExecErr = error{ Msg, OutOfMemory };

fn reqTarget(req: Request) store.Target {
    if (req.file) |f| return .{ .file = f };
    return .{ .db = .{ .dir = req.dir orelse "", .coll = req.coll } };
}

fn optsOf(req: Request) store.Opts {
    return .{
        .delim = req.delimiter,
        .no_header = req.no_header,
        .raw = req.raw,
        .in_fmt = req.in_fmt,
        .create_fmt = req.create_fmt,
        .auto_id = req.auto_id,
        .no_id = req.no_id,
        .dry_run = req.dry_run,
        .allow_delete_all = req.allow_delete_all,
        .upsert = req.upsert,
        .returning = req.returning != null,
    };
}

/// Select conversion: rust passes the raw Val through; we mirror
/// parseSelect's rules (array/object/comma-list, "*" = none).
pub fn selectOf(a: *Arena, req: Request) error{ Msg, OutOfMemory }! ?exec.Select {
    const sv = req.select orelse return null;
    return selectOfVal(a, sv);
}

/// The shared Val→Select parser (remote mode projects with the same
/// include/exclude semantics as file mode).
pub fn selectOfVal(a: *Arena, sv: Val) error{ Msg, OutOfMemory }! ?exec.Select {
    switch (sv) {
        .str => |s| {
            const t = trim(s);
            if (t.len == 0) {
                fail("select needs at least one field");
                return error.Msg;
            }
            if (eql(t, "*")) return null;
            if (t[0] == '{') {
                const v = json.parse(a, t) catch {
                    fail("invalid select JSON");
                    return error.Msg;
                };
                const sfo = try selectFromObj(a, v);
                return sfo;
            }
            // comma list
            var keys: []const []const u8 = &.{};
            var it = SplitIter{ .s = t };
            while (it.next()) |part_raw| {
                const part = trim(part_raw);
                if (part.len == 0) continue;
                const dup = a.dupe(part) catch return error.OutOfMemory;
                keys = appendKey(a, keys, dup) catch return error.OutOfMemory;
            }
            if (keys.len == 0) {
                fail("select needs at least one field");
                return error.Msg;
            }
            return .{ .mode = .include, .keys = keys };
        },
        .arr => |items| {
            var keys: []const []const u8 = &.{};
            for (items) |it| {
                const name = switch (it) {
                    .str => |s| s,
                    else => {
                        fail("select must be field names");
                        return error.Msg;
                    },
                };
                keys = appendKey(a, keys, name) catch return error.OutOfMemory;
            }
            if (keys.len == 0) {
                fail("select needs at least one field");
                return error.Msg;
            }
            return .{ .mode = .include, .keys = keys };
        },
        .obj => {
            const sfo = try selectFromObj(a, sv);
            return sfo;
        },
        else => {
            fail("select must be field names");
            return error.Msg;
        },
    }
}

fn selectFromObj(a: *Arena, v: Val) error{ Msg, OutOfMemory }!exec.Select {
    const members = switch (v) {
        .obj => |m| m,
        else => {
            fail("select must be field names");
            return error.Msg;
        },
    };
    if (members.len == 0) {
        fail("select needs at least one field");
        return error.Msg;
    }
    var include = false;
    var mode_set = false;
    var keys: []const []const u8 = &.{};
    for (members) |m| {
        const truth = truthyOf(m.val);
        if (!mode_set) {
            include = truth;
            mode_set = true;
        } else if (include != truth) {
            fail("cannot mix include and exclude in --select");
            return error.Msg;
        }
        keys = appendKey(a, keys, m.key) catch return error.OutOfMemory;
    }
    return .{ .mode = if (include) .include else .exclude, .keys = keys };
}

fn truthyOf(v: Val) bool {
    return switch (v) {
        .boolean => |b| b,
        .int => |i| i != 0,
        .float => |f| f.v != 0,
        .str => |s| s.len > 0,
        else => false,
    };
}

const SplitIter = struct {
    s: []const u8,
    done: bool = false,
    fn next(self: *SplitIter) ?[]const u8 {
        if (self.done or self.s.len == 0) return null;
        if (text.indexOfScalar(self.s, ',')) |at| {
            const part = self.s[0..at];
            self.s = self.s[at + 1 ..];
            return part;
        }
        self.done = true;
        const part = self.s;
        self.s = "";
        return part;
    }
};

fn appendKey(a: *Arena, keys: []const []const u8, k: []const u8) error{OutOfMemory}![]const []const u8 {
    const bytes = a.alloc(@sizeOf([]const u8) * (keys.len + 1)) catch return error.OutOfMemory;
    const out: [][]const u8 = @ptrCast(@alignCast(bytes));
    if (keys.len > 0) @memcpy(out[0..keys.len], keys);
    out[keys.len] = k;
    return out[0 .. keys.len + 1];
}

pub fn execute(a: *Arena, la: *Arena, req: Request, target: ?[]const u8) ExecErr!Val {
    if (target) |tname| {
        // remote providers answer through the same Request (rust
        // remote::execute_target via handle_line_target).
        return remote.execute(a, la, req, tname) catch |e| switch (e) {
            error.Msg => error.Msg,
            error.OutOfMemory => error.OutOfMemory,
        };
    }
    const op = req.op;
    const t = reqTarget(req);
    const so = optsOf(req);

    if (eql(op, "collections")) {
        const dir = req.dir orelse {
            fail("'collections' requires --db <directory>");
            return error.Msg;
        };
        return store.listCollections(a, dir) catch |e| return storeErr(e);
    }
    if (eql(op, "drop")) {
        const dir = req.dir orelse {
            fail("'drop' requires --db <directory>");
            return error.Msg;
        };
        return store.dropCollection(a, dir, req.coll) catch |e| return storeErr(e);
    }
    if (eql(op, "find") or eql(op, "find-one") or eql(op, "count") or eql(op, "distinct")) {
        return readOp(a, la, req, t, so);
    }
    if (eql(op, "schema")) {
        return schemaOp(a, la, req, t, so);
    }
    if (eql(op, "aggregate")) {
        return aggregateOp(a, la, req, t, so);
    }
    if (eql(op, "insert") or eql(op, "insert-one") or eql(op, "insert-many")) {
        const sel = try selectOf(a, req);
        const dv = req.doc orelse req.docs orelse {
            fail("insert requires a document or an array of documents");
            return error.Msg;
        };
        const env = store.insertOp(a, la, t, so, dv, sel) catch |e| return storeErr(e);
        return env;
    }
    if (eql(op, "update") or eql(op, "update-one")) {
        const sel = try selectOf(a, req);
        const res = store.updateOp(a, la, t, so, req.query, req.update, eql(op, "update-one"), sel) catch |e| return storeErr(e);
        return envelopeUpdate(a, res);
    }
    if (eql(op, "delete") or eql(op, "delete-one")) {
        const sel = try selectOf(a, req);
        const res = store.deleteOp(a, la, t, so, req.query, eql(op, "delete-one"), sel) catch |e| return storeErr(e);
        return envelopeDelete(a, res);
    }
    var buf: [96]u8 = undefined;
    const p = "unknown command '";
    if (p.len + op.len + 1 <= buf.len) {
        @memcpy(buf[0..p.len], p);
        @memcpy(buf[p.len..][0..op.len], op);
        buf[p.len + op.len] = '\'';
        fail(buf[0 .. p.len + op.len + 1]);
    } else {
        fail("unknown command");
    }
    return error.Msg;
}

fn storeErr(e: anyerror) ExecErr {
    return switch (e) {
        error.Reject => blk: {
            fail(store.why);
            break :blk error.Msg;
        },
        error.Io => blk: {
            fail("cannot open file");
            break :blk error.Msg;
        },
        error.OutOfMemory => error.OutOfMemory,
        else => blk: {
            fail("operation failed");
            break :blk error.Msg;
        },
    };
}

fn envelopeUpdate(a: *Arena, res: store.UpdateRes) Val {
    var items: []json.Member = &.{};
    items = putMember(a, items, "matchedCount", .{ .int = @intCast(res.matched) });
    items = putMember(a, items, "modifiedCount", .{ .int = @intCast(res.modified) });
    items = putMember(a, items, "upsertedCount", .{ .int = @intCast(res.upserted) });
    items = putMember(a, items, "documents", .{ .arr = res.affected });
    return .{ .obj = items };
}

fn envelopeDelete(a: *Arena, res: store.DeleteRes) Val {
    var items: []json.Member = &.{};
    items = putMember(a, items, "deletedCount", .{ .int = @intCast(res.deleted) });
    items = putMember(a, items, "documents", .{ .arr = res.removed });
    return .{ .obj = items };
}

fn putMember(a: *Arena, items: []json.Member, key: []const u8, val: Val) []json.Member {
    const bytes = a.alloc(@sizeOf(json.Member) * (items.len + 1)) catch return items;
    const out: []json.Member = @ptrCast(@alignCast(bytes));
    if (items.len > 0) @memcpy(out[0..items.len], items);
    out[items.len] = .{ .key = key, .val = val };
    return out[0 .. items.len + 1];
}

// ------------------------------------------------------------- read glue

fn readOp(a: *Arena, la: *Arena, req: Request, t: store.Target, so: store.Opts) ExecErr!Val {
    const r = store.resolve(a, t, so) catch |e| return storeErr(e);
    const op: exec.Op = blk: {
        if (eql(req.op, "find-one")) break :blk .find_one;
        if (eql(req.op, "count")) break :blk .count;
        if (eql(req.op, "distinct")) break :blk .distinct;
        break :blk .find;
    };
    const sel = try selectOf(a, req);
    var sort_keys: []const query.SortKey = &.{};
    if (req.sort) |sv| {
        sort_keys = query.parseSort(a, sv) catch {
            fail(query.err_msg);
            return error.Msg;
        };
    }
    const opts = exec.Options{
        .skip = req.skip,
        .limit = req.limit,
        .dedupe = false,
        .sort = sort_keys,
        .select = sel,
        .distinct_field = req.field,
    };
    if (!r.exists) {
        return switch (op) {
            .count => @as(Val, .{ .int = 0 }),
            .find_one => @as(Val, .{ .null = {} }),
            else => @as(Val, .{ .arr = &.{} }),
        };
    }
    const scan = exec.ScanOpts{
        .fmt = r.fmt,
        .ropts = .{ .raw = so.raw, .no_header = so.no_header, .delimiter = so.delim },
    };
    const outcome = exec.run(a, la, r.path orelse "-", op, req.query, opts, scan) catch |e| switch (e) {
        error.Io => {
            fail("cannot open file");
            return error.Msg;
        },
        error.Corrupt => {
            fail("invalid JSON record (not the final line)");
            return error.Msg;
        },
        error.BadQuery => {
            if (query.err_msg.len > 0) {
                fail(query.err_msg);
            } else {
                fail("bad query");
            }
            return error.Msg;
        },
        error.OutOfMemory => return error.OutOfMemory,
    };
    return outcome.data;
}

fn schemaOp(a: *Arena, la: *Arena, req: Request, t: store.Target, so: store.Opts) ExecErr!Val {
    const r = store.resolve(a, t, so) catch |e| return storeErr(e);
    if (!r.exists) {
        var buf: [320]u8 = undefined;
        var len: usize = 0;
        const p1 = "no such file: '";
        const p2 = r.path orelse "";
        const p3 = "'";
        @memcpy(buf[0..p1.len], p1);
        len = p1.len;
        @memcpy(buf[len..][0..p2.len], p2);
        len += p2.len;
        @memcpy(buf[len..][0..p3.len], p3);
        len += 1;
        fail(buf[0..len]);
        return error.Msg;
    }
    const p = r.path orelse {
        fail("schema requires a file on disk (not stdin)");
        return error.Msg;
    };
    var sample_n: usize = schema.DEFAULT_SAMPLE;
    if (req.sample > 0) sample_n = @intCast(req.sample);
    const summary = schema.ofFile(a, la, p, r.fmt, .{ .delimiter = so.delim, .no_header = so.no_header, .raw = so.raw }, sample_n) catch |e| switch (e) {
        error.Msg => {
            fail(schema.err_msg);
            return error.Msg;
        },
        error.OutOfMemory => return error.OutOfMemory,
    };
    return summary.toVal();
}

fn aggregateOp(a: *Arena, la: *Arena, req: Request, t: store.Target, so: store.Opts) ExecErr!Val {
    const pipeline = req.pipeline orelse {
        fail("aggregate requires a pipeline array");
        return error.Msg;
    };
    const loaded = store.load(a, la, t, so) catch |e| return storeErr(e);
    const dir: ?[]const u8 = req.dir;
    const out = agg.aggregate(a, la, loaded.docs, pipeline, dir, .{ .delimiter = so.delim, .no_header = so.no_header, .raw = so.raw }) catch |e| switch (e) {
        error.Msg => {
            fail(agg.err_msg);
            return error.Msg;
        },
        error.OutOfMemory => return error.OutOfMemory,
    };
    return .{ .arr = out };
}
