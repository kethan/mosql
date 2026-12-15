// Aggregation pipeline — mirrors ref/memory-db.mjs stageOps and the
// aggregate() dispatcher. Stages: $match $project $addFields $set
// $unset $group $sort $skip $limit $count $unwind $bucket $sortByCount.
const json = @import("json.zig");
const Arena = @import("arena.zig").Arena;
const query = @import("query.zig");
const Value = json.Value;
const Member = json.Member;

fn membersOf(v: *const Value) ?[]const Member {
    return switch (v.*) {
        .obj => |m| m,
        else => null,
    };
}

/// Replace-or-append a top-level member (JS `res[k] = ...`: key order
/// keeps the first occurrence; dotted keys stay literal, as in the
/// reference's `res[k]` assignments).
fn setMember(root: *Value, key: []const u8, val: Value, arena: *Arena) !void {
    switch (root.*) {
        .obj => |ms| {
            for (ms) |*m| {
                if (query.eqlBytes(m.key, key)) {
                    m.value = val;
                    return;
                }
            }
            const grown = try arena.allocSlice(Member, ms.len + 1);
            @memcpy(grown[0..ms.len], ms);
            grown[members_len(ms)] = .{ .key = key, .value = val };
            root.* = Value{ .obj = grown };
        },
        else => return error.BadStage,
    }
}

fn members_len(ms: []Member) usize {
    return ms.len;
}

fn copyShallow(v: *const Value, arena: *Arena) !Value {
    const ms = membersOf(v) orelse return error.BadStage;
    const out = try arena.allocSlice(Member, ms.len);
    @memcpy(out, ms);
    return Value{ .obj = out };
}

fn isTruthyNum(v: *const Value) bool {
    return switch (v.*) {
        .int => |i| i == 1,
        .boolean => |b| b,
        else => false,
    };
}

fn isZeroish(v: *const Value) bool {
    return switch (v.*) {
        .int => |i| i == 0,
        .boolean => |b| !b,
        else => false,
    };
}

// ---------------------------------------------------------------------------
// Per-document stages
// ---------------------------------------------------------------------------

fn stageProject(doc: *const Value, proj: *const Value, arena: *Arena) !Value {
    const fields = membersOf(proj) orelse return error.BadStage;

    var excl = false;
    for (fields) |f| {
        if (isZeroish(&f.value)) excl = true;
    }

    if (excl) {
        // Reference: top-level copy minus the excluded keys.
        const doc_ms = membersOf(doc) orelse return error.BadStage;
        const out = try arena.allocSlice(Member, doc_ms.len);
        var n: usize = 0;
        for (doc_ms) |m| {
            var skip = false;
            for (fields) |f| {
                if (query.eqlBytes(f.key, m.key) and isZeroish(&f.value)) {
                    skip = true;
                    break;
                }
            }
            if (!skip) {
                out[n] = m;
                n += 1;
            }
        }
        const trimmed = try arena.allocSlice(Member, n);
        @memcpy(trimmed, out[0..n]);
        return Value{ .obj = trimmed };
    }

    var res = Value{ .obj = try arena.allocSlice(Member, 0) };
    var has_id_field = false;
    for (fields) |f| {
        if (query.eqlBytes(f.key, "_id")) has_id_field = true;
        if (isTruthyNum(&f.value)) {
            if (query.getPath(doc, f.key)) |v| {
                try setMember(&res, f.key, v.*, arena);
            }
        } else if (f.value == .obj or query.isDollar(f.key)) {
            // Computed field. (A non-$ object is a literal — evalExpr
            // returns it as-is, mongo-style.)
            const val = query.evalExpr(&f.value, doc) orelse return error.BadExpr;
            try setMember(&res, f.key, val, arena);
        } else {
            try setMember(&res, f.key, f.value, arena);
        }
    }
    // _id rules: appended unless explicitly projected, removed on 0/false.
    if (!has_id_field) {
        if (query.getPath(doc, "_id")) |id| {
            try setMember(&res, "_id", id.*, arena);
        }
    } else if (query.getPath(proj, "_id")) |pid| {
        if (isZeroish(pid)) {
            query.delPath(&res, "_id", arena);
        }
    }
    return res;
}

fn stageAddFields(doc: *const Value, fields_v: *const Value, arena: *Arena) !Value {
    var res = try copyShallow(doc, arena);
    const fields = membersOf(fields_v) orelse return error.BadStage;
    for (fields) |f| {
        const val = query.evalExpr(&f.value, doc) orelse return error.BadExpr;
        try setMember(&res, f.key, val, arena);
    }
    return res;
}

fn stageUnset(doc: *const Value, fields_v: *const Value, arena: *Arena) !Value {
    var res = try copyShallow(doc, arena);
    switch (fields_v.*) {
        .str => |s| query.delPath(&res, s, arena),
        .arr => |items| {
            for (items) |*it| {
                switch (it.*) {
                    .str => |s| query.delPath(&res, s, arena),
                    else => return error.BadStage,
                }
            }
        },
        else => return error.BadStage,
    }
    return res;
}

// ---------------------------------------------------------------------------
// Accumulators ($group / $bucket output)
// ---------------------------------------------------------------------------

fn accum(op: []const u8, arg: *const Value, items: []const Value, arena: *Arena) !Value {
    if (query.eqlBytes(op, "$sum")) {
        // Reference: literal 1 counts; otherwise sum of (value || 0).
        if (arg.* == .int and arg.int == 1) return Value{ .int = @intCast(items.len) };
        var all_int = true;
        var acc: f64 = 0;
        for (items) |*d| {
            const v = query.evalExpr(arg, d) orelse return error.BadExpr;
            if (v != .int) all_int = false;
            acc += query.asNum(&v) orelse 0;
        }
        if (all_int) return Value{ .int = @intFromFloat(acc) };
        return Value{ .float = acc };
    }
    if (query.eqlBytes(op, "$avg")) {
        if (items.len == 0) return Value{ .nil = {} };
        var acc: f64 = 0;
        for (items) |*d| {
            const v = query.evalExpr(arg, d) orelse return error.BadExpr;
            acc += query.asNum(&v) orelse 0;
        }
        return Value{ .float = acc / @as(f64, @floatFromInt(items.len)) };
    }
    if (query.eqlBytes(op, "$min") or query.eqlBytes(op, "$max")) {
        const want_min = query.eqlBytes(op, "$min");
        var best: ?Value = null;
        for (items) |*d| {
            const v = query.evalExpr(arg, d) orelse return error.BadExpr;
            if (v == .nil) continue; // reference filters nulls
            const b = best orelse {
                best = v;
                continue;
            };
            if (query.compareValues(&v, &b)) |c| {
                if ((want_min and c < 0) or (!want_min and c > 0)) best = v;
            }
        }
        // JSON.stringify(-Infinity) is null — match that output.
        return best orelse Value{ .nil = {} };
    }
    if (query.eqlBytes(op, "$push")) {
        const out = try arena.allocSlice(Value, items.len);
        for (items, 0..) |*d, i| {
            out[i] = query.evalExpr(arg, d) orelse return error.BadExpr;
        }
        return Value{ .arr = out };
    }
    if (query.eqlBytes(op, "$addToSet")) {
        const out = try arena.allocSlice(Value, items.len);
        var n: usize = 0;
        var keys: [128][]const u8 = undefined;
        var kn: usize = 0;
        for (items) |*d| {
            const v = query.evalExpr(arg, d) orelse return error.BadExpr;
            var kbuf: [512]u8 = undefined;
            const k = query.keyString(&v, &kbuf) catch return error.BadExpr;
            var dup = false;
            for (keys[0..kn]) |ek| {
                if (query.eqlBytes(ek, k)) {
                    dup = true;
                    break;
                }
            }
            if (dup) continue;
            if (kn == keys.len) return error.BadExpr; // >128 uniques: corpus max is 3
            const kmem = try arena.allocSlice(u8, k.len);
            @memcpy(kmem, k);
            keys[kn] = kmem;
            kn += 1;
            out[n] = v;
            n += 1;
        }
        const trimmed = try arena.allocSlice(Value, n);
        @memcpy(trimmed, out[0..n]);
        return Value{ .arr = trimmed };
    }
    if (query.eqlBytes(op, "$count")) {
        return Value{ .int = @intCast(items.len) };
    }
    if (query.eqlBytes(op, "$first")) {
        if (items.len == 0) return Value{ .nil = {} };
        return query.evalExpr(arg, &items[0]) orelse return error.BadExpr;
    }
    if (query.eqlBytes(op, "$last")) {
        if (items.len == 0) return Value{ .nil = {} };
        return query.evalExpr(arg, &items[items.len - 1]) orelse return error.BadExpr;
    }
    return error.UnknownAccumulator;
}

// ---------------------------------------------------------------------------
// Grouping stages
// ---------------------------------------------------------------------------

const Group = struct {
    key: []const u8, // keyString of the computed _id (grouping identity)
    id: Value,
    items: std_list,
};

// Tiny growable list of docs (arena-backed; corpus-sized).
const std_list = struct {
    items: []Value,
    len: usize,
};

fn listPush(l: *std_list, v: Value, arena: *Arena) !void {
    if (l.len == l.items.len) {
        const cap = if (l.items.len == 0) 8 else l.items.len * 2;
        const grown = try arena.allocSlice(Value, cap);
        @memcpy(grown[0..l.len], l.items[0..l.len]);
        l.items = grown;
    }
    l.items[l.len] = v;
    l.len += 1;
}

fn stageGroup(ctx: []const Value, arg: *const Value, arena: *Arena) ![]Value {
    const ms = membersOf(arg) orelse return error.BadStage;
    if (ms.len == 0 or !query.eqlBytes(ms[0].key, "_id")) return error.BadStage;
    const id_expr = &ms[0].value;

    var groups: []Group = &[_]Group{};
    var gbuf: [64]Group = undefined; // stack for small corpora
    var gcount: usize = 0;

    for (ctx) |*doc| {
        const idv = query.evalExpr(id_expr, doc) orelse return error.BadExpr;
        var kbuf: [512]u8 = undefined;
        const k = query.keyString(&idv, &kbuf) catch return error.BadExpr;
        var gi: ?usize = null;
        for (gbuf[0..gcount], 0..) |*g, i| {
            if (query.eqlBytes(g.key, k)) {
                gi = i;
                break;
            }
        }
        const idx = gi orelse blk: {
            if (gcount == gbuf.len) return error.TooManyGroups;
            const kmem = try arena.allocSlice(u8, k.len);
            @memcpy(kmem, k);
            gbuf[gcount] = .{
                .key = kmem,
                .id = idv,
                .items = .{ .items = try arena.allocSlice(Value, 8), .len = 0 },
            };
            gcount += 1;
            break :blk gcount - 1;
        };
        try listPush(&gbuf[idx].items, doc.*, arena);
    }
    // Copy groups out of the stack buffer (arena-owned struct slice).
    groups = try arena.allocSlice(Group, gcount);
    @memcpy(groups, gbuf[0..gcount]);

    const out = try arena.allocSlice(Value, groups.len);
    for (groups, 0..) |*g, i| {
        var res = Value{ .obj = try arena.allocSlice(Member, ms.len) };
        res.obj[0] = .{ .key = "_id", .value = g.id };
        for (ms[1..], 1..) |acc, ai| {
            if (acc.value != .obj) return error.BadStage;
            const ams = membersOf(&acc.value) orelse return error.BadStage;
            if (ams.len == 0) return error.BadStage;
            const val = try accum(ams[0].key, &ams[0].value, g.items.items[0..g.items.len], arena);
            res.obj[ai] = .{ .key = acc.key, .value = val };
        }
        out[i] = res;
    }
    return out;
}

fn stageBucket(ctx: []const Value, arg: *const Value, arena: *Arena) ![]Value {
    const group_by = query.getPath(arg, "groupBy") orelse return error.BadStage;
    const boundaries_v = query.getPath(arg, "boundaries") orelse return error.BadStage;
    const boundaries = switch (boundaries_v.*) { .arr => |a| a, else => return error.BadStage };
    if (boundaries.len < 2) return error.BadStage;
    const def = query.getPath(arg, "default");
    const output = query.getPath(arg, "output");

    var gbuf: [64]struct { id: Value, items: std_list } = undefined;
    var gcount: usize = 0;

    for (ctx) |*doc| {
        const v = query.evalExpr(group_by, doc) orelse return error.BadExpr;
        var bucket: Value = if (def) |d| d.* else Value{ .nil = {} };
        for (0..boundaries.len - 1) |i| {
            const lo = &boundaries[i];
            const hi = &boundaries[i + 1];
            const c1 = query.compareValues(&v, lo) orelse continue;
            const c2 = query.compareValues(&v, hi) orelse continue;
            if (c1 >= 0 and c2 < 0) {
                bucket = lo.*;
                break;
            }
        }
        var kbuf: [512]u8 = undefined;
        const k = query.keyString(&bucket, &kbuf) catch return error.BadExpr;
        var gi: ?usize = null;
        for (gbuf[0..gcount], 0..) |*g, i| {
            var kb: [512]u8 = undefined;
            const gk = query.keyString(&g.id, &kb) catch return error.BadExpr;
            if (query.eqlBytes(gk, k)) {
                gi = i;
                break;
            }
        }
        const idx = gi orelse blk: {
            if (gcount == gbuf.len) return error.TooManyGroups;
            gbuf[gcount] = .{ .id = bucket, .items = .{ .items = try arena.allocSlice(Value, 8), .len = 0 } };
            gcount += 1;
            break :blk gcount - 1;
        };
        try listPush(&gbuf[idx].items, doc.*, arena);
    }

    const out = try arena.allocSlice(Value, gcount);
    for (gbuf[0..gcount], 0..) |*g, i| {
        const items = g.items.items[0..g.items.len];
        var res = Value{ .obj = try arena.allocSlice(Member, 2) };
        res.obj[0] = .{ .key = "_id", .value = g.id };
        res.obj[1] = .{ .key = "count", .value = Value{ .int = @intCast(items.len) } };
        if (output) |o| {
            const oms = membersOf(o) orelse return error.BadStage;
            const grown = try arena.allocSlice(Member, 2 + oms.len);
            grown[0] = res.obj[0];
            grown[1] = res.obj[1];
            for (oms, 0..) |acc, ai| {
                if (acc.value != .obj) return error.BadStage;
                const ams = membersOf(&acc.value) orelse return error.BadStage;
                if (ams.len == 0) return error.BadStage;
                const val = try accum(ams[0].key, &ams[0].value, items, arena);
                grown[2 + ai] = .{ .key = acc.key, .value = val };
            }
            res = Value{ .obj = grown };
        }
        out[i] = res;
    }
    return out;
}

fn stageSortByCount(ctx: []const Value, expr: *const Value, arena: *Arena) ![]Value {
    var gbuf: [64]struct { id: Value, count: usize } = undefined;
    var gcount: usize = 0;
    for (ctx) |*doc| {
        const v = blk: {
            if (expr.* == .str and expr.str.len > 0 and expr.str[0] == '$') {
                break :blk if (query.getPath(doc, expr.str[1..])) |x| x.* else Value{ .nil = {} };
            }
            break :blk (query.evalExpr(expr, doc) orelse return error.BadExpr);
        };
        var kbuf: [512]u8 = undefined;
        const k = query.keyString(&v, &kbuf) catch return error.BadExpr;
        var gi: ?usize = null;
        for (gbuf[0..gcount], 0..) |*g, i| {
            var kb: [512]u8 = undefined;
            const gk = query.keyString(&g.id, &kb) catch return error.BadExpr;
            if (query.eqlBytes(gk, k)) {
                gi = i;
                break;
            }
        }
        const idx = gi orelse blk: {
            if (gcount == gbuf.len) return error.TooManyGroups;
            gbuf[gcount] = .{ .id = v, .count = 0 };
            gcount += 1;
            break :blk gcount - 1;
        };
        gbuf[idx].count += 1;
    }

    const out = try arena.allocSlice(Value, gcount);
    for (gbuf[0..gcount], 0..) |*g, i| {
        const o = try arena.allocSlice(Member, 2);
        o[0] = .{ .key = "_id", .value = g.id };
        o[1] = .{ .key = "count", .value = Value{ .int = @intCast(g.count) } };
        out[i] = Value{ .obj = o };
    }
    // Stable sort by count desc (first-seen order breaks ties).
    var i: usize = 1;
    while (i < out.len) : (i += 1) {
        var j = i;
        while (j > 0 and countOf(&out[j - 1]) < countOf(&out[j])) : (j -= 1) {
            const t = out[j - 1];
            out[j - 1] = out[j];
            out[j] = t;
        }
    }
    return out;
}

fn countOf(v: *const Value) i64 {
    if (query.getPath(v, "count")) |c| {
        if (c.* == .int) return c.int;
    }
    return 0;
}

fn stageUnwind(ctx: []const Value, cfg: *const Value, arena: *Arena) ![]Value {
    var path: []const u8 = undefined;
    var preserve = false;
    var idx_field: ?[]const u8 = null;
    switch (cfg.*) {
        .str => |s| {
            path = if (s.len > 0 and s[0] == '$') s[1..] else s;
        },
        .obj => {
            const p = query.getPath(cfg, "path") orelse return error.BadStage;
            const ps = switch (p.*) { .str => |s| s, else => return error.BadStage };
            path = if (ps.len > 0 and ps[0] == '$') ps[1..] else ps;
            if (query.getPath(cfg, "preserveNullAndEmptyArrays")) |pr| {
                preserve = pr.* == .boolean and pr.boolean;
            }
            if (query.getPath(cfg, "includeArrayIndex")) |ix| {
                idx_field = switch (ix.*) { .str => |s| s, else => null };
            }
        },
        else => return error.BadStage,
    }

    var out: []Value = try arena.allocSlice(Value, 0);
    for (ctx) |*doc| {
        const arr_v = query.getPath(doc, path);
        const is_nonempty = if (arr_v) |a| a.* == .arr and a.arr.len > 0 else false;
        if (is_nonempty) {
            for (arr_v.?.arr, 0..) |*item, i| {
                var n = try query.deepCopy(doc, arena);
                try query.setPath(&n, path, item.*, arena);
                if (idx_field) |f| {
                    try query.setPath(&n, f, Value{ .int = @intCast(i) }, arena);
                }
                const grown = try arena.allocSlice(Value, out.len + 1);
                @memcpy(grown[0..out.len], out);
                grown[out.len] = n;
                out = grown;
            }
        } else if (preserve) {
            var n = try query.deepCopy(doc, arena);
            try query.setPath(&n, path, Value{ .nil = {} }, arena);
            const grown = try arena.allocSlice(Value, out.len + 1);
            @memcpy(grown[0..out.len], out);
            grown[out.len] = n;
            out = grown;
        }
    }
    return out;
}

// ---------------------------------------------------------------------------
// Dispatcher
// ---------------------------------------------------------------------------

pub fn run(docs: []const Value, pipeline: *const Value, arena: *Arena) ![]Value {
    const stages = switch (pipeline.*) { .arr => |a| a, else => return error.BadPipeline };
    var ctx = try arena.allocSlice(Value, docs.len);
    @memcpy(ctx, docs);

    for (stages) |*stage| {
        const ms = membersOf(stage) orelse return error.BadStage;
        if (ms.len == 0) return error.BadStage;
        const op = ms[0].key;
        const arg = &ms[0].value;

        if (query.eqlBytes(op, "$match")) {
            const out = try arena.allocSlice(Value, ctx.len);
            var n: usize = 0;
            for (ctx) |*d| {
                if (query.match(d, arg, arena)) {
                    out[n] = d.*;
                    n += 1;
                }
            }
            const trimmed = try arena.allocSlice(Value, n);
            @memcpy(trimmed, out[0..n]);
            ctx = trimmed;
        } else if (query.eqlBytes(op, "$project")) {
            const out = try arena.allocSlice(Value, ctx.len);
            for (ctx, 0..) |*d, i| out[i] = try stageProject(d, arg, arena);
            ctx = out;
        } else if (query.eqlBytes(op, "$addFields") or query.eqlBytes(op, "$set")) {
            const out = try arena.allocSlice(Value, ctx.len);
            for (ctx, 0..) |*d, i| out[i] = try stageAddFields(d, arg, arena);
            ctx = out;
        } else if (query.eqlBytes(op, "$unset")) {
            const out = try arena.allocSlice(Value, ctx.len);
            for (ctx, 0..) |*d, i| out[i] = try stageUnset(d, arg, arena);
            ctx = out;
        } else if (query.eqlBytes(op, "$group")) {
            ctx = try stageGroup(ctx, arg, arena);
        } else if (query.eqlBytes(op, "$bucket")) {
            ctx = try stageBucket(ctx, arg, arena);
        } else if (query.eqlBytes(op, "$sortByCount")) {
            ctx = try stageSortByCount(ctx, arg, arena);
        } else if (query.eqlBytes(op, "$sort")) {
            // Sort a pointer view, then write back through a temp: the
            // pointers alias ctx, so a direct copy-back would read slots
            // already overwritten (rotation corruption).
            const ptrs = try arena.allocSlice(*const Value, ctx.len);
            for (ctx, 0..) |*d, i| ptrs[i] = d;
            query.sortDocs(ptrs, arg);
            const tmp = try arena.allocSlice(Value, ctx.len);
            for (ptrs, 0..) |p, i| tmp[i] = p.*;
            @memcpy(ctx, tmp);
        } else if (query.eqlBytes(op, "$skip")) {
            const n: usize = if (arg.* == .int and arg.int > 0) @intCast(arg.int) else 0;
            ctx = if (n < ctx.len) ctx[n..] else ctx[ctx.len..];
        } else if (query.eqlBytes(op, "$limit")) {
            const n: usize = if (arg.* == .int and arg.int >= 0) @intCast(arg.int) else 0;
            ctx = ctx[0..@min(ctx.len, n)];
        } else if (query.eqlBytes(op, "$count")) {
            const field = switch (arg.*) { .str => |s| s, else => return error.BadStage };
            const out = try arena.allocSlice(Member, 1);
            out[0] = .{ .key = field, .value = Value{ .int = @intCast(ctx.len) } };
            const one = try arena.allocSlice(Value, 1);
            one[0] = Value{ .obj = out };
            ctx = one;
        } else if (query.eqlBytes(op, "$unwind")) {
            ctx = try stageUnwind(ctx, arg, arena);
        } else {
            return error.UnknownStage;
        }
    }
    return ctx;
}
