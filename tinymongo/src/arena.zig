// Caller-supplied bump arena — the only allocator the core uses.
// No std: the engine never touches the heap, the caller hands in a buffer
// (tm_open's arena_ptr/arena_len, or a stack buffer in tests).
pub const Arena = struct {
    buf: []u8,
    used: usize,

    pub fn init(buffer: []u8) Arena {
        return .{ .buf = buffer, .used = 0 };
    }

    /// Bump-allocate `n` bytes with `alignment`. Freed as a whole only by
    /// resetting the arena — per-object free does not exist by design.
    pub fn alloc(self: *Arena, n: usize, alignment: usize) error{OutOfMemory}![]u8 {
        const start = alignUp(self.used, alignment);
        if (start > self.buf.len or n > self.buf.len - start) return error.OutOfMemory;
        self.used = start + n;
        return self.buf[start .. start + n];
    }

    pub fn allocSlice(self: *Arena, comptime T: type, n: usize) error{OutOfMemory}![]T {
        const bytes = try self.alloc(n * @sizeOf(T), @alignOf(T));
        return @as([*]T, @ptrCast(@alignCast(bytes.ptr)))[0..n];
    }

    pub fn dupe(self: *Arena, bytes: []const u8) error{OutOfMemory}![]u8 {
        const out = try self.alloc(bytes.len, 1);
        @memcpy(out, bytes);
        return out;
    }

    fn alignUp(addr: usize, alignment: usize) usize {
        const mask = alignment - 1; // alignment is always a power of two
        return (addr + mask) & ~mask;
    }
};
