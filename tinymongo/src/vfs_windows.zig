//! Native file bindings for the VFS vtable on Windows (kernel32).
//! Same contract as vfs_posix: <0 = error. Handles are stored in ctx
//! as pointers; stdio and file I/O are seek-based (single-threaded v1).

const builtin = @import("builtin");
const std = @import("std");
const vfs = @import("vfs.zig");

const HANDLE = ?*anyopaque;

extern "kernel32" fn CreateFileW(
    lpFileName: [*:0]const u16,
    dwDesiredAccess: u32,
    dwShareMode: u32,
    lpSecurityAttributes: ?*anyopaque,
    dwCreationDisposition: u32,
    dwFlagsAndAttributes: u32,
    hTemplateFile: HANDLE,
) callconv(.winapi) HANDLE;
extern "kernel32" fn SetFilePointerEx(
    h: HANDLE,
    liDistanceToMove: i64,
    lpNewFilePointer: ?*i64,
    dwMoveMethod: u32,
) callconv(.winapi) i32;
extern "kernel32" fn ReadFile(
    h: HANDLE,
    lpBuffer: [*]u8,
    nNumberOfBytesToRead: u32,
    lpNumberOfBytesRead: ?*u32,
    lpOverlapped: ?*anyopaque,
) callconv(.winapi) i32;
extern "kernel32" fn WriteFile(
    h: HANDLE,
    lpBuffer: [*]const u8,
    nNumberOfBytesToWrite: u32,
    lpNumberOfBytesWritten: ?*u32,
    lpOverlapped: ?*anyopaque,
) callconv(.winapi) i32;
extern "kernel32" fn SetEndOfFile(h: HANDLE) callconv(.winapi) i32;
extern "kernel32" fn FlushFileBuffers(h: HANDLE) callconv(.winapi) i32;
extern "kernel32" fn CloseHandle(hObject: HANDLE) callconv(.winapi) i32;
extern "kernel32" fn GetFileSizeEx(h: HANDLE, lpFileSize: *i64) callconv(.winapi) i32;
extern "kernel32" fn GetLastError() callconv(.winapi) u32;

const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const FILE_SHARE_READ: u32 = 0x1;
const FILE_SHARE_WRITE: u32 = 0x2;
const FILE_SHARE_DELETE: u32 = 0x4;
const OPEN_EXISTING: u32 = 3;
const OPEN_ALWAYS: u32 = 4;
const FILE_BEGIN: u32 = 0;
const FILE_ATTRIBUTE_NORMAL: u32 = 0x80;
const INVALID_HANDLE_VALUE: HANDLE = @ptrFromInt(std.math.maxInt(usize));

pub fn open(path: []const u8, create: bool) vfs.OpenError!vfs.File {
    if (builtin.os.tag != .windows) return error.NotSupported;
    var w: [1024]u16 = undefined;
    if (path.len > w.len - 1) return error.Io;
    const n = std.unicode.utf8ToUtf16Le(w[0 .. w.len - 1], path) catch return error.Io;
    w[n] = 0;
    const h = CreateFileW(
        w[0..n :0].ptr,
        GENERIC_READ | GENERIC_WRITE,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        null,
        if (create) OPEN_ALWAYS else OPEN_EXISTING, // no truncation on create
        FILE_ATTRIBUTE_NORMAL,
        null,
    );
    if (h == INVALID_HANDLE_VALUE) {
        if (!create) {
            const e = GetLastError();
            if (e == 2 or e == 3) return error.FileNotFound; // file / path not found
        }
        return error.Io;
    }
    return .{ .ctx = @ptrFromInt(@intFromPtr(h)), .vtable = &vtable };
}

fn handleOf(ctx: *anyopaque) HANDLE {
    return @ptrFromInt(@intFromPtr(ctx));
}

fn seekTo(h: HANDLE, offset: u64) bool {
    return SetFilePointerEx(h, @intCast(offset), null, FILE_BEGIN) != 0;
}

fn sizeFn(ctx: *anyopaque) i64 {
    if (builtin.os.tag != .windows) return -1;
    var n: i64 = 0;
    if (GetFileSizeEx(handleOf(ctx), &n) == 0) return -1;
    return n;
}

fn readAtFn(ctx: *anyopaque, offset: u64, buf: []u8) isize {
    if (builtin.os.tag != .windows) return -1;
    if (buf.len == 0) return 0;
    const h = handleOf(ctx);
    if (!seekTo(h, offset)) return -1;
    var got: u32 = 0;
    if (ReadFile(h, buf.ptr, @intCast(buf.len), &got, null) == 0) return -1;
    return @intCast(got);
}

fn writeAtFn(ctx: *anyopaque, offset: u64, buf: []const u8) isize {
    if (builtin.os.tag != .windows) return -1;
    if (buf.len == 0) return 0;
    const h = handleOf(ctx);
    if (!seekTo(h, offset)) return -1;
    var put: u32 = 0;
    if (WriteFile(h, buf.ptr, @intCast(buf.len), &put, null) == 0) return -1;
    return @intCast(put);
}

fn truncateFn(ctx: *anyopaque, len: u64) i32 {
    if (builtin.os.tag != .windows) return -1;
    const h = handleOf(ctx);
    if (!seekTo(h, len)) return -1;
    return if (SetEndOfFile(h) != 0) 0 else -1;
}

fn syncFn(ctx: *anyopaque) i32 {
    if (builtin.os.tag != .windows) return -1;
    return if (FlushFileBuffers(handleOf(ctx)) != 0) 0 else -1;
}

fn closeFn(ctx: *anyopaque) void {
    if (builtin.os.tag != .windows) return;
    const rc = CloseHandle(handleOf(ctx));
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
