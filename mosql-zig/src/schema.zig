//! `schema` — one pass over a file, memory proportional to fields not rows
//! (ported from schema.rs, M3): type per field, presence, min/max, distinct
//! string values (capped at 25), sample.

const json = @import("json.zig");
const Val = json.Val;
const codec = @import("codec.zig");
const exec = @import("exec.zig");
const store = @import("store.zig");
const mem = @import("mem.zig");
const Arena = mem.Arena;

pub const DEFAULT_SAMPLE: usize = 20_000;
const MAX_DISTINCT: usize = 25;

pub var err_msg: []const u8 = "";
pub const SError = error{ Msg, OutOfMemory };

fn fail(msg: []const u8) SError {
    err_msg = msg;
    return error.Msg;
}

fn allocSlice(a: *Arena, comptime T: type, n: usize) SError![]T {
    const bytes = a.alloc(@sizeOf(T) * n) catch return error.OutOfMemory;
    return @as([*]T, @ptrCast(@alignCast(bytes.ptr)))[0..n];
}

fn appendItem(a: *Arena, comptime T: type, list: []const T, item: T) SError![]T {
    const grown = try allocSlice(a, T, list.len + 1);
    @memcpy(grown[0..list.len], list);
    grown[list.len] = item;
    return grown;
}

const Field = struct {
    seen: u64 = 0,
    present: u64 = 0,
    // type counts: null,bool,number,string,array,object
    t_null: u64 = 0,
    t_bool: u64 = 0,
    t_number: u64 = 0,
    t_string: u64 = 0,
    t_array: u64 = 0,
    t_object: u64 = 0,
    distinct: []const []const u8 = &.{},
    distinct_overflow: bool = false,
    min: ?f64 = null,
    max: ?f64 = null,
    sample: ?[]const u8 = null,

    fn typeCount(self: *const Field, name: []const u8) u64 {
        if (codec.eql(name, "null")) return self.t_null;
        if (codec.eql(name, "bool")) return self.t_bool;
        if (codec.eql(name, "number")) return self.t_number;
        if (codec.eql(name, "string")) return self.t_string;
        if (codec.eql(name, "array")) return self.t_array;
        if (codec.eql(name, "object")) return self.t_object;
        return 0;
    }

    fn typeLabel(self: *const Field, a: *Arena) []const u8 {
        var nonempty: usize = 0;
        var only: []const u8 = "";
        const names = [_][]const u8{ "null", "bool", "number", "string", "array", "object" };
        for (names) |n| {
            const c = self.typeCount(n);
            if (c > 0) {
                nonempty += 1;
                only = n;
            }
        }
        if (nonempty == 1) return only;
        if (nonempty == 0) return "null";
        // mixed(name:count,...) in a fixed order: rust BTreeMap → alphabetical
        var b = Arena.Buf{};
        b.append(a, "mixed(") catch return "mixed";
        const alpha = [_][]const u8{ "array", "bool", "null", "number", "object", "string" };
        var first = true;
        for (alpha) |n| {
            const c = self.typeCount(n);
            if (c == 0) continue;
            if (!first) b.appendByte(a, ',') catch return "mixed";
            first = false;
            b.append(a, n) catch return "mixed";
            b.append(a, ":") catch return "mixed";
            var tmp: [24]u8 = undefined;
            const num = mem.itoa(u64, c, &tmp);
            b.append(a, num) catch return "mixed";
        }
        b.appendByte(a, ')') catch return "mixed";
        return b.slice();
    }
};

fn short(a: *Arena, v: Val) []const u8 {
    switch (v) {
        .str => |s| {
            const cut = cutChars(s, 28);
            var b = Arena.Buf{};
            b.append(a, "\"") catch return "";
            b.append(a, cut) catch return "";
            if (cut.len < s.len) b.append(a, "\u{2026}") catch return "";
            b.append(a, "\"") catch return "";
            return b.slice();
        },
        .int => |i| {
            var b = Arena.Buf{};
            json.writeNumber(&b, a, @floatFromInt(i)) catch return "";
            return b.slice();
        },
        .float => |f| {
            var b = Arena.Buf{};
            json.writeNumber(&b, a, f.v) catch return "";
            return b.slice();
        },
        .boolean => |bo| return if (bo) "true" else "false",
        .null => return "null",
        .arr => |items| {
            var b = Arena.Buf{};
            b.append(a, "[") catch return "";
            var tmp: [24]u8 = undefined;
            b.append(a, mem.itoa(usize, items.len, &tmp)) catch return "";
            b.append(a, " items]") catch return "";
            return b.slice();
        },
        .obj => |m| {
            var b = Arena.Buf{};
            b.append(a, "{") catch return "";
            var tmp: [24]u8 = undefined;
            b.append(a, mem.itoa(usize, m.len, &tmp)) catch return "";
            b.append(a, " fields}") catch return "";
            return b.slice();
        },
    }
}

/// First `n` BYTES of `s` not splitting a UTF-8 sequence (rust chars().take).
fn cutChars(s: []const u8, n: usize) []const u8 {
    if (s.len <= n) return s;
    var end = n;
    while (end > 0 and (s[end] & 0xC0) == 0x80) end -= 1;
    return s[0..end];
}

fn formatNum(a: *Arena, n: f64) []const u8 {
    var b = Arena.Buf{};
    if (@abs(n) >= 1e15) {
        // scientific — reuse writeNumber's path (it picks scientific itself
        // for |n| >= 1e21; for 1e15..1e21 rust schema uses scientific too).
        json.writeNumber(&b, a, n) catch return "";
        return b.slice();
    }
    // fixed 2 decimals, trailing zeros trimmed — FmtBuf.fixed(n, 2)
    fixed2(&b, a, n) catch return "";
    return b.slice();
}

fn fixed2(b: *Arena.Buf, a: *Arena, x: f64) SError!void {
    // mirrors json.rs FmtBuf::fixed(x, 2)
    if (x < 0.0) b.appendByte(a, '-') catch return error.OutOfMemory;
    const abs = if (x < 0.0) -x else x;
    var int_part = @trunc(abs);
    const frac = abs - int_part;
    const scale: u64 = 100;
    var scaled: u64 = @intFromFloat(if (frac * 100.0 >= 0) @trunc(frac * 100.0 + 0.5) else 0);
    if (scaled >= scale) {
        scaled = 0;
        int_part += 1.0;
    }
    var tmp: [24]u8 = undefined;
    b.append(a, mem.itoa(u64, @intFromFloat(int_part), &tmp)) catch return error.OutOfMemory;
    if (scaled > 0) {
        b.appendByte(a, '.') catch return error.OutOfMemory;
        if (scaled < 10) b.appendByte(a, '0') catch return error.OutOfMemory;
        var t2: [8]u8 = undefined;
        b.append(a, mem.itoa(u64, scaled, &t2)) catch return error.OutOfMemory;
    }
}

fn observe(a: *Arena, f: *Field, v: Val) SError!void {
    f.seen += 1;
    if (v == .null) return;
    f.present += 1;
    switch (v) {
        .null => f.t_null += 1,
        .boolean => f.t_bool += 1,
        .int, .float => f.t_number += 1,
        .str => f.t_string += 1,
        .arr => f.t_array += 1,
        .obj => f.t_object += 1,
    }
    if (f.sample == null) f.sample = short(a, v);
    switch (v) {
        .int => |i| {
            const n: f64 = @floatFromInt(i);
            f.min = if (f.min) |m| @min(m, n) else n;
            f.max = if (f.max) |m| @max(m, n) else n;
        },
        .float => |fl| {
            f.min = if (f.min) |m| @min(m, fl.v) else fl.v;
            f.max = if (f.max) |m| @max(m, fl.v) else fl.v;
        },
        .str => |s| {
            if (!f.distinct_overflow) {
                for (f.distinct) |d| {
                    if (codec.eql(d, s)) return;
                }
                f.distinct = try appendItem(a, []const u8, f.distinct, s);
                if (f.distinct.len > MAX_DISTINCT) {
                    f.distinct_overflow = true;
                    f.distinct = &.{};
                }
            }
        },
        else => {},
    }
}

pub const Summary = struct {
    arena: *Arena,
    rows: u64,
    sampled: bool,
    fields: []const []const u8, // field names (ordered by presence desc)
    field_data: []const Field,

    pub fn toText(self: Summary) []const u8 {
        const a = self.arena;
        var b = Arena.Buf{};
        // "N rows[(sampled)]\n"
        var tmp: [24]u8 = undefined;
        b.append(a, mem.itoa(u64, self.rows, &tmp)) catch return "";
        b.append(a, if (self.rows == 1) " row" else " rows") catch return "";
        if (self.sampled) b.append(a, " (sampled)") catch return "";
        b.appendByte(a, '\n') catch return "";
        if (self.fields.len == 0) {
            b.append(a, "  (no object fields)\n") catch return "";
            return b.slice();
        }
        // width = max name len clamped [3,19]
        var width: usize = 3;
        for (self.fields) |n| {
            const l = countChars(n);
            if (l > width) width = l;
        }
        if (width > 19) width = 19;
        for (self.fields, 0..) |name, i| {
            const f = &self.field_data[i];
            const pct: f64 = if (self.rows == 0) 0 else @as(f64, @floatFromInt(f.seen)) * 100.0 / @as(f64, @floatFromInt(self.rows));
            var presence: []const u8 = undefined;
            var pbuf: [32]u8 = undefined;
            if (pct >= 99.95) {
                presence = "always";
            } else if (pct < 0.05 and f.seen > 0) {
                presence = "<0.1%";
            } else {
                var fb = Arena.Buf{};
                fixed0(&fb, a, pct) catch return "";
                fb.appendByte(a, '%') catch return "";
                presence = fb.slice();
            }
            _ = &pbuf;
            b.append(a, "  ") catch return "";
            pad(&b, a, name, width) catch return "";
            b.append(a, "  ") catch return "";
            pad(&b, a, f.typeLabel(a), 20) catch return "";
            b.append(a, "  ") catch return "";
            pad(&b, a, presence, 7) catch return "";
            b.append(a, "  ") catch return "";
            b.append(a, describe(a, f)) catch return "";
            b.appendByte(a, '\n') catch return "";
        }
        return b.slice();
    }

    pub fn toVal(self: Summary) Val {
        const a = self.arena;
        var list: []Val = &.{};
        for (self.fields, 0..) |name, i| {
            const f = &self.field_data[i];
            var m: []json.Member = &.{};
            m = appendItem(a, json.Member, m, .{ .key = "field", .val = .{ .str = name } }) catch continue;
            m = appendItem(a, json.Member, m, .{ .key = "type", .val = .{ .str = f.typeLabel(a) } }) catch continue;
            const pct: f64 = if (self.rows == 0) 0 else @as(f64, @floatFromInt(f.seen)) * 100.0 / @as(f64, @floatFromInt(self.rows));
            m = appendItem(a, json.Member, m, .{ .key = "percent", .val = .{ .float = .{ .v = pct, .raw = "" } } }) catch continue;
            if (f.min != null and f.max != null) {
                m = appendItem(a, json.Member, m, .{ .key = "min", .val = .{ .float = .{ .v = f.min.?, .raw = "" } } }) catch continue;
                m = appendItem(a, json.Member, m, .{ .key = "max", .val = .{ .float = .{ .v = f.max.?, .raw = "" } } }) catch continue;
            }
            if (f.distinct.len > 0) {
                var vals: []Val = &.{};
                for (f.distinct) |d| vals = appendItem(a, Val, vals, @as(Val, .{ .str = d })) catch continue;
                // sorted (rust sorts the Val::Str list)
                sortStrs(vals);
                m = appendItem(a, json.Member, m, .{ .key = "distinct", .val = .{ .arr = vals } }) catch continue;
            } else if (f.distinct_overflow) {
                var b = Arena.Buf{};
                b.append(a, ">25") catch continue;
                m = appendItem(a, json.Member, m, .{ .key = "distinct", .val = .{ .str = b.slice() } }) catch continue;
            }
            if (f.sample) |s| {
                m = appendItem(a, json.Member, m, .{ .key = "sample", .val = .{ .str = s } }) catch continue;
            }
            list = appendItem(a, Val, list, @as(Val, .{ .obj = m })) catch continue;
        }
        var top: []json.Member = &.{};
        top = appendItem(a, json.Member, top, .{ .key = "rows", .val = .{ .float = .{ .v = @floatFromInt(self.rows), .raw = "" } } }) catch return .{ .null = {} };
        top = appendItem(a, json.Member, top, .{ .key = "sampled", .val = .{ .boolean = self.sampled } }) catch return .{ .null = {} };
        top = appendItem(a, json.Member, top, .{ .key = "fields", .val = .{ .arr = list } }) catch return .{ .null = {} };
        return .{ .obj = top };
    }
};

fn sortStrs(vals: []Val) void {
    var i: usize = 1;
    while (i < vals.len) : (i += 1) {
        const key = vals[i];
        var j: usize = i;
        while (j > 0 and strLtVal(key, vals[j - 1])) : (j -= 1) {
            const t = vals[j - 1];
            vals[j - 1] = key;
            vals[j] = t;
        }
    }
}

fn strLtVal(x: Val, y: Val) bool {
    const xs = switch (x) {
        .str => |s| s,
        else => return false,
    };
    const ys = switch (y) {
        .str => |s| s,
        else => return true,
    };
    const n = @min(xs.len, ys.len);
    var i: usize = 0;
    while (i < n) : (i += 1) {
        if (xs[i] != ys[i]) return xs[i] < ys[i];
    }
    return xs.len < ys.len;
}

fn fixed0(b: *Arena.Buf, a: *Arena, x: f64) SError!void {
    if (x < 0.0) b.appendByte(a, '-') catch return error.OutOfMemory;
    const abs = if (x < 0.0) -x else x;
    var int_part = @trunc(abs);
    const frac = abs - int_part;
    var scaled: u64 = @intFromFloat(@trunc(frac * 10.0 + 0.5));
    if (scaled >= 10) {
        scaled = 0;
        int_part += 1.0;
    }
    var tmp: [24]u8 = undefined;
    b.append(a, mem.itoa(u64, @intFromFloat(int_part), &tmp)) catch return error.OutOfMemory;
}

fn pad(b: *Arena.Buf, a: *Arena, s: []const u8, width: usize) SError!void {
    b.append(a, s) catch return error.OutOfMemory;
    const n = countChars(s);
    var i: usize = n;
    while (i < width) : (i += 1) b.appendByte(a, ' ') catch return error.OutOfMemory;
}

fn countChars(s: []const u8) usize {
    var n: usize = 0;
    for (s) |c| {
        if (c & 0xC0 != 0x80) n += 1;
    }
    return n;
}

fn describe(a: *Arena, f: *const Field) []const u8 {
    if (f.present == 0) return "all null";
    if (f.min != null and f.max != null) {
        var b = Arena.Buf{};
        b.append(a, formatNum(a, f.min.?)) catch return "";
        b.append(a, " \u{2026} ") catch return "";
        b.append(a, formatNum(a, f.max.?)) catch return "";
        return b.slice();
    }
    if (f.distinct_overflow) {
        var b = Arena.Buf{};
        b.append(a, ">25 distinct") catch return "";
        return b.slice();
    }
    if (f.distinct.len > 0) {
        // sorted, quoted (20-char ellipsis), joined " | "
        var sorted: []const []const u8 = f.distinct;
        // insertion sort
        var i: usize = 1;
        while (i < sorted.len) : (i += 1) {
            const key = sorted[i];
            var j: usize = i;
            while (j > 0 and strLt(key, sorted[j - 1])) : (j -= 1) {
                const t = sorted[j - 1];
                const g = allocSlice(a, []const u8, sorted.len) catch return "";
                @memcpy(g, sorted);
                g[j - 1] = key;
                g[j] = t;
                sorted = g;
            }
        }
        var b = Arena.Buf{};
        for (sorted, 0..) |s, k| {
            if (k > 0) b.append(a, " | ") catch return "";
            const cut = cutChars(s, 20);
            b.append(a, "\"") catch return "";
            b.append(a, cut) catch return "";
            if (cut.len < s.len) b.append(a, "\u{2026}") catch return "";
            b.append(a, "\"") catch return "";
        }
        return b.slice();
    }
    return f.sample orelse "";
}

fn strLt(x: []const u8, y: []const u8) bool {
    const n = @min(x.len, y.len);
    var i: usize = 0;
    while (i < n) : (i += 1) {
        if (x[i] != y[i]) return x[i] < y[i];
    }
    return x.len < y.len;
}

/// Read `path` and summarise it; `sample` caps the rows visited.
pub fn ofFile(a: *Arena, la: *Arena, path: []const u8, fmt: codec.Format, ropts: codec.ReadOpts, sample: usize) SError!Summary {
    // Stream via exec's .all scan with an early-exit limit (find-style).
    const opts = exec.Options{ .limit = @intCast(sample) };
    const scan = exec.ScanOpts{ .fmt = fmt, .ropts = ropts };
    const outcome = exec.run(a, la, path, .find, @as(Val, .{ .null = {} }), opts, scan) catch |e| switch (e) {
        error.Io => return fail("cannot open file"),
        error.Corrupt => return fail("invalid JSON record (not the final line)"),
        error.BadQuery => return fail("bad query"),
        error.OutOfMemory => return error.OutOfMemory,
    };
    const docs = switch (outcome.data) {
        .arr => |d| d,
        else => return fail("cannot open file"),
    };

    var names: []const []const u8 = &.{};
    var data: []Field = &.{};
    for (docs) |doc| {
        if (doc != .obj) continue;
        for (doc.obj) |m| {
            var slot: ?usize = null;
            for (names, 0..) |n, i| {
                if (codec.eql(n, m.key)) {
                    slot = i;
                    break;
                }
            }
            const idx = slot orelse blk: {
                names = appendItem(a, []const u8, names, m.key) catch return error.OutOfMemory;
                data = appendItem(a, Field, data, .{}) catch return error.OutOfMemory;
                break :blk names.len - 1;
            };
            try observe(a, &data[idx], m.val);
        }
    }

    // Sort fields by presence desc, stable (first-seen for ties) — rust
    // sort_by is stable.
    var order: []usize = allocSlice(a, usize, names.len) catch return error.OutOfMemory;
    for (order, 0..) |*o, i| o.* = i;
    var i: usize = 1;
    while (i < order.len) : (i += 1) {
        const key = order[i];
        var j: usize = i;
        while (j > 0 and data[order[j - 1]].present < data[key].present) : (j -= 1) {
            const t = order[j - 1];
            order[j - 1] = key;
            order[j] = t;
        }
    }
    var onames: []const []const u8 = &.{};
    var odata: []Field = &.{};
    for (order) |oi| {
        onames = appendItem(a, []const u8, onames, names[oi]) catch return error.OutOfMemory;
        odata = appendItem(a, Field, odata, data[oi]) catch return error.OutOfMemory;
    }

    return .{
        .arena = a,
        .rows = docs.len,
        .sampled = docs.len >= sample,
        .fields = onames,
        .field_data = odata,
    };
}
