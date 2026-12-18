// Raw x86_64 Linux syscalls — zero std, zero libc. The `syscall`
// instruction wrapper is the entire OS surface mosql-zig is allowed
// to touch (until M5 routes HTTPS through tiny-net's native TLS).

pub const STDIN: i32 = 0;
pub const STDOUT: i32 = 1;
pub const STDERR: i32 = 2;

// x86_64 syscall numbers.
const NR_READ: usize = 0;
const NR_WRITE: usize = 1;
const NR_OPEN: usize = 2;
const NR_CLOSE: usize = 3;
const NR_STAT: usize = 4;
const NR_LSEEK: usize = 8;
const NR_MKDIR: usize = 83;
const NR_RENAME: usize = 82;
const NR_UNLINK: usize = 87;
const NR_GETDENTS64: usize = 217;
const NR_FSYNC: usize = 74;
const NR_GETPID: usize = 39;
const NR_CLOCK_GETTIME: usize = 228;
const NR_BRK: usize = 12;
const NR_EXIT_GROUP: usize = 231;

pub const O_RDONLY: usize = 0;
pub const O_WRONLY: usize = 1;
pub const O_RDWR: usize = 2;
pub const O_CREAT: usize = 0o100;
pub const O_TRUNC: usize = 0o1000;
pub const O_APPEND: usize = 0o2000;
pub const O_DIRECTORY: usize = 0o200000;

pub const S_IFDIR: u32 = 0o040000;
pub const S_IFREG: u32 = 0o100000;

const SEEK_SET: usize = 0;
const SEEK_CUR: usize = 1;
const SEEK_END: usize = 2;

inline fn sys1(nr: usize, a1: usize) isize {
    return asm volatile ("syscall"
        : [r] "={rax}" (-> isize),
        : [n] "{rax}" (nr), [a] "{rdi}" (a1),
        : .{ .rcx = true, .r11 = true, .memory = true }
    );
}

inline fn sys2(nr: usize, a1: usize, a2: usize) isize {
    return asm volatile ("syscall"
        : [r] "={rax}" (-> isize),
        : [n] "{rax}" (nr), [a] "{rdi}" (a1), [b] "{rsi}" (a2),
        : .{ .rcx = true, .r11 = true, .memory = true }
    );
}

inline fn sys3(nr: usize, a1: usize, a2: usize, a3: usize) isize {
    return asm volatile ("syscall"
        : [r] "={rax}" (-> isize),
        : [n] "{rax}" (nr), [a] "{rdi}" (a1), [b] "{rsi}" (a2), [c] "{rdx}" (a3),
        : .{ .rcx = true, .r11 = true, .memory = true }
    );
}

fn fdArg(fd: i32) usize {
    return @bitCast(@as(i64, fd));
}

/// Raw: returns byte count, or negative errno on failure.
pub fn write(fd: i32, buf: []const u8) isize {
    if (buf.len == 0) return 0;
    return sys3(NR_WRITE, fdArg(fd), @intFromPtr(buf.ptr), buf.len);
}

pub fn read(fd: i32, buf: []u8) isize {
    if (buf.len == 0) return 0;
    return sys3(NR_READ, fdArg(fd), @intFromPtr(buf.ptr), buf.len);
}

/// Kernel wants a NUL-terminated path — copied into a stack buffer.
pub fn open(path: []const u8, flags: usize, mode: usize) isize {
    var tmp: [4096]u8 = undefined;
    if (path.len >= tmp.len) return -36; // ENAMETOOLONG
    @memcpy(tmp[0..path.len], path);
    tmp[path.len] = 0;
    return sys3(NR_OPEN, @intFromPtr(&tmp), flags, mode);
}

pub fn close(fd: i32) isize {
    return sys1(NR_CLOSE, fdArg(fd));
}

/// Two NUL-terminated paths on the stack, like `open`.
pub fn rename(old_path: []const u8, new_path: []const u8) isize {
    var a: [4096]u8 = undefined;
    var b: [4096]u8 = undefined;
    if (old_path.len >= a.len or new_path.len >= b.len) return -36;
    @memcpy(a[0..old_path.len], old_path);
    a[old_path.len] = 0;
    @memcpy(b[0..new_path.len], new_path);
    b[new_path.len] = 0;
    return sys2(NR_RENAME, @intFromPtr(&a), @intFromPtr(&b));
}

pub fn unlink(path: []const u8) isize {
    var tmp: [4096]u8 = undefined;
    if (path.len >= tmp.len) return -36;
    @memcpy(tmp[0..path.len], path);
    tmp[path.len] = 0;
    return sys1(NR_UNLINK, @intFromPtr(&tmp));
}

pub fn mkdir(path: []const u8, mode: usize) isize {
    var tmp: [4096]u8 = undefined;
    if (path.len >= tmp.len) return -36;
    @memcpy(tmp[0..path.len], path);
    tmp[path.len] = 0;
    return sys2(NR_MKDIR, @intFromPtr(&tmp), mode);
}

/// struct stat (x86_64): st_mode at 24 (u32), st_size at 48 (i64).
pub const Stat = struct { mode: u32, size: i64 };

pub fn stat(path: []const u8) ?Stat {
    var tmp: [4096]u8 = undefined;
    if (path.len >= tmp.len) return null;
    @memcpy(tmp[0..path.len], path);
    tmp[path.len] = 0;
    var buf: [144]u8 align(8) = undefined;
    const rc = sys2(NR_STAT, @intFromPtr(&tmp), @intFromPtr(&buf));
    if (rc < 0) return null;
    var mode: u32 = 0;
    for (0..4) |i| {
        mode |= @as(u32, buf[24 + i]) << @intCast(8 * i);
    }
    var size: i64 = 0;
    for (0..8) |i| {
        size |= @as(i64, buf[48 + i]) << @intCast(8 * i);
    }
    return .{ .mode = mode, .size = size };
}

pub fn is_file(path: []const u8) bool {
    const st = stat(path) orelse return false;
    return (st.mode & 0o170000) == S_IFREG;
}

pub fn is_dir(path: []const u8) bool {
    const st = stat(path) orelse return false;
    return (st.mode & 0o170000) == S_IFDIR;
}

pub fn file_size(path: []const u8) i64 {
    const st = stat(path) orelse return 0;
    return st.size;
}

/// Last byte of a file, or null when empty/missing (for the append
/// "is it newline-terminated?" check).
pub fn tail_byte(path: []const u8) ?u8 {
    const fd = open(path, O_RDONLY, 0);
    if (fd < 0) return null;
    defer _ = close(@intCast(fd));
    const off = lseek(@intCast(fd), -1, whenceEnd());
    if (off < 0) return null;
    var b: [1]u8 = undefined;
    if (read(@intCast(fd), &b) != 1) return null;
    return b[0];
}

/// One directory entry from getdents64.
pub const DirEnt = struct { name_buf: [256]u8 = undefined, name_len: usize = 0 };

/// Iterate directory entries: calls `cb(name)` for each. Returns false on error.
pub fn list_dir(path: []const u8, cb: *const fn (name: []const u8) bool) bool {
    var tmp: [4096]u8 = undefined;
    if (path.len >= tmp.len) return false;
    @memcpy(tmp[0..path.len], path);
    tmp[path.len] = 0;
    const fd = open(path, O_RDONLY | O_DIRECTORY, 0);
    if (fd < 0) return false;
    defer _ = close(@intCast(fd));
    var buf: [8192]u8 align(8) = undefined;
    while (true) {
        const n = sys3(NR_GETDENTS64, fdArg(@intCast(fd)), @intFromPtr(&buf), buf.len);
        if (n <= 0) return n == 0;
        var off: usize = 0;
        while (off < @as(usize, @intCast(n))) {
            const reclen = @as(u16, buf[off + 16]) | (@as(u16, buf[off + 17]) << 8);
            if (reclen == 0) return false;
            // dirent64: d_ino(8) d_off(8) d_reclen(2) d_type(1) d_name...
            const name_ptr = buf[off + 19 ..].ptr;
            var len: usize = 0;
            while (len < 255 and name_ptr[len] != 0) len += 1;
            const name: []const u8 = name_ptr[0..len];
            if (len > 0 and !(len == 1 and name[0] == '.') and !(len == 2 and name[0] == '.' and name[1] == '.')) {
                if (!cb(name)) return true; // caller stopped; not an error
            }
            off += reclen;
        }
    }
}

pub fn lseek(fd: i32, off: i64, whence: usize) isize {
    return sys3(NR_LSEEK, fdArg(fd), @bitCast(off), whence);
}

pub fn fsync(fd: i32) isize {
    return sys1(NR_FSYNC, fdArg(fd));
}

/// brk(0) reports the current break; brk(n) attempts to move it and
/// returns the break actually in effect (on failure the kernel returns
/// the OLD break, i.e. < requested).
pub fn brk(addr: usize) usize {
    return @bitCast(sys1(NR_BRK, addr));
}

pub fn getpid() i32 {
    return @intCast(sys1(NR_GETPID, 0));
}

pub fn exit(code: u8) noreturn {
    _ = sys1(NR_EXIT_GROUP, code);
    while (true) {}
}

/// CLOCK_REALTIME, nanoseconds. Best-effort: 0 when the call fails.
pub fn now_millis() i64 {
    return @divFloor(now_ns(), 1_000_000);
}

pub fn now_ns() i64 {
    var ts: [2]i64 = undefined; // {sec, nsec}
    const rc = sys3(NR_CLOCK_GETTIME, 0, @intFromPtr(&ts), 8);
    if (rc < 0) return 0;
    return ts[0] * 1_000_000_000 + ts[1];
}

pub fn whenceSet() usize {
    return SEEK_SET;
}
pub fn whenceCur() usize {
    return SEEK_CUR;
}
pub fn whenceEnd() usize {
    return SEEK_END;
}

/// Maps a negative-errno result to its positive errno, else null.
pub fn errno(rc: isize) ?isize {
    if (rc < 0 and rc >= -4095) return -rc;
    return null;
}
