// main.zig — pure Zig standalone entrypoint for tiny_net.
//
//   tiny-net copy <src> <dst>        stream-copy a file (128 KB buffer)
//   tiny-net serve <port> <dir>      HTTP/1.1 + static file server
//
// Exit codes: 0 ok, 1 runtime failure, 2 usage.
// Zig 0.17 entry: main receives std.process.Init.Minimal (args + environ).

const builtin = @import("builtin");
const std = @import("std");
const tn = @import("tiny_net.zig");

fn strEql(a: []const u8, b: []const u8) bool {
    if (a.len != b.len) return false;
    var i: usize = 0;
    while (i < a.len) : (i += 1) if (a[i] != b[i]) return false;
    return true;
}

fn handler(ctx: *tn.Context) void {
    if (strEql(ctx.path, "/ping")) {
        ctx.text(200, "pong\n");
        return;
    }
    if (strEql(ctx.method, "POST") and strEql(ctx.path, "/echo")) {
        ctx.json(200, ctx.body);
        return;
    }
    ctx.serveStatic();
}

fn parseU16(s: []const u8) ?u16 {
    if (s.len == 0 or s.len > 5) return null;
    var v: u32 = 0;
    var i: usize = 0;
    while (i < s.len) : (i += 1) {
        const ch = s[i];
        if (ch < '0' or ch > '9') return null;
        v = v * 10 + (ch - '0');
        if (v > 65535) return null;
    }
    return @intCast(v);
}

const ArgCollector = struct {
    buf: []u8,
    used: usize = 0,
    args: [4][]const u8 = undefined,
    argc: usize = 0,

    fn push(self: *ArgCollector, a: []const u8) bool {
        if (self.argc >= 4) return true; // stop collecting
        if (self.used + a.len + 1 > self.buf.len) return false;
        const start = self.used;
        var i: usize = 0;
        while (i < a.len) : (i += 1) self.buf[self.used + i] = a[i];
        self.used += a.len;
        self.buf[self.used] = 0;
        self.used += 1;
        self.args[self.argc] = self.buf[start .. start + a.len];
        self.argc += 1;
        return true;
    }
};

pub fn main(init: std.process.Init.Minimal) u8 {
    var arg_buf: [4096]u8 = undefined;
    var ac = ArgCollector{ .buf = &arg_buf };

    if (comptime builtin.os.tag == .windows) {
        var it = std.process.Args.Iterator.initAllocator(init.args, std.heap.page_allocator) catch return 1;
        defer it.deinit();
        while (it.next()) |a| {
            if (!ac.push(a)) return 2;
        }
    } else {
        var it = std.process.Args.Iterator.init(init.args);
        while (it.next()) |a| {
            if (!ac.push(a)) return 2;
        }
    }

    if (ac.argc < 2) return 2;

    if (strEql(ac.args[1], "copy")) {
        if (ac.argc < 4) return 2;
        const n = tn.streamCopy(toC(ac.args[2]), toC(ac.args[3]));
        return if (n < 0) 1 else 0;
    }
    if (strEql(ac.args[1], "serve")) {
        if (ac.argc < 4) return 2;
        const port = parseU16(ac.args[2]) orelse return 2;
        const rc = tn.listenAndServe(port, ac.args[3], handler);
        return if (rc == 0) 0 else 1;
    }
    return 2;
}

/// Reinterpret an arg-arena slice as a C string (a NUL follows each copy).
fn toC(s: []const u8) [*:0]const u8 {
    return @ptrCast(s.ptr);
}
