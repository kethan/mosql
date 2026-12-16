//! Native file bindings for the VFS vtable via libc (macOS / BSD /
//! other POSIX-with-libc targets). Same contract as vfs_posix: raw
//! fds, <0 = error. Only selected on non-Linux libc targets — Linux
//! keeps the raw-syscall backend so the release gate stays identical.

const builtin = @import("builtin");
const std = @import("std");
const vfs = @import("vfs.zig");

const c = std.c;

fn enabled() bool {
    return builtin.link_libc and builtin.os.tag != .linux and builtin.os.tag != .windows;
}

pub fn open(path: []const u8, create: bool) vfs.OpenError!vfs.File {
    if (!enabled()) return error.NotSupported;
    var buf: [4096]u8 = undefined;
    if (path.len >= buf.len) return error.Io;
    @memcpy(buf[0..path.len], path);
    buf[path.len] = 0;
    // linux/bsd/macos style has ACCMODE; wasi-musl uses read/write bits.
    const flags: c.O = if (@hasField(c.O, "ACCMODE"))
        .{ .ACCMODE = .RDWR, .CREAT = create }
    else
        .{ .read = true, .write = true, .CREAT = create };
    const fd = c.open(buf[0..path.len :0].ptr, flags, @as(c_int, 0o644));
    if (fd < 0) {
        const e = c._errno().*;
        if (!create and e == @as(c_int, @intCast(@intFromEnum(std.posix.E.NOENT))))
            return error.FileNotFound;
        return error.Io;
    }
    return .{ .ctx = @ptrFromInt(@as(usize, @intCast(fd))), .vtable = &vtable };
}

fn fdOf(ctx: *anyopaque) c.fd_t {
    return @intCast(@intFromPtr(ctx));
}

fn sizeFn(ctx: *anyopaque) i64 {
    if (!enabled()) return -1;
    const off = c.lseek(fdOf(ctx), 0, c.SEEK.END);
    return off; // -1 on error
}

fn readAtFn(ctx: *anyopaque, offset: u64, buf: []u8) isize {
    if (!enabled()) return -1;
    if (buf.len == 0) return 0;
    return c.pread(fdOf(ctx), buf.ptr, buf.len, @intCast(offset));
}

fn writeAtFn(ctx: *anyopaque, offset: u64, buf: []const u8) isize {
    if (!enabled()) return -1;
    if (buf.len == 0) return 0;
    return c.pwrite(fdOf(ctx), buf.ptr, buf.len, @intCast(offset));
}

fn truncateFn(ctx: *anyopaque, len: u64) i32 {
    if (!enabled()) return -1;
    return if (c.ftruncate(fdOf(ctx), @intCast(len)) == 0) 0 else -1;
}

fn syncFn(ctx: *anyopaque) i32 {
    if (!enabled()) return -1;
    return if (c.fsync(fdOf(ctx)) == 0) 0 else -1;
}

fn closeFn(ctx: *anyopaque) void {
    if (!enabled()) return;
    const rc = c.close(fdOf(ctx));
    _ = rc;
}

const vtable = vfs.VTable{
    .size = sizeFn,
    .read_at = readAtFn,
    .write_at = writeAtFn,
    .truncate = truncateFn,
    .sync = syncFn,
    .close = closeFn,
};
