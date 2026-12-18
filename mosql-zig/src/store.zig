//! Collection targets and durable writes — ported from store.rs (M2):
//! resolve/load/persist, auto-ids, insert/update/delete envelopes,
//! collections/drop. Read commands still live in exec.zig; this module
//! owns everything that touches the collection file as a writer.

const json = @import("json.zig");
const Val = json.Val;
const codec = @import("codec.zig");
const sys = @import("sys.zig");
const query = @import("query.zig");
const exec = @import("exec.zig");
const mem = @import("mem.zig");
const Arena = mem.Arena;

pub const Target = union(enum) {
    file: []const u8,
    stdin: void,
    db: struct { dir: []const u8, coll: []const u8 },
};

pub const Opts = struct {
    delim: ?u8 = null,
    no_header: bool = false,
    raw: bool = false,
    in_fmt: ?codec.Format = null,
    create_fmt: ?codec.Format = null,
    auto_id: bool = false,
    no_id: bool = false,
    dry_run: bool = false,
    allow_delete_all: bool = false,
    upsert: bool = false,
    returning: bool = false,
};

pub const WError = error{ Io, OutOfMemory, Reject };
pub var why: []const u8 = "";
fn reject(msg: []const u8) WError {
    why = msg;
    return error.Reject;
}

// Message formatting for reject paths that have no caller arena.
var gpa_arena: Arena = undefined;
var gpa_ready = false;
fn gpa() *Arena {
    if (!gpa_ready) {
        gpa_arena = Arena.init();
        gpa_ready = true;
    }
    return &gpa_arena;
}

fn gmsg(parts: []const []const u8) WError {
    var b = Arena.Buf{};
    for (parts) |p| b.append(gpa(), p) catch return error.OutOfMemory;
    why = b.slice();
    return error.Reject;
}

// --------------------------------------------------------------------------
// Allocation helpers (arena has byte-level alloc; these add typing + growth)
// --------------------------------------------------------------------------

fn allocSlice(a: *Arena, comptime T: type, n: usize) WError![]T {
    const bytes = a.alloc(@sizeOf(T) * n) catch return error.OutOfMemory;
    return @as([*]T, @ptrCast(@alignCast(bytes.ptr)))[0..n];
}

fn appendItem(a: *Arena, comptime T: type, list: []const T, item: T) WError![]T {
    const grown = try allocSlice(a, T, list.len + 1);
    @memcpy(grown[0..list.len], list);
    grown[list.len] = item;
    return grown;
}

// --------------------------------------------------------------------------
// Target resolution
// --------------------------------------------------------------------------

pub const Resolved = struct {
    path: ?[]const u8,
    fmt: codec.Format,
    exists: bool,
};

pub fn extOfPath(path: []const u8) ?[]const u8 {
    var base_start: usize = 0;
    for (path, 0..) |c, i| {
        if (c == '/') base_start = i + 1;
    }
    const base = path[base_start..];
    var dot: ?usize = null;
    for (base, 0..) |c, i| {
        if (c == '.') dot = i;
    }
    const d = dot orelse return null;
    if (d == 0 or d + 1 >= base.len) return null;
    return base[d + 1 ..];
}

fn joinPath(a: *Arena, dir: []const u8, name: []const u8) WError![]const u8 {
    var b = Arena.Buf{};
    b.append(a, dir) catch return error.OutOfMemory;
    if (dir.len > 0 and dir[dir.len - 1] != '/') b.appendByte(a, '/') catch return error.OutOfMemory;
    b.append(a, name) catch return error.OutOfMemory;
    return b.slice();
}

fn resolveExisting(a: *Arena, dir: []const u8, coll: []const u8) WError!?[]const u8 {
    if (coll.len == 0) return reject("collection name must not be empty");
    const order = [_]codec.Format{ .ndjson, .csv, .tsv, .json, .txt };
    for (order) |f| {
        var name = Arena.Buf{};
        name.append(a, coll) catch return error.OutOfMemory;
        name.append(a, ".") catch return error.OutOfMemory;
        name.append(a, codec.extension(f)) catch return error.OutOfMemory;
        const cand = try joinPath(a, dir, name.slice());
        if (sys.is_file(cand)) return cand;
    }
    return null;
}

pub fn resolve(a: *Arena, t: Target, o: Opts) WError!Resolved {
    switch (t) {
        .file => |p| {
            if (codec.eql(p, "-")) {
                const f = o.in_fmt orelse o.create_fmt orelse .ndjson;
                return .{ .path = null, .fmt = f, .exists = true };
            }
            const f = codec.fromPath(p) orelse o.create_fmt orelse o.in_fmt orelse {
                return gmsg(&.{
                    "cannot infer format of '",
                    p,
                    "' (use --format ndjson|json|csv|tsv|txt)",
                });
            };
            return .{ .path = p, .fmt = f, .exists = sys.is_file(p) };
        },
        .stdin => {
            const f = o.in_fmt orelse o.create_fmt orelse .ndjson;
            return .{ .path = null, .fmt = f, .exists = true };
        },
        .db => |d| {
            if (try resolveExisting(a, d.dir, d.coll)) |found| {
                const f = codec.fromPath(found) orelse .ndjson;
                return .{ .path = found, .fmt = f, .exists = true };
            }
            const f = o.create_fmt orelse .ndjson;
            var name = Arena.Buf{};
            name.append(a, d.coll) catch return error.OutOfMemory;
            name.append(a, ".") catch return error.OutOfMemory;
            name.append(a, codec.extension(f)) catch return error.OutOfMemory;
            const path = try joinPath(a, d.dir, name.slice());
            return .{ .path = path, .fmt = f, .exists = false };
        },
    }
}

// --------------------------------------------------------------------------
// Load / persist
// --------------------------------------------------------------------------

pub const Loaded = struct {
    path: ?[]const u8,
    docs: []Val,
    header: ?[]const []const u8,
    fmt: codec.Format,
};

fn delimOf(fmt: codec.Format, o: Opts) u8 {
    if (o.delim) |d| return d;
    return switch (fmt) {
        .csv => ',',
        .tsv => '\t',
        else => ' ',
    };
}

/// First record of a flat file = its stored header (`--no-header` → none).
pub fn headerOf(a: *Arena, la: *Arena, path: []const u8, fmt: codec.Format, o: Opts) WError!?[]const []const u8 {
    if (!codec.isFlat(fmt)) return null;
    if (o.no_header) return null;
    const bytes = codec.readFile(a, path) catch return error.Io;
    if (bytes.len == 0) return null;
    la.reset();
    const rows = codec.parseDelimited(la, bytes, delimOf(fmt, o));
    if (rows.len == 0) return null;
    const cells = rows[0];
    if (cells.len == 0) return null;
    var out: []const []const u8 = &.{};
    for (cells) |c| out = try appendItem(a, []const u8, out, c);
    return out;
}

pub fn resolveExistingPub(a: *Arena, dir: []const u8, coll: []const u8) WError!?[]const u8 {
    return resolveExisting(a, dir, coll);
}

/// Load every document from an explicit file path ($lookup / schema helper).
pub fn loadFile(a: *Arena, la: *Arena, path: []const u8, ropts: codec.ReadOpts) WError![]Val {
    const fmt = codec.fromPath(path) orelse .ndjson;
    const scan = exec.ScanOpts{ .fmt = fmt, .ropts = ropts };
    const outcome = exec.run(a, la, path, .all, @as(Val, .{ .null = {} }), .{}, scan) catch |e| switch (e) {
        error.Io => return error.Io,
        error.Corrupt => return reject("invalid JSON record (not the final line)"),
        error.BadQuery => return gmsg(&.{query.err_msg}),
        error.OutOfMemory => return error.OutOfMemory,
    };
    return switch (outcome.data) {
        .arr => |d| @constCast(d),
        else => &.{},
    };
}

pub fn load(a: *Arena, la: *Arena, t: Target, o: Opts) WError!Loaded {
    const r = try resolve(a, t, o);
    if (!r.exists) {
        return .{ .path = r.path, .docs = &.{}, .header = null, .fmt = r.fmt };
    }
    const scan = exec.ScanOpts{ .fmt = r.fmt, .ropts = .{ .delimiter = o.delim, .no_header = o.no_header, .raw = o.raw } };
    const outcome = exec.run(a, la, r.path orelse "-", .all, @as(Val, .{ .null = {} }), .{}, scan) catch |e| switch (e) {
        error.Io => return error.Io,
        error.Corrupt => return reject("invalid JSON record (not the final line)"),
        error.BadQuery => return gmsg(&.{query.err_msg}),
        error.OutOfMemory => return error.OutOfMemory,
    };
    const docs: []Val = switch (outcome.data) {
        .arr => |d| @constCast(d),
        else => &.{},
    };
    const header = if (r.path) |p| try headerOf(a, la, p, r.fmt, o) else null;
    return .{ .path = r.path, .docs = docs, .header = header, .fmt = r.fmt };
}

pub fn persist(a: *Arena, t: Target, path: ?[]const u8, docs: []const Val, header: ?[]const []const u8, fmt: codec.Format, o: Opts) WError!void {
    if (o.dry_run) return;
    const p = path orelse return reject("cannot write to stdin");
    switch (t) {
        .db => |d| codec.createDirAll(d.dir) catch return error.Io,
        else => {},
    }
    const wo = codec.WriteOpts{ .delimiter = o.delim, .header = !o.no_header };
    const bytes = codec.encode(a, docs, fmt, header orelse &.{}, wo);
    codec.saveAtomic(p, bytes) catch return error.Io;
}

// --------------------------------------------------------------------------
// Auto-ids
// --------------------------------------------------------------------------

var id_counter: u32 = 0;

const FixedBuf = struct {
    data: []u8,
    len: usize = 0,
    fn put(self: *FixedBuf, byte: u8) void {
        if (self.len < self.data.len) {
            self.data[self.len] = byte;
            self.len += 1;
        }
    }
    fn slice(self: *FixedBuf) []const u8 {
        return self.data[0..self.len];
    }
};

fn pushHexFixed(out: *FixedBuf, value: u32, width: usize) void {
    const HEX = "0123456789abcdef";
    var i: usize = width;
    while (i > 0) {
        i -= 1;
        const nib: usize = @intCast((value >> @intCast(i * 4)) & 0xF);
        out.put(HEX[nib]);
    }
}

/// 24-char lowercase hex id: seconds + pid + counter + mix (store.rs gen_id).
pub fn genId(a: *Arena) WError![]const u8 {
    const millis: u64 = @bitCast(sys.now_millis());
    id_counter +%= 1;
    const counter = id_counter;
    const pid: u64 = @as(u64, @intCast(@as(u32, @bitCast(sys.getpid()))));
    var mix = millis *% 0x9E37_79B9_7F4A_7C15;
    mix +%= pid *% 0xC2B2_AE3D_27D4_EB4F;
    mix +%= @as(u64, counter) *% 0x1656_67B1_9E37_79F9;
    var out: [24]u8 = undefined;
    var fb = FixedBuf{ .data = &out };
    pushHexFixed(&fb, @truncate(millis / 1000), 8);
    pushHexFixed(&fb, @truncate(pid), 4);
    pushHexFixed(&fb, counter, 4);
    pushHexFixed(&fb, @truncate(mix >> 32), 4);
    mix ^= mix >> 29;
    pushHexFixed(&fb, @truncate((mix *% 0xBF58_476D_1CE4_E5B9) >> 32), 4);
    return a.dupe(fb.slice()) catch error.OutOfMemory;
}

fn autoIdEnabled(fmt: codec.Format, header: ?[]const []const u8, o: Opts) bool {
    if (o.no_id) return false;
    if (o.auto_id) return true;
    switch (fmt) {
        .ndjson, .json => return true,
        .csv, .tsv => {
            const h = header orelse return false;
            for (h) |k| {
                if (codec.eql(k, "_id")) return true;
            }
            return false;
        },
        .txt => return false,
    }
}

fn ensureId(a: *Arena, fmt: codec.Format, header: ?[]const []const u8, o: Opts, doc: *Val) WError!void {
    if (!autoIdEnabled(fmt, header, o)) return;
    switch (doc.*) {
        .obj => |members| {
            var has: ?usize = null;
            for (members, 0..) |m, i| {
                if (codec.eql(m.key, "_id")) {
                    has = i;
                    break;
                }
            }
            if (has) |i| {
                switch (members[i].val) {
                    .null => {},
                    else => return,
                }
            }
            const id = try genId(a);
            if (has) |i| {
                const grown = try allocSlice(a, json.Member, members.len);
                @memcpy(grown, members);
                grown[i].val = .{ .str = id };
                doc.* = .{ .obj = grown };
            } else {
                const grown = try allocSlice(a, json.Member, members.len + 1);
                @memcpy(grown[0..members.len], members);
                grown[members.len] = .{ .key = "_id", .val = .{ .str = id } };
                doc.* = .{ .obj = grown };
            }
        },
        else => {},
    }
}

// --------------------------------------------------------------------------
// Path surgery for update operators
// --------------------------------------------------------------------------

fn putMember(a: *Arena, members: []json.Member, key: []const u8, val: Val) WError![]json.Member {
    return appendItem(a, json.Member, members, .{ .key = key, .val = val });
}

fn replaceMemberVal(a: *Arena, members: []json.Member, idx: usize, val: Val) WError![]json.Member {
    const grown = try allocSlice(a, json.Member, members.len);
    @memcpy(grown, members);
    grown[idx].val = val;
    return grown;
}

const SplitDot = struct {
    s: []const u8,
    pos: usize = 0,
    fn next(self: *SplitDot) ?[]const u8 {
        if (self.pos >= self.s.len and self.pos > self.s.len) return null;
        if (self.pos == self.s.len) {
            self.pos += 1;
            return null;
        }
        var i = self.pos;
        while (i < self.s.len and self.s[i] != '.') i += 1;
        const seg = self.s[self.pos..i];
        self.pos = i + 1;
        return seg;
    }
};

fn splitSegs(segs_buf: *[64][]const u8, path: []const u8) usize {
    var n: usize = 0;
    var it = SplitDot{ .s = path };
    while (it.next()) |seg| {
        if (n < segs_buf.len) {
            segs_buf[n] = seg;
            n += 1;
        }
    }
    return n;
}

fn isDigits(s: []const u8) bool {
    if (s.len == 0) return false;
    for (s) |c| {
        if (c < '0' or c > '9') return false;
    }
    return true;
}

fn segIndex(seg: []const u8) ?usize {
    if (!isDigits(seg)) return null;
    var ix: usize = 0;
    for (seg) |c| ix = ix * 10 + (c - '0');
    return ix;
}

pub fn setPath(a: *Arena, v: *Val, path: []const u8, val: Val) WError!void {
    var seg_list: [64][]const u8 = undefined;
    const n = splitSegs(&seg_list, path);
    try setPathSegs(a, v, seg_list[0..n], val);
}

fn setPathSegs(a: *Arena, v: *Val, segs: []const []const u8, val: Val) WError!void {
    if (segs.len == 0) {
        v.* = val;
        return;
    }
    const seg = segs[0];
    switch (v.*) {
        .obj => |members| {
            if (segs.len == 1) {
                for (members, 0..) |m, i| {
                    if (codec.eql(m.key, seg)) {
                        v.* = .{ .obj = try replaceMemberVal(a, members, i, val) };
                        return;
                    }
                }
                v.* = .{ .obj = try putMember(a, members, seg, val) };
                return;
            }
            const next_is_index = isDigits(segs[1]);
            var entry: ?Val = null;
            var idx: ?usize = null;
            for (members, 0..) |m, i| {
                if (codec.eql(m.key, seg)) {
                    entry = m.val;
                    idx = i;
                    break;
                }
            }
            var e = entry orelse @as(Val, if (next_is_index) .{ .arr = &.{} } else .{ .obj = &.{} });
            if (e != .obj and e != .arr) {
                e = if (next_is_index) @as(Val, .{ .arr = &.{} }) else .{ .obj = &.{} };
            }
            try setPathSegs(a, &e, segs[1..], val);
            if (idx) |i| {
                v.* = .{ .obj = try replaceMemberVal(a, members, i, e) };
            } else {
                v.* = .{ .obj = try putMember(a, members, seg, e) };
            }
        },
        .arr => |items| {
            const ix = segIndex(seg) orelse 0;
            var list = items;
            while (list.len <= ix) list = try appendItem(a, Val, list, .{ .null = {} });
            if (segs.len == 1) {
                list[ix] = val;
            } else {
                var child = list[ix];
                if (child != .obj and child != .arr) child = .{ .obj = &.{} };
                try setPathSegs(a, &child, segs[1..], val);
                list[ix] = child;
            }
            v.* = .{ .arr = list };
        },
        else => {
            var obj: Val = .{ .obj = &.{} };
            try setPathSegs(a, &obj, segs, val);
            v.* = obj;
        },
    }
}

pub fn unsetPath(a: *Arena, v: *Val, path: []const u8) WError!?Val {
    var seg_list: [64][]const u8 = undefined;
    const n = splitSegs(&seg_list, path);
    return unsetSegs(a, v, seg_list[0..n]);
}

fn unsetSegs(a: *Arena, v: *Val, segs: []const []const u8) WError!?Val {
    if (segs.len == 0) return null;
    const seg = segs[0];
    switch (v.*) {
        .obj => |members| {
            for (members, 0..) |m, i| {
                if (!codec.eql(m.key, seg)) continue;
                if (segs.len == 1) {
                    var out: []json.Member = &.{};
                    for (members, 0..) |mm, j| {
                        if (j != i) out = try appendItem(a, json.Member, out, mm);
                    }
                    v.* = .{ .obj = out };
                    return m.val;
                }
                var child = m.val;
                const removed = try unsetSegs(a, &child, segs[1..]);
                if (removed != null) {
                    var out: []json.Member = &.{};
                    for (members, 0..) |mm, j| {
                        if (j == i) {
                            out = try appendItem(a, json.Member, out, .{ .key = mm.key, .val = child });
                        } else {
                            out = try appendItem(a, json.Member, out, mm);
                        }
                    }
                    v.* = .{ .obj = out };
                }
                return removed;
            }
            return null;
        },
        .arr => |items| {
            const ix = segIndex(seg) orelse return null;
            if (ix >= items.len) return null;
            if (segs.len == 1) {
                const removed = items[ix];
                var out: []Val = &.{};
                for (items, 0..) |it, j| {
                    if (j != ix) out = try appendItem(a, Val, out, it);
                }
                v.* = .{ .arr = out };
                return removed;
            }
            var child = items[ix];
            const removed = try unsetSegs(a, &child, segs[1..]);
            if (removed != null) {
                const grown = try allocSlice(a, Val, items.len);
                @memcpy(grown, items);
                grown[ix] = child;
                v.* = .{ .arr = grown };
            }
            return removed;
        },
        else => return null,
    }
}

fn numericValue(v: ?Val) ?f64 {
    const x = v orelse return null;
    switch (x) {
        .int => |i| return @floatFromInt(i),
        .float => |f| return f.v,
        .str => |s| {
            var trimmed_start: usize = 0;
            var trimmed_end: usize = s.len;
            while (trimmed_start < trimmed_end and (s[trimmed_start] == ' ' or s[trimmed_start] == '\t')) trimmed_start += 1;
            while (trimmed_end > trimmed_start and (s[trimmed_end - 1] == ' ' or s[trimmed_end - 1] == '\t')) trimmed_end -= 1;
            const t = s[trimmed_start..trimmed_end];
            if (t.len == 0) return null;
            const parsed = json.parse(gpa(), t) catch return null;
            switch (parsed) {
                .int => |i| return @floatFromInt(i),
                .float => |f| return f.v,
                else => return null,
            }
        },
        else => return null,
    }
}

fn numericArg(op: []const u8, key: []const u8, v: Val) WError!f64 {
    switch (v) {
        .int => |i| return @floatFromInt(i),
        .float => |f| return f.v,
        else => return gmsg(&.{ op, " value for '", key, "' must be numeric" }),
    }
}

// --------------------------------------------------------------------------
// apply_update / build_upsert_doc (engine.rs port)
// --------------------------------------------------------------------------

pub fn applyUpdate(a: *Arena, doc: *Val, update: Val) WError!bool {
    const spec = switch (update) {
        .obj => |m| m,
        else => return reject("update must be a JSON object"),
    };
    var all_ops = spec.len > 0;
    for (spec) |p| {
        if (p.key.len == 0 or p.key[0] != '$') {
            all_ops = false;
            break;
        }
    }
    if (!all_ops) {
        // Replacement form: the spec *is* the new document; `_id` carried over.
        const prev = doc.*;
        var replacement = spec;
        if (query.getPath(prev, "_id")) |pid| {
            var has = false;
            for (replacement) |p| {
                if (codec.eql(p.key, "_id")) {
                    has = true;
                    break;
                }
            }
            if (!has) replacement = try putMember(a, replacement, "_id", pid);
        }
        doc.* = .{ .obj = replacement };
        return !query.valuesEqual(doc.*, prev);
    }
    const before = doc.*;
    for (spec) |p| {
        const op = p.key;
        const arg = p.val;
        const fields = switch (arg) {
            .obj => |m| m,
            else => return gmsg(&.{ op, " requires an object" }),
        };
        if (codec.eql(op, "$set")) {
            for (fields) |f| try setPath(a, doc, f.key, f.val);
        } else if (codec.eql(op, "$unset")) {
            for (fields) |f| _ = try unsetPath(a, doc, f.key);
        } else if (codec.eql(op, "$inc") or codec.eql(op, "$mul")) {
            for (fields) |f| {
                const delta = try numericArg(op, f.key, f.val);
                const cur = numericValue(query.getPath(doc.*, f.key)) orelse 0.0;
                const next = if (codec.eql(op, "$inc")) cur + delta else cur * delta;
                try setPath(a, doc, f.key, .{ .float = .{ .v = next, .raw = "" } });
            }
        } else if (codec.eql(op, "$min") or codec.eql(op, "$max")) {
            for (fields) |f| {
                const current = query.getPath(doc.*, f.key);
                var do_replace = false;
                switch (current orelse @as(Val, .{ .null = {} })) {
                    .null => do_replace = true,
                    else => |c| {
                        const ord = query.compareValues(c, f.val);
                        do_replace = if (codec.eql(op, "$min")) ord > 0 else ord < 0;
                    },
                }
                if (do_replace) try setPath(a, doc, f.key, f.val);
            }
        } else if (codec.eql(op, "$rename")) {
            for (fields) |f| {
                const target = switch (f.val) {
                    .str => |s| s,
                    else => return reject("$rename target must be a string"),
                };
                if (try unsetPath(a, doc, f.key)) |v| try setPath(a, doc, target, v);
            }
        } else if (codec.eql(op, "$push")) {
            for (fields) |f| {
                var arr: []Val = switch (query.getPath(doc.*, f.key) orelse @as(Val, .{ .null = {} })) {
                    .arr => |items| items,
                    .null => &.{},
                    else => return fieldNotArray(f.key),
                };
                if (f.val == .obj) {
                    var push_items: []const Val = &.{};
                    var position: ?i64 = null;
                    var slice_at: ?i64 = null;
                    var has_each = false;
                    for (f.val.obj) |omf| {
                        if (codec.eql(omf.key, "$each")) {
                            has_each = true;
                            push_items = switch (omf.val) {
                                .arr => |items| items,
                                else => return reject("$each requires an array"),
                            };
                        } else if (codec.eql(omf.key, "$position")) {
                            position = asI64(omf.val);
                        } else if (codec.eql(omf.key, "$slice")) {
                            slice_at = asI64(omf.val);
                        }
                    }
                    if (has_each) {
                        if (position) |pos| {
                            if (pos >= 0) {
                                const at: usize = @min(@as(usize, @intCast(pos)), arr.len);
                                var out: []Val = &.{};
                                for (arr[0..at]) |x| out = try appendItem(a, Val, out, x);
                                for (push_items) |x| out = try appendItem(a, Val, out, x);
                                for (arr[at..]) |x| out = try appendItem(a, Val, out, x);
                                arr = out;
                            } else {
                                for (push_items) |x| arr = try appendItem(a, Val, arr, x);
                            }
                        } else {
                            for (push_items) |x| arr = try appendItem(a, Val, arr, x);
                        }
                        if (slice_at) |sl| {
                            if (sl >= 0) {
                                arr = arr[0..@min(arr.len, @as(usize, @intCast(sl)))];
                            } else {
                                const keep: usize = @intCast(-sl);
                                if (arr.len > keep) arr = arr[arr.len - keep ..];
                            }
                        }
                        try setPath(a, doc, f.key, .{ .arr = arr });
                        continue;
                    }
                }
                arr = try appendItem(a, Val, arr, f.val);
                try setPath(a, doc, f.key, .{ .arr = arr });
            }
        } else if (codec.eql(op, "$pull")) {
            for (fields) |f| {
                if (query.getPath(doc.*, f.key)) |cur| {
                    if (cur == .arr) {
                        const items = cur.arr;
                        var kept: []Val = &.{};
                        for (items) |item| {
                            var remove = false;
                            var cond_is_op = false;
                            if (f.val == .obj) {
                                for (f.val.obj) |cf| {
                                    if (cf.key.len > 0 and cf.key[0] == '$') {
                                        cond_is_op = true;
                                        break;
                                    }
                                }
                            }
                            if (cond_is_op) {
                                remove = query.matchCondition(item, f.val) catch return gmsg(&.{query.err_msg});
                            } else {
                                remove = query.valuesEqual(item, f.val);
                            }
                            if (!remove) kept = try appendItem(a, Val, kept, item);
                        }
                        try setPath(a, doc, f.key, .{ .arr = kept });
                    }
                }
            }
        } else if (codec.eql(op, "$addToSet")) {
            for (fields) |f| {
                var arr: []Val = switch (query.getPath(doc.*, f.key) orelse @as(Val, .{ .null = {} })) {
                    .arr => |items| items,
                    .null => &.{},
                    else => return fieldNotArray(f.key),
                };
                var candidates: []const Val = &.{f.val};
                if (f.val == .obj) {
                    for (f.val.obj) |omf| {
                        if (codec.eql(omf.key, "$each")) {
                            candidates = switch (omf.val) {
                                .arr => |items| items,
                                else => &.{},
                            };
                        }
                    }
                }
                for (candidates) |cand| {
                    var dup = false;
                    for (arr) |existing| {
                        if (query.valuesEqual(existing, cand)) {
                            dup = true;
                            break;
                        }
                    }
                    if (!dup) arr = try appendItem(a, Val, arr, cand);
                }
                try setPath(a, doc, f.key, .{ .arr = arr });
            }
        } else {
            return gmsg(&.{ "unknown update operator ", op });
        }
    }
    return !query.valuesEqual(doc.*, before);
}

fn fieldNotArray(key: []const u8) WError {
    return gmsg(&.{ "field '", key, "' is not an array" });
}

fn asI64(v: Val) ?i64 {
    return switch (v) {
        .int => |i| i,
        else => null,
    };
}

/// Upsert doc: equality fields from the query, then the update (engine.rs).
pub fn buildUpsertDoc(a: *Arena, q: Val, update: Val) WError!Val {
    const doc = try queryToDoc(a, q);
    var all_plain = false;
    if (update == .obj and update.obj.len > 0) {
        all_plain = true;
        for (update.obj) |p| {
            if (p.key.len > 0 and p.key[0] == '$') {
                all_plain = false;
                break;
            }
        }
    }
    if (all_plain) {
        var merged = update;
        if (doc == .obj) {
            for (doc.obj) |qp| {
                var has = false;
                for (merged.obj) |mp| {
                    if (codec.eql(mp.key, qp.key)) {
                        has = true;
                        break;
                    }
                }
                if (!has) merged = .{ .obj = try putMember(a, merged.obj, qp.key, qp.val) };
            }
        }
        return merged;
    }
    var d = doc;
    _ = try applyUpdate(a, &d, update);
    return d;
}

pub fn queryToDoc(a: *Arena, q: Val) WError!Val {
    var out: []json.Member = &.{};
    try collectQueryFields(a, q, &out);
    return .{ .obj = out };
}

fn collectQueryFields(a: *Arena, q: Val, out: *[]json.Member) WError!void {
    const map = switch (q) {
        .obj => |m| m,
        else => return,
    };
    for (map) |p| {
        if (codec.eql(p.key, "$and")) {
            if (p.val == .arr) {
                for (p.val.arr) |clause| try collectQueryFields(a, clause, out);
            }
            continue;
        }
        if (p.key.len > 0 and p.key[0] == '$') continue;
        var eq_val: ?Val = null;
        if (p.val == .obj and p.val.obj.len == 1) {
            const only = p.val.obj[0];
            if (codec.eql(only.key, "$eq")) eq_val = only.val;
        }
        if (p.val == .obj and eq_val == null) continue;
        const v = eq_val orelse p.val;
        var has = false;
        for (out.*) |m| {
            if (codec.eql(m.key, p.key)) {
                has = true;
                break;
            }
        }
        if (!has) out.* = try putMember(a, out.*, p.key, v);
    }
}

// --------------------------------------------------------------------------
// TXT $0 rebuild after $set (codec.rs sync_txt_row)
// --------------------------------------------------------------------------

pub fn syncTxtRow(a: *Arena, doc: *Val, delim: ?u8) WError!void {
    const d = delim orelse ' ';
    switch (doc.*) {
        .obj => |members| {
            var raw: ?[]const u8 = null;
            for (members) |m| {
                if (codec.eql(m.key, "$0")) {
                    switch (m.val) {
                        .str => |s| raw = s,
                        else => return,
                    }
                }
            }
            const line_raw = raw orelse return;
            // cells: $1..$n in numeric order
            var vals: []const Val = &.{};
            var idxs: []const usize = &.{};
            for (members) |m| {
                if (codec.eql(m.key, "$0") or !codec.isPositionalKey(m.key)) continue;
                var num: usize = 0;
                for (m.key[1..]) |c| {
                    if (c >= '0' and c <= '9') num = num * 10 + (c - '0');
                }
                var at = idxs.len;
                var j: usize = 0;
                while (j < idxs.len) : (j += 1) {
                    if (idxs[j] > num) {
                        at = j;
                        break;
                    }
                }
                var nv: []const Val = &.{};
                var ni: []const usize = &.{};
                var k: usize = 0;
                while (k < idxs.len) : (k += 1) {
                    if (k == at) {
                        nv = try appendItem(a, Val, nv, m.val);
                        ni = try appendItem(a, usize, ni, num);
                    }
                    nv = try appendItem(a, Val, nv, vals[k]);
                    ni = try appendItem(a, usize, ni, idxs[k]);
                }
                if (at == idxs.len) {
                    nv = try appendItem(a, Val, nv, m.val);
                    ni = try appendItem(a, usize, ni, num);
                }
                vals = nv;
                idxs = ni;
            }
            if (vals.len == 0) return;
            // original split of the raw line (plain split — no quoting in txt)
            var orig: []const []const u8 = &.{};
            if (delim != null) {
                var start: usize = 0;
                var i: usize = 0;
                while (i <= line_raw.len) : (i += 1) {
                    if (i == line_raw.len or line_raw[i] == d) {
                        orig = try appendItem(a, []const u8, orig, line_raw[start..i]);
                        start = i + 1;
                    }
                }
            } else {
                var start: ?usize = null;
                var i: usize = 0;
                while (i <= line_raw.len) : (i += 1) {
                    const ws = i < line_raw.len and (line_raw[i] == ' ' or line_raw[i] == '\t');
                    if (!ws and start != null) {
                        orig = try appendItem(a, []const u8, orig, line_raw[start.?..i]);
                        start = null;
                    } else if (ws and start == null) {
                        start = i;
                    }
                }
            }
            var cells: []const []const u8 = &.{};
            for (vals, 0..) |v, i| {
                if (i < orig.len) {
                    const c = codec.coerceCell(a, orig[i], false);
                    if (query.valuesEqual(c, v)) {
                        cells = try appendItem(a, []const u8, cells, orig[i]);
                        continue;
                    }
                }
                cells = try appendItem(a, []const u8, cells, codec.cellText(a, v));
            }
            var b = Arena.Buf{};
            for (cells, 0..) |c, i| {
                if (i > 0) b.appendByte(a, d) catch return error.OutOfMemory;
                b.append(a, c) catch return error.OutOfMemory;
            }
            const new_line = b.slice();
            for (members, 0..) |m, i| {
                if (codec.eql(m.key, "$0")) {
                    const grown = try allocSlice(a, json.Member, members.len);
                    @memcpy(grown, members);
                    grown[i].val = .{ .str = new_line };
                    doc.* = .{ .obj = grown };
                    return;
                }
            }
        },
        else => {},
    }
}

// --------------------------------------------------------------------------
// Insert / update / delete
// --------------------------------------------------------------------------

const MemberList = struct {
    items: []json.Member = &.{},
    fn put(self: *MemberList, a: *Arena, key: []const u8, val: Val) WError!void {
        self.items = try appendItem(a, json.Member, self.items, .{ .key = key, .val = val });
    }
};

fn project(a: *Arena, doc: Val, sel: ?exec.Select) Val {
    if (sel) |s| return exec.applySelect(a, doc, s);
    return doc;
}

pub fn insertOp(
    a: *Arena,
    la: *Arena,
    t: Target,
    o: Opts,
    doc_val: Val,
    sel: ?exec.Select,
) WError!Val {
    var docs: []Val = &.{};
    switch (doc_val) {
        .arr => |items| {
            for (items) |item| {
                if (item != .obj) return reject("insert documents must be JSON objects");
                docs = try appendItem(a, Val, docs, item);
            }
        },
        .obj => docs = try appendItem(a, Val, docs, doc_val),
        else => return reject("insert documents must be JSON objects"),
    }
    if (docs.len == 0) return reject("insert requires a document or an array of documents");

    const r = try resolve(a, t, o);
    var probe_header: ?[]const []const u8 = null;
    if (r.path) |p| {
        if (r.exists) probe_header = try headerOf(a, la, p, r.fmt, o);
    }
    for (docs) |*d| try ensureId(a, r.fmt, probe_header, o, d);

    var ids: []Val = &.{};
    for (docs) |d| ids = try appendItem(a, Val, ids, query.getPath(d, "_id") orelse @as(Val, .{ .null = {} }));

    var env = MemberList{};
    try env.put(a, "insertedCount", .{ .int = @intCast(docs.len) });
    try env.put(a, "insertedIds", .{ .arr = ids });
    if (o.returning) {
        var arr: []Val = &.{};
        for (docs) |d| arr = try appendItem(a, Val, arr, project(a, d, sel));
        try env.put(a, "documents", .{ .arr = arr });
    }
    if (o.dry_run) {
        try env.put(a, "dryRun", .{ .boolean = true });
        return .{ .obj = env.items };
    }

    if (try tryAppend(a, la, r, t, docs, o)) return .{ .obj = env.items };

    const loaded = try load(a, la, t, o);
    for (docs) |*d| try ensureId(a, loaded.fmt, loaded.header, o, d);
    var all: []Val = loaded.docs;
    for (docs) |d| all = try appendItem(a, Val, all, d);
    try persist(a, t, loaded.path, all, loaded.header, loaded.fmt, o);
    return .{ .obj = env.items };
}

/// Append fast path; false = caller must do load-modify-save.
fn tryAppend(a: *Arena, la: *Arena, r: Resolved, t: Target, docs: []const Val, o: Opts) WError!bool {
    if (o.dry_run) return false;
    const p = r.path orelse return false;
    if (!codec.isFlat(r.fmt)) return false;
    const exists_nonempty = r.exists and sys.file_size(p) > 0;
    switch (t) {
        .db => |d| codec.createDirAll(d.dir) catch return error.Io,
        else => {},
    }
    const wo = codec.WriteOpts{ .delimiter = o.delim, .header = !o.no_header };
    const existing_header = if (exists_nonempty) try headerOf(a, la, p, r.fmt, o) else null;
    var payload: []const u8 = if (exists_nonempty)
        codec.encodeAppend(a, docs, r.fmt, existing_header orelse &.{}, wo)
    else
        codec.encode(a, docs, r.fmt, existing_header orelse &.{}, wo);
    if (exists_nonempty and sys.tail_byte(p) != '\n') {
        if (r.fmt == .ndjson and !lastRecordParses(a, p)) return false;
        var b = Arena.Buf{};
        b.appendByte(a, '\n') catch return error.OutOfMemory;
        b.append(a, payload) catch return error.OutOfMemory;
        payload = b.slice();
    }
    codec.appendFile(p, payload) catch return error.Io;
    return true;
}

fn lastRecordParses(a: *Arena, path: []const u8) bool {
    const data = codec.readFile(a, path) catch return true;
    var start: usize = 0;
    var i: usize = data.len;
    while (i > 0) {
        i -= 1;
        if (data[i] == '\n') {
            start = i + 1;
            break;
        }
    }
    var seg = data[start..];
    while (seg.len > 0 and (seg[seg.len - 1] == '\r' or seg[seg.len - 1] == '\n')) seg = seg[0 .. seg.len - 1];
    if (seg.len == 0) return true;
    var scratch = Arena.init();
    _ = json.parse(&scratch, seg) catch return false;
    return true;
}

pub const UpdateRes = struct {
    matched: usize,
    modified: usize,
    upserted: usize,
    affected: []Val,
    dry: bool,
};

pub fn updateOp(
    a: *Arena,
    la: *Arena,
    t: Target,
    o: Opts,
    query_val: Val,
    update: ?Val,
    single: bool,
    sel: ?exec.Select,
) WError!UpdateRes {
    const upd = update orelse return reject("update requires an update document");
    const loaded = try load(a, la, t, o);
    var docs = loaded.docs;
    var matched: usize = 0;
    var modified: usize = 0;
    var affected: []Val = &.{};

    for (docs, 0..) |doc, i| {
        const is_match = query.matches(doc, query_val) catch return gmsg(&.{query.err_msg});
        if (!is_match) continue;
        matched += 1;
        if (single and matched > 1) {
            matched -= 1;
            break;
        }
        var next = doc;
        const changed = try applyUpdate(a, &next, upd);
        if (changed) {
            modified += 1;
            if (loaded.fmt == .txt) try syncTxtRow(a, &next, o.delim);
        }
        docs[i] = next;
        affected = try appendItem(a, Val, affected, project(a, next, sel));
    }

    var upserted: usize = 0;
    if (matched == 0 and o.upsert) {
        var new_doc = try buildUpsertDoc(a, query_val, upd);
        try ensureId(a, loaded.fmt, loaded.header, o, &new_doc);
        affected = try appendItem(a, Val, affected, project(a, new_doc, sel));
        docs = try appendItem(a, Val, docs, new_doc);
        upserted = 1;
    }

    try persist(a, t, loaded.path, docs, loaded.header, loaded.fmt, o);
    return .{ .matched = matched, .modified = modified, .upserted = upserted, .affected = affected, .dry = o.dry_run };
}

pub const DeleteRes = struct {
    deleted: usize,
    removed: []Val,
    dry: bool,
};

pub fn deleteOp(
    a: *Arena,
    la: *Arena,
    t: Target,
    o: Opts,
    query_val: Val,
    single: bool,
    sel: ?exec.Select,
) WError!DeleteRes {
    const empty = switch (query_val) {
        .null => true,
        .obj => |m| m.len == 0,
        else => false,
    };
    if (empty and !o.allow_delete_all) {
        return reject("refusing to delete with an empty query — pass --allow-delete-all to confirm");
    }
    const loaded = try load(a, la, t, o);
    var kept: []Val = &.{};
    var removed: []Val = &.{};
    for (loaded.docs) |doc| {
        const is_match = query.matches(doc, query_val) catch return gmsg(&.{query.err_msg});
        if (is_match and (!single or removed.len == 0)) {
            removed = try appendItem(a, Val, removed, project(a, doc, sel));
        } else {
            kept = try appendItem(a, Val, kept, doc);
        }
    }
    try persist(a, t, loaded.path, kept, loaded.header, loaded.fmt, o);
    return .{ .deleted = removed.len, .removed = removed, .dry = o.dry_run };
}

// --------------------------------------------------------------------------
// collections / drop
// --------------------------------------------------------------------------

var cb_names: []const []const u8 = &.{};
var cb_arena: *Arena = undefined;

fn nameCb(name: []const u8) bool {
    const ext = extOfPath(name) orelse return true;
    if (codec.fromExtension(ext) == null) return true;
    const base = name[0 .. name.len - ext.len - 1];
    if (base.len == 0) return true;
    if (base.len >= 4 and codec.eql(base[base.len - 4 ..], ".tmp")) return true;
    if (containsSub(base, ".tmp.")) return true;
    for (cb_names) |n| {
        if (codec.eql(n, base)) return true;
    }
    const grown = allocSlice(cb_arena, []const u8, cb_names.len + 1) catch return true;
    @memcpy(grown[0..cb_names.len], cb_names);
    grown[cb_names.len] = cb_arena.dupe(base) catch return true;
    cb_names = grown;
    return true;
}

fn containsSub(hay: []const u8, needle: []const u8) bool {
    if (needle.len == 0 or hay.len < needle.len) return false;
    var i: usize = 0;
    while (i + needle.len <= hay.len) : (i += 1) {
        var j: usize = 0;
        while (j < needle.len and hay[i + j] == needle[j]) j += 1;
        if (j == needle.len) return true;
    }
    return false;
}

fn strLt(x: []const u8, y: []const u8) bool {
    const n = @min(x.len, y.len);
    var i: usize = 0;
    while (i < n) : (i += 1) {
        if (x[i] != y[i]) return x[i] < y[i];
    }
    return x.len < y.len;
}

pub fn listCollections(a: *Arena, dir: []const u8) WError!Val {
    if (!sys.is_dir(dir)) {
        return gmsg(&.{ "database directory '", dir, "' does not exist" });
    }
    cb_names = &.{};
    cb_arena = a;
    _ = sys.list_dir(dir, nameCb);
    // insertion sort, byte order (Rust String Ord)
    var names = cb_names;
    var i: usize = 1;
    while (i < names.len) : (i += 1) {
        const key = names[i];
        var j: usize = i;
        while (j > 0 and strLt(key, names[j - 1])) : (j -= 1) {
            const g = allocSlice(a, []const u8, names.len) catch return error.OutOfMemory;
            @memcpy(g, names);
            g[j - 1] = key;
            g[j] = names[j - 1];
            names = g;
        }
    }
    var out: []Val = &.{};
    for (names) |n| out = try appendItem(a, Val, out, @as(Val, .{ .str = n }));
    return .{ .arr = out };
}

pub fn dropCollection(a: *Arena, dir: []const u8, coll: []const u8) WError!Val {
    const found = (try resolveExisting(a, dir, coll)) orelse {
        return gmsg(&.{ "collection '", coll, "' not found in '", dir, "'" });
    };
    if (sys.unlink(found) < 0) return error.Io;
    var env = MemberList{};
    try env.put(a, "dropped", .{ .boolean = true });
    return .{ .obj = env.items };
}
