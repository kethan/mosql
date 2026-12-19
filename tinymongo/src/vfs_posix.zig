//! Native file bindings for the VFS vtable — raw Linux syscalls.
//!
//! Deliberately avoids std.Io (its Threaded machinery alone blows the
//! 40 KB shared-library gate). The release gate runs on Linux; other
//! OSes compile and return NotSupported/-1 at runtime.

const builtin = @import("builtin");
const std = @import("std");
const vfs = @import("vfs.zig");

const linux = std.os.linux;

pub fn open(path: []const u8, create: bool) vfs.OpenError!vfs.File {
    if (builtin.os.tag != .linux) return error.NotSupported;

    var path_buf: [4096]u8 = undefined;
    if (path.len >= path_buf.len) return error.Io;
    @memcpy(path_buf[0..path.len], path);
    path_buf[path.len] = 0;

    const flags: linux.O = .{ .ACCMODE = .RDWR, .CREAT = create };
    const dirfd: linux.fd_t = @bitCast(@as(i32, linux.AT.FDCWD));
    const rc: isize = @bitCast(linux.openat(dirfd, path_buf[0 .. path.len :0].ptr, flags, 0o644));
    if (rc < 0) {
        if (!create and -rc == @intFromEnum(std.posix.E.NOENT)) return error.FileNotFound;
        return error.Io;
    }
    return .{ .ctx = @ptrFromInt(@as(usize, @intCast(rc))), .vtable = &vtable };
}

fn fdOf(ctx: *anyopaque) linux.fd_t {
    return @intCast(@intFromPtr(ctx));
}

fn sizeFn(ctx: *anyopaque) i64 {
    if (builtin.os.tag != .linux) return -1;
    const pos = linux.lseek(fdOf(ctx), 0, 2); // SEEK_END
    const signed: i64 = @bitCast(pos);
    if (signed < -4095) return -1; // error-encoded -errno
    return signed;
}

fn readAtFn(ctx: *anyopaque, offset: u64, buf: []u8) isize {
    if (builtin.os.tag != .linux) return -1;
    if (buf.len == 0) return 0;
    return @bitCast(linux.pread(fdOf(ctx), buf.ptr, buf.len, @intCast(offset)));
}

fn writeAtFn(ctx: *anyopaque, offset: u64, buf: []const u8) isize {
    if (builtin.os.tag != .linux) return -1;
    if (buf.len == 0) return 0;
    return @bitCast(linux.pwrite(fdOf(ctx), buf.ptr, buf.len, @intCast(offset)));
}

fn truncateFn(ctx: *anyopaque, len: u64) i32 {
    if (builtin.os.tag != .linux) return -1;
    const rc: isize = @bitCast(linux.ftruncate(fdOf(ctx), @intCast(len)));
    if (rc < 0) return -1;
    return 0;
}

fn syncFn(ctx: *anyopaque) i32 {
    if (builtin.os.tag != .linux) return -1;
    const rc: isize = @bitCast(linux.fsync(fdOf(ctx)));
    if (rc < 0) return -1;
    return 0;
}

fn closeFn(ctx: *anyopaque) void {
    if (builtin.os.tag != .linux) return;
    const rc: isize = @bitCast(linux.close(fdOf(ctx)));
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
