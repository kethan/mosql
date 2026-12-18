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
const NR_LSEEK: usize = 8;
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
