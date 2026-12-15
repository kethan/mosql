// tinymongo library root — nostd engine + C ABI surface.
pub const Arena = @import("arena.zig").Arena;
pub const json = @import("json.zig");
pub const query = @import("query.zig");
pub const update = @import("update.zig");
pub const pipeline = @import("pipeline.zig");
pub const store = @import("store.zig");
pub const vfs = @import("vfs.zig");
pub const c_abi = @import("c_abi.zig");

// Force the `export fn` surface into every compilation of this module
// (lazy analysis would otherwise tree-shake the whole C ABI away).
comptime {
    _ = c_abi.tm_open;
    _ = c_abi.tm_insert;
    _ = c_abi.tm_find;
    _ = c_abi.tm_update;
    _ = c_abi.tm_delete;
    _ = c_abi.tm_compact;
    _ = c_abi.tm_close;
}
