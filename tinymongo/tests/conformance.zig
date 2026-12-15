// Conformance loader: runs the committed vectors (../conformance/*.json)
// against the engine. Tests may use std — only the core is nostd.
//
// v1 scope: find.json (query operators, sort/skip/limit, projection,
// count, distinct). update.json and aggregate.json are generated and
// gated against the JS reference; their zig runs land with those stages.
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

fn runFindJson(alloc: std.mem.Allocator, engine_buf: []u8) !void {
    // zig build runs tests with cwd = build root (tinymongo/).
    const path = "conformance/find.json";
    const bytes = try std.Io.Dir.cwd().readFileAlloc(std.testing.io, path, alloc, .limited(128 * 1024 * 1024));
    defer alloc.free(bytes);

    // Parsed vector lives in its own arena (stable for the whole run).
    const vec_buf = try alloc.alloc(u8, 16 * 1024 * 1024);
    defer alloc.free(vec_buf);
    var vec_arena = Arena.init(vec_buf);
    const cases_v = json.parse(bytes, &vec_arena) catch |e| {
        std.debug.print("vector parse error: {}\n", .{e});
        return error.TestFailed;
    };
    const cases = switch (cases_v) { .arr => |a| a, else => return error.TestFailed };

    var ran: usize = 0;
    var skipped: usize = 0;
    var failures: usize = 0;

    for (cases) |*case| {
        const name = switch (member(case, "name").?.*) { .str => |s| s, else => return error.TestFailed };
        const op = switch (member(case, "op").?.*) { .str => |s| s, else => return error.TestFailed };
        const docs_v = member(case, "docs").?;
        const docs = switch (docs_v.*) { .arr => |a| a, else => return error.TestFailed };
        const args = member(case, "args").?;
        const expect = member(case, "expect").?;
        const strip_id = if (member(case, "strip_id")) |f| f.* == .boolean and f.boolean else false;

        if (hasRegex(args)) {
            skipped += 1;
            var found = false;
            for (SKIP_CASES) |s| {
                if (std.mem.eql(u8, s, name)) found = true;
            }
            if (!found) {
                std.debug.print("FAIL {s}: $regex case not in SKIP_CASES\n", .{name});
                return error.TestFailed;
            }
            continue;
        }

        var e_arena = Arena.init(engine_buf);
        const query_v = member(args, "query") orelse blk: {
            const empty = try e_arena.allocSlice(json.Member, 0);
            break :blk &@as(json.Value, .{ .obj = empty });
        };

        var fargs = tm.query.FindArgs{ .query = query_v };
        if (member(args, "projection")) |p| fargs.projection = p;
        if (member(args, "sort")) |s| fargs.sort = s;
        if (member(args, "skip")) |s| switch (s.*) {
            .int => |i| fargs.skip = @intCast(@max(i, 0)),
            else => return error.TestFailed,
        };
        if (member(args, "limit")) |l| switch (l.*) {
            .int => |i| fargs.limit = @intCast(@max(i, 0)),
            else => return error.TestFailed,
        };
        if (member(args, "count")) |c| fargs.count = c.* == .boolean and c.boolean;

        const on_err = struct {
            fn handle(nm: []const u8, e: anyerror) error{TestFailed} {
                std.debug.print("FAIL {s}: engine error {}\n", .{ nm, e });
                return error.TestFailed;
            }
        }.handle;
        const result: tm.query.FindResult = if (std.mem.eql(u8, op, "count")) blk: {
            fargs.count = true;
            break :blk tm.query.find(docs, fargs, &e_arena) catch |e| return on_err(name, e);
        } else if (std.mem.eql(u8, op, "distinct")) blk: {
            const field = switch (member(args, "field").?.*) { .str => |s| s, else => return error.TestFailed };
            fargs.distinct = field;
            break :blk tm.query.find(docs, fargs, &e_arena) catch |e| return on_err(name, e);
        } else if (std.mem.eql(u8, op, "find")) blk: {
            break :blk tm.query.find(docs, fargs, &e_arena) catch |e| return on_err(name, e);
        } else {
            std.debug.print("FAIL {s}: unsupported op {s}\n", .{ name, op });
            return error.TestFailed;
        };

        var actual: json.Value = switch (result) {
            .docs => |d| json.Value{ .arr = d },
            .values => |v| json.Value{ .arr = v },
            .count => |c| json.Value{ .int = @intCast(c) },
        };
        if (strip_id) {
            switch (actual) {
                .arr => |d| actual = json.Value{ .arr = try stripIds(d, &e_arena) },
                else => {},
            }
        }

        if (!query.deepEquals(expect, &actual)) {
            fail(name, expect.*, actual);
            failures += 1;
        }
        ran += 1;
    }

    // The skip list must match reality exactly.
    if (skipped != SKIP_CASES.len) {
        std.debug.print("skip mismatch: ran skip on {d} cases, SKIP_CASES has {d}\n", .{ skipped, SKIP_CASES.len });
        return error.TestFailed;
    }
    std.debug.print(
        "find.json: {d} ran, {d} skipped ($regex), {d} failed\n",
        .{ ran, skipped, failures },
    );
    if (failures > 0) return error.TestFailed;
    try std.testing.expect(ran >= 35);
}

test "find.json conformance" {
    const alloc = std.testing.allocator;
    const engine_buf = try alloc.alloc(u8, 64 * 1024 * 1024);
    defer alloc.free(engine_buf);
    try runFindJson(alloc, engine_buf);
}
