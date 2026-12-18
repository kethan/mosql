// Small byte-string helpers — the no-std replacements for the handful of
// std.mem/unicode/fmt calls the serve/stdio/rest layer needs. Keeps the
// battle rule: zero @import("std") anywhere under src/.

pub fn eql(a: []const u8, b: []const u8) bool {
    if (a.len != b.len) return false;
    for (a, b) |x, y| {
        if (x != y) return false;
    }
    return true;
}

pub fn indexOfScalar(s: []const u8, c: u8) ?usize {
    for (s, 0..) |b, i| {
        if (b == c) return i;
    }
    return null;
}

pub fn lastIndexOfScalar(s: []const u8, c: u8) ?usize {
    var i = s.len;
    while (i > 0) {
        i -= 1;
        if (s[i] == c) return i;
    }
    return null;
}

pub fn indexOf(hay: []const u8, needle: []const u8) ?usize {
    if (needle.len > hay.len) return null;
    var i: usize = 0;
    while (i + needle.len <= hay.len) : (i += 1) {
        if (eql(hay[i .. i + needle.len], needle)) return i;
    }
    return null;
}

pub fn startsWith(s: []const u8, p: []const u8) bool {
    return s.len >= p.len and eql(s[0..p.len], p);
}

pub fn copyForwards(dest: []u8, src: []const u8) void {
    for (src, 0..) |b, i| dest[i] = b;
}

pub fn lowerAscii(s: []const u8, buf: []u8) []const u8 {
    const n = @min(s.len, buf.len);
    for (s[0..n], 0..) |b, i| {
        buf[i] = if (b >= 'A' and b <= 'Z') b + 32 else b;
    }
    return buf[0..n];
}

/// Minimal UTF-8 validation (RFC 3629): overlongs, surrogates, >U+10FFFF.
pub fn utf8Validate(s: []const u8) bool {
    var i: usize = 0;
    while (i < s.len) {
        const b = s[i];
        if (b < 0x80) {
            i += 1;
            continue;
        }
        const len: usize = if (b >= 0xF0 and b <= 0xF4)
            4
        else if (b >= 0xE0 and b <= 0xEF)
            3
        else if (b >= 0xC2 and b <= 0xDF)
            2
        else
            return false;
        if (i + len > s.len) return false;
        for (s[i + 1 .. i + len]) |cb| {
            if (cb < 0x80 or cb > 0xBF) return false;
        }
        // reject overlong / surrogate / out-of-range sequences
        if (len == 3) {
            const cp: u24 = @as(u24, @intCast(b & 0x0F)) << 12 |
                @as(u24, @intCast(s[i + 1] & 0x3F)) << 6 |
                @as(u24, @intCast(s[i + 2] & 0x3F));
            if (cp < 0x800 or (cp >= 0xD800 and cp <= 0xDFFF)) return false;
        } else if (len == 4) {
            const cp: u32 = @as(u32, @intCast(b & 0x07)) << 18 |
                @as(u32, @intCast(s[i + 1] & 0x3F)) << 12 |
                @as(u32, @intCast(s[i + 2] & 0x3F)) << 6 |
                @as(u32, @intCast(s[i + 3] & 0x3F));
            if (cp < 0x10000 or cp > 0x10FFFF) return false;
        }
        i += len;
    }
    return true;
}

/// Decimal unsigned int → buf (returns the written slice, or null if the
/// buffer is too small). Replaces std.fmt.bufPrint("{d}") for integers.
pub fn bufPrintInt(buf: []u8, v: anytype) ?[]const u8 {
    const T = @TypeOf(v);
    if (buf.len == 0) return null;
    var unsigned: u64 = undefined;
    if (@typeInfo(T) == .int) {
        if (@typeInfo(T).int.signedness == .signed) {
            if (v < 0) return null;
            unsigned = @intCast(v);
        } else {
            unsigned = v;
        }
    } else {
        return null;
    }
    if (unsigned == 0) {
        buf[0] = '0';
        return buf[0..1];
    }
    var tmp: [24]u8 = undefined;
    var n: usize = 0;
    var x = unsigned;
    while (x > 0) : (n += 1) {
        tmp[n] = @intCast('0' + (x % 10));
        x /= 10;
    }
    if (n > buf.len) return null;
    for (0..n) |i| {
        buf[i] = tmp[n - 1 - i];
    }
    return buf[0..n];
}
