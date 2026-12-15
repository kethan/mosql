// tinymongo CLI (spec §5) — file commands over the store. Not part of
// the nostd core: the CLI may use std.
//
// v1 single-threaded; one process owns the file. Exit codes: 0 ok
// (including bare usage — the CI smoke step relies on it), 1 error.
const std = @import("std");
const tm = @import("tinymongo");

const usage =
    "tinymongo — embedded document database\n" ++
    "\n" ++
    "usage:\n" ++
    "  tinymongo <file.db|file.ndjson|file.json> insert '<doc>'\n" ++
    "  tinymongo <file.db|file.ndjson|file.json> find    '{\"selector\":{},\"fields\":[\"_id\",\"age\"],\"limit\":10}'\n" ++
    "  tinymongo <file.db|file.ndjson|file.json> update  '<selector>' '<update>'\n" ++
    "  tinymongo <file.db|file.ndjson|file.json> delete  '<selector>'\n" ++
    "  tinymongo <file.db|file.ndjson|file.json> compact\n" ++
    "\n" ++
    "find spec keys: selector, fields (array of paths), sort, skip, limit.\n" ++
    "update is updateMany ($set/$unset/$inc/... operators).\n";

var g_threaded: std.Io.Threaded = undefined;
var g_io: ?std.Io = null;

fn io() std.Io {
    if (g_io == null) {
        g_threaded = std.Io.Threaded.init(std.heap.page_allocator, .{});
        g_io = g_threaded.io();
    }
    return g_io.?;
}

fn fail(comptime fmt: []const u8, args: anytype) noreturn {
    std.debug.print(fmt ++ "\n", args);
    std.process.exit(1);
}

fn stdoutWrite(bytes: []const u8) void {
    std.Io.File.stdout().writeStreamingAll(io(), bytes) catch |e|
        fail("stdout: {}", .{e});
}

/// formatJson into a heap buffer, growing until it fits.
fn toJson(alloc: std.mem.Allocator, value: *const tm.json.Value) []u8 {
    var cap: usize = 1 << 20;
    while (true) {
        const buf = alloc.alloc(u8, cap) catch fail("out of memory", .{});
        if (tm.json.formatJson(value, buf)) |s| {
            const out = alloc.alloc(u8, s.len + 1) catch fail("out of memory", .{});
            @memcpy(out[0..s.len], s);
            out[s.len] = '\n';
            alloc.free(buf);
            return out;
        } else |e| switch (e) {
            error.BufferTooSmall => {
                alloc.free(buf);
                if (cap > 256 << 20) fail("result too large", .{});
                cap *= 4;
            },
        }
    }
}

pub fn main(init: std.process.Init.Minimal) !void {
    const alloc = std.heap.page_allocator;
    var args_buf: [8][:0]const u8 = undefined;
    var args_n: usize = 0;
    {
        var it = std.process.Args.Iterator.init(init.args);
        defer it.deinit();
        while (it.next()) |a| {
            if (args_n < args_buf.len) {
                args_buf[args_n] = a;
                args_n += 1;
            }
        }
    }
    const args = args_buf[0..args_n];

    // Bare invocation prints usage and exits 0 (the CI smoke step).
    if (args.len < 3) {
        std.debug.print("{s}", .{usage});
        return;
    }
    const file = args[1];
    const cmd = args[2];

    const mem = try alloc.alloc(u8, 64 << 20);
    defer alloc.free(mem);
    const st = tm.store.Store.open(file, mem) catch |e|
        fail("open {s}: {}", .{ file, e });
    defer st.close();

    if (std.mem.eql(u8, cmd, "insert")) {
        if (args.len < 4) fail("insert needs a document\n{s}", .{usage});
        st.insert(args[3]) catch |e| fail("insert: {}", .{e});
        stdoutWrite("{\"inserted\":1}\n");
    } else if (std.mem.eql(u8, cmd, "find")) {
        const spec: []const u8 = if (args.len >= 4) args[3] else "{}";
        const result = st.find(spec) catch |e| fail("find: {}", .{e});
        const value: tm.json.Value = switch (result) {
            .docs => |d| .{ .arr = d },
            .values => |v| .{ .arr = v },
            .count => |c| blk: {
                const m = st.arena.allocSlice(tm.json.Member, 1) catch fail("oom", .{});
                m[0] = .{ .key = "count", .value = .{ .int = @intCast(c) } };
                const one = st.arena.allocSlice(tm.json.Value, 1) catch fail("oom", .{});
                one[0] = .{ .obj = m };
                break :blk .{ .arr = one };
            },
        };
        const s = toJson(alloc, &value);
        defer alloc.free(s);
        stdoutWrite(s);
    } else if (std.mem.eql(u8, cmd, "update")) {
        if (args.len < 5) fail("update needs selector and update\n{s}", .{usage});
        const r = st.updateMany(args[3], args[4], false) catch |e| fail("update: {}", .{e});
        var buf: [128]u8 = undefined;
        const s = std.fmt.bufPrint(&buf, "{{\"matched\":{d},\"modified\":{d}}}\n", .{ r.matched, r.modified }) catch fail("fmt", .{});
        stdoutWrite(s);
    } else if (std.mem.eql(u8, cmd, "delete")) {
        if (args.len < 4) fail("delete needs a selector\n{s}", .{usage});
        const n = st.deleteMany(args[3]) catch |e| fail("delete: {}", .{e});
        var buf: [64]u8 = undefined;
        const s = std.fmt.bufPrint(&buf, "{{\"deleted\":{d}}}\n", .{n}) catch fail("fmt", .{});
        stdoutWrite(s);
    } else if (std.mem.eql(u8, cmd, "compact")) {
        st.compact() catch |e| fail("compact: {}", .{e});
        stdoutWrite("{\"compacted\":1}\n");
    } else {
        fail("unknown command {s}\n{s}", .{ cmd, usage });
    }
}
