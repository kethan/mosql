// Conformance loader: runs the committed vectors (../conformance/*.json)
// against the engine. Tests may use std — only the core is nostd.
//
// Runs every committed vector file: find.json (query surface),
// update.json (writes), aggregate.json (pipeline), mongo_compat.json
// (compared against mongo_expect — mongo semantics win for zig).
const std = @import("std"); // forced-rerun
const tm = @import("tinymongo");
const json = tm.json;
const query = tm.query;
const Arena = tm.Arena;

const SKIP_CASES = [_][]const u8{
    // $regex needs a real regex engine (v2); the loader refuses to run it
    // silently by asserting this list matches what it skipped.
    "find/regex",
};

fn hasRegex(v: *const json.Value) bool {
    switch (v.*) {
        .str => |s| return std.mem.indexOf(u8, s, "$regex") != null,
        .arr => |items| {
            for (items) |*it| {
                if (hasRegex(it)) return true;
            }
            return false;
        },
        .obj => |members| {
            for (members) |*m| {
                if (std.mem.eql(u8, m.key, "$regex")) return true;
                if (hasRegex(&m.value)) return true;
            }
            return false;
        },
        else => return false,
    }
}

fn member(v: *const json.Value, key: []const u8) ?*const json.Value {
    switch (v.*) {
        .obj => |members| for (members) |*m| {
            if (std.mem.eql(u8, m.key, key)) return &m.value;
        },
        else => {},
    }
    return null;
}

/// Deterministic JSON for failure messages: object keys sorted, arrays
/// in order.
fn stableString(v: json.Value, buf: []u8) []const u8 {
    var w = SBuf{ .buf = buf };
    w.value(v) catch return "<too long>";
    return w.buf[0..w.len];
}

const SBuf = struct {
    buf: []u8,
    len: usize = 0,

    fn raw(self: *SBuf, s: []const u8) void {
        if (self.len + s.len <= self.buf.len) {
            @memcpy(self.buf[self.len..][0..s.len], s);
            self.len += s.len;
        }
    }

    fn value(self: *SBuf, v: json.Value) error{OutOfMemory}!void {
        switch (v) {
            .nil => self.raw("null"),
            .boolean => |b| self.raw(if (b) "true" else "false"),
            .int => |i| {
                var tmp: [24]u8 = undefined;
                const s = std.fmt.bufPrint(&tmp, "{d}", .{i}) catch return error.OutOfMemory;
                self.raw(s);
            },
            .float => |f| {
                var tmp: [40]u8 = undefined;
                const s = std.fmt.bufPrint(&tmp, "{d}", .{f}) catch return error.OutOfMemory;
                self.raw(s);
            },
            .str => |s| {
                self.raw("\"");
                self.raw(s);
                self.raw("\"");
            },
            .arr => |items| {
                self.raw("[");
                for (items, 0..) |it, i| {
                    if (i > 0) self.raw(",");
                    try self.value(it);
                }
                self.raw("]");
            },
            .obj => |members| {
                // Sorted keys for deterministic output.
                var order: [256]usize = undefined;
                if (members.len > order.len) return error.OutOfMemory;
                for (members, 0..) |_, i| order[i] = i;
                var si: usize = 1;
                while (si < members.len) : (si += 1) {
                    var j = si;
                    while (j > 0 and std.mem.order(u8, members[order[j - 1]].key, members[order[j]].key) == .gt) : (j -= 1) {
                        const t = order[j - 1];
                        order[j - 1] = order[j];
                        order[j] = t;
                    }
                }
                self.raw("{");
                for (0..members.len) |ix| {
                    if (ix > 0) self.raw(",");
                    const m = members[order[ix]];
                    self.raw("\"");
                    self.raw(m.key);
                    self.raw("\":");
                    try self.value(m.value);
                }
                self.raw("}");
            },
        }
    }
};

fn fail(name: []const u8, expected: json.Value, actual: json.Value) void {
    var eb: [8192]u8 = undefined;
    var ab: [8192]u8 = undefined;
    std.debug.print(
        "\nFAIL {s}\n  expected: {s}\n  actual:   {s}\n",
        .{ name, stableString(expected, &eb), stableString(actual, &ab) },
    );
}

/// Strip top-level `_id` (strip_id cases: generated ids differ by design).
fn stripIds(docs: []json.Value, arena: *Arena) ![]json.Value {
    const out = try arena.allocSlice(json.Value, docs.len);
    for (docs, 0..) |d, i| {
        switch (d) {
            .obj => |members| {
                var n: usize = 0;
                for (members) |m| {
                    if (!std.mem.eql(u8, m.key, "_id")) n += 1;
                }
                const kept = try arena.allocSlice(json.Member, n);
                var k: usize = 0;
                for (members) |m| {
                    if (!std.mem.eql(u8, m.key, "_id")) {
                        kept[k] = m;
                        k += 1;
                    }
                }
                out[i] = json.Value{ .obj = kept };
            },
            else => out[i] = d,
        }
    }
    return out;
}

/// Build the output value for a find/count/distinct row (the harness
/// shapes: [docs] | [{count:n}] | n | [values]).
fn findOutput(docs: []const json.Value, args: *const json.Value, op: []const u8, arena: *Arena) !json.Value {
    const empty = try arena.allocSlice(json.Member, 0);
    const query_v = member(args, "query") orelse &@as(json.Value, .{ .obj = empty });

    var fargs = tm.query.FindArgs{ .query = query_v };
    if (member(args, "projection")) |p| fargs.projection = p;
    if (member(args, "sort")) |srt| fargs.sort = srt;
    if (member(args, "skip")) |sk| switch (sk.*) {
        .int => |i| fargs.skip = @intCast(@max(i, 0)),
        else => return error.BadVector,
    };
    if (member(args, "limit")) |l| switch (l.*) {
        .int => |i| fargs.limit = @intCast(@max(i, 0)),
        else => return error.BadVector,
    };
    if (member(args, "count")) |c| fargs.count = c.* == .boolean and c.boolean;
    if (std.mem.eql(u8, op, "count")) fargs.count = true;
    if (std.mem.eql(u8, op, "distinct")) {
        const field = switch (member(args, "field").?.*) { .str => |str| str, else => return error.BadVector };
        fargs.distinct = field;
    }

    const result = try tm.query.find(docs, fargs, arena);
    return switch (result) {
        .docs => |d| json.Value{ .arr = d },
        .values => |v| json.Value{ .arr = v },
        // op=count returns the bare number; find(...).count() returns
        // [{count:n}] (harness.runCase output shapes).
        .count => |c| blk: {
            if (std.mem.eql(u8, op, "find")) {
                const m = try arena.allocSlice(json.Member, 1);
                m[0] = .{ .key = "count", .value = json.Value{ .int = @intCast(c) } };
                const one = try arena.allocSlice(json.Value, 1);
                one[0] = json.Value{ .obj = m };
                break :blk json.Value{ .arr = one };
            }
            break :blk json.Value{ .int = @intCast(c) };
        },
    };
}

/// Execute one vector row exactly as conformance/harness.mjs does.
fn runCase(case: *const json.Value, arena: *Arena) !json.Value {
    const op = switch (member(case, "op").?.*) { .str => |s| s, else => return error.BadVector };
    const docs_v = member(case, "docs").?;
    const docs = switch (docs_v.*) { .arr => |a| a, else => return error.BadVector };
    const args = member(case, "args").?;
    const strip_id = if (member(case, "strip_id")) |f| f.* == .boolean and f.boolean else false;

    var out: json.Value = if (std.mem.eql(u8, op, "find") or
        std.mem.eql(u8, op, "count") or
        std.mem.eql(u8, op, "distinct"))
        try findOutput(docs, args, op, arena)
    else if (std.mem.eql(u8, op, "aggregate"))
    blk: {
        const pipe = member(args, "pipeline") orelse return error.BadVector;
        const res = try tm.pipeline.run(docs, pipe, arena);
        break :blk json.Value{ .arr = res };
    } else blk: {
        const outcome = try tm.update.run(docs, op, args, arena);
        // Harness: insert* + strip_id -> {docs} only (insertedId is
        // engine-specific); every other write -> {result, docs}.
        const is_insert = std.mem.eql(u8, op, "insertOne") or std.mem.eql(u8, op, "insertMany");
        if (strip_id and is_insert) {
            const stripped = try stripIds(outcome.docs, arena);
            const m = try arena.allocSlice(json.Member, 1);
            m[0] = .{ .key = "docs", .value = json.Value{ .arr = stripped } };
            break :blk json.Value{ .obj = m };
        }
        const docs_out: []json.Value = if (strip_id) try stripIds(outcome.docs, arena) else outcome.docs;
        const m = try arena.allocSlice(json.Member, 2);
        m[0] = .{ .key = "result", .value = outcome.result };
        m[1] = .{ .key = "docs", .value = json.Value{ .arr = docs_out } };
        break :blk json.Value{ .obj = m };
    };

    if (strip_id) {
        switch (out) {
            .arr => |d| out = json.Value{ .arr = try stripIds(d, arena) },
            else => {},
        }
    }
    return out;
}

fn runVectorFile(
    alloc: std.mem.Allocator,
    engine_buf: []u8,
    path: []const u8,
    expect_key: []const u8,
    min_ran: usize,
    allow_skip: bool,
    label: []const u8,
) !void {
    const bytes = try std.Io.Dir.cwd().readFileAlloc(std.testing.io, path, alloc, .limited(128 * 1024 * 1024));
    defer alloc.free(bytes);

    const vec_buf = try alloc.alloc(u8, 32 * 1024 * 1024);
    defer alloc.free(vec_buf);
    var vec_arena = Arena.init(vec_buf);
    const cases_v = json.parse(bytes, &vec_arena) catch |e| {
        std.debug.print("{s} parse error: {}\n", .{ label, e });
        return error.TestFailed;
    };
    const cases = switch (cases_v) { .arr => |a| a, else => return error.TestFailed };

    var ran: usize = 0;
    var skipped: usize = 0;
    var failures: usize = 0;

    for (cases) |*case| {
        const name = switch (member(case, "name").?.*) { .str => |s| s, else => return error.BadVector };
        const args = member(case, "args").?;

        if (hasRegex(args)) {
            if (!allow_skip) {
                std.debug.print("FAIL {s}: $regex not supported here\n", .{name});
                failures += 1;
                continue;
            }
            skipped += 1;
            var found = false;
            for (SKIP_CASES) |sc| {
                if (std.mem.eql(u8, sc, name)) found = true;
            }
            if (!found) {
                std.debug.print("FAIL {s}: $regex case not in SKIP_CASES\n", .{name});
                return error.TestFailed;
            }
            continue;
        }

        var e_arena = Arena.init(engine_buf);
        const actual = runCase(case, &e_arena) catch |e| {
            std.debug.print("FAIL {s}: engine error {}\n", .{ name, e });
            return error.TestFailed;
        };
        const expect = member(case, expect_key) orelse member(case, "expect").?;
        if (!query.deepEquals(expect, &actual)) {
            fail(name, expect.*, actual);
            failures += 1;
        }
        ran += 1;
    }

    if (allow_skip and skipped != SKIP_CASES.len) {
        std.debug.print("skip mismatch: {d} skipped, SKIP_CASES has {d}\n", .{ skipped, SKIP_CASES.len });
        return error.TestFailed;
    }
    std.debug.print(
        "{s}: {d} ran, {d} skipped, {d} failed\n",
        .{ label, ran, skipped, failures },
    );
    if (failures > 0) return error.TestFailed;
    try std.testing.expect(ran >= min_ran);
}

fn freshBuf(alloc: std.mem.Allocator) ![]u8 {
    return try alloc.alloc(u8, 64 * 1024 * 1024);
}

test "find.json conformance" {
    const alloc = std.testing.allocator;
    const engine_buf = try freshBuf(alloc);
    defer alloc.free(engine_buf);
    try runVectorFile(alloc, engine_buf, "conformance/find.json", "expect", 35, true, "find.json");
}

test "update.json conformance" {
    const alloc = std.testing.allocator;
    const engine_buf = try freshBuf(alloc);
    defer alloc.free(engine_buf);
    try runVectorFile(alloc, engine_buf, "conformance/update.json", "expect", 28, false, "update.json");
}

test "aggregate.json conformance" {
    const alloc = std.testing.allocator;
    const engine_buf = try freshBuf(alloc);
    defer alloc.free(engine_buf);
    try runVectorFile(alloc, engine_buf, "conformance/aggregate.json", "expect", 16, false, "aggregate.json");
}

test "mongo_compat.json conformance" {
    const alloc = std.testing.allocator;
    const engine_buf = try freshBuf(alloc);
    defer alloc.free(engine_buf);
    // Mongo semantics win for zig: compare against mongo_expect.
    try runVectorFile(alloc, engine_buf, "conformance/mongo_compat.json", "mongo_expect", 7, false, "mongo_compat.json");
}


