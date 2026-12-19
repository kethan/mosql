const Arena = @import("mem.zig").Arena;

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
    var negative = false;
    var magnitude: u64 = undefined;
    if (@typeInfo(T) == .int) {
        if (@typeInfo(T).int.signedness == .signed) {
            if (v < 0) {
                negative = true;
                magnitude = @as(u64, @intCast(-(v + 1))) + 1; // i64.MIN safe
            } else magnitude = @intCast(v);
        } else {
            magnitude = v;
        }
    } else return null;
    var tmp: [24]u8 = undefined;
    var n: usize = 0;
    var x = magnitude;
    while (true) {
        tmp[n] = @intCast('0' + (x % 10));
        n += 1;
        x /= 10;
        if (x == 0) break;
    }
    const need = n + @as(usize, @intFromBool(negative));
    if (need > buf.len) return null;
    var off: usize = 0;
    if (negative) {
        buf[0] = '-';
        off = 1;
    }
    for (0..n) |i| {
        buf[off + i] = tmp[n - 1 - i];
    }
    return buf[0..need];
}

pub fn trimStart(s: []const u8) []const u8 {
    var i: usize = 0;
    while (i < s.len and (s[i] == ' ' or s[i] == '\t' or s[i] == '\n' or s[i] == '\r')) i += 1;
    return s[i..];
}

pub fn countChars(s: []const u8) usize {
    var n: usize = 0;
    for (s) |c| {
        if (c < 0x80 or (c & 0xC0) != 0x80) n += 1;
    }
    return n;
}

pub fn parseNum(s: []const u8, comptime T: type) error{InvalidNumber}!T {
    if (s.len == 0) return error.InvalidNumber;
    if (T == f64) {
        // minimal strtod: sign, digits, fraction, exponent
        var i: usize = 0;
        var neg = false;
        if (s[0] == '+') i = 1 else if (s[0] == '-') {
            neg = true;
            i = 1;
        }
        if (i >= s.len) return error.InvalidNumber;
        var mant: u64 = 0;
        var digits: u32 = 0;
        var seen_digit = false;
        var frac = false;
        var frac_digits: u32 = 0;
        var exp: i32 = 0;
        var exp_neg = false;
        while (i < s.len) : (i += 1) {
            const c = s[i];
            if (c >= '0' and c <= '9') {
                seen_digit = true;
                if (digits < 19) {
                    mant = mant * 10 + (c - '0');
                    if (frac) frac_digits += 1 else digits += 1;
                } else if (!frac) exp += 1;
            } else if (c == '.' and !frac) {
                frac = true;
            } else if ((c == 'e' or c == 'E') and seen_digit and i + 1 < s.len) {
                i += 1;
                if (s[i] == '+') {} else if (s[i] == '-') exp_neg = true else return error.InvalidNumber;
                while (i + 1 < s.len and s[i + 1] >= '0' and s[i + 1] <= '9') {
                    i += 1;
                    if (exp < 100000) exp = exp * 10 + (s[i] - '0');
                }
                break;
            } else return error.InvalidNumber;
        }
        if (!seen_digit) return error.InvalidNumber;
        var v: f64 = @floatFromInt(mant);
        // scale by 10
        const e: i32 = (if (exp_neg) -exp else exp) - @as(i32, @intCast(frac_digits));
        if (e != 0) {
            var k: i32 = if (e > 0) e else -e;
            const base: f64 = if (e > 0) 10.0 else 0.1;
            while (k > 0) : (k -= 1) v *= base;
        }
        return if (neg) -v else v;
    } else {
        var i: usize = 0;
        var neg = false;
        if (s[0] == '+') i = 1 else if (s[0] == '-') {
            neg = true;
            i = 1;
        }
        if (i >= s.len) return error.InvalidNumber;
        var v: T = 0;
        var any = false;
        const info = @typeInfo(T);
        const max: T = if (info == .int and info.int.signedness == .signed) ~@as(T, 0) >> 1 else ~@as(T, 0);
        while (i < s.len) : (i += 1) {
            const c = s[i];
            if (c < '0' or c > '9') return error.InvalidNumber;
            any = true;
            const d: T = c - '0';
            if (v > @divFloor(max - d, 10)) return error.InvalidNumber;
            v = v * 10 + d;
        }
        if (!any) return error.InvalidNumber;
        if (neg) {
            if (@typeInfo(T) == .int and @typeInfo(T).int.signedness == .signed) return -v;
            return error.InvalidNumber;
        }
        return v;
    }
}

/// Integer → owned text (arena), for call sites that need a slice.
pub fn bufPrintIntOwned(a: *Arena, v: anytype) error{OutOfMemory}![]const u8 {
    var buf: [24]u8 = undefined;
    const s = bufPrintInt(&buf, v) orelse return error.OutOfMemory;
    return a.dupe(s);
}
