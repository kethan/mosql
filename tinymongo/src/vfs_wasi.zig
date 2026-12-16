//! Native file bindings for the VFS vtable on WASI (wasm32-wasi).
//!
//! Raw `wasi_snapshot_preview1` syscalls via std.os.wasi — deliberately
//! no wasi-libc: it isn't PIC, so the wasm shared module (which needs
//! -dynamic for its exports) cannot link it. Files come from the host's
//! preopens (node:wasi `preopens`, wasmtime `--dir`, ...).

const builtin = @import("builtin");
const std = @import("std");
const vfs = @import("vfs.zig");
const w = std.os.wasi;

fn enabled() bool {
    return builtin.os.tag == .wasi;
}

// Rights requested on the opened file (must be a subset of what the
// preopen grants; these are what the vtable actually exercises).
const FILE_RIGHTS: w.rights_t = .{
    .FD_READ = true,
    .FD_SEEK = true,
    .FD_SYNC = true,
    .FD_TELL = true,
    .FD_WRITE = true,
    .FD_FILESTAT_GET = true,
    .FD_FILESTAT_SET_SIZE = true,
};

pub fn open(path: []const u8, create: bool) vfs.OpenError!vfs.File {
    if (!enabled()) return error.NotSupported;

    // Locate a directory preopen covering `path`: absolute paths must
    // match the preopen name; relative paths use the first one.
    var dirfd: w.fd_t = -1;
    var rel: []const u8 = "";
    var fd: w.fd_t = 3;
    while (fd < 64) : (fd += 1) {
        var ps: w.prestat_t = undefined;
        if (w.fd_prestat_get(fd, &ps) != .SUCCESS) continue;
        if (ps.pr_type != .DIR) continue;
        const nlen = ps.u.dir.pr_name_len;
        if (nlen == 0) continue;
        var name_buf: [512]u8 = undefined;
        if (nlen > name_buf.len) continue;
        if (w.fd_prestat_dir_name(fd, &name_buf, nlen) != .SUCCESS) continue;
        const pre = name_buf[0..nlen];
        if (path.len > 0 and path[0] == '/') {
            // absolute: need a prefix match ("/" matches everything)
            if (!(path.len >= pre.len and std.mem.eql(u8, path[0..pre.len], pre))) continue;
            var rest = path[pre.len..];
            while (rest.len > 0 and rest[0] == '/') rest = rest[1..];
            dirfd = fd;
            rel = if (rest.len == 0) "." else rest;
            break;
        } else {
            // relative: first directory preopen wins (host cwd)
            dirfd = fd;
            rel = if (path.len == 0) "." else path;
            break;
        }
    }
    if (dirfd < 0) return error.FileNotFound;

    const oflags: w.oflags_t = .{ .CREAT = create, .TRUNC = false };
    var newfd: w.fd_t = undefined;
    const rc = w.path_open(
        dirfd,
        .{},
        rel.ptr,
        rel.len,
        oflags,
        FILE_RIGHTS,
        .{}, // inheriting rights: none
        .{},
        &newfd,
    );
    if (rc != .SUCCESS) {
        if (!create and (rc == .NOENT or rc == .NOTCAPABLE)) return error.FileNotFound;
        return error.Io;
    }
    return .{ .ctx = @ptrFromInt(@as(usize, @intCast(newfd))), .vtable = &vtable };
}

fn fdOf(ctx: *anyopaque) w.fd_t {
    return @intCast(@intFromPtr(ctx));
}

fn sizeFn(ctx: *anyopaque) i64 {
    if (!enabled()) return -1;
    var st: w.filestat_t = undefined;
    if (w.fd_filestat_get(fdOf(ctx), &st) != .SUCCESS) return -1;
    return @intCast(st.size);
}

fn readAtFn(ctx: *anyopaque, offset: u64, buf: []u8) isize {
    if (!enabled()) return -1;
    if (buf.len == 0) return 0;
    var iov: w.iovec_t = .{ .base = buf.ptr, .len = buf.len };
    const iovs: [*]const w.iovec_t = @ptrCast(&iov);
    var n: usize = 0;
    if (w.fd_pread(fdOf(ctx), iovs, 1, offset, &n) != .SUCCESS) return -1;
    return @intCast(n);
}

fn writeAtFn(ctx: *anyopaque, offset: u64, buf: []const u8) isize {
    if (!enabled()) return -1;
    if (buf.len == 0) return 0;
    var iov: w.ciovec_t = .{ .base = buf.ptr, .len = buf.len };
    const iovs: [*]const w.ciovec_t = @ptrCast(&iov);
    var n: usize = 0;
    if (w.fd_pwrite(fdOf(ctx), iovs, 1, offset, &n) != .SUCCESS) return -1;
    return @intCast(n);
}

fn truncateFn(ctx: *anyopaque, len: u64) i32 {
    if (!enabled()) return -1;
    return if (w.fd_filestat_set_size(fdOf(ctx), len) == .SUCCESS) 0 else -1;
}

fn syncFn(ctx: *anyopaque) i32 {
    if (!enabled()) return -1;
    return if (w.fd_sync(fdOf(ctx)) == .SUCCESS) 0 else -1;
}

fn closeFn(ctx: *anyopaque) void {
    if (!enabled()) return;
    const rc = w.fd_close(fdOf(ctx));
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
