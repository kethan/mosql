// tinymongo CLI (spec §5) — file commands over the store.
//
// nostd on purpose: argv comes from /proc/self/cmdline, output goes
// through raw Linux write(2), numbers are hand-rolled — no std.Io
// (Threaded epoll machinery) and no std.fmt, which is what kept the
// std-based build at 186 KB. Target band: 15–35 KB.
//
// v1 single-threaded; one process owns the file. Exit codes: 0 ok
// (including bare usage — the CI smoke step relies on it), 1 error.
const std = @import("std");
const builtin = @import("builtin");
const linux = std.os.linux;
const tm = @import("tinymongo");

// Own entry point: skips std.start entirely (argv/envp parsing we
// never read, signal-stack attach, stack expansion). The kernel hands
// us the stack, we call main, we exit_group. x86_64 v1 — the size
// gate runs there; std.start only exports its own _start when the
// root doesn't declare one (std/start.zig checks @hasDecl).
pub fn _start() callconv(.naked) noreturn {
    if (builtin.cpu.arch != .x86_64)
        @compileError("tinymongo CLI: custom _start is x86_64-only in v1");
    asm volatile (
        \\xorl %%ebp, %%ebp
        \\movq %%rsp, %%rdi // argc at (%rsp), argv at 8(%rsp)
        \\andq $-16, %%rsp
        \\callq *%[m]
        \\movzbl %%al, %%edi
        \\movl $231, %%eax // exit_group
        \\syscall
        :
        : [m] "r" (&run),
    );
}

/// Kernel stack layout at entry: argc, argv[0..argc], NULL, envp..., NULL.
/// Split it in place — no /proc read needed.
fn run(raw_rsp: usize) callconv(.c) u8 {
    const argc = @as(*const usize, @ptrFromInt(raw_rsp)).*;
    const argv: [*][*:0]const u8 = @ptrFromInt(raw_rsp + @sizeOf(usize));
    var i: usize = 0;
    while (i < argc and i < g_args.len) : (i += 1) {
        const p = argv[i];
        var len: usize = 0;
        while (p[len] != 0) len += 1;
        g_args[i] = p[0..len];
    }
    g_args_n = @min(argc, g_args.len);
    return main(g_args[0..g_args_n]);
}

// std.start only exports its own when @hasDecl(root, "_start") is
// false; `pub fn` satisfies that check but needs explicit @export to
// reach the ELF symbol table.
comptime {
    @export(&_start, .{ .name = "_start" });
}

const usage =
    "usage: tinymongo <file> <command>\n" ++
    "  insert '<doc json>'\n" ++
    "  find    '<spec json>'\n" ++
    "  update  '<selector>' '<update json>'\n" ++
    "  delete  '<selector>'\n" ++
    "  compact\n";

// ---- raw syscalls ------------------------------------------------

noinline fn writeAll(fd: linux.fd_t, bytes: []const u8) void {
    var off: usize = 0;
    while (off < bytes.len) {
        const rc: isize = @bitCast(linux.write(fd, bytes.ptr + off, bytes.len - off));
        if (rc <= 0) return; // reader closed (EPIPE) or hard error: stop
        off += @intCast(rc);
    }
}

noinline fn failParts(parts: []const []const u8) noreturn {
    for (parts) |p| writeAll(2, p);
    linux.exit_group(1);
}

noinline fn failOp(op: []const u8, e: anyerror) noreturn {
    writeAll(2, op);
    writeAll(2, ": ");
    writeAll(2, @errorName(e));
    writeAll(2, "\n");
    linux.exit_group(1);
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

// ---- argv (NUL-separated /proc/self/cmdline) ---------------------

var g_args: [8][]const u8 = undefined;
var g_args_n: usize = 0;

// Static backing memory: .bss, so it costs nothing in the binary.
var g_store_mem: [64 << 20]u8 align(16) = undefined;
var g_out_mem: [16 << 20]u8 align(16) = undefined;

fn main(args_in: []const []const u8) u8 {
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
