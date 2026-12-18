// Arena over the kernel heap (brk) — the only allocator mosql-zig
// gets. Bump allocation, whole-arena reset per document keeps peak
// memory at O(one doc + sort window), which is the memory battle's
// entire point.

const sys = @import("sys.zig");

pub const Arena = struct {
    base: usize = 0, // first break we claimed
    cap: usize = 0, // break address (end of committed heap)
    pos: usize = 0, // bump cursor

    const MIN_GROW: usize = 64 * 1024; // was 256K: thousands of grows x headroom = GBs

    pub fn init() Arena {
        var a: Arena = .{};
        const cur = sys.brk(0);
        a.base = cur;
        a.cap = cur;
        a.pos = cur;
        return a;
    }

    pub fn reset(self: *Arena) void {
        self.pos = self.base;
    }

    pub fn alloc(self: *Arena, n: usize) ![]u8 {
        if (alignUp(self.pos, 8) + n > self.cap) {
            // Monotonic growth: two arenas share ONE brk heap, so a grow
            // must never move the break backwards (that unmaps the other
            // arena's live pages) and must never hand out a region another
            // arena already owns. Rebase forward to the current break and
            // claim fresh pages beyond it.
            const cur = sys.brk(0);
            const from = @max(alignUp(self.pos, 8), cur);
            const size = alignUp(n + MIN_GROW, 4096);
            const got = sys.brk(from + size);
            if (got < from + n) return error.OutOfMemory;
            self.base = from; // reset() lands in the newest region
            self.pos = from;
            self.cap = got;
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
