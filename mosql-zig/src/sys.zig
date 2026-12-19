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

inline fn sys4(nr: usize, a1: usize, a2: usize, a3: usize, a4: usize) isize {
    return asm volatile ("syscall"
        : [r] "={rax}" (-> isize),
        : [n] "{rax}" (nr), [a] "{rdi}" (a1), [b] "{rsi}" (a2), [c] "{rdx}" (a3), [d] "{r10}" (a4),
        : .{ .rcx = true, .r11 = true, .memory = true }
    );
}

inline fn sys5(nr: usize, a1: usize, a2: usize, a3: usize, a4: usize, a5: usize) isize {
    return asm volatile ("syscall"
        : [r] "={rax}" (-> isize),
        : [n] "{rax}" (nr), [a] "{rdi}" (a1), [b] "{rsi}" (a2), [c] "{rdx}" (a3), [d] "{r10}" (a4), [e] "{r8}" (a5),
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

// ------------------------------------------------- sockets & poll (M4 serve)
// x86_64 Linux: socket(41) connect(42) accept(43) bind(49) listen(50)
// setsockopt(54) poll(7) readlink(89).
const NR_POLL: usize = 7;
const NR_SOCKET: usize = 41;
const NR_CONNECT: usize = 42;
const NR_ACCEPT: usize = 43;
const NR_BIND: usize = 49;
const NR_LISTEN: usize = 50;
const NR_SETSOCKOPT: usize = 54;
const NR_READLINK: usize = 89;

pub const AF_INET: usize = 2;
pub const SOCK_STREAM: usize = 1;
pub const IPPROTO_TCP: usize = 6;
pub const SOL_SOCKET: usize = 1;
pub const SO_RCVTIMEO: usize = 20;
pub const POLLIN: i16 = 1;

/// A 16-byte `struct sockaddr_in` built from an IPv4 literal + port.
pub fn sockaddrIn(ip: [4]u8, port: u16) [16]u8 {
    var a: [16]u8 = undefined;
    a[0] = 2; // AF_INET (u16 LE)
    a[1] = 0;
    a[2] = @intCast(port >> 8); // u16 big-endian
    a[3] = @intCast(port & 0xff);
    a[4] = ip[0];
    a[5] = ip[1];
    a[6] = ip[2];
    a[7] = ip[3];
    @memset(a[8..16], 0);
    return a;
}

/// socket(AF_INET, SOCK_STREAM, IPPROTO_TCP); -1 on failure.
pub fn socket() i32 {
    const rc = sys3(NR_SOCKET, AF_INET, SOCK_STREAM, IPPROTO_TCP);
    if (rc < 0) return -1;
    return @intCast(rc);
}

pub fn bind(fd: i32, addr: *const [16]u8) bool {
    return sys3(NR_BIND, fdArg(fd), @intFromPtr(addr), 16) == 0;
}

pub fn listen(fd: i32, backlog: usize) bool {
    return sys2(NR_LISTEN, fdArg(fd), backlog) == 0;
}

/// accept() without recording the peer address; -1 on failure.
pub fn accept(fd: i32) i32 {
    const rc = sys3(NR_ACCEPT, fdArg(fd), 0, 0);
    if (rc < 0) return -1;
    return @intCast(rc);
}

/// connect() for M5 (same sockaddr layout as bind).
pub fn connect(fd: i32, addr: *const [16]u8) bool {
    return sys3(NR_CONNECT, fdArg(fd), @intFromPtr(addr), 16) == 0;
}

/// SO_RCVTIMEO in milliseconds — read()/poll() return EAGAIN past it.
pub fn setRcvTimeout(fd: i32, ms: i64) bool {
    var tv: [2]i64 = .{ @divFloor(ms, 1000), @mod(ms, 1000) * 1000 };
    return sys5(NR_SETSOCKOPT, fdArg(fd), SOL_SOCKET, SO_RCVTIMEO, @intFromPtr(&tv), 16) == 0;
}

const PollFd = extern struct { fd: i32, events: i16, revents: i16 };

/// Wait until fd is readable or the timeout elapses. true = readable.
pub fn waitReadable(fd: i32, timeout_ms: i32) bool {
    var p = PollFd{ .fd = fd, .events = POLLIN, .revents = 0 };
    while (true) {
        const rc = sys3(NR_POLL, @intFromPtr(&p), 1, @bitCast(@as(i64, timeout_ms)));
        if (rc < 0) {
            if (errno(@intCast(rc)) == @as(isize, 4)) continue; // EINTR
            return false;
        }
        return rc > 0 and (p.revents & POLLIN) != 0;
    }
}

/// readlink(2) into buf; returns the byte length, -1 on failure.
pub fn readlink(path: []const u8, buf: []u8) isize {
    return sys3(NR_READLINK, @intFromPtr(path.ptr), @intFromPtr(buf.ptr), buf.len);
}

// ---------------------------------------------------------------------
// mmap — anonymous arena backing (coexists with libc malloc, unlike brk)
// ---------------------------------------------------------------------
pub const PROT_READ: usize = 0x1;
pub const PROT_WRITE: usize = 0x2;
pub const MAP_PRIVATE: usize = 0x02;
pub const MAP_ANONYMOUS: usize = 0x20;
pub const MAP_NORESERVE: usize = 0x4000;

pub fn mmap(len: usize) usize {
    const rc = asm volatile ("syscall"
        : [ret] "={rax}" (-> isize),
        : [n] "{rax}" (@as(usize, 9)),
          [a1] "{rdi}" (@as(usize, 0)),
          [a2] "{rsi}" (len),
          [a3] "{rdx}" (PROT_READ | PROT_WRITE),
          [a4] "{r10}" (MAP_PRIVATE | MAP_ANONYMOUS | MAP_NORESERVE),
          [a5] "{r8}" (@as(isize, -1)),
          [a6] "{r9}" (@as(usize, 0)),
        : .{ .rcx = true, .r11 = true, .memory = true }
    );
    if (rc < 0) return 0;
    return @intCast(rc);
}

pub fn munmap(addr: usize, len: usize) void {
    _ = asm volatile ("syscall"
        : [ret] "={rax}" (-> isize),
        : [n] "{rax}" (@as(usize, 11)),
          [a1] "{rdi}" (addr),
          [a2] "{rsi}" (len),
        : .{ .rcx = true, .r11 = true, .memory = true }
    );
}
