// Arena over anonymous mmap — the only allocator mosql-zig gets.
// Bump allocation, whole-arena reset per document keeps peak memory at
// O(one doc + sort window), which is the memory battle's entire point.
//
// mmap (MAP_NORESERVE) rather than brk: M4's TLS path pulls in libc
// malloc (curl), and a raw brk heap hands glibc's top chunk straight
// through our live pages — malloc then overwrites arena contents.

const sys = @import("sys.zig");

pub const Arena = struct {
    base: usize = 0, // start of the current mapping
    cap: usize = 0, // end of the current mapping
    pos: usize = 0, // bump cursor

    const MIN_GROW: usize = 64 * 1024;

    pub fn init() Arena {
        return .{};
    }

    pub fn reset(self: *Arena) void {
        self.pos = self.base;
    }

    pub fn alloc(self: *Arena, n: usize) ![]u8 {
        if (alignUp(self.pos, 8) + n > self.cap) {
            const used = self.pos - self.base;
            // Grow geometrically, not by a fixed +MIN_GROW: every grow
            // copies `used` bytes into a fresh mapping and ABANDONS the old
            // one (its touched pages stay resident). Linear +64 KB refills
            // made peak RSS ~ A^2/128 KB — a 100 k-row `find` died at
            // 3.8 GB. Doubling keeps abandoned pages at ~2x live data.
            // cap/base are absolute addresses — double the MAPPING SIZE.
            const map_size = if (self.cap > self.base) self.cap - self.base else 0;
            const dbl = map_size * 2;
            const size = alignUp(@max(used + n + MIN_GROW, dbl), 4096);
            const nbase = sys.mmap(size);
            if (nbase == 0) return error.OutOfMemory;
            if (used > 0) {
                @memcpy(@as([*]u8, @ptrFromInt(nbase))[0..used],
                    @as([*]u8, @ptrFromInt(self.base))[0..used]);
            }
            // Abandon (never unmap) the old mapping: slices handed out
            // earlier — parsed URLs, host dupes — must stay readable for
            // the whole request, exactly like the brk heap we replaced.
            self.base = nbase; // reset() lands in the current mapping
            self.pos = nbase + used;
            self.cap = nbase + size;
        }
        const start = alignUp(self.pos, 8);
        self.pos = start + n;
        return @as([*]u8, @ptrFromInt(start))[0..n];
    }

    pub fn allocSentinel(self: *Arena, n: usize) ![:0]u8 {
        const s = try self.alloc(n + 1);
        s[n] = 0;
        return s[0..n :0];
    }

    pub fn create(self: *Arena, comptime T: type) !*T {
        const bytes = try self.alloc(@sizeOf(T));
        return @ptrFromInt(@intFromPtr(bytes.ptr));
    }

    pub fn dupe(self: *Arena, s: []const u8) ![]const u8 {
        const out = try self.alloc(s.len);
        @memcpy(out, s);
        return out;
    }

    pub fn dupeZ(self: *Arena, s: []const u8) ![:0]const u8 {
        const out = try self.allocSentinel(s.len);
        @memcpy(out[0..s.len], s);
        return out[0..s.len :0];
    }

    /// Append-only byte buffer (output accumulation, line building).
    pub const Buf = struct {
            data: []u8 = &.{},
            len: usize = 0,

            pub fn ensure(self: *@This(), arena: *Arena, extra: usize) !void {
                if (self.data.len < self.len + extra) {
                    // Exact-or-double, no fixed floor: a scratch buffer
                    // serializing a 7-byte distinct value used to pull 4 KB
                    // out of the arena per record (2M x 4096 = 8 GB).
                    const need = self.len + extra;
                    const dbl = self.data.len * 2;
                    const newcap = @max(need, dbl);
                    const grown = try arena.alloc(newcap);
                    @memcpy(grown[0..self.len], self.data[0..self.len]);
                    self.data = grown;
                }
            }

            pub fn append(self: *@This(), arena: *Arena, bytes: []const u8) !void {
                try self.ensure(arena, bytes.len);
                @memcpy(self.data[self.len..][0..bytes.len], bytes);
                self.len += bytes.len;
            }

            pub fn appendByte(self: *@This(), arena: *Arena, b: u8) !void {
                try self.ensure(arena, 1);
                self.data[self.len] = b;
                self.len += 1;
            }

            pub fn appendInt(self: *@This(), arena: *Arena, v: i64) !void {
                var tmp: [24]u8 = undefined;
                const s = itoa(i64, v, &tmp);
                try self.append(arena, s);
            }

            pub fn appendUInt(self: *@This(), arena: *Arena, v: u64) !void {
                var tmp: [24]u8 = undefined;
                const s = itoa(u64, v, &tmp);
                try self.append(arena, s);
            }

            pub fn slice(self: *@This()) []const u8 {
                return self.data[0..self.len];
            }
    };
};

pub fn alignUp(x: usize, a: usize) usize {
    return (x + a - 1) & ~(a - 1);
}

/// itoa into buf; returns the written slice.
pub fn itoa(comptime T: type, v: T, buf: []u8) []const u8 {
    var i: usize = buf.len;
    if (T == i64) {
        var u: u64 = @bitCast(v); // two's complement
        const neg = v < 0;
        if (neg) u = 0 -% u; // magnitude (i64.MIN stays 0x8000…, prints right)
        if (u == 0) {
            i -= 1;
            buf[i] = '0';
            return buf[i..];
        }
        while (u != 0) {
            i -= 1;
            buf[i] = @intCast('0' + (u % 10));
            u /= 10;
        }
        if (neg) {
            i -= 1;
            buf[i] = '-';
        }
        return buf[i..];
    } else {
        var n: u64 = v;
        if (v == 0) {
            i -= 1;
            buf[i] = '0';
            return buf[i..];
        }
        while (n != 0) {
            i -= 1;
            buf[i] = @intCast('0' + (n % 10));
            n /= 10;
        }
        return buf[i..];
    }
}

/// Arena-backed growable slice — the no-std replacement for
/// std.ArrayList (which would drag the allocator interface back in).
pub fn List(comptime T: type) type {
    return struct {
        a: *Arena,
        buf: []T,
        len: usize = 0,

        pub fn initCapacity(a: *Arena, cap: usize) error{OutOfMemory}!@This() {
            const bytes = try a.alloc(@max(cap, 4) * @sizeOf(T));
            const items: []T = @ptrCast(@alignCast(bytes));
            return .{ .a = a, .buf = items, .len = 0 };
        }

        pub fn append(self: *@This(), v: T) error{OutOfMemory}!void {
            if (self.len >= self.buf.len) {
                const nb = try self.a.alloc(self.buf.len * 2 * @sizeOf(T));
                const items: []T = @ptrCast(@alignCast(nb));
                @memcpy(items[0..self.len], self.buf[0..self.len]);
                self.buf = items;
            }
            self.buf[self.len] = v;
            self.len += 1;
        }

        pub fn appendSlice(self: *@This(), s: []const T) error{OutOfMemory}!void {
            for (s) |v| try self.append(v);
        }

        pub fn toOwned(self: *@This()) []T {
            return self.buf[0..self.len];
        }
    };
}
