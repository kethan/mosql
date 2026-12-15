// Update operators + collection write ops — mirrors ref/memory-db.mjs
// (updateOps + Collection.insert/update/replace/delete). Mongo semantics
// where the two diverge and the corpus says so: $pull on a plain object
// matches exactly, upsert base docs extract equality fields from the
// query (no operator leakage).
const json = @import("json.zig");
const Arena = @import("arena.zig").Arena;
const query = @import("query.zig");
const Value = json.Value;
const Member = json.Member;

pub const Outcome = struct {
    /// The result object ({...}); compared verbatim by the harness.
    result: Value,
    /// The whole collection after the op (arena-owned).
    docs: []Value,
};

fn membersOf(v: *const Value) ?[]const Member {
    return switch (v.*) {
        .obj => |m| m,
        else => null,
    };
}

fn emptyObj(arena: *Arena) !Value {
    const m = try arena.allocSlice(Member, 0);
    return Value{ .obj = m };
}

fn mkObj(arena: *Arena, entries: []const Member) !Value {
    const out = try arena.allocSlice(Member, entries.len);
    @memcpy(out, entries);
    return Value{ .obj = out };
}

/// Auto id: max numeric or 16-hex `_id`, plus one, rendered as a
/// 16-digit hex string (README: zig generates hex ids; strip_id cases
/// drop it before comparison, and insert results are never compared).
pub fn genId(docs: []const Value, arena: *Arena) !Value {
    var max: i64 = 0;
    for (docs) |*d| {
        const id = query.getPath(d, "_id") orelse continue;
        switch (id.*) {
            .int => |i| {
                if (i > max) max = i;
            },
            .str => |s| {
                if (s.len == 16) {
                    var n: i64 = 0;
                    var ok = true;
                    for (s) |c| {
                        const digit: i64 = switch (c) {
                            '0'...'9' => c - '0',
                            'a'...'f' => c - 'a' + 10,
                            else => {
                                ok = false;
                                break;
                            },
                        };
                        n = n * 16 + digit;
                    }
                    if (ok and n > max) max = n;
                }
            },
            else => {},
        }
    }
    max += 1;
    var buf: [16]u8 = undefined;
    var n: u64 = @intCast(max);
    var i: usize = 16;
    while (i > 0) {
        i -= 1;
        const digit: u8 = @intCast(n & 0xf);
        buf[i] = if (digit < 10) '0' + digit else 'a' + (digit - 10);
        n >>= 4;
    }
    const s = try arena.allocSlice(u8, 16);
    @memcpy(s, &buf);
    return Value{ .str = s };
}

fn hasDollarKey(v: *const Value) bool {
    const ms = membersOf(v) orelse return false;
    for (ms) |m| {
        if (query.isDollar(m.key)) return true;
    }
    return false;
}

fn memberVal(v: *const Value, key: []const u8) ?*const Value {
    return query.getPath(v, key);
}

// ---------------------------------------------------------------------------
// Update operators
// ---------------------------------------------------------------------------

fn arrPush(items: []Value, v: Value, arena: *Arena) ![]Value {
    const out = try arena.allocSlice(Value, items.len + 1);
    @memcpy(out[0..items.len], items);
    out[items.len] = v;
    return out;
}

fn updateOp(op: []const u8, arg: *const Value, doc: *Value, isInsert: bool, arena: *Arena) !void {
    if (query.eqlBytes(op, "$set")) {
        const fields = membersOf(arg) orelse return;
        for (fields) |f| try query.setPath(doc, f.key, f.value, arena);
        return;
    }
    if (query.eqlBytes(op, "$unset")) {
        const fields = membersOf(arg) orelse return;
        for (fields) |f| query.delPath(doc, f.key, arena);
        return;
    }
    if (query.eqlBytes(op, "$inc") or query.eqlBytes(op, "$mul")) {
        const fields = membersOf(arg) orelse return;
        for (fields) |f| {
            const cur = query.getPath(doc, f.key);
            const a: f64 = if (cur) |c| query.asNum(c) orelse 0 else 0;
            const b = query.asNum(&f.value) orelse continue;
            const both_int = (if (cur) |c| c.* == .int else false) and f.value == .int;
            if (query.eqlBytes(op, "$inc")) {
                const r = a + b;
                if (both_int) {
                    try query.setPath(doc, f.key, Value{ .int = @intFromFloat(r) }, arena);
                } else {
                    try query.setPath(doc, f.key, Value{ .float = r }, arena);
                }
            } else {
                const r = a * b;
                if (both_int) {
                    try query.setPath(doc, f.key, Value{ .int = @intFromFloat(r) }, arena);
                } else {
                    try query.setPath(doc, f.key, Value{ .float = r }, arena);
                }
            }
        }
        return;
    }
    if (query.eqlBytes(op, "$min") or query.eqlBytes(op, "$max")) {
        const fields = membersOf(arg) orelse return;
        const is_min = query.eqlBytes(op, "$min");
        for (fields) |f| {
            const cur = query.getPath(doc, f.key);
            if (cur == null or cur.?.* == .nil) {
                try query.setPath(doc, f.key, f.value, arena);
                continue;
            }
            // JS: `v < curr` / `v > curr` — incomparable types never set.
            if (query.compareValues(&f.value, cur.?)) |c| {
                if ((is_min and c < 0) or (!is_min and c > 0)) {
                    try query.setPath(doc, f.key, f.value, arena);
                }
            }
        }
        return;
    }
    if (query.eqlBytes(op, "$push")) {
        const fields = membersOf(arg) orelse return;
        for (fields) |f| {
            const cur = query.getPath(doc, f.key);
            const is_arr = if (cur) |c| c.* == .arr else false;
            if (!is_arr) {
                // Reference: non-array (incl. missing) becomes [v] as-is.
                const one = try arena.allocSlice(Value, 1);
                one[0] = f.value;
                try query.setPath(doc, f.key, Value{ .arr = one }, arena);
                continue;
            }
            var items = cur.?.arr;
            var v = f.value;
            if (v == .obj) {
                if (memberVal(&v, "$each")) |each_raw| {
                    const each = switch (each_raw.*) { .arr => |a| a, else => &[_]Value{} };
                    var pos: ?usize = null;
                    if (memberVal(&v, "$position")) |p| {
                        if (p.* == .int) pos = @intCast(@max(p.int, 0));
                    }
                    const at = pos orelse items.len;
                    // splice(at, 0, ...each)
                    const grown = try arena.allocSlice(Value, items.len + each.len);
                    @memcpy(grown[0..at], items[0..at]);
                    @memcpy(grown[at..][0..each.len], each);
                    @memcpy(grown[at + each.len ..], items[at..]);
                    items = grown;
                    if (memberVal(&v, "$sort")) |srt| {
                        sortInPlace(items, srt);
                    }
                    if (memberVal(&v, "$slice")) |sl| {
                        if (sl.* == .int) {
                            const n: i64 = sl.int;
                            items = if (n < 0)
                                items[@max(items.len - @as(usize, @intCast(-n)), 0)..]
                            else
                                items[0..@min(items.len, @as(usize, @intCast(n)))];
                        }
                    }
                } else {
                    items = try arrPush(items, v, arena);
                }
            } else {
                items = try arrPush(items, v, arena);
            }
            try query.setPath(doc, f.key, Value{ .arr = items }, arena);
        }
        return;
    }
    if (query.eqlBytes(op, "$pull")) {
        const fields = membersOf(arg) orelse return;
        for (fields) |f| {
            const cur = query.getPath(doc, f.key);
            if (cur == null or cur.?.* != .arr) continue;
            const items = cur.?.arr;
            const out = try arena.allocSlice(Value, items.len);
            var n: usize = 0;
            for (items) |*it| {
                const hit = blk: {
                    if (f.value == .obj and hasDollarKey(&f.value)) {
                        // Operator selector: {$lt: 60} etc.
                        break :blk query.match(it, &f.value, arena);
                    }
                    // Mongo: plain objects (and scalars) match exactly.
                    break :blk query.deepEquals(&f.value, it);
                };
                if (!hit) {
                    out[n] = it.*;
                    n += 1;
                }
            }
            const trimmed = try arena.allocSlice(Value, n);
            @memcpy(trimmed, out[0..n]);
            try query.setPath(doc, f.key, Value{ .arr = trimmed }, arena);
        }
        return;
    }
    if (query.eqlBytes(op, "$pullAll")) {
        const fields = membersOf(arg) orelse return;
        for (fields) |f| {
            const cur = query.getPath(doc, f.key);
            if (cur == null or cur.?.* != .arr) continue;
            const vals = switch (f.value) { .arr => |a| a, else => continue };
            const items = cur.?.arr;
            const out = try arena.allocSlice(Value, items.len);
            var n: usize = 0;
            for (items) |*it| {
                var remove = false;
                for (vals) |*x| {
                    if (query.deepEquals(x, it)) {
                        remove = true;
                        break;
                    }
                }
                if (!remove) {
                    out[n] = it.*;
                    n += 1;
                }
            }
            const trimmed = try arena.allocSlice(Value, n);
            @memcpy(trimmed, out[0..n]);
            try query.setPath(doc, f.key, Value{ .arr = trimmed }, arena);
        }
        return;
    }
    if (query.eqlBytes(op, "$addToSet")) {
        const fields = membersOf(arg) orelse return;
        for (fields) |f| {
            const cur = query.getPath(doc, f.key);
            const is_arr = if (cur) |c| c.* == .arr else false;
            if (!is_arr) {
                const one = try arena.allocSlice(Value, 1);
                one[0] = f.value;
                try query.setPath(doc, f.key, Value{ .arr = one }, arena);
                continue;
            }
            var items = cur.?.arr;
            var add: []const Value = &[_]Value{};
            if (f.value == .obj) {
                if (memberVal(&f.value, "$each")) |each_raw| {
                    add = switch (each_raw.*) { .arr => |a| a, else => &[_]Value{} };
                } else add = &[_]Value{f.value};
            } else add = &[_]Value{f.value};
            for (add) |*x| {
                var present = false;
                for (items) |*e| {
                    if (query.deepEquals(e, x)) {
                        present = true;
                        break;
                    }
                }
                if (!present) items = try arrPush(items, x.*, arena);
            }
            try query.setPath(doc, f.key, Value{ .arr = items }, arena);
        }
        return;
    }
    if (query.eqlBytes(op, "$pop")) {
        const fields = membersOf(arg) orelse return;
        for (fields) |f| {
            const cur = query.getPath(doc, f.key);
            if (cur == null or cur.?.* != .arr) continue;
            const items = cur.?.arr;
            if (items.len == 0) continue;
            const which = if (f.value == .int) f.value.int else continue;
            const out = try arena.allocSlice(Value, items.len - 1);
            if (which == -1) {
                @memcpy(out, items[1..]);
            } else if (which == 1) {
                @memcpy(out, items[0 .. items.len - 1]);
            } else continue;
            try query.setPath(doc, f.key, Value{ .arr = out }, arena);
        }
        return;
    }
    if (query.eqlBytes(op, "$rename")) {
        const fields = membersOf(arg) orelse return;
        for (fields) |f| {
            const cur = query.getPath(doc, f.key);
            if (cur == null) continue;
            const new_key = switch (f.value) { .str => |s| s, else => continue };
            try query.setPath(doc, new_key, cur.?.*, arena);
            query.delPath(doc, f.key, arena);
        }
        return;
    }
    if (query.eqlBytes(op, "$setOnInsert")) {
        if (!isInsert) return;
        const fields = membersOf(arg) orelse return;
        for (fields) |f| try query.setPath(doc, f.key, f.value, arena);
        return;
    }
    // $currentDate and friends: not JSON, not in the corpus.
    return error.UnsupportedUpdateOp;
}

/// $push $sort: 1 / -1 / {field: ord} — JS plain comparison (corpus
/// numbers); stable, like V8's sort.
fn sortInPlace(items: []Value, srt: *const Value) void {
    const ord: i32 = switch (srt.*) {
        .int => |i| if (i < 0) -1 else 1,
        else => 1,
    };
    const key: ?[]const u8 = switch (srt.*) {
        .str => |s| s,
        .obj => |ms| if (ms.len > 0) ms[0].key else null,
        else => null,
    };
    var i: usize = 1;
    while (i < items.len) : (i += 1) {
        var j = i;
        while (j > 0 and sort_swap(&items[j - 1], &items[j], key, ord)) : (j -= 1) {
            const t = items[j - 1];
            items[j - 1] = items[j];
            items[j] = t;
        }
    }
}

fn sort_swap(a: *const Value, b: *const Value, key: ?[]const u8, ord: i32) bool {
    const av: *const Value = if (key) |k| (query.getPath(a, k) orelse &@as(Value, .{ .nil = {} })) else a;
    const bv: *const Value = if (key) |k| (query.getPath(b, k) orelse &@as(Value, .{ .nil = {} })) else b;
    const c = query.compareValues(av, bv) orelse {
        // JS: incomparable -> NaN comparisons are false -> keep order.
        return false;
    };
    return (c > 0) == (ord > 0) and c != 0;
}

// ---------------------------------------------------------------------------
// Collection write ops
// ---------------------------------------------------------------------------

fn appendDoc(docs: []const Value, doc: Value, arena: *Arena) ![]Value {
    const out = try arena.allocSlice(Value, docs.len + 1);
    @memcpy(out[0..docs.len], docs);
    out[docs.len] = doc;
    return out;
}

fn insertInto(docs: []const Value, src: *const Value, arena: *Arena) !struct { docs: []Value, id: Value } {
    var doc = try query.deepCopy(src, arena);
    if (query.getPath(&doc, "_id") == null) {
        const id = try genId(docs, arena);
        try query.setPath(&doc, "_id", id, arena);
    }
    const out = try appendDoc(docs, doc, arena);
    return .{ .docs = out, .id = query.getPath(&doc, "_id").?.* };
}

/// Mongo upsert base: equality fields extracted from the query —
/// literals, $eq values, and clauses under $and/$or/$nor. Operators
/// like $gt contribute nothing (compat/upsert-operator-query: the JS
/// reference spreads the raw query and leaks `$and`; mongo must not).
fn extractEquality(q: *const Value, arena: *Arena) error{OutOfMemory}!Value {
    var out = try emptyObj(arena);
    try mergeEquality(&out, q, arena);
    return out;
}

fn mergeEquality(out: *Value, q: *const Value, arena: *Arena) error{OutOfMemory}!void {
    const ms = membersOf(q) orelse return;
    for (ms) |m| {
        if (query.eqlBytes(m.key, "$and") or query.eqlBytes(m.key, "$or") or query.eqlBytes(m.key, "$nor")) {
            const clauses = switch (m.value) { .arr => |a| a, else => continue };
            for (clauses) |*c| try mergeEquality(out, c, arena);
        } else if (query.isDollar(m.key)) {
            continue; // bare operators carry no field to extract
        } else if (m.value == .obj) {
            // Operator object: only $eq contributes ({a: {$eq: 5}} -> a:5).
            if (memberVal(&m.value, "$eq")) |eq| {
                try query.setPath(out, m.key, eq.*, arena);
            }
        } else {
            try query.setPath(out, m.key, m.value, arena);
        }
    }
}

fn resultObj(arena: *Arena, entries: []const Member) !Value {
    return mkObj(arena, entries);
}

fn ack() Value {
    return Value{ .boolean = true };
}

fn intVal(v: i64) Value {
    return Value{ .int = v };
}

/// Dispatch one write op (mirrors harness.runCase). `args` is the
/// case's `args` object. Returns the result object plus the full
/// post-op collection.
pub fn run(docs: []const Value, op: []const u8, args: *const Value, arena: *Arena) !Outcome {
    if (query.eqlBytes(op, "insertOne")) {
        const doc = query.getPath(args, "doc") orelse return error.BadArgs;
        const r = try insertInto(docs, doc, arena);
        var entries: [2]Member = undefined;
        entries[0] = .{ .key = "insertedId", .value = r.id };
        entries[1] = .{ .key = "acknowledged", .value = ack() };
        return .{ .result = try resultObj(arena, &entries), .docs = r.docs };
    }
    if (query.eqlBytes(op, "insertMany")) {
        const list = query.getPath(args, "docs") orelse return error.BadArgs;
        const src = switch (list.*) { .arr => |a| a, else => return error.BadArgs };
        var cur = try arena.allocSlice(Value, docs.len);
        @memcpy(cur, docs);
        const ids = try arena.allocSlice(Value, src.len);
        for (src, 0..) |*d, i| {
            const r = try insertInto(cur, d, arena);
            cur = r.docs;
            ids[i] = r.id;
        }
        var entries: [2]Member = undefined;
        entries[0] = .{ .key = "insertedIds", .value = Value{ .arr = ids } };
        entries[1] = .{ .key = "acknowledged", .value = ack() };
        return .{ .result = try resultObj(arena, &entries), .docs = cur };
    }

    const q = query.getPath(args, "query");
    const opts = query.getPath(args, "options");
    const upsert = if (opts) |o| blk: {
        const u = query.getPath(o, "upsert") orelse break :blk false;
        break :blk u.* == .boolean and u.boolean;
    } else false;

    if (query.eqlBytes(op, "updateOne") or query.eqlBytes(op, "updateMany")) {
        const upd = query.getPath(args, "update") orelse return error.BadArgs;
        const many = query.eqlBytes(op, "updateMany");
        const query_v = q orelse return error.BadArgs;

        // First match (updateOne) / all matches (updateMany).
        var out = try arena.allocSlice(Value, docs.len);
        @memcpy(out, docs);
        var matched: usize = 0;
        if (many) {
            for (out, 0..) |*slot, i| {
                if (query.match(slot, query_v, arena)) {
                    var c = try query.deepCopy(slot, arena);
                    try applyUpdate(&c, upd, false, arena);
                    out[i] = c;
                    matched += 1;
                }
            }
            var entries: [3]Member = undefined;
            entries[0] = .{ .key = "modifiedCount", .value = intVal(@intCast(matched)) };
            entries[1] = .{ .key = "matchedCount", .value = intVal(@intCast(matched)) };
            entries[2] = .{ .key = "acknowledged", .value = ack() };
            return .{ .result = try resultObj(arena, &entries), .docs = out };
        }

        var hit: ?usize = null;
        for (out, 0..) |*slot, i| {
            if (query.match(slot, query_v, arena)) {
                hit = i;
                break;
            }
        }
        if (hit) |i| {
            var c = try query.deepCopy(&out[i], arena);
            try applyUpdate(&c, upd, false, arena);
            out[i] = c;
            var entries: [3]Member = undefined;
            entries[0] = .{ .key = "modifiedCount", .value = intVal(1) };
            entries[1] = .{ .key = "matchedCount", .value = intVal(1) };
            entries[2] = .{ .key = "acknowledged", .value = ack() };
            return .{ .result = try resultObj(arena, &entries), .docs = out };
        }
        if (upsert) {
            var base = try extractEquality(query_v, arena);
            try applyUpdate(&base, upd, true, arena);
            const r = try insertInto(out, &base, arena);
            var entries: [3]Member = undefined;
            entries[0] = .{ .key = "modifiedCount", .value = intVal(0) };
            entries[1] = .{ .key = "upsertedCount", .value = intVal(1) };
            entries[2] = .{ .key = "acknowledged", .value = ack() };
            return .{ .result = try resultObj(arena, &entries), .docs = r.docs };
        }
        var entries: [3]Member = undefined;
        entries[0] = .{ .key = "modifiedCount", .value = intVal(0) };
        entries[1] = .{ .key = "matchedCount", .value = intVal(0) };
        entries[2] = .{ .key = "acknowledged", .value = ack() };
        return .{ .result = try resultObj(arena, &entries), .docs = out };
    }

    if (query.eqlBytes(op, "replaceOne")) {
        const repl = query.getPath(args, "replacement") orelse return error.BadArgs;
        const query_v = q orelse return error.BadArgs;
        var out = try arena.allocSlice(Value, docs.len);
        @memcpy(out, docs);
        for (out, 0..) |*slot, i| {
            if (query.match(slot, query_v, arena)) {
                // {...repl, _id: oldId} — the old _id always wins.
                var c = try query.deepCopy(repl, arena);
                if (query.getPath(slot, "_id")) |old_id| {
                    query.delPath(&c, "_id", arena);
                    try query.setPath(&c, "_id", old_id.*, arena);
                }
                out[i] = c;
                var entries: [3]Member = undefined;
                entries[0] = .{ .key = "modifiedCount", .value = intVal(1) };
                entries[1] = .{ .key = "matchedCount", .value = intVal(1) };
                entries[2] = .{ .key = "acknowledged", .value = ack() };
                return .{ .result = try resultObj(arena, &entries), .docs = out };
            }
        }
        if (upsert) {
            // Reference: insertOne(repl) as-is (no query merge).
            const r = try insertInto(out, repl, arena);
            var entries: [3]Member = undefined;
            entries[0] = .{ .key = "modifiedCount", .value = intVal(0) };
            entries[1] = .{ .key = "upsertedCount", .value = intVal(1) };
            entries[2] = .{ .key = "acknowledged", .value = ack() };
            return .{ .result = try resultObj(arena, &entries), .docs = r.docs };
        }
        var entries: [3]Member = undefined;
        entries[0] = .{ .key = "modifiedCount", .value = intVal(0) };
        entries[1] = .{ .key = "matchedCount", .value = intVal(0) };
        entries[2] = .{ .key = "acknowledged", .value = ack() };
        return .{ .result = try resultObj(arena, &entries), .docs = out };
    }

    if (query.eqlBytes(op, "deleteOne") or query.eqlBytes(op, "deleteMany")) {
        const query_v = q orelse return error.BadArgs;
        const one = query.eqlBytes(op, "deleteOne");
        const out = try arena.allocSlice(Value, docs.len);
        var n: usize = 0;
        var deleted: usize = 0;
        for (docs) |*d| {
            if ((one and deleted == 0) or !one) {
                if (query.match(d, query_v, arena)) {
                    deleted += 1;
                    continue; // drop
                }
            }
            out[n] = d.*;
            n += 1;
        }
        const trimmed = try arena.allocSlice(Value, n);
        @memcpy(trimmed, out[0..n]);
        var entries: [2]Member = undefined;
        entries[0] = .{ .key = "deletedCount", .value = intVal(@intCast(deleted)) };
        entries[1] = .{ .key = "acknowledged", .value = ack() };
        return .{ .result = try resultObj(arena, &entries), .docs = trimmed };
    }

    return error.UnknownWriteOp;
}

fn applyUpdate(doc: *Value, upd: *const Value, isInsert: bool, arena: *Arena) !void {
    const ms = membersOf(upd) orelse return error.BadArgs;
    for (ms) |m| {
        if (query.isDollar(m.key)) {
            try updateOp(m.key, &m.value, doc, isInsert, arena);
        } else {
            // Replacement-style field in an update doc.
            try query.setPath(doc, m.key, m.value, arena);
        }
    }
}
