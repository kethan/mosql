// Minimal JSON parser for the core engine — nostd, arena-backed.
//
// Design notes:
// * Strings without escapes are zero-copy slices into the source bytes.
// * Numbers: i64 fast path, f64 otherwise (simple digit accumulation —
//   round-trips every value in the conformance corpus; a full strtod is
//   a later upgrade).
// * Object/array member counts come from a cheap pre-scan so the bump
//   arena never needs to grow a buffer.
const Arena = @import("arena.zig").Arena;

pub const Value = union(enum) {
    nil: void, // JSON null (missing fields are `null` pointers, not this)
    boolean: bool,
    int: i64,
    float: f64,
    str: []const u8,
    arr: []Value,
    obj: []Member,
};

pub const Member = struct { key: []const u8, value: Value };

pub const Error = error{ Syntax, OutOfMemory };

pub fn parse(src: []const u8, arena: *Arena) Error!Value {
    var p = Parser{ .src = src, .pos = 0, .arena = arena };
    const v = try p.value();
    p.skipWs();
    if (p.pos != p.src.len) return error.Syntax;
    return v;
}

const Parser = struct {
    src: []const u8,
    pos: usize,
    arena: *Arena,

    fn skipWs(p: *Parser) void {
        while (p.pos < p.src.len) : (p.pos += 1) {
            switch (p.src[p.pos]) {
                ' ', '\t', '\n', '\r' => {},
                else => return,
            }
        }
    }

    fn peek(p: *Parser) ?u8 {
        p.skipWs();
        if (p.pos >= p.src.len) return null;
        return p.src[p.pos];
    }

    fn value(p: *Parser) Error!Value {
        const c = p.peek() orelse return error.Syntax;
        switch (c) {
            '{' => return p.object(),
            '[' => return p.array(),
            '"' => return Value{ .str = try p.string() },
            't' => return p.keyword("true", Value{ .boolean = true }),
            'f' => return p.keyword("false", Value{ .boolean = false }),
            'n' => return p.keyword("null", Value{ .nil = {} }),
            '-', '0'...'9' => return p.number(),
            else => return error.Syntax,
        }
    }

    fn keyword(p: *Parser, word: []const u8, out: Value) Error!Value {
        if (p.pos + word.len > p.src.len) return error.Syntax;
        if (!eql(p.src[p.pos .. p.pos + word.len], word)) return error.Syntax;
        p.pos += word.len;
        return out;
    }

    fn object(p: *Parser) Error!Value {
        // p.pos at '{'
        const open = p.pos;
        const n = try p.countMembers(open, '{', '}');
        p.pos = open + 1;
        const members = try p.arena.allocSlice(Member, n);
        var i: usize = 0;
        while (true) {
            const c = p.peek() orelse return error.Syntax;
            if (c == '}') {
                p.pos += 1;
                if (i != n) return error.Syntax; // count drifted
                return Value{ .obj = members[0..i] };
            }
            if (c != '"') return error.Syntax;
            const key = try p.string();
            if (p.peek() != ':') return error.Syntax;
            p.pos += 1;
            members[i] = .{ .key = key, .value = try p.value() };
            i += 1;
            const sep = p.peek() orelse return error.Syntax;
            if (sep == ',') {
                p.pos += 1;
            } else if (sep != '}') {
                return error.Syntax;
            }
        }
    }

    fn array(p: *Parser) Error!Value {
        const open = p.pos;
        const n = try p.countMembers(open, '[', ']');
        p.pos = open + 1;
        const items = try p.arena.allocSlice(Value, n);
        var i: usize = 0;
        while (true) {
            const c = p.peek() orelse return error.Syntax;
            if (c == ']') {
                p.pos += 1;
                if (i != n) return error.Syntax;
                return Value{ .arr = items[0..i] };
            }
            items[i] = try p.value();
            i += 1;
            const sep = p.peek() orelse return error.Syntax;
            if (sep == ',') {
                p.pos += 1;
            } else if (sep != ']') {
                return error.Syntax;
            }
        }
    }

    /// Count top-level elements between the bracket at `open` and its
    /// match, skipping strings and nested brackets.
    fn countMembers(p: *Parser, open: usize, comptime open_c: u8, comptime close_c: u8) Error!usize {
        var depth: i32 = 0;
        var in_str = false;
        var escape = false;
        var count: usize = 0;
        var saw_value = false;
        var i = open;
        while (i < p.src.len) : (i += 1) {
            const c = p.src[i];
            if (in_str) {
                if (escape) {
                    escape = false;
                } else if (c == '\\') {
                    escape = true;
                } else if (c == '"') {
                    in_str = false;
                }
                continue;
            }
            switch (c) {
                '"' => in_str = true,
                // Track BOTH bracket types: a nested array inside an
                // object must raise depth so its commas are not mistaken
                // for member separators (and vice versa).
                '{', '[' => {
                    depth += 1;
                    if (depth == 1) {
                        if (i != open or c != open_c) return error.Syntax;
                    } else if (depth == 2) {
                        saw_value = true; // a nested container is a value
                    }
                },
                '}', ']' => {
                    depth -= 1;
                    if (depth == 0) {
                        if (c != close_c) return error.Syntax;
                        if (saw_value) count += 1;
                        return count;
                    }
                },
                ',' => {
                    if (depth == 1) {
                        if (!saw_value) return error.Syntax;
                        count += 1;
                        saw_value = false;
                    }
                },
                else => {
                    if (depth == 1) saw_value = true;
                },
            }
        }
        return error.Syntax;
    }

    fn string(p: *Parser) Error![]const u8 {
        // p.pos at '"'
        p.pos += 1;
        const start = p.pos;
        var i = p.pos;
        var has_escape = false;
        while (i < p.src.len) : (i += 1) {
            const c = p.src[i];
            if (c == '"') break;
            if (c == '\\') {
                has_escape = true;
                i += 1; // skip the escaped byte (may be '\' of \\)
                continue;
            }
            if (c < 0x20) return error.Syntax;
        }
        if (i >= p.src.len) return error.Syntax;
        const raw_end = i;
        if (!has_escape) {
            p.pos = i + 1;
            return p.src[start..raw_end];
        }
        // Decode into the arena (decoded length <= raw length).
        const out = try p.arena.alloc(raw_end - start, 1);
        var o: usize = 0;
        var j = start;
        while (j < raw_end) {
            const c = p.src[j];
            if (c != '\\') {
                out[o] = c;
                o += 1;
                j += 1;
                continue;
            }
            j += 1;
            if (j >= raw_end) return error.Syntax;
            const e = p.src[j];
            j += 1;
            switch (e) {
                '"' => out[o] = '"',
                '\\' => out[o] = '\\',
                '/' => out[o] = '/',
                'b' => out[o] = 0x08,
                'f' => out[o] = 0x0c,
                'n' => out[o] = '\n',
                'r' => out[o] = '\r',
                't' => out[o] = '\t',
                'u' => {
                    if (j + 4 > raw_end) return error.Syntax;
                    var cp: u21 = try p.hex4(p.src[j .. j + 4]);
                    j += 4;
                    if (cp >= 0xD800 and cp <= 0xDBFF and j + 6 <= raw_end and p.src[j] == '\\' and p.src[j + 1] == 'u') {
                        const lo = try p.hex4(p.src[j + 2 .. j + 6]);
                        if (lo >= 0xDC00 and lo <= 0xDFFF) {
                            cp = 0x10000 + ((cp - 0xD800) << 10) + (lo - 0xDC00);
                            j += 6;
                        }
                    }
                    var buf: [4]u8 = undefined;
                    const n = utf8Encode(cp, &buf);
                    if (o + n > out.len) return error.Syntax;
                    @memcpy(out[o .. o + n], buf[0..n]);
                    o += n;
                    continue;
                },
                else => return error.Syntax,
            }
            o += 1;
        }
        p.pos = raw_end + 1;
        return out[0..o];
    }

    fn hex4(p: *Parser, s: []const u8) Error!u21 {
        _ = p;
        var v: u16 = 0;
        for (s) |c| {
            const d: u16 = switch (c) {
                '0'...'9' => c - '0',
                'a'...'f' => c - 'a' + 10,
                'A'...'F' => c - 'A' + 10,
                else => return error.Syntax,
            };
            v = (v << 4) | d;
        }
        return @intCast(v);
    }

    fn number(p: *Parser) Error!Value {
        const start = p.pos;
        var i = start;
        if (i < p.src.len and p.src[i] == '-') i += 1;
        const digits_start = i;
        while (i < p.src.len and p.src[i] >= '0' and p.src[i] <= '9') : (i += 1) {}
        const int_len = i - digits_start;
        if (int_len == 0) return error.Syntax;
        var is_float = false;
        if (i < p.src.len and p.src[i] == '.') {
            is_float = true;
            i += 1;
            while (i < p.src.len and p.src[i] >= '0' and p.src[i] <= '9') : (i += 1) {}
        }
        if (i < p.src.len and (p.src[i] == 'e' or p.src[i] == 'E')) is_float = true;
        if (is_float) {
            p.pos = start;
            return p.floatNumber();
        }
        p.pos = i;
        const neg = p.src[start] == '-';
        var acc: u64 = 0;
        var j = digits_start;
        while (j < digits_start + int_len) : (j += 1) {
            const d: u64 = p.src[j] - '0';
            if (acc > (std_max_u64 - d) / 10) {
                // Out of i64 range: fall back to the float path.
                p.pos = start;
                return p.floatNumber();
            }
            acc = acc * 10 + d;
        }
        const limit: u64 = if (neg) 9223372036854775808 else 9223372036854775807;
        if (acc > limit) {
            p.pos = start;
            return p.floatNumber();
        }
        if (neg and acc == 9223372036854775808) return Value{ .int = -9223372036854775807 - 1 };
        const signed: i64 = if (neg) -@as(i64, @intCast(acc)) else @as(i64, @intCast(acc));
        return Value{ .int = signed };
    }

    fn floatNumber(p: *Parser) Error!Value {
        const start = p.pos;
        var i = start;
        if (i < p.src.len and p.src[i] == '-') i += 1;
        var val: f64 = 0;
        var int_digits: usize = 0;
        while (i < p.src.len and p.src[i] >= '0' and p.src[i] <= '9') : (i += 1) {
            val = val * 10.0 + @as(f64, @floatFromInt(p.src[i] - '0'));
            int_digits += 1;
        }
        var frac: usize = 0;
        if (i < p.src.len and p.src[i] == '.') {
            i += 1;
            while (i < p.src.len and p.src[i] >= '0' and p.src[i] <= '9') : (i += 1) {
                val = val * 10.0 + @as(f64, @floatFromInt(p.src[i] - '0'));
                frac += 1;
            }
        }
        if (int_digits == 0 and frac == 0) return error.Syntax;
        var exp10: i32 = 0;
        if (i < p.src.len and (p.src[i] == 'e' or p.src[i] == 'E')) {
            i += 1;
            var neg_exp = false;
            if (i < p.src.len and (p.src[i] == '+' or p.src[i] == '-')) {
                neg_exp = p.src[i] == '-';
                i += 1;
            }
            var e: i32 = 0;
            var any = false;
            while (i < p.src.len and p.src[i] >= '0' and p.src[i] <= '9') : (i += 1) {
                e = e * 10 + (p.src[i] - '0');
                any = true;
                if (e > 400) e = 400;
            }
            if (!any) return error.Syntax;
            exp10 = if (neg_exp) -e else e;
        }
        p.pos = i;
        var k: i32 = 0;
        while (k < frac) : (k += 1) val /= 10.0;
        if (exp10 >= 0) {
            k = 0;
            while (k < exp10) : (k += 1) val *= 10.0;
        } else {
            k = 0;
            while (k < -exp10) : (k += 1) val /= 10.0;
        }
        return Value{ .float = val };
    }
};

const std_max_u64: u64 = 18446744073709551615;

fn eql(a: []const u8, b: []const u8) bool {
    if (a.len != b.len) return false;
    for (a, b) |x, y| if (x != y) return false;
    return true;
}

fn utf8Encode(cp: u21, out: *[4]u8) usize {
    if (cp < 0x80) {
        out[0] = @intCast(cp);
        return 1;
    } else if (cp < 0x800) {
        out[0] = 0xC0 | @as(u8, @intCast(cp >> 6));
        out[1] = 0x80 | @as(u8, @intCast(cp & 0x3F));
        return 2;
    } else if (cp < 0x10000) {
        out[0] = 0xE0 | @as(u8, @intCast(cp >> 12));
        out[1] = 0x80 | @as(u8, @intCast((cp >> 6) & 0x3F));
        out[2] = 0x80 | @as(u8, @intCast(cp & 0x3F));
        return 3;
    } else {
        out[0] = 0xF0 | @as(u8, @intCast(cp >> 18));
        out[1] = 0x80 | @as(u8, @intCast((cp >> 12) & 0x3F));
        out[2] = 0x80 | @as(u8, @intCast((cp >> 6) & 0x3F));
        out[3] = 0x80 | @as(u8, @intCast(cp & 0x3F));
        return 4;
    }
}
