//! Aggregation pipeline — ported from engine.rs (M3): expression evaluator
//! (`eval_value`), projection (`project`), stages `$match $project
//! $addFields|$set $unset $group $sort $skip $limit $unwind $count $lookup`
//! and the `$sum $avg $min $max $count $first $last $push $addToSet`
//! accumulators.

const json = @import("json.zig");
const Val = json.Val;
const query = @import("query.zig");
const store = @import("store.zig");
const codec = @import("codec.zig");
const mem = @import("mem.zig");
const Arena = mem.Arena;

pub var err_msg: []const u8 = "";
pub const AError = error{ Msg, OutOfMemory };

fn fail(msg: []const u8) AError {
    err_msg = msg;
    return error.Msg;
}

/// Map store.WError into this module's error set (carrying its message).
fn sw(e: anyerror) AError {
    return switch (e) {
        error.OutOfMemory => error.OutOfMemory,
        else => {
            err_msg = store.why;
            return error.Msg;
        },
    };
}

fn gmsg(parts: []const []const u8) AError {
    var b = Arena.Buf{};
    for (parts) |p| b.append(gpa(), p) catch return error.OutOfMemory;
    err_msg = b.slice();
    return error.Msg;
}

var gpa_arena: Arena = undefined;
var gpa_ready = false;
fn gpa() *Arena {
    if (!gpa_ready) {
        gpa_arena = Arena.init();
        gpa_ready = true;
    }
    return &gpa_arena;
}

fn allocSlice(a: *Arena, comptime T: type, n: usize) AError![]T {
    const bytes = a.alloc(@sizeOf(T) * n) catch return error.OutOfMemory;
    return @as([*]T, @ptrCast(@alignCast(bytes.ptr)))[0..n];
}

fn appendItem(a: *Arena, comptime T: type, list: []const T, item: T) AError![]T {
    const grown = try allocSlice(a, T, list.len + 1);
    @memcpy(grown[0..list.len], list);
    grown[list.len] = item;
    return grown;
}

pub fn truthy(v: Val) bool {
    return switch (v) {
        .null => false,
        .boolean => |b| b,
        .int => |i| i != 0,
        .float => |f| f.v != 0.0 and f.v == f.v,
        .str => |s| s.len > 0,
        .arr => |a| a.len > 0,
        .obj => |m| m.len > 0,
    };
}

fn typeName(v: Val) []const u8 {
    return switch (v) {
        .null => "null",
        .boolean => "bool",
        .int, .float => "number",
        .str => "string",
        .arr => "array",
        .obj => "object",
    };
}

/// text_of: strings verbatim, numbers via write_number, bools lower, else
/// compact JSON.
pub fn textOf(a: *Arena, v: ?Val) []const u8 {
    const x = v orelse return "";
    switch (x) {
        .null => return "",
        .str => |s| return s,
        .boolean => |b| return if (b) "true" else "false",
        .int, .float => {
            var b = Arena.Buf{};
            json.writeNumber(&b, a, numAsF64(x)) catch return "";
            return b.slice();
        },
        else => {
            var b = Arena.Buf{};
            json.writeVal(&b, a, x) catch return "";
            return b.slice();
        },
    }
}

fn numAsF64(v: Val) f64 {
    return switch (v) {
        .int => |i| @floatFromInt(i),
        .float => |f| f.v,
        else => 0,
    };
}

// ---------------------------------------------------------------------------
// Expressions ($expr, $project, $group, $addFields)
// ---------------------------------------------------------------------------

fn firstArg(arg: Val) AError!Val {
    switch (arg) {
        .arr => |items| {
            if (items.len == 0) return fail("expression requires an argument");
            return items[0];
        },
        else => return arg,
    }
}

fn twoArgs(arg: Val) AError![2]Val {
    switch (arg) {
        .arr => |items| {
            if (items.len < 2) return fail("comparison requires two operands");
            return .{ items[0], items[1] };
        },
        else => return fail("comparison requires a two-element array"),
    }
}

fn argList(arg: Val, buf: []Val) []Val {
    switch (arg) {
        .arr => |items| return items,
        else => {
            buf[0] = arg;
            return buf[0..1];
        },
    }
}

/// Evaluate an aggregation expression against `doc`.
pub fn evalValue(a: *Arena, doc: Val, expr: Val) AError!Val {
    switch (expr) {
        .str => |s| {
            if (s.len >= 2 and s[0] == '$' and s[1] == '$') {
                return query.getPath(doc, s[1..]) orelse @as(Val, .{ .null = {} });
            }
            if (s.len > 0 and s[0] == '$') {
                return query.getPath(doc, s[1..]) orelse @as(Val, .{ .null = {} });
            }
            return expr;
        },
        .arr => |items| {
            var out: []Val = &.{};
            for (items) |item| out = try appendItem(a, Val, out, try evalValue(a, doc, item));
            return .{ .arr = out };
        },
        .obj => |members| {
            if (members.len == 0) return .{ .obj = &.{} };
            const key = members[0].key;
            if (key.len == 0 or key[0] != '$') {
                // Literal object: evaluate each field.
                var out: []json.Member = &.{};
                for (members) |m| out = try appendItem(a, json.Member, out, .{ .key = m.key, .val = try evalValue(a, doc, m.val) });
                return .{ .obj = out };
            }
            const arg = members[0].val;
            if (codec.eql(key, "$concat")) {
                var b = Arena.Buf{};
                var scratch: [8]Val = undefined;
                for (argList(arg, scratch[0..])) |item| {
                    const v = try evalValue(a, doc, item);
                    b.append(a, textOf(a, v)) catch return error.OutOfMemory;
                }
                return .{ .str = b.slice() };
            }
            if (codec.eql(key, "$toLower")) {
                const v = try evalValue(a, doc, try firstArg(arg));
                return .{ .str = lowerAscii(textOf(a, v)) };
            }
            if (codec.eql(key, "$toUpper")) {
                const v = try evalValue(a, doc, try firstArg(arg));
                return .{ .str = upperAscii(textOf(a, v)) };
            }
            if (codec.eql(key, "$add") or codec.eql(key, "$subtract") or codec.eql(key, "$multiply") or
                codec.eql(key, "$divide") or codec.eql(key, "$mod"))
            {
                var scratch: [16]Val = undefined;
                const list = argList(arg, scratch[0..]);
                var nums: [16]?f64 = undefined;
                for (list, 0..) |item, i| {
                    const v = try evalValue(a, doc, item);
                    nums[i] = switch (v) {
                        .int => |n| @floatFromInt(n),
                        .float => |f| f.v,
                        else => null,
                    };
                }
                if (codec.eql(key, "$add")) {
                    var acc: f64 = 0;
                    for (list, 0..) |_, i| acc += nums[i] orelse 0;
                    return .{ .float = .{ .v = acc, .raw = "" } };
                }
                if (codec.eql(key, "$subtract")) {
                    const x = nums[0] orelse 0;
                    const y = if (list.len > 1) (nums[1] orelse 0) else 0;
                    return .{ .float = .{ .v = x - y, .raw = "" } };
                }
                if (codec.eql(key, "$multiply")) {
                    var acc: f64 = 1;
                    for (list, 0..) |_, i| acc *= nums[i] orelse 0;
                    return .{ .float = .{ .v = acc, .raw = "" } };
                }
                const x = nums[0] orelse 0;
                const y = if (list.len > 1) (nums[1] orelse 0) else 0;
                if (y == 0) return .{ .null = {} };
                if (codec.eql(key, "$divide")) return .{ .float = .{ .v = x / y, .raw = "" } };
                return .{ .float = .{ .v = @mod(x, y), .raw = "" } };
            }
            if (codec.eql(key, "$cond")) {
                if (arg == .obj) {
                    var cond_v = false;
                    var then_v: Val = .{ .null = {} };
                    var else_v: Val = .{ .null = {} };
                    for (arg.obj) |f| {
                        if (codec.eql(f.key, "if")) cond_v = truthy(try evalValue(a, doc, f.val));
                        if (codec.eql(f.key, "then")) then_v = f.val;
                        if (codec.eql(f.key, "else")) else_v = f.val;
                    }
                    return if (cond_v) evalValue(a, doc, then_v) else evalValue(a, doc, else_v);
                }
                switch (arg) {
                    .arr => |list| {
                        if (list.len < 3) return fail("$cond requires [$cond, then, else]");
                        if (truthy(try evalValue(a, doc, list[0]))) return evalValue(a, doc, list[1]);
                        return evalValue(a, doc, list[2]);
                    },
                    else => return fail("$cond requires [$cond, then, else]"),
                }
            }
            if (codec.eql(key, "$ifNull")) {
                var scratch: [8]Val = undefined;
                const list = argList(arg, scratch[0..]);
                const v = try evalValue(a, doc, if (list.len > 0) list[0] else @as(Val, .{ .null = {} }));
                if (v == .null) {
                    return evalValue(a, doc, if (list.len > 1) list[1] else @as(Val, .{ .null = {} }));
                }
                return v;
            }
            if (codec.eql(key, "$size")) {
                const v = try evalValue(a, doc, try firstArg(arg));
                return switch (v) {
                    .arr => |items| .{ .int = @intCast(items.len) },
                    else => .{ .null = {} },
                };
            }
            if (codec.eql(key, "$literal")) return arg;
            if (codec.eql(key, "$eq") or codec.eql(key, "$ne") or codec.eql(key, "$gt") or
                codec.eql(key, "$gte") or codec.eql(key, "$lt") or codec.eql(key, "$lte"))
            {
                const pair = try twoArgs(arg);
                const l = try evalValue(a, doc, pair[0]);
                const r = try evalValue(a, doc, pair[1]);
                const eq = query.valuesEqual(l, r);
                const ord = query.compareValues(l, r);
                const res = if (codec.eql(key, "$eq"))
                    eq
                else if (codec.eql(key, "$ne"))
                    !eq
                else if (codec.eql(key, "$gt"))
                    ord > 0
                else if (codec.eql(key, "$gte"))
                    ord >= 0
                else if (codec.eql(key, "$lt"))
                    ord < 0
                else
                    ord <= 0;
                return .{ .boolean = res };
            }
            if (codec.eql(key, "$and") or codec.eql(key, "$or")) {
                var scratch: [16]Val = undefined;
                const list = argList(arg, scratch[0..]);
                var acc = codec.eql(key, "$and");
                for (list) |item| {
                    const v = truthy(try evalValue(a, doc, item));
                    if (codec.eql(key, "$and")) acc = acc and v else acc = acc or v;
                }
                return .{ .boolean = acc };
            }
            if (codec.eql(key, "$not")) {
                const v = try evalValue(a, doc, try firstArg(arg));
                return .{ .boolean = !truthy(v) };
            }
            return gmsg(&.{ "unsupported expression operator ", key });
        },
        else => return expr,
    }
}

/// eval_expr_cond (engine.rs): the boolean form used by `$expr`.
/// Two-arg form for query.zig (no caller arena): temps live in gpa().
pub fn evalExprCond(doc: Val, expr: Val) AError!bool {
    return evalExprCondA(gpa(), doc, expr);
}

fn evalExprCondA(a: *Arena, doc: Val, expr: Val) AError!bool {
    if (expr != .obj) return fail("$expr requires an object");
    if (expr.obj.len == 0) return fail("$expr requires an operator");
    const key = expr.obj[0].key;
    const arg = expr.obj[0].val;
    if (codec.eql(key, "$eq") or codec.eql(key, "$ne") or codec.eql(key, "$gt") or
        codec.eql(key, "$gte") or codec.eql(key, "$lt") or codec.eql(key, "$lte"))
    {
        const pair = try twoArgs(arg);
        const l = try evalValue(a, doc, pair[0]);
        const r = try evalValue(a, doc, pair[1]);
        const eq = query.valuesEqual(l, r);
        const ord = query.compareValues(l, r);
        return if (codec.eql(key, "$eq"))
            eq
        else if (codec.eql(key, "$ne"))
            !eq
        else if (codec.eql(key, "$gt"))
            ord > 0
        else if (codec.eql(key, "$gte"))
            ord >= 0
        else if (codec.eql(key, "$lt"))
            ord < 0
        else
            ord <= 0;
    }
    if (codec.eql(key, "$and") or codec.eql(key, "$or")) {
        switch (arg) {
            .arr => |items| {
                var acc = codec.eql(key, "$and");
                for (items) |item| {
                    const v = try evalExprCondA(a, doc, item);
                    if (codec.eql(key, "$and")) acc = acc and v else acc = acc or v;
                }
                return acc;
            },
            else => return gmsg(&.{ key, " requires an array" }),
        }
    }
    if (codec.eql(key, "$not")) return !(try evalExprCondA(a, doc, arg));
    return truthy(try evalValue(a, doc, expr));
}

fn lowerAscii(s: []const u8) []const u8 {
    // ASCII-only lowercasing (rust to_lowercase is unicode; our corpus is
    // ASCII — documented parity checkpoint for non-ASCII paths).
    var b = Arena.Buf{};
    for (s) |c| {
        const o = if (c >= 'A' and c <= 'Z') c + 32 else c;
        b.appendByte(gpa(), o) catch return s;
    }
    return b.slice();
}

fn upperAscii(s: []const u8) []const u8 {
    var b = Arena.Buf{};
    for (s) |c| {
        const o = if (c >= 'a' and c <= 'z') c - 32 else c;
        b.appendByte(gpa(), o) catch return s;
    }
    return b.slice();
}

// ---------------------------------------------------------------------------
// Projection
// ---------------------------------------------------------------------------

fn mergeInto(a: *Arena, dst: *[]json.Member, src: []const json.Member) AError!void {
    for (src) |sv| {
        var idx: ?usize = null;
        for (dst.*, 0..) |dm, i| {
            if (codec.eql(dm.key, sv.key)) {
                idx = i;
                break;
            }
        }
        if (idx) |i| {
            if (dst.*[i].val == .obj and sv.val == .obj) {
                var child = dst.*[i].val;
                try mergeInto(a, &child.obj, sv.val.obj);
                const grown = try allocSlice(a, json.Member, dst.*.len);
                @memcpy(grown, dst.*);
                grown[i].val = child;
                dst.* = grown;
            } else {
                const grown = try allocSlice(a, json.Member, dst.*.len);
                @memcpy(grown, dst.*);
                grown[i].val = sv.val;
                dst.* = grown;
            }
        } else {
            dst.* = try appendItem(a, json.Member, dst.*, sv);
        }
    }
}

/// Copy the value at dotted `path` into `out`, creating nested containers.
fn copyPathInto(a: *Arena, doc: Val, path: []const u8, out: *[]json.Member) AError!void {
    const found = query.getPath(doc, path) orelse return;
    if (!containsDot(path)) {
        var idx: ?usize = null;
        for (out.*, 0..) |m, i| {
            if (codec.eql(m.key, path)) {
                idx = i;
                break;
            }
        }
        if (idx) |i| {
            const grown = try allocSlice(a, json.Member, out.*.len);
            @memcpy(grown, out.*);
            grown[i].val = found;
            out.* = grown;
        } else {
            out.* = try appendItem(a, json.Member, out.*, .{ .key = path, .val = found });
        }
        return;
    }
    // Build {"a":{"b":{"c": value}}} then deep-merge into `out`.
    var nested = found;
    var it = SegIter{ .s = path };
    var segs: [32][]const u8 = undefined;
    var n: usize = 0;
    while (it.next()) |seg| {
        if (n < segs.len) {
            segs[n] = seg;
            n += 1;
        }
    }
    var i: usize = n;
    while (i > 0) {
        i -= 1;
        var wrapper: []json.Member = &.{};
        wrapper = try appendItem(a, json.Member, wrapper, .{ .key = segs[i], .val = nested });
        nested = .{ .obj = wrapper };
    }
    if (nested == .obj) try mergeInto(a, out, nested.obj);
}

const SegIter = struct {
    s: []const u8,
    pos: usize = 0,
    fn next(self: *SegIter) ?[]const u8 {
        if (self.pos >= self.s.len) return null;
        var i = self.pos;
        while (i < self.s.len and self.s[i] != '.') i += 1;
        const seg = self.s[self.pos..i];
        self.pos = i + 1;
        return seg;
    }
};

fn containsDot(s: []const u8) bool {
    for (s) |c| {
        if (c == '.') return true;
    }
    return false;
}

/// `project` (engine.rs): object/array/comma-string specs, inclusion,
/// exclusion, computed fields, `_id` handling, dotted keeps structure.
pub fn project(a: *Arena, doc: Val, projection: Val) AError!Val {
    switch (projection) {
        .null => return doc,
        .str => |s| {
            var m: []json.Member = &.{};
            var start: usize = 0;
            while (start <= s.len) {
                var end = start;
                while (end < s.len and s[end] != ',') end += 1;
                const part = trim(s[start..end]);
                if (part.len > 0) m = try appendItem(a, json.Member, m, .{ .key = part, .val = .{ .int = 1 } });
                if (end >= s.len) break;
                start = end + 1;
            }
            return project(a, doc, .{ .obj = m });
        },
        .arr => |list| {
            var out: []json.Member = &.{};
            for (list) |item| {
                const spec: Val = switch (item) {
                    .str => |name| blk: {
                        var m: []json.Member = &.{};
                        m = try appendItem(a, json.Member, m, .{ .key = name, .val = .{ .int = 1 } });
                        break :blk .{ .obj = m };
                    },
                    .obj => item,
                    else => continue,
                };
                const part = try project(a, doc, spec);
                if (part == .obj) try mergeInto(a, &out, part.obj);
            }
            // Re-insert in requested order.
            var ordered: []json.Member = &.{};
            for (list) |item| {
                switch (item) {
                    .str => |name| {
                        for (out) |m| {
                            if (codec.eql(m.key, name)) ordered = try appendItem(a, json.Member, ordered, m);
                        }
                    },
                    .obj => |om| {
                        for (om) |ok| {
                            for (out) |m| {
                                if (codec.eql(m.key, ok.key)) ordered = try appendItem(a, json.Member, ordered, m);
                            }
                        }
                    },
                    else => {},
                }
            }
            for (out) |m| {
                var seen = false;
                for (ordered) |om| {
                    if (codec.eql(om.key, m.key)) {
                        seen = true;
                        break;
                    }
                }
                if (!seen) ordered = try appendItem(a, json.Member, ordered, m);
            }
            return .{ .obj = ordered };
        },
        .obj => |spec| {
            if (spec.len == 0) return doc;
            var has_computed = false;
            for (spec) |m| {
                switch (m.val) {
                    .int, .float, .boolean => {},
                    else => has_computed = true,
                }
            }
            var include_id = true;
            for (spec) |m| {
                if (codec.eql(m.key, "_id") and !truthy(m.val)) include_id = false;
            }
            var has_inclusion = false;
            for (spec) |m| {
                if (codec.eql(m.key, "_id")) continue;
                const inc = switch (m.val) {
                    .int => |n| n != 0,
                    .float => |f| f.v != 0,
                    .boolean => |b| b,
                    else => false,
                };
                if (inc) has_inclusion = true;
            }
            if (!has_inclusion and !has_computed) {
                // Pure exclusion.
                var out = doc;
                for (spec) |m| {
                    if (!truthy(m.val)) {
                        _ = store.unsetPath(a, &out, m.key) catch |e| return sw(e);
                    }
                }
                return out;
            }
            var out: []json.Member = &.{};
            if (include_id) {
                if (query.getPath(doc, "_id")) |id| out = try appendItem(a, json.Member, out, .{ .key = "_id", .val = id });
            }
            for (spec) |m| {
                if (codec.eql(m.key, "_id")) continue;
                switch (m.val) {
                    .int => |n| {
                        if (n != 0) try copyPathInto(a, doc, m.key, &out);
                    },
                    .boolean => |b| {
                        if (b) try copyPathInto(a, doc, m.key, &out);
                    },
                    .float => |f| {
                        if (f.v != 0) try copyPathInto(a, doc, m.key, &out);
                    },
                    else => {
                        const computed = try evalValue(a, doc, m.val);
                        out = try appendItem(a, json.Member, out, .{ .key = m.key, .val = computed });
                    },
                }
            }
            return .{ .obj = out };
        },
        else => return fail("projection must be an object, array or comma list"),
    }
}

fn trim(s: []const u8) []const u8 {
    var x: usize = 0;
    var y: usize = s.len;
    while (x < y and (s[x] == ' ' or s[x] == '\t' or s[x] == '\n' or s[x] == '\r')) x += 1;
    while (y > x and (s[y - 1] == ' ' or s[y - 1] == '\t' or s[y - 1] == '\n' or s[y - 1] == '\r')) y -= 1;
    return s[x..y];
}

// ---------------------------------------------------------------------------
// Group index: serialized-key hash → group slot
// ---------------------------------------------------------------------------

const GroupIndex = struct {
    slots: []i64, // -1 empty, else group slot
    keys: [][]const u8,
    mask: usize,
    len: usize = 0,

    fn init(a: *Arena, cap_hint: usize) AError!GroupIndex {
        var cap: usize = 16;
        while (cap < cap_hint * 2 + 16) cap *= 2;
        const slots = try allocSlice(a, i64, cap);
        for (slots) |*s| s.* = -1;
        const keys = try allocSlice(a, []const u8, cap);
        for (keys) |*k| k.* = "";
        return .{ .slots = slots, .keys = keys, .mask = cap - 1 };
    }

    fn getOrPut(self: *GroupIndex, key: []const u8) AError!i64 {
        _ = gpa();
        const h = fnv1a(key);
        var i = h & self.mask;
        while (true) : (i = (i + 1) & self.mask) {
            if (self.slots[i] == -1) {
                self.slots[i] = @intCast(self.len);
                self.keys[i] = key;
                self.len += 1;
                return self.slots[i];
            }
            if (codec.eql(self.keys[i], key)) return self.slots[i];
        }
    }
};

fn fnv1a(s: []const u8) usize {
    var h: usize = 0xcbf29ce484222325;
    for (s) |c| {
        h ^= c;
        h *%= 0x100000001b3;
    }
    return h;
}

fn serializeKey(a: *Arena, v: Val) AError![]const u8 {
    var b = Arena.Buf{};
    json.writeVal(&b, a, v) catch return error.OutOfMemory;
    return b.slice();
}

// ---------------------------------------------------------------------------
// Accumulators
// ---------------------------------------------------------------------------

const AccState = struct {
    name: []const u8,
    op: []const u8,
    arg: Val,

    fn init(name: []const u8, acc: Val) AError!AccState {
        if (acc != .obj or acc.obj.len == 0) {
            if (acc == .obj) return gmsg(&.{ "accumulator '", name, "' is empty" });
            return gmsg(&.{ "accumulator '", name, "' must be an object" });
        }
        const op = acc.obj[0].key;
        if (!(codec.eql(op, "$sum") or codec.eql(op, "$avg") or codec.eql(op, "$min") or codec.eql(op, "$max") or
            codec.eql(op, "$count") or codec.eql(op, "$first") or codec.eql(op, "$last") or
            codec.eql(op, "$push") or codec.eql(op, "$addToSet")))
        {
            return gmsg(&.{ "unsupported accumulator ", op });
        }
        return .{ .name = name, .op = op, .arg = acc.obj[0].val };
    }

    fn initial(self: AccState) Val {
        if (codec.eql(self.op, "$sum")) return .{ .float = .{ .v = 0, .raw = "" } };
        if (codec.eql(self.op, "$avg")) {
            var m: []json.Member = &.{};
            m = appendItem(gpa(), json.Member, m, .{ .key = "sum", .val = .{ .float = .{ .v = 0, .raw = "" } } }) catch return .{ .null = {} };
            m = appendItem(gpa(), json.Member, m, .{ .key = "count", .val = .{ .int = 0 } }) catch return .{ .null = {} };
            return .{ .obj = m };
        }
        if (codec.eql(self.op, "$count")) return .{ .int = 0 };
        if (codec.eql(self.op, "$push") or codec.eql(self.op, "$addToSet")) return .{ .arr = &.{} };
        return .{ .null = {} };
    }

    fn fold(self: AccState, a: *Arena, state: *Val, doc: Val) AError!void {
        if (codec.eql(self.op, "$sum")) {
            const v = try evalValue(a, doc, self.arg);
            const n: f64 = switch (v) {
                .int => |i| @floatFromInt(i),
                .float => |f| f.v,
                else => 0,
            };
            const cur: f64 = switch (state.*) {
                .int => |i| @floatFromInt(i),
                .float => |f| f.v,
                else => 0,
            };
            state.* = .{ .float = .{ .v = cur + n, .raw = "" } };
            return;
        }
        if (codec.eql(self.op, "$avg")) {
            const v = try evalValue(a, doc, self.arg);
            const n: ?f64 = switch (v) {
                .int => |i| @floatFromInt(i),
                .float => |f| f.v,
                else => null,
            };
            if (n) |nn| {
                var sum: f64 = 0;
                var cnt: i64 = 0;
                if (state.* == .obj) {
                    for (state.*.obj) |m| {
                        if (codec.eql(m.key, "sum")) sum = numAsF64(m.val);
                        if (codec.eql(m.key, "count")) cnt = switch (m.val) {
                            .int => |i| i,
                            else => 0,
                        };
                    }
                }
                var m: []json.Member = &.{};
                m = try appendItem(a, json.Member, m, .{ .key = "sum", .val = .{ .float = .{ .v = sum + nn, .raw = "" } } });
                m = try appendItem(a, json.Member, m, .{ .key = "count", .val = .{ .int = cnt + 1 } });
                state.* = .{ .obj = m };
            }
            return;
        }
        if (codec.eql(self.op, "$min") or codec.eql(self.op, "$max")) {
            const v = try evalValue(a, doc, self.arg);
            if (v == .null) return;
            var replace = false;
            switch (state.*) {
                .null => replace = true,
                else => {
                    const ord = query.compareValues(v, state.*);
                    replace = if (codec.eql(self.op, "$min")) ord < 0 else ord > 0;
                },
            }
            if (replace) state.* = v;
            return;
        }
        if (codec.eql(self.op, "$count")) {
            const cur = switch (state.*) {
                .int => |i| i,
                else => 0,
            };
            state.* = .{ .int = cur + 1 };
            return;
        }
        if (codec.eql(self.op, "$first")) {
            if (state.* == .null) state.* = try evalValue(a, doc, self.arg);
            return;
        }
        if (codec.eql(self.op, "$last")) {
            state.* = try evalValue(a, doc, self.arg);
            return;
        }
        if (codec.eql(self.op, "$push")) {
            const v = try evalValue(a, doc, self.arg);
            if (state.* == .arr) state.* = .{ .arr = try appendItem(a, Val, state.*.arr, v) };
            return;
        }
        if (codec.eql(self.op, "$addToSet")) {
            const v = try evalValue(a, doc, self.arg);
            if (state.* == .arr) {
                for (state.*.arr) |x| {
                    if (query.valuesEqual(x, v)) return;
                }
                state.* = .{ .arr = try appendItem(a, Val, state.*.arr, v) };
            }
            return;
        }
    }

    fn finish(self: AccState, state: Val) Val {
        if (codec.eql(self.op, "$avg")) {
            var sum: f64 = 0;
            var cnt: i64 = 0;
            if (state == .obj) {
                for (state.obj) |m| {
                    if (codec.eql(m.key, "sum")) sum = numAsF64(m.val);
                    if (codec.eql(m.key, "count")) cnt = switch (m.val) {
                        .int => |i| i,
                        else => 0,
                    };
                }
            }
            if (cnt == 0) return .{ .null = {} };
            return .{ .float = .{ .v = sum / @as(f64, @floatFromInt(cnt)), .raw = "" } };
        }
        return state;
    }
};

// ---------------------------------------------------------------------------
// Stages
// ---------------------------------------------------------------------------

fn groupStage(a: *Arena, docs: []const Val, spec: Val) AError![]Val {
    if (spec != .obj) return fail("$group requires an object");
    var id_expr: ?Val = null;
    for (spec.obj) |m| {
        if (codec.eql(m.key, "_id")) id_expr = m.val;
    }
    const id_e = id_expr orelse return fail("$group requires an _id");

    var states: []AccState = &.{};
    for (spec.obj) |m| {
        if (codec.eql(m.key, "_id")) continue;
        states = try appendItem(a, AccState, states, try AccState.init(m.key, m.val));
    }

    var group_keys: []Val = &.{};
    var group_rows: [][]Val = &.{};
    var index = try GroupIndex.init(a, docs.len / 4 + 8);

    for (docs) |doc| {
        const key = try evalValue(a, doc, id_e);
        const key_s = try serializeKey(a, key);
        const slot_i = try index.getOrPut(key_s);
        const slot: usize = @intCast(slot_i);
        if (slot >= group_keys.len) {
            group_keys = try appendItem(a, Val, group_keys, key);
            var row: []Val = &.{};
            for (states) |st| row = try appendItem(a, Val, row, st.initial());
            group_rows = try appendItem(a, []Val, group_rows, row);
        }
        var row = group_rows[slot];
        for (states, 0..) |st, i| {
            var cell = row[i];
            try st.fold(a, &cell, doc);
            row[i] = cell;
        }
        group_rows[slot] = row;
    }

    var out: []Val = &.{};
    for (group_keys, 0..) |key, gi| {
        var m: []json.Member = &.{};
        m = try appendItem(a, json.Member, m, .{ .key = "_id", .val = key });
        for (states, 0..) |st, i| {
            m = try appendItem(a, json.Member, m, .{ .key = st.name, .val = st.finish(group_rows[gi][i]) });
        }
        out = try appendItem(a, Val, out, .{ .obj = m });
    }
    return out;
}

fn unwindStage(a: *Arena, docs: []const Val, arg: Val) AError![]Val {
    var path: []const u8 = "";
    var preserve = false;
    var index_field: ?[]const u8 = null;
    switch (arg) {
        .str => |s| path = if (s.len > 0 and s[0] == '$') s[1..] else s,
        .obj => |m| {
            var got_path = false;
            for (m) |f| {
                if (codec.eql(f.key, "path")) {
                    switch (f.val) {
                        .str => |ps| {
                            path = if (ps.len > 0 and ps[0] == '$') ps[1..] else ps;
                            got_path = true;
                        },
                        else => return fail("$unwind requires {path: \"$field\"}"),
                    }
                } else if (codec.eql(f.key, "preserveNullAndEmptyArrays")) {
                    preserve = truthy(f.val);
                } else if (codec.eql(f.key, "includeArrayIndex")) {
                    switch (f.val) {
                        .str => |ix| index_field = ix,
                        else => {},
                    }
                }
            }
            if (!got_path) return fail("$unwind requires {path: \"$field\"}");
        },
        else => return fail("$unwind requires a field name"),
    }
    var out: []Val = &.{};
    for (docs) |doc| {
        const cur = query.getPath(doc, path);
        if (cur == null) {
            // Missing field: drop, or keep with null when preserving.
            if (preserve) {
                var next = doc;
                store.setPath(a, &next, path, .{ .null = {} }) catch |e| return sw(e);
                out = try appendItem(a, Val, out, next);
            }
            continue;
        }
        switch (cur.?) {
            .arr => |items| {
                if (items.len > 0) {
                    for (items, 0..) |item, i| {
                        var next = doc;
                        store.setPath(a, &next, path, item) catch |e| return sw(e);
                        if (index_field) |f| store.setPath(a, &next, f, .{ .int = @intCast(i) }) catch |e| return sw(e);
                        out = try appendItem(a, Val, out, next);
                    }
                } else if (preserve) {
                    var next = doc;
                    store.setPath(a, &next, path, .{ .null = {} }) catch |e| return sw(e);
                    out = try appendItem(a, Val, out, next);
                }
            },
            else => out = try appendItem(a, Val, out, doc),
        }
    }
    return out;
}

fn lookupJoin(a: *Arena, la: *Arena, dir: ?[]const u8, collection: []const u8, ropts: codec.ReadOpts) AError![]Val {
    const d = dir orelse return fail("$lookup needs --db <dir> to find the `from` collection");
    const found = (store.resolveExistingPub(a, d, collection) catch |e| return sw(e)) orelse
        return gmsg(&.{ "$lookup: collection '", collection, "' not found in '", d, "'" });
    const loaded = store.loadFile(a, la, found, ropts) catch return gmsg(&.{ "$lookup: cannot read '", collection, "'" });
    return loaded;
}

/// Execute an aggregation pipeline. `dir` (when the target is `--db`)
/// resolves `$lookup.from` collections.
pub fn aggregate(
    a: *Arena,
    la: *Arena,
    docs: []const Val,
    pipeline: Val,
    dir: ?[]const u8,
    ropts: codec.ReadOpts,
) AError![]Val {
    const stages = switch (pipeline) {
        .arr => |s| s,
        else => return fail("pipeline must be a JSON array"),
    };
    var current: []Val = try allocSlice(a, Val, docs.len);
    @memcpy(current, docs);
    for (stages) |stage| {
        if (stage != .obj) return fail("each pipeline stage must be an object");
        if (stage.obj.len == 0) return fail("empty pipeline stage");
        const op = stage.obj[0].key;
        const arg = stage.obj[0].val;
        if (codec.eql(op, "$match")) {
            var out: []Val = &.{};
            for (current) |doc| {
                const ok = query.matches(doc, arg) catch return gmsg(&.{query.err_msg});
                if (ok) out = try appendItem(a, Val, out, doc);
            }
            current = out;
        } else if (codec.eql(op, "$project")) {
            var out: []Val = &.{};
            for (current) |doc| out = try appendItem(a, Val, out, try project(a, doc, arg));
            current = out;
        } else if (codec.eql(op, "$addFields") or codec.eql(op, "$set")) {
            if (arg != .obj) return gmsg(&.{ op, " requires an object" });
            var out: []Val = &.{};
            for (current) |doc| {
                var next = doc;
                for (arg.obj) |f| {
                    const v = try evalValue(a, doc, f.val);
                    store.setPath(a, &next, f.key, v) catch |e| return sw(e);
                }
                out = try appendItem(a, Val, out, next);
            }
            current = out;
        } else if (codec.eql(op, "$unset")) {
            var names: []const []const u8 = &.{};
            switch (arg) {
                .arr => |list| {
                    for (list) |v| {
                        switch (v) {
                            .str => |s| names = try appendItem(a, []const u8, names, s),
                            else => {},
                        }
                    }
                },
                .str => |s| names = try appendItem(a, []const u8, names, s),
                else => return fail("$unset requires a field name or array"),
            }
            var out: []Val = &.{};
            for (current) |doc| {
                var next = doc;
                for (names) |n| _ = store.unsetPath(a, &next, n) catch |e| return sw(e);
                out = try appendItem(a, Val, out, next);
            }
            current = out;
        } else if (codec.eql(op, "$group")) {
            current = try groupStage(a, current, arg);
        } else if (codec.eql(op, "$sort")) {
            const keys = query.parseSort(a, arg) catch return gmsg(&.{query.err_msg});
            const scratch = try allocSlice(a, Val, current.len);
            query.sortDocs(current, keys, scratch);
        } else if (codec.eql(op, "$skip")) {
            const n: usize = switch (arg) {
                .int => |i| if (i > 0) @intCast(i) else 0,
                else => return fail("$skip requires an integer"),
            };
            current = if (n >= current.len) &.{} else current[n..];
        } else if (codec.eql(op, "$limit")) {
            const n: usize = switch (arg) {
                .int => |i| if (i > 0) @intCast(i) else 0,
                else => return fail("$limit requires an integer"),
            };
            current = current[0..@min(n, current.len)];
        } else if (codec.eql(op, "$unwind")) {
            current = try unwindStage(a, current, arg);
        } else if (codec.eql(op, "$lookup")) {
            if (arg != .obj) return fail("$lookup requires an object");
            var from: ?[]const u8 = null;
            var local: ?[]const u8 = null;
            var foreign: ?[]const u8 = null;
            var as_field: ?[]const u8 = null;
            for (arg.obj) |f| {
                if (codec.eql(f.key, "pipeline") or codec.eql(f.key, "let")) {
                    return fail("$lookup supports {from, localField, foreignField, as}; the `let`/`pipeline` form is not implemented");
                }
                if (codec.eql(f.key, "from")) {
                    switch (f.val) {
                        .str => |s| from = s,
                        else => return fail("$lookup requires a `from` collection name"),
                    }
                } else if (codec.eql(f.key, "localField")) {
                    switch (f.val) {
                        .str => |s| local = s,
                        else => return fail("$lookup requires a `localField`"),
                    }
                } else if (codec.eql(f.key, "foreignField")) {
                    switch (f.val) {
                        .str => |s| foreign = s,
                        else => return fail("$lookup requires a `foreignField`"),
                    }
                } else if (codec.eql(f.key, "as")) {
                    switch (f.val) {
                        .str => |s| as_field = s,
                        else => return fail("$lookup requires an `as` field name"),
                    }
                }
            }
            const from_c = from orelse return fail("$lookup requires a `from` collection name");
            const local_c = local orelse return fail("$lookup requires a `localField`");
            const foreign_c = foreign orelse return fail("$lookup requires a `foreignField`");
            const as_c = as_field orelse return fail("$lookup requires an `as` field name");
            const foreign_docs = try lookupJoin(a, la, dir, from_c, ropts);
            // Index by serialized foreign key.
            var idx_keys: []const []const u8 = &.{};
            var idx_hits: [][]Val = &.{};
            var index = try GroupIndex.init(a, foreign_docs.len / 4 + 8);
            for (foreign_docs) |fdoc| {
                const kv = query.getPath(fdoc, foreign_c) orelse continue;
                const ks = try serializeKey(a, kv);
                const slot: usize = @intCast(try index.getOrPut(ks));
                if (slot >= idx_keys.len) {
                    idx_keys = try appendItem(a, []const u8, idx_keys, ks);
                    idx_hits = try appendItem(a, []Val, idx_hits, &.{});
                }
                idx_hits[slot] = try appendItem(a, Val, idx_hits[slot], fdoc);
            }
            var out: []Val = &.{};
            for (current) |doc| {
                var hits: []Val = &.{};
                if (query.getPath(doc, local_c)) |kv| {
                    const ks = try serializeKey(a, kv);
                    for (idx_keys, 0..) |ik, i| {
                        if (codec.eql(ik, ks)) {
                            hits = idx_hits[i];
                            break;
                        }
                    }
                }
                var next = doc;
                store.setPath(a, &next, as_c, .{ .arr = hits }) catch |e| return sw(e);
                out = try appendItem(a, Val, out, next);
            }
            current = out;
        } else if (codec.eql(op, "$count")) {
            const field = switch (arg) {
                .str => |s| s,
                else => return fail("$count requires a field name string"),
            };
            if (field.len == 0) return fail("$count field name must not be empty");
            if (current.len == 0) {
                current = &.{};
            } else {
                var m: []json.Member = &.{};
                m = try appendItem(a, json.Member, m, .{ .key = field, .val = .{ .int = @intCast(current.len) } });
                var out: []Val = &.{};
                out = try appendItem(a, Val, out, .{ .obj = m });
                current = out;
            }
        } else {
            return gmsg(&.{ "unsupported pipeline stage ", op });
        }
    }
    return current;
}
