// Cross-platform storage shim (spec §1): a four-function table handed to
// the engine at open time, so the core never imports an OS layer.
//
// Native bindings (raw syscalls on Linux, kernel32 on Windows, libc on
// macOS, callbacks for wasm32-freestanding) land with the .db/.ndjson
// storage work; for now the table is defined and `native()` reports that
// no backend is wired yet.
pub const File = struct {
    ctx: *anyopaque,
    vtable: *const VTable,
};

pub const VTable = struct {
    /// Read up to buf.len bytes at offset; bytes read or <0 on error.
    read_at: *const fn (ctx: *anyopaque, offset: u64, buf: []u8) isize,
    /// Write buf.len bytes at offset; bytes written or <0 on error.
    write_at: *const fn (ctx: *anyopaque, offset: u64, buf: []const u8) isize,
    /// Set the file length; 0 on success, <0 on error.
    truncate: *const fn (ctx: *anyopaque, len: u64) i32,
    /// Flush to stable storage; 0 on success, <0 on error.
    sync: *const fn (ctx: *anyopaque) i32,
    /// Release the handle (engine calls this from tm_close).
    close: *const fn (ctx: *anyopaque) void,
};

/// Build a File from a caller-supplied table (the wasm/callback mode).
pub fn fromTable(ctx: *anyopaque, vtable: *const VTable) File {
    return .{ .ctx = ctx, .vtable = vtable };
}

/// Native OS backend — not wired yet (storage lands next).
pub fn native() ?File {
    return null;
}
