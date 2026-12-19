// tinymongo CLI entry for linux/x86_64 — skips std.start entirely
// (argv/envp parsing we never read, signal-stack attach, stack
// expansion). The kernel hands us the stack, we hand argv to the
// portable command layer in cli.zig, we exit_group. x86_64 v1 — the
// size gate runs there; std.start only exports its own _start when
// the root doesn't declare one (std/start.zig checks @hasDecl).
const builtin = @import("builtin");
const cli = @import("cli.zig");

var g_args: [8][]const u8 = undefined;

pub fn _start() callconv(.naked) noreturn {
    if (builtin.cpu.arch != .x86_64)
        @compileError("tinymongo CLI: custom _start is x86_64-only in v1");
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
    return cli.run(g_args[0..@min(argc, g_args.len)]);
}

// std.start only exports its own when @hasDecl(root, "_start") is
// false; `pub fn` satisfies that check but needs explicit @export to
// reach the ELF symbol table.
comptime {
    @export(&_start, .{ .name = "_start" });
}
