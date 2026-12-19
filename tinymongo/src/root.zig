// tinymongo library root — nostd engine + C ABI surface.
pub const Arena = @import("arena.zig").Arena;
pub const json = @import("json.zig");
pub const query = @import("query.zig");
pub const update = @import("update.zig");
pub const pipeline = @import("pipeline.zig");
pub const store = @import("store.zig");
pub const vfs = @import("vfs.zig");
pub const c_abi = @import("c_abi.zig");

// Force the `export fn` surface into the shared library (lazy analysis
// would otherwise tree-shake the whole C ABI away). The CLI and the
// tests reference what they use directly — they don't pay ~1.5 KB for
// an ABI surface they never call.
const builtin = @import("builtin");
comptime {
    // Reactor convention: hosts (node:wasi) call wasi.initialize() ->
    // _initialize before the first syscall, which activates the WASI
    // context. wasm-only, so native exports stay at the 7 tm_* symbols.
    if (builtin.cpu.arch.isWasm()) {
        @export(&initialize, .{ .name = "_initialize" });
    }
    if (builtin.output_mode == .Lib) {
        _ = c_abi.tm_open;
        _ = c_abi.tm_insert;
        _ = c_abi.tm_find;
        _ = c_abi.tm_update;
        _ = c_abi.tm_delete;
        _ = c_abi.tm_compact;
        _ = c_abi.tm_close;
    }
}

fn initialize() callconv(.c) void {}

