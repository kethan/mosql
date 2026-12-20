// The OS surface mo is allowed to touch — zero std, zero @cImport.
//
// Three implementations, picked at comptime from the target:
//   * raw x86_64 Linux — the `syscall` instruction wrapper (the proven
//     gate target; byte-for-byte the same code as before the port);
//   * libc POSIX (linux aarch64, macOS) — extern "c" declarations only;
//   * CRT + Win32 (windows) — ucrt io + ws2_32 sockets + kernel32
//     for path/mmap details.
//
// tiny-net's HTTPS client pulls in libc on every platform anyway, so
// the non-raw paths just call it directly; the runtime code stays
// @import("std")-free.

const builtin = @import("builtin");
const raw = builtin.os.tag == .linux and builtin.cpu.arch == .x86_64;
const win = builtin.os.tag == .windows;
const posix = !win; // extern "c" surface: every non-windows target

pub const STDIN: i32 = 0;
pub const STDOUT: i32 = 1;
pub const STDERR: i32 = 2;

// ------------------------------------------------------------- open flags
// linux (all arches) and macOS follow the POSIX octal values; the CRT
// uses hex, and every file must be O_BINARY or \r\n leaks into the data.
pub const O_RDONLY: usize = 0;
pub const O_WRONLY: usize = 1;
pub const O_RDWR: usize = 2;
pub const O_CREAT: usize = if (win) 0x0100 else if (builtin.os.tag == .macos) 0x0200 else 0o100;
pub const O_TRUNC: usize = if (win) 0x0200 else if (builtin.os.tag == .macos) 0x0400 else 0o1000;
pub const O_APPEND: usize = if (win) 0x0008 else if (builtin.os.tag == .macos) 0x0008 else 0o2000;
pub const O_DIRECTORY: usize = if (win) 0 else if (builtin.os.tag == .macos) 0x100000 else 0o200000;
const O_BINARY: usize = 0x8000;

// --------------------------------------------------------------- file mode
pub const S_IFDIR: u32 = if (win) 0x4000 else 0o040000;
pub const S_IFREG: u32 = if (win) 0x8000 else 0o100000;
const S_IFMT: u32 = if (win) 0xF000 else 0o170000;

const SEEK_SET: usize = 0;
const SEEK_CUR: usize = 1;
const SEEK_END: usize = 2;

// ======================================================= raw x86_64 Linux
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
const NR_POLL: usize = 7;
const NR_SOCKET: usize = 41;
const NR_CONNECT: usize = 42;
const NR_ACCEPT: usize = 43;
const NR_BIND: usize = 49;
const NR_LISTEN: usize = 50;
const NR_SETSOCKOPT: usize = 54;
const NR_READLINK: usize = 89;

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
        : [n] "{rax}" (nr), [a] "{rdi}" (a1), [b] "{rsi}" (a2), [c] "{rdx}" (a3),
          [d] "{r10}" (a4),
        : .{ .rcx = true, .r11 = true, .memory = true }
    );
}

inline fn sys5(nr: usize, a1: usize, a2: usize, a3: usize, a4: usize, a5: usize) isize {
    return asm volatile ("syscall"
        : [r] "={rax}" (-> isize),
        : [n] "{rax}" (nr), [a] "{rdi}" (a1), [b] "{rsi}" (a2), [c] "{rdx}" (a3),
          [d] "{r10}" (a4), [e] "{r8}" (a5),
        : .{ .rcx = true, .r11 = true, .memory = true }
    );
}

fn fdArg(fd: i32) usize {
    return @bitCast(@as(i64, fd));
}

// ========================================================== libc (posix)
// Only compiled for linux-aarch64 + macOS. Symbol names, flags and
// struct layouts are per-platform; nothing here imports std.
const c = if (posix) struct {
    extern "c" fn open(path: [*:0]const u8, flags: c_int, ...) c_int; // C variadic
    extern "c" fn read(fd: c_int, buf: [*]u8, count: usize) isize;
    extern "c" fn write(fd: c_int, buf: [*]const u8, count: usize) isize;
    extern "c" fn close(fd: c_int) c_int;
    extern "c" fn rename(old: [*:0]const u8, new: [*:0]const u8) c_int;
    extern "c" fn unlink(path: [*:0]const u8) c_int;
    extern "c" fn mkdir(path: [*:0]const u8, mode: c_uint) c_int;
    extern "c" fn stat(path: [*:0]const u8, buf: *StatBuf) c_int;
    extern "c" fn @"stat$INODE64"(path: [*:0]const u8, buf: *StatBuf) c_int;
    extern "c" fn lseek(fd: c_int, off: i64, whence: c_int) i64;
    extern "c" fn fsync(fd: c_int) c_int;
    extern "c" fn getpid() c_int;
    extern "c" fn exit(code: c_int) noreturn;
    extern "c" fn clock_gettime(clockid: c_int, ts: *Timespec) c_int;
    extern "c" fn readlink(path: [*:0]const u8, buf: [*]u8, len: usize) isize;
    extern "c" fn opendir(path: [*:0]const u8) ?*anyopaque;
    extern "c" fn readdir(dir: ?*anyopaque) ?*const Dirent;
    extern "c" fn @"readdir$INODE64"(dir: ?*anyopaque) ?*const Dirent;
    extern "c" fn closedir(dir: ?*anyopaque) c_int;
    extern "c" fn poll(fds: *PollFd, nfds: usize, timeout: c_int) c_int;
    extern "c" fn socket(domain: c_int, stype: c_int, proto: c_int) c_int;
    extern "c" fn bind(fd: c_int, addr: *const [16]u8, len: u32) c_int;
    extern "c" fn listen(fd: c_int, backlog: c_int) c_int;
    extern "c" fn accept(fd: c_int, addr: ?*anyopaque, len: ?*u32) c_int;
    extern "c" fn connect(fd: c_int, addr: *const [16]u8, len: u32) c_int;
    extern "c" fn setsockopt(fd: c_int, level: c_int, name: c_int, val: *const anyopaque, len: u32) c_int;
    extern "c" fn realpath(path: [*:0]const u8, out: *[4096]u8) ?[*:0]u8;
    extern "c" fn fcntl(fd: c_int, cmd: c_int, ...) c_int;

    const Timespec = extern struct { sec: i64, nsec: i64 };

    // struct stat — field prefixes sized so mode/size land on the real
    // platform offsets (linux aarch64: mode@16 size@48; darwin: mode@4
    // size@96; both taken from the platform UAPI / zig's c.zig).
    const StatBuf = if (builtin.os.tag == .macos) extern struct {
        dev: i32,
        mode: u16,
        nlink: u16,
        ino: u64,
        uid: u32,
        gid: u32,
        rdev: i32,
        pad0: u32,
        atim: [2]i64,
        mtim: [2]i64,
        ctim: [2]i64,
        btim: [2]i64,
        size: i64,
        _rest: [64]u8 = undefined,
    } else extern struct {
        // asm-generic (aarch64) struct stat
        dev: u64,
        ino: u64,
        mode: u32,
        nlink: u32,
        uid: u32,
        gid: u32,
        rdev: u64,
        pad1: u64,
        size: i64,
        _rest: [96]u8 = undefined,
    };

    // dirent — name offset differs: glibc @19 (after ino/off/reclen/type),
    // darwin @21 (ino/seekoff/reclen/namlen/type).
    const Dirent = if (builtin.os.tag == .macos) extern struct {
        ino: u64,
        seekoff: u64,
        reclen: u16,
        namlen: u16,
        type: u8,
        name: [1024]u8,
    } else extern struct {
        ino: u64,
        off: i64,
        reclen: u16,
        type: u8,
        name: [256]u8,
    };
} else undefined;

// ===================================================== CRT + Win32 (win)
const w = if (win) struct {
    extern "c" fn _open(path: [*:0]const u8, flags: c_int, mode: c_int) c_int;
    extern "c" fn _read(fd: c_int, buf: [*]u8, count: u32) c_int;
    extern "c" fn _write(fd: c_int, buf: [*]const u8, count: u32) c_int;
    extern "c" fn _close(fd: c_int) c_int;
    extern "c" fn _lseek(fd: c_int, off: i64, whence: c_int) i64;
    extern "c" fn _commit(fd: c_int) c_int;
    extern "c" fn _getpid() c_int;
    extern "c" fn exit(code: c_int) noreturn;
    extern "c" fn _stat64(path: [*:0]const u8, buf: *Stat64) c_int;
    extern "c" fn rename(old: [*:0]const u8, new: [*:0]const u8) c_int; // mingw/ucrt: no underscore
    extern "c" fn _unlink(path: [*:0]const u8) c_int;
    extern "c" fn _mkdir(path: [*:0]const u8, mode: c_int) c_int;
    extern "c" fn _setmode(fd: c_int, mode: c_int) c_int;
    extern "c" fn _get_osfhandle(fd: c_int) isize;
    extern "c" fn _errno() *c_int;

    extern "kernel32" fn GetFileAttributesA(path: [*:0]const u8) u32;
    extern "kernel32" fn GetSystemTimePreciseAsFileTime(ft: *FileTime) void;
    extern "kernel32" fn CreateFileA(
        path: [*:0]const u8,
        access: u32,
        share: u32,
        sec: ?*anyopaque,
        disp: u32,
        flags: u32,
        tmpl: ?*anyopaque,
    ) ?*anyopaque;
    extern "kernel32" fn CloseHandle(h: ?*anyopaque) i32;
    extern "kernel32" fn GetFinalPathNameByHandleA(
        h: ?*anyopaque,
        buf: [*]u8,
        len: u32,
        flags: u32,
    ) u32;
    extern "kernel32" fn VirtualAlloc(addr: ?*anyopaque, len: usize, atype: u32, protect: u32) ?*anyopaque;
    extern "kernel32" fn VirtualFree(addr: ?*anyopaque, len: usize, ftype: u32) i32;
    extern "kernel32" fn FindFirstFileA(pattern: [*:0]const u8, data: *FindDataA) ?*anyopaque;
    extern "kernel32" fn FindNextFileA(h: ?*anyopaque, data: *FindDataA) i32;
    extern "kernel32" fn FindClose(h: ?*anyopaque) i32;

    extern "ws2_32" fn WSAStartup(ver: u16, data: *WsaData) c_int;
    extern "ws2_32" fn socket(domain: c_int, stype: c_int, proto: c_int) usize;
    extern "ws2_32" fn closesocket(s: usize) c_int;
    extern "ws2_32" fn bind(s: usize, addr: *const [16]u8, len: c_int) c_int;
    extern "ws2_32" fn listen(s: usize, backlog: c_int) c_int;
    extern "ws2_32" fn accept(s: usize, addr: ?*anyopaque, len: ?*c_int) usize;
    extern "ws2_32" fn connect(s: usize, addr: *const [16]u8, len: c_int) c_int;
    extern "ws2_32" fn send(s: usize, buf: [*]const u8, len: c_int, flags: c_int) c_int;
    extern "ws2_32" fn recv(s: usize, buf: [*]u8, len: c_int, flags: c_int) c_int;
    extern "ws2_32" fn setsockopt(s: usize, level: c_int, name: c_int, val: [*]const u8, len: c_int) c_int;
    extern "ws2_32" fn getsockopt(s: usize, level: c_int, name: c_int, val: [*]u8, len: *c_int) c_int;
    extern "ws2_32" fn WSAPoll(fds: *WinPollFd, nfds: u32, timeout: c_int) c_int;
    extern "ws2_32" fn WSAGetLastError() c_int;

    const WsaData = extern struct { _pad: [512]u8 = undefined };
    const FileTime = extern struct { lo: u32, hi: u32 };

    const Stat64 = extern struct {
        dev: u32,
        ino: u16,
        mode: u16,
        nlink: i16,
        uid: i16,
        gid: i16,
        rdev: u32,
        size: i64,
        atime: i64,
        mtime: i64,
        ctime: i64,
    };

    const FindDataA = extern struct {
        attrs: u32,
        ctime: [2]u32,
        atime: [2]u32,
        wtime: [2]u32,
        size_hi: u32,
        size_lo: u32,
        res0: u32,
        res1: u32,
        name: [260]u8,
        alternate_name: [14]u8,
    };

    var wsa_started = false;
    fn wsa() void {
        if (!wsa_started) {
            var data: WsaData = .{};
            _ = WSAStartup(0x0202, &data);
            wsa_started = true;
        }
    }

    /// true when fd is a winsock SOCKET (not a CRT file descriptor).
    /// winsock validates object type, so a CRT fd number can never be
    /// mistaken for a socket (handle values are unique per process).
    fn isSock(fd: i32) bool {
        var ty: c_int = 0;
        var len: c_int = 4;
        return getsockopt(@intCast(fd), SOL_SOCKET, SO_TYPE, @ptrCast(&ty), &len) == 0;
    }
} else undefined;

fn toZ(path: []const u8, tmp: *[4096]u8) ?[*:0]const u8 {
    if (path.len >= tmp.len) return null;
    if (comptime win) {
        // CI probe: forward-slash db paths fail inserts where the
        // backslash equivalent succeeds; normalize at the C boundary.
        for (path, 0..) |ch, i| tmp[i] = if (ch == '/') '\\' else ch;
    } else {
        @memcpy(tmp[0..path.len], path);
    }
    tmp[path.len] = 0;
    return @ptrCast(tmp);
}

// ================================================================ io
pub fn write(fd: i32, buf: []const u8) isize {
    if (buf.len == 0) return 0;
    if (comptime raw) {
        return sys3(NR_WRITE, fdArg(fd), @intFromPtr(buf.ptr), buf.len);
    } else if (comptime win) {
        if (w.isSock(fd)) return w.send(@intCast(fd), buf.ptr, @intCast(buf.len), 0);
        return w._write(fd, buf.ptr, @intCast(buf.len));
    } else {
        return c.write(fd, buf.ptr, buf.len);
    }
}

pub fn read(fd: i32, buf: []u8) isize {
    if (buf.len == 0) return 0;
    if (comptime raw) {
        return sys3(NR_READ, fdArg(fd), @intFromPtr(buf.ptr), buf.len);
    } else if (comptime win) {
        if (w.isSock(fd)) return w.recv(@intCast(fd), buf.ptr, @intCast(buf.len), 0);
        return w._read(fd, buf.ptr, @intCast(buf.len));
    } else {
        return c.read(fd, buf.ptr, buf.len);
    }
}

/// Kernel wants a NUL-terminated path — copied into a stack buffer.
pub fn open(path: []const u8, flags: usize, mode: usize) isize {
    var tmp: [4096]u8 = undefined;
    const z = toZ(path, &tmp) orelse return -36; // ENAMETOOLONG
    if (comptime raw) {
        return sys3(NR_OPEN, @intFromPtr(z), flags, mode);
    } else if (comptime win) {
        // O_BINARY on every open: the CRT would otherwise translate
        // \n -> \r\n and corrupt NDJSON/CSV bytes on read AND write.
        return w._open(z, @intCast(flags | O_BINARY), @intCast(mode));
    } else {
        return c.open(z, @intCast(flags), @as(c_uint, @intCast(mode)));
    }
}

pub fn close(fd: i32) isize {
    if (comptime raw) {
        return sys1(NR_CLOSE, fdArg(fd));
    } else if (comptime win) {
        // sockets first (WSAENOTSOCK on a CRT fd), then the CRT fd —
        // the two idiom spaces never collide in the other direction.
        if (w.closesocket(@intCast(fd)) == 0) return 0;
        return w._close(fd);
    } else {
        return c.close(fd);
    }
}

/// Two NUL-terminated paths on the stack, like `open`.
pub fn rename(old_path: []const u8, new_path: []const u8) isize {
    var a: [4096]u8 = undefined;
    var b: [4096]u8 = undefined;
    const za = toZ(old_path, &a) orelse return -36;
    const zb = toZ(new_path, &b) orelse return -36;
    if (comptime raw) {
        return sys2(NR_RENAME, @intFromPtr(za), @intFromPtr(zb));
    } else if (comptime win) {
        return w.rename(za, zb);
    } else {
        return c.rename(za, zb);
    }
}

pub fn unlink(path: []const u8) isize {
    var tmp: [4096]u8 = undefined;
    const z = toZ(path, &tmp) orelse return -36;
    if (comptime raw) {
        return sys1(NR_UNLINK, @intFromPtr(z));
    } else if (comptime win) {
        return w._unlink(z);
    } else {
        return c.unlink(z);
    }
}

pub fn mkdir(path: []const u8, mode: usize) isize {
    var tmp: [4096]u8 = undefined;
    const z = toZ(path, &tmp) orelse return -36;
    if (comptime raw) {
        return sys2(NR_MKDIR, @intFromPtr(z), mode);
    } else if (comptime win) {
        return w._mkdir(z, @intCast(mode));
    } else {
        return c.mkdir(z, @intCast(mode));
    }
}

/// struct stat (x86_64): st_mode at 24 (u32), st_size at 48 (i64).
/// libc paths parse via the per-platform StatBuf (mode@16 aarch64,
/// mode@4 darwin, mode@6 windows).
pub const Stat = struct { mode: u32, size: i64 };

pub fn stat(path: []const u8) ?Stat {
    var tmp: [4096]u8 = undefined;
    const z = toZ(path, &tmp) orelse return null;
    if (comptime raw) {
        var buf: [144]u8 align(8) = undefined;
        const rc = sys2(NR_STAT, @intFromPtr(z), @intFromPtr(&buf));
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
    } else if (comptime win) {
        var buf: w.Stat64 = undefined;
        if (w._stat64(z, &buf) != 0) return null;
        return .{ .mode = buf.mode, .size = buf.size };
    } else {
        var buf: c.StatBuf = undefined;
        const rc = if (comptime builtin.os.tag == .macos and builtin.cpu.arch == .x86_64) c.@"stat$INODE64"(z, &buf) else c.stat(z, &buf);
        if (rc != 0) return null;
        const mode: u32 = if (builtin.os.tag == .macos) buf.mode else buf.mode;
        return .{ .mode = mode, .size = buf.size };
    }
}

pub fn is_file(path: []const u8) bool {
    const st = stat(path) orelse return false;
    return (st.mode & S_IFMT) == S_IFREG;
}

pub fn is_dir(path: []const u8) bool {
    const st = stat(path) orelse return false;
    return (st.mode & S_IFMT) == S_IFDIR;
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
    if (comptime raw) {
        var tmp: [4096]u8 = undefined;
        const z = toZ(path, &tmp) orelse return false;
        const fd = open(z[0..path.len], O_RDONLY | O_DIRECTORY, 0);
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
    } else if (comptime win) {
        var pat: [4096]u8 = undefined;
        var n = path.len;
        if (n >= pat.len - 2) return false;
        @memcpy(pat[0..n], path);
        if (n > 0 and path[n - 1] != '/' and path[n - 1] != '\\') {
            pat[n] = '\\';
            n += 1;
        }
        pat[n] = '*';
        pat[n + 1] = 0;
        const zpat: [*:0]const u8 = @ptrCast(&pat);
        var data: w.FindDataA = undefined;
        const h = w.FindFirstFileA(zpat, &data) orelse return false;
        defer _ = w.FindClose(h);
        while (true) {
            const name_ptr: [*]const u8 = @ptrCast(&data.name);
            var len: usize = 0;
            while (len < 259 and name_ptr[len] != 0) len += 1;
            const name: []const u8 = name_ptr[0..len];
            if (len > 0 and !(len == 1 and name[0] == '.') and !(len == 2 and name[0] == '.' and name[1] == '.')) {
                if (!cb(name)) return true;
            }
            if (w.FindNextFileA(h, &data) == 0) return true;
        }
    } else {
        var tmp: [4096]u8 = undefined;
        const z = toZ(path, &tmp) orelse return false;
        const dir = c.opendir(z) orelse return false;
        defer _ = c.closedir(dir);
        while (true) {
            const de = (if (comptime builtin.os.tag == .macos and builtin.cpu.arch == .x86_64) c.@"readdir$INODE64"(dir) else c.readdir(dir)) orelse return true;
            const name_ptr: [*]const u8 = @ptrCast(&de.name);
            var len: usize = 0;
            const cap: usize = if (builtin.os.tag == .macos) 1023 else 255;
            while (len < cap and name_ptr[len] != 0) len += 1;
            const name: []const u8 = name_ptr[0..len];
            if (len > 0 and !(len == 1 and name[0] == '.') and !(len == 2 and name[0] == '.' and name[1] == '.')) {
                if (!cb(name)) return true;
            }
        }
    }
}

pub fn lseek(fd: i32, off: i64, whence: usize) isize {
    if (comptime raw) {
        return sys3(NR_LSEEK, fdArg(fd), @bitCast(off), whence);
    } else if (comptime win) {
        return w._lseek(fd, off, @intCast(whence));
    } else {
        return c.lseek(fd, off, @intCast(whence));
    }
}

pub fn fsync(fd: i32) isize {
    if (comptime raw) {
        return sys1(NR_FSYNC, fdArg(fd));
    } else if (comptime win) {
        return w._commit(fd);
    } else {
        return c.fsync(fd);
    }
}

/// brk(0) reports the current break; brk(n) attempts to move it and
/// returns the break actually in effect (on failure the kernel returns
/// the OLD break, i.e. < requested). Unused outside the raw path —
/// the arena went to mmap — kept for API parity.
pub fn brk(addr: usize) usize {
    if (comptime raw) return brkRaw(addr);
    return brkUnused(addr);
}
fn brkRaw(addr: usize) usize {
    return @bitCast(sys1(NR_BRK, addr));
}
fn brkUnused(addr: usize) usize {
    _ = addr; // no brk outside raw linux — the arena went to mmap
    return 0;
}

pub fn getpid() i32 {
    if (comptime raw) {
        return @intCast(sys1(NR_GETPID, 0));
    } else if (comptime win) {
        return w._getpid();
    } else {
        return c.getpid();
    }
}

pub fn exit(code: u8) noreturn {
    if (comptime raw) {
        _ = sys1(NR_EXIT_GROUP, code);
        while (true) {}
    } else if (comptime win) {
        w.exit(@intCast(code));
    } else {
        c.exit(@intCast(code));
    }
}

/// CLOCK_REALTIME, nanoseconds. Best-effort: 0 when the call fails.
pub fn now_millis() i64 {
    return @divFloor(now_ns(), 1_000_000);
}

pub fn now_ns() i64 {
    if (comptime raw) {
        var ts: [2]i64 = undefined; // {sec, nsec}
        const rc = sys3(NR_CLOCK_GETTIME, 0, @intFromPtr(&ts), 8);
        if (rc < 0) return 0;
        return ts[0] * 1_000_000_000 + ts[1];
    } else if (comptime win) {
        var ft: w.FileTime = undefined;
        w.GetSystemTimePreciseAsFileTime(&ft);
        const t100: u64 = (@as(u64, ft.hi) << 32) | ft.lo;
        const epoch = @as(u64, 116444736000000000); // 1601 -> 1970, 100ns
        if (t100 < epoch) return 0;
        return @intCast((t100 - epoch) * 100);
    } else {
        var ts: c.Timespec = undefined;
        if (c.clock_gettime(0, &ts) != 0) return 0;
        return ts.sec * 1_000_000_000 + ts.nsec;
    }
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
    if (comptime raw) {
        if (rc < 0 and rc >= -4095) return -rc;
        return null;
    } else {
        if (rc == -1) {
            if (comptime win) {
                return @as(isize, w._errno().*);
            } else {
                const loc = errnoLocation();
                return @as(isize, loc.*);
            }
        }
        return null;
    }
}

const errnoLoc = if (posix) struct {
    extern "c" fn __errno_location() *c_int;
    // glibc on linux, __error on darwin — resolved by target below.
} else undefined;

fn errnoLocation() *c_int {
    if (builtin.os.tag == .macos) {
        const f = struct {
            extern "c" fn __error() *c_int;
        };
        return f.__error();
    } else {
        return errnoLoc.__errno_location();
    }
}

// ------------------------------------------------- sockets & poll (serve)
pub const AF_INET: usize = 2;
pub const SOCK_STREAM: usize = 1;
pub const IPPROTO_TCP: usize = 6;
pub const SOL_SOCKET: usize = if (win) 0xFFFF else 1;
pub const SO_RCVTIMEO: usize = if (win or builtin.os.tag == .macos) 0x1006 else 20;
pub const SO_TYPE: c_int = if (win or builtin.os.tag == .macos) 0x1008 else 3;
pub const POLLIN: i16 = 1;

/// A 16-byte `struct sockaddr_in` built from an IPv4 literal + port.
/// Layout is identical on linux, darwin and winsock.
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
    if (comptime raw) {
        const rc = sys3(NR_SOCKET, AF_INET, SOCK_STREAM, IPPROTO_TCP);
        if (rc < 0) return -1;
        return @intCast(rc);
    } else if (comptime win) {
        w.wsa();
        const s = w.socket(@intCast(AF_INET), @intCast(SOCK_STREAM), @intCast(IPPROTO_TCP));
        if (s == ~@as(usize, 0)) return -1;
        return @intCast(s); // winsock handles are small table indices
    } else {
        const rc = c.socket(@intCast(AF_INET), @intCast(SOCK_STREAM), @intCast(IPPROTO_TCP));
        if (rc < 0) return -1;
        return @intCast(rc);
    }
}

pub fn bind(fd: i32, addr: *const [16]u8) bool {
    if (comptime raw) {
        return sys3(NR_BIND, fdArg(fd), @intFromPtr(addr), 16) == 0;
    } else if (comptime win) {
        return w.bind(@intCast(fd), addr, 16) == 0;
    } else {
        return c.bind(fd, addr, 16) == 0;
    }
}

pub fn listen(fd: i32, backlog: usize) bool {
    if (comptime raw) {
        return sys2(NR_LISTEN, fdArg(fd), backlog) == 0;
    } else if (comptime win) {
        return w.listen(@intCast(fd), @intCast(backlog)) == 0;
    } else {
        return c.listen(fd, @intCast(backlog)) == 0;
    }
}

/// accept() without recording the peer address; -1 on failure.
pub fn accept(fd: i32) i32 {
    if (comptime raw) {
        const rc = sys3(NR_ACCEPT, fdArg(fd), 0, 0);
        if (rc < 0) return -1;
        return @intCast(rc);
    } else if (comptime win) {
        const s = w.accept(@intCast(fd), null, null);
        if (s == ~@as(usize, 0)) return -1;
        return @intCast(s);
    } else {
        const rc = c.accept(fd, null, null);
        if (rc < 0) return -1;
        return @intCast(rc);
    }
}

/// connect() for M5 (same sockaddr layout as bind).
pub fn connect(fd: i32, addr: *const [16]u8) bool {
    if (comptime raw) {
        return sys3(NR_CONNECT, fdArg(fd), @intFromPtr(addr), 16) == 0;
    } else if (comptime win) {
        return w.connect(@intCast(fd), addr, 16) == 0;
    } else {
        return c.connect(fd, addr, 16) == 0;
    }
}

/// SO_RCVTIMEO in milliseconds — read()/poll() return EAGAIN past it.
pub fn setRcvTimeout(fd: i32, ms: i64) bool {
    if (comptime raw) {
        var tv: [2]i64 = .{ @divFloor(ms, 1000), @mod(ms, 1000) * 1000 };
        return sys5(NR_SETSOCKOPT, fdArg(fd), SOL_SOCKET, SO_RCVTIMEO, @intFromPtr(&tv), 16) == 0;
    } else if (comptime win) {
        var tv: [2]i32 = .{ @intCast(@divFloor(ms, 1000)), @intCast(@mod(ms, 1000) * 1000) };
        w.wsa();
        return w.setsockopt(@intCast(fd), @intCast(SOL_SOCKET), @intCast(SO_RCVTIMEO), @ptrCast(&tv), 8) == 0;
    } else {
        // darwin timeval is {i64 sec, i32 usec} — little-endian it reads
        // identically to [2]i64 with the usec in the low half.
        var tv: [2]i64 = .{ @divFloor(ms, 1000), @mod(ms, 1000) * 1000 };
        return c.setsockopt(fd, @intCast(SOL_SOCKET), @intCast(SO_RCVTIMEO), &tv, 16) == 0;
    }
}

const PollFd = extern struct { fd: i32, events: i16, revents: i16 };
const WinPollFd = extern struct { fd: usize, events: i16, revents: i16 };

/// Wait until fd is readable or the timeout elapses. true = readable.
pub fn waitReadable(fd: i32, timeout_ms: i32) bool {
    var p = PollFd{ .fd = fd, .events = POLLIN, .revents = 0 };
    while (true) {
        if (comptime raw) {
            const rc = sys3(NR_POLL, @intFromPtr(&p), 1, @bitCast(@as(i64, timeout_ms)));
            if (rc < 0) {
                if (errno(@intCast(rc)) == @as(isize, 4)) continue; // EINTR
                return false;
            }
            return rc > 0 and (p.revents & POLLIN) != 0;
        } else if (comptime win) {
            w.wsa();
            var wp = WinPollFd{ .fd = @intCast(fd), .events = 0x0300, .revents = 0 };
            const rc = w.WSAPoll(&wp, 1, timeout_ms);
            if (rc < 0) {
                if (w.WSAGetLastError() == 10004) continue; // WSAEINTR
                return false;
            }
            return rc > 0 and (wp.revents & 0x0300) != 0;
        } else {
            const rc = c.poll(&p, 1, timeout_ms);
            if (rc < 0) {
                if (errno(@intCast(rc)) == @as(isize, 4)) continue; // EINTR
                return false;
            }
            return rc > 0 and (p.revents & POLLIN) != 0;
        }
    }
}

/// readlink(2) into buf; returns the byte length, -1 on failure.
pub fn readlink(path: []const u8, buf: []u8) isize {
    if (comptime raw) {
        return sys3(NR_READLINK, @intFromPtr(path.ptr), @intFromPtr(buf.ptr), buf.len);
    } else if (comptime win) {
        return readlinkWin(path, buf); // use readFdPath/realpath instead
    } else {
        var tmp: [4096]u8 = undefined;
        const z = toZ(path, &tmp) orelse return -1;
        return c.readlink(z, buf.ptr, buf.len);
    }
}
fn readlinkWin(path: []const u8, buf: []u8) isize {
    _ = path;
    _ = buf;
    return -1;
}

/// fd -> canonical path (symlinks resolved). Linux: /proc/self/fd,
/// macOS: /dev/fd, windows: GetFinalPathNameByHandle. -1 on failure.
pub fn readFdPath(fd: i32, buf: []u8) isize {
    if (comptime win) {
        const h = w._get_osfhandle(fd);
        if (h == -1) return -1;
        var tmp: [4096]u8 = undefined;
        const n = w.GetFinalPathNameByHandleA(@ptrFromInt(@as(usize, @bitCast(h))), &tmp, tmp.len - 1, 0);
        if (n == 0 or n >= tmp.len) return -1;
        return normalizeDosPath(tmp[0..n], buf);
    } else if (comptime builtin.os.tag == .macos) {
        var tmp: [1024]u8 = undefined; // PATH_MAX on darwin
        if (c.fcntl(fd, 50, &tmp) < 0) return -1; // F_GETPATH
        var len: usize = 0;
        while (len < tmp.len and tmp[len] != 0) len += 1;
        if (len > buf.len) return -1;
        @memcpy(buf[0..len], tmp[0..len]);
        return @intCast(len);
    } else {
        const prefix: []const u8 = "/proc/self/fd/";
        var pf: [80]u8 = undefined;
        @memcpy(pf[0..prefix.len], prefix);
        var i: usize = 0;
        var v: u32 = @intCast(if (fd < 0) 0 else fd);
        var digits: [12]u8 = undefined;
        var d: usize = 0;
        if (v == 0) {
            digits[0] = '0';
            d = 1;
        } else {
            while (v > 0) : (d += 1) {
                digits[d] = '0' + @as(u8, @intCast(v % 10));
                v /= 10;
            }
        }
        while (d > 0) {
            d -= 1;
            pf[prefix.len + i] = digits[d];
            i += 1;
        }
        pf[prefix.len + i] = 0; // readlink needs a NUL-terminated path
        const p = pf[0 .. prefix.len + i];
        const rl = readlink(p, buf);
        if (rl < 0) return -1;
        return rl;
    }
}

/// Canonical path for an existing filesystem path (used for the
/// --static root jail). libc realpath on posix; handle dance on windows.
pub fn realpath(path: []const u8, buf: []u8) ?[]const u8 {
    if (comptime win) {
        var tmp: [4096]u8 = undefined;
        const z = toZ(path, &tmp) orelse return null;
        const h = w.CreateFileA(z, 0, 7, null, 3, 0x02000000, null); // OPEN_EXISTING, BACKUP_SEMANTICS
        if (h == null) return null;
        defer _ = w.CloseHandle(h);
        var out: [4096]u8 = undefined;
        const n = w.GetFinalPathNameByHandleA(h, &out, out.len - 1, 0);
        if (n == 0 or n >= out.len) return null;
        const m = normalizeDosPath(out[0..n], buf);
        if (m < 0) return null;
        return buf[0..@intCast(m)];
    } else {
        var tmp: [4096]u8 = undefined;
        const z = toZ(path, &tmp) orelse return null;
        var out: [4096]u8 = undefined;
        const r = c.realpath(z, &out) orelse return null;
        var len: usize = 0;
        while (len < out.len and r[len] != 0) len += 1;
        if (len > buf.len) return null;
        @memcpy(buf[0..len], out[0..len]);
        return buf[0..len];
    }
}

/// `\\?\C:\a\b` -> `C:/a/b` (forward slashes, prefix stripped).
fn normalizeDosPath(src: []const u8, buf: []u8) isize {
    var s: usize = 0;
    if (src.len >= 4 and src[0] == '\\' and src[1] == '\\' and (src[2] == '?' or src[2] == '.') and src[3] == '\\') {
        s = 4;
    }
    const n = src.len - s;
    if (n > buf.len) return -1;
    for (0..n) |i| {
        buf[i] = if (src[s + i] == '\\') '/' else src[s + i];
    }
    return @intCast(n);
}

// ---------------------------------------------------------------------
// mmap — anonymous arena backing (coexists with libc malloc, unlike brk)
// ---------------------------------------------------------------------
pub const PROT_READ: usize = 0x1;
pub const PROT_WRITE: usize = 0x2;
pub const MAP_PRIVATE: usize = 0x02;
pub const MAP_ANONYMOUS: usize = if (builtin.os.tag == .macos) 0x1000 else 0x20;
pub const MAP_NORESERVE: usize = 0x4000;

pub fn mmap(len: usize) usize {
    if (comptime raw) {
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
    } else if (comptime win) {
        const p = w.VirtualAlloc(null, len, 0x3000, 0x04); // MEM_COMMIT|RESERVE, PAGE_READWRITE
        if (p == null) return 0;
        return @intFromPtr(p);
    } else {
        const mm = struct {
            extern "c" fn mmap(addr: ?*anyopaque, len2: usize, prot: c_int, flags: c_int, fd: c_int, off: i64) ?*anyopaque;
            extern "c" fn munmap(addr: ?*anyopaque, len2: usize) c_int;
        };
        const flags: c_int = @intCast(MAP_PRIVATE | MAP_ANONYMOUS |
            (if (builtin.os.tag == .linux) MAP_NORESERVE else 0));
        const p = mm.mmap(null, len, @intCast(PROT_READ | PROT_WRITE), flags, -1, 0);
        if (p == @as(?*anyopaque, @ptrFromInt(@as(usize, @bitCast(@as(isize, -1)))))) return 0;
        if (p == null) return 0;
        return @intFromPtr(p);
    }
}

pub fn munmap(addr: usize, len: usize) void {
    if (comptime raw) {
        _ = asm volatile ("syscall"
            : [ret] "={rax}" (-> isize),
            : [n] "{rax}" (@as(usize, 11)),
              [a1] "{rdi}" (addr),
              [a2] "{rsi}" (len),
            : .{ .rcx = true, .r11 = true, .memory = true }
        );
    } else if (comptime win) {
        _ = w.VirtualFree(@ptrFromInt(addr), 0, 0x8000); // MEM_RELEASE
    } else {
        const mm = struct {
            extern "c" fn munmap(addr2: ?*anyopaque, len2: usize) c_int;
        };
        _ = mm.munmap(@ptrFromInt(addr), len);
    }
}
