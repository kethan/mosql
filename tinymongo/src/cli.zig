// tinymongo CLI (spec §5) — file commands over the store.
//
// nostd on purpose: output goes through raw write(2), numbers are
// hand-rolled — no std.Io (Threaded epoll machinery) and no std.fmt,
// which is what kept the std-based build at 186 KB. Target band:
// 15–35 KB (linux/x86_64 gate; the entry lives in cli_linux.zig).
//
// Portable: linux/x86_64 boots via cli_linux.zig's stack argv; every
// other OS goes through std's start -> main(Minimal) below.
//
// v1 single-threaded; one process owns the file. Exit codes: 0 ok
// (including bare usage — the CI smoke step relies on it), 1 error.
const std = @import("std");
const builtin = @import("builtin");
const linux = std.os.linux;
const tm = @import("tinymongo");

// Windows stdio (only referenced from the comptime-dead-on-linux
// branch of writeAll, so Linux never links kernel32).
const winapi = struct {
    extern "kernel32" fn GetStdHandle(n: u32) callconv(.winapi) ?*anyopaque;
    extern "kernel32" fn WriteFile(
        h: ?*anyopaque,
        buf: [*]const u8,
        n: u32,
        written: *u32,
        overlapped: ?*anyopaque,
    ) callconv(.winapi) i32;
    const STD_OUTPUT_HANDLE: u32 = @bitCast(@as(i32, -11));
    const STD_ERROR_HANDLE: u32 = @bitCast(@as(i32, -12));
};

const usage =
    "usage: tinymongo <file> <command>\n" ++
    "  insert '<doc json>'\n" ++
    "  find    '<spec json>'\n" ++
    "  update  '<selector>' '<update json>'\n" ++
    "  delete  '<selector>'\n" ++
    "  compact\n";

// ---- raw syscalls ------------------------------------------------

noinline fn writeAll(fd: i32, bytes: []const u8) void {
    if (builtin.os.tag == .linux) {
        var off: usize = 0;
        while (off < bytes.len) {
            const rc: isize = @bitCast(linux.write(@intCast(fd), bytes.ptr + off, bytes.len - off));
            if (rc <= 0) return; // reader closed (EPIPE) or hard error: stop
            off += @intCast(rc);
        }
    } else if (builtin.os.tag == .windows) {
        const handle = winapi.GetStdHandle(if (fd == 2) winapi.STD_ERROR_HANDLE else winapi.STD_OUTPUT_HANDLE);
        var off: usize = 0;
        while (off < bytes.len) {
            var put: u32 = 0;
            if (winapi.WriteFile(handle, bytes.ptr + off, @intCast(bytes.len - off), &put, null) == 0) return;
            if (put == 0) return;
            off += put;
        }
    } else {
        var off: usize = 0;
        while (off < bytes.len) {
            const rc = std.c.write(fd, bytes.ptr + off, bytes.len - off);
            if (rc <= 0) return;
            off += @intCast(rc);
        }
    }
}

noinline fn exit1() noreturn {
    if (builtin.os.tag == .linux) {
        linux.exit_group(1);
    } else {
        std.process.exit(1); // comptime-else: never analyzed on linux
    }
}

noinline fn failParts(parts: []const []const u8) noreturn {
    for (parts) |p| writeAll(2, p);
    exit1();
}

noinline fn failOp(op: []const u8, e: anyerror) noreturn {
    writeAll(2, op);
    writeAll(2, ": ");
    writeAll(2, @errorName(e));
    writeAll(2, "\n");
    exit1();
}

noinline fn eql(a: []const u8, b: []const u8) bool {
    if (a.len != b.len) return false;
    var i: usize = 0;
    while (i < a.len) : (i += 1) if (a[i] != b[i]) return false;
    return true;
}

/// Decimal rendering without std.fmt.
noinline fn putU64(buf: []u8, v: u64) []const u8 {
    var tmp: [20]u8 = undefined;
    var n: usize = 0;
    var x: u64 = v;
    if (x == 0) {
        tmp[0] = '0';
        n = 1;
    }
    while (x > 0) {
        tmp[n] = @intCast('0' + (x % 10));
        n += 1;
        x /= 10;
    }
    var i: usize = 0;
    while (i < n) : (i += 1) buf[i] = tmp[n - 1 - i];
    return buf[0..n];
}

// ---- argv (raw stack on linux/x86_64; iterator elsewhere) --------

var g_args: [8][]const u8 = undefined;
var g_arg_buf: [4096]u8 = undefined;

// Static backing memory: .bss, so it costs nothing in the binary.
var g_store_mem: [64 << 20]u8 align(16) = undefined;
var g_out_mem: [16 << 20]u8 align(16) = undefined;

/// std.start entry for every non-(linux/x86_64) target: Minimal args
/// -> portable command layer.
pub fn main(init: std.process.Init.Minimal) u8 {
    var it = std.process.Args.Iterator.initAllocator(init.args, std.heap.page_allocator) catch return 1;
    defer it.deinit();
    var buf_off: usize = 0;
    var n: usize = 0;
    while (it.next()) |a| {
        if (n >= g_args.len) break;
        const len = @min(a.len, g_arg_buf.len - buf_off);
        @memcpy(g_arg_buf[buf_off..][0..len], a[0..len]);
        g_args[n] = g_arg_buf[buf_off..][0..len];
        buf_off += len;
        n += 1;
    }
    return run(g_args[0..n]);
}

/// Command layer: file + command + args. Shared by both entries.
pub fn run(args_in: []const []const u8) u8 {
    const args = args_in;

    // Bare invocation prints usage and exits 0 (the CI smoke step).
    if (args.len < 3) {
        writeAll(1, usage);
        return 0;
    }
    const file = args[1];
    const cmd = args[2];

    const st = tm.store.Store.open(file, &g_store_mem) catch |e|
        failParts(&.{ "open ", file, ": ", @errorName(e), "\n" });
    defer st.close();

    if (eql(cmd, "insert")) {
        if (args.len < 4) failParts(&.{ "insert: need doc\n", usage });
        st.insert(args[3]) catch |e| failOp("insert", e);
        writeAll(1, "{\"inserted\":1}\n");
    } else if (eql(cmd, "find")) {
        const spec: []const u8 = if (args.len >= 4) args[3] else "{}";
        const result = st.find(spec) catch |e| failOp("find", e);
        const value: tm.json.Value = switch (result) {
            .docs => |d| .{ .arr = d },
            .values => |v| .{ .arr = v },
            .count => |c| blk: {
                const m = st.arena.allocSlice(tm.json.Member, 1) catch
                    failParts(&.{"find: oom\n"});
                m[0] = .{ .key = "count", .value = .{ .int = @intCast(c) } };
                const one = st.arena.allocSlice(tm.json.Value, 1) catch
                    failParts(&.{"find: oom\n"});
                one[0] = .{ .obj = m };
                break :blk .{ .arr = one };
            },
        };
        const s = tm.json.formatJson(&value, &g_out_mem) catch
            failParts(&.{"find: too big\n"});
        writeAll(1, s);
        writeAll(1, "\n");
    } else if (eql(cmd, "update")) {
        if (args.len < 5) failParts(&.{ "update: need 2 args\n", usage });
        const r = st.updateMany(args[3], args[4], false) catch |e|
            failOp("update", e);
        var n1: [20]u8 = undefined;
        var n2: [20]u8 = undefined;
        writeAll(1, "{\"matched\":");
        writeAll(1, putU64(&n1, @intCast(r.matched)));
        writeAll(1, ",\"modified\":");
        writeAll(1, putU64(&n2, @intCast(r.modified)));
        writeAll(1, "}\n");
    } else if (eql(cmd, "delete")) {
        if (args.len < 4) failParts(&.{ "delete: need selector\n", usage });
        const n = st.deleteMany(args[3]) catch |e| failOp("delete", e);
        var num: [20]u8 = undefined;
        writeAll(1, "{\"deleted\":");
        writeAll(1, putU64(&num, @intCast(n)));
        writeAll(1, "}\n");
    } else if (eql(cmd, "compact")) {
        st.compact() catch |e| failOp("compact", e);
        writeAll(1, "{\"compacted\":1}\n");
    } else {
        failParts(&.{ "bad cmd: ", cmd, "\n", usage });
    }
    return 0;
}
