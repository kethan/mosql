// mosql-zig entry — no std: crt1 hands us argc/argv, we split them in
// place, dispatch, return the exit code. (libc arrives only for
// tiny-net's HTTPS client — the runtime code stays @import("std")-free.)
const builtin = @import("builtin");
const cli = @import("cli.zig");

var g_args: [64][]const u8 = undefined;

/// libc entry (crt1 → main). tiny-net's HTTPS client pulls in libc, so
/// the freestanding naked _start gives way to the normal C ABI entry —
/// same argv split, same cli.run dispatch (and unlocks non-x86_64).
pub fn main(argc: i32, argv: [*][*:0]const u8, envp: [*][*:0]const u8) callconv(.c) i32 {
    _ = envp;
    const n: usize = @max(@as(usize, @intCast(argc)), 0);
    var i: usize = 0;
    while (i < n and i < g_args.len) : (i += 1) {
        const p = argv[i];
        var len: usize = 0;
        while (p[len] != 0) len += 1;
        g_args[i] = p[0..len];
    }
    return cli.run(g_args[0..@min(n, g_args.len)]);
}

comptime {
    @export(&main, .{ .name = "main" });
}
