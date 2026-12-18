// mosql-zig entry — pure no-std: the kernel hands us the stack, we
// split argv in place, dispatch, exit_group. (Pattern proven by
// tinymongo/src/cli_linux.zig; no std.start, no libc, no TLS data.)
const builtin = @import("builtin");
const cli = @import("cli.zig");

var g_args: [64][]const u8 = undefined;

pub fn _start() callconv(.naked) noreturn {
    if (builtin.cpu.arch != .x86_64)
        @compileError("mosql-zig: custom _start is x86_64-only in M1");
    asm volatile (
        \\xorl %%ebp, %%ebp
        \\movq %%rsp, %%rdi // argc at (%rsp), argv at 8(%rsp)
        \\andq $-16, %%rsp
        \\callq *%[m]
        \\movl %%eax, %%edi
        \\movl $231, %%eax // exit_group
        \\syscall
        :
        : [m] "r" (&run),
    );
}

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
    return cli.run(g_args[0..@min(argc, g_args.len)]);
}

comptime {
    @export(&_start, .{ .name = "_start" });
}
