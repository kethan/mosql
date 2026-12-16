// Cross-platform storage shim (spec §1): a function table handed to the
// engine at open time, so the core never imports an OS layer.
//
// Native bindings (posix via std.Io; raw syscalls / kernel32 / wasm
// callbacks land per-platform as needed) are behind `native()`: on
// freestanding targets it reports NotSupported, and the wasm build plugs
// in `fromTable` instead.
const builtin = @import("builtin");

pub const File = struct {
    ctx: *anyopaque,
    vtable: *const VTable,
};

pub const VTable = struct {
    /// File length in bytes; <0 on error.
    size: *const fn (ctx: *anyopaque) i64,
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

pub const OpenError = error{ NotSupported, Io, FileNotFound };

/// Build a File from a caller-supplied table (the wasm/callback mode).
pub fn fromTable(ctx: *anyopaque, vtable: *const VTable) File {
    return .{ .ctx = ctx, .vtable = vtable };
}

/// Native OS backend. `create` allows materializing a missing file.
/// Freestanding targets (browser wasm) have no files: NotSupported.
/// Linux keeps the raw-syscall table (size gate); macOS/BSD go through
/// libc; Windows through kernel32. Non-selected backends are
/// comptime-dead, so each platform only links its own code.
pub fn native(path: []const u8, create: bool) OpenError!File {
    if (builtin.os.tag == .freestanding) return error.NotSupported;
    if (builtin.os.tag == .linux) return @import("vfs_posix.zig").open(path, create);
    if (builtin.os.tag == .windows) return @import("vfs_windows.zig").open(path, create);
    if (builtin.os.tag == .wasi) return @import("vfs_wasi.zig").open(path, create);
    return @import("vfs_libc.zig").open(path, create);
}

// Convenience wrappers over the table.
pub fn size(f: File) error{Io}!u64 {
    const n = f.vtable.size(f.ctx);
    if (n < 0) return error.Io;
    return @intCast(n);
}

pub fn readAllAt(f: File, offset: u64, buf: []u8) error{Io}!void {
    var off = offset;
    var got: usize = 0;
    while (got < buf.len) {
        const n = f.vtable.read_at(f.ctx, off, buf[got..]);
        if (n < 0) return error.Io;
        if (n == 0) return error.Io; // short read: caller sized exactly
        got += @intCast(n);
        off += @intCast(n);
    }
}

pub fn writeAllAt(f: File, offset: u64, buf: []const u8) error{Io}!void {
    const n = f.vtable.write_at(f.ctx, offset, buf);
    if (n < 0 or n != buf.len) return error.Io;
}

pub fn truncate(f: File, len: u64) error{Io}!void {
    if (f.vtable.truncate(f.ctx, len) < 0) return error.Io;
}

pub fn sync(f: File) error{Io}!void {
    if (f.vtable.sync(f.ctx) < 0) return error.Io;
}

pub fn close(f: File) void {
    f.vtable.close(f.ctx);
}
