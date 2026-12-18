// JSON parse/stringify — pure zig, arena-allocated values.
//
// Design notes for parity with mosql-file's json.rs:
//  * numbers keep their SOURCE SPELLING (float.raw) so output is a
//    byte-exact round-trip of what was read — no dtoa needed, and it
//    matches mosql-file's "preserve cell spelling" instinct;
//  * integers that fit i64 parse to .int (exact), everything else to
//    .float with a hand-rolled decimal→f64 (documented M1 gap: not
//    guaranteed correctly-rounded on >17-significant-digit inputs —
//    parity checkpoint #3/#5 in BATTLE.md);
//  * objects preserve insertion order (BSON-style document order).

const mem = @import("mem.zig");
const Arena = mem.Arena;

pub const Float = struct { v: f64, raw: []const u8 };
pub const Member = struct { key: []const u8, val: Val };

pub const Val = union(enum) {
    null,
    boolean: bool,
    int: i64,
    float: Float,
    str: []const u8,
    arr: []Val,
    obj: []Member,
};

pub const ParseError = error{
    UnexpectedEnd,
    UnexpectedChar,
    InvalidNumber,
    InvalidEscape,
    DepthExceeded,
    OutOfMemory,
};

const MAX_DEPTH = 128;

pub fn parse(arena: *Arena, text: []const u8) ParseError!Val {
    var p = P{ .arena = arena, .s = text, .i = 0, .alias = false };
    p.skipWs();
    const v = try p.value(0);
    p.skipWs();
    if (p.i != p.s.len) return error.UnexpectedChar;
    return v;
}

/// Scratch-mode parse: strings, keys and float spellings are slices into
/// `text` instead of arena copies. Safe exactly as long as every reader
/// (matcher, serializer, deepCopy) runs before the line buffer is reset —
/// which is how exec drives it. Cuts the per-record alloc count from
/// ~18 to ~1 (the member/val lists), and the string work from
/// byte-by-byte buf appends to one span slice.
pub fn parseScratch(arena: *Arena, text: []const u8) ParseError!Val {
    var p = P{ .arena = arena, .s = text, .i = 0, .alias = true };
    p.skipWs();
    const v = try p.value(0);
    p.skipWs();
    if (p.i != p.s.len) return error.UnexpectedChar;
    return v;
}

/// Alloc-free structural validation with byte-identical acceptance to
/// `parse` (same grammar, same depth cap, same trailing-junk rule) — the
/// `count {}` fast path: no tree, no arena traffic, just the walk.
pub fn validate(text: []const u8) bool {
    var w = W{ .s = text, .i = 0 };
    w.skipWs();
    if (!w.value(0)) return false;
    w.skipWs();
    return w.i == w.s.len;
}

const P = struct {
    arena: *Arena,
    s: []const u8,
    i: usize,
    alias: bool = false,

    fn skipWs(self: *P) void {
        while (self.i < self.s.len) : (self.i += 1) {
            const c = self.s[self.i];
            if (c != ' ' and c != '\t' and c != '\n' and c != '\r') return;
        }
    }

    fn peek(self: *P) ?u8 {
        if (self.i >= self.s.len) return null;
        return self.s[self.i];
    }

    fn value(self: *P, depth: usize) ParseError!Val {
        if (depth > MAX_DEPTH) return error.DepthExceeded;
        const c = self.peek() orelse return error.UnexpectedEnd;
        switch (c) {
            '{' => return self.object(depth),
            '[' => return self.array(depth),
            '"' => return .{ .str = try self.string() },
            't' => return self.keyword("true", .{ .boolean = true }),
            'f' => return self.keyword("false", .{ .boolean = false }),
            'n' => return self.keyword("null", .{ .null = {} }),
            '-', '0'...'9' => return self.number(),
            else => return error.UnexpectedChar,
        }
    }

    fn keyword(self: *P, kw: []const u8, v: Val) ParseError!Val {
        if (self.i + kw.len > self.s.len) return error.UnexpectedEnd;
        if (!stdEql(self.s[self.i..][0..kw.len], kw)) return error.UnexpectedChar;
        self.i += kw.len;
        return v;
    }

    fn object(self: *P, depth: usize) ParseError!Val {
        self.i += 1; // '{'
        var list = MemberList.init(self.arena);
        self.skipWs();
        if (self.peek() == '}') {
            self.i += 1;
            return .{ .obj = list.slice() };
        }
        while (true) {
            self.skipWs();
            if (self.peek() != '"') return error.UnexpectedChar;
            const key = try self.string();
            self.skipWs();
            if (self.peek() != ':') return error.UnexpectedChar;
            self.i += 1;
            self.skipWs();
            const v = try self.value(depth + 1);
            try list.push(.{ .key = key, .val = v });
            self.skipWs();
            const n = self.peek() orelse return error.UnexpectedEnd;
            if (n == ',') {
                self.i += 1;
                continue;
            } else if (n == '}') {
                self.i += 1;
                return .{ .obj = list.slice() };
            } else return error.UnexpectedChar;
        }
    }

    fn array(self: *P, depth: usize) ParseError!Val {
        self.i += 1; // '['
        var list = ValList.init(self.arena);
        self.skipWs();
        if (self.peek() == ']') {
            self.i += 1;
            return .{ .arr = list.slice() };
        }
        while (true) {
            self.skipWs();
            const v = try self.value(depth + 1);
            try list.push(v);
            self.skipWs();
            const n = self.peek() orelse return error.UnexpectedEnd;
            if (n == ',') {
                self.i += 1;
                continue;
            } else if (n == ']') {
                self.i += 1;
                return .{ .arr = list.slice() };
            } else return error.UnexpectedChar;
        }
    }

    fn string(self: *P) ParseError![]const u8 {
        self.i += 1; // opening quote
        const start = self.i;
        // Fast path: scan for the closing quote or an escape. No escapes
        // means one span slice (alias) or one dupe — not a byte-by-byte
        // buf append per character.
        while (self.i < self.s.len) {
            const c = self.s[self.i];
            if (c == '"') {
                const span = self.s[start..self.i];
                self.i += 1;
                if (self.alias) return span;
                return try self.arena.dupe(span);
            }
            if (c == '\\') break;
            self.i += 1;
        }
        if (self.i >= self.s.len) return error.UnexpectedEnd;
        // Escaped (or unterminated): materialize via the buf path.
        return self.stringSlow(start);
    }

    fn stringSlow(self: *P, start: usize) ParseError![]const u8 {
        self.i = start;
        var out = Arena.Buf{};
        while (true) {
            if (self.i >= self.s.len) return error.UnexpectedEnd;
            const c = self.s[self.i];
            if (c == '"') {
                self.i += 1;
                const bytes = out.slice();
                const dup = try self.arena.dupe(bytes);
                return dup;
            }
            if (c == '\\') {
                self.i += 1;
                if (self.i >= self.s.len) return error.UnexpectedEnd;
                const e = self.s[self.i];
                self.i += 1;
                switch (e) {
                    '"' => try out.appendByte(self.arena, '"'),
                    '\\' => try out.appendByte(self.arena, '\\'),
                    '/' => try out.appendByte(self.arena, '/'),
                    'b' => try out.appendByte(self.arena, 0x08),
                    'f' => try out.appendByte(self.arena, 0x0c),
                    'n' => try out.appendByte(self.arena, '\n'),
                    'r' => try out.appendByte(self.arena, '\r'),
                    't' => try out.appendByte(self.arena, '\t'),
                    'u' => {
                        const cp = try self.hex4();
                        var code: u21 = @intCast(cp);
                        if (cp >= 0xD800 and cp <= 0xDBFF) {
                            // surrogate pair
                            if (self.i + 1 < self.s.len and self.s[self.i] == '\\' and self.s[self.i + 1] == 'u') {
                                self.i += 2;
                                const lo = try self.hex4();
                                if (lo < 0xDC00 or lo > 0xDFFF) return error.InvalidEscape;
                                code = 0x10000 + (@as(u21, @intCast(cp - 0xD800)) << 10) + @as(u21, @intCast(lo - 0xDC00));
                            } else return error.InvalidEscape;
                        } else if (cp >= 0xDC00 and cp <= 0xDFFF) return error.InvalidEscape;
                        var utf8: [4]u8 = undefined;
                        const n = utf8Encode(code, &utf8);
                        try out.append(self.arena, utf8[0..n]);
                    },
                    else => return error.InvalidEscape,
                }
                continue;
            }
            try out.appendByte(self.arena, c);
            self.i += 1;
        }
    }

    fn hex4(self: *P) ParseError!u32 {
        if (self.i + 4 > self.s.len) return error.UnexpectedEnd;
        var v: u32 = 0;
        for (0..4) |_| {
            const c = self.s[self.i];
            self.i += 1;
            const d: u32 = switch (c) {
                '0'...'9' => c - '0',
                'a'...'f' => c - 'a' + 10,
                'A'...'F' => c - 'A' + 10,
                else => return error.InvalidEscape,
            };
            v = (v << 4) | d;
        }
        return v;
    }

    fn number(self: *P) ParseError!Val {
        const start = self.i;
        if (self.peek() == '-') self.i += 1;
        var is_float = false;
        var mant: u64 = 0;
        var mant_digits: u32 = 0;
        var dec_exp: i32 = 0;
        var neg = false;
        if (self.s[start] == '-') neg = true;

        // integer part
        var any = false;
        while (self.i < self.s.len and isDigit(self.s[self.i])) {
            any = true;
            const d: u64 = self.s[self.i] - '0';
            if (mant_digits < 19) {
                mant = mant * 10 + d;
                mant_digits += 1;
            } else dec_exp += 1;
            self.i += 1;
        }
        if (!any) return error.InvalidNumber;

        if (self.i < self.s.len and self.s[self.i] == '.') {
            is_float = true;
            self.i += 1;
            any = false;
            while (self.i < self.s.len and isDigit(self.s[self.i])) {
                any = true;
                const d: u64 = self.s[self.i] - '0';
                if (mant_digits < 19) {
                    mant = mant * 10 + d;
                    mant_digits += 1;
                    dec_exp -= 1;
                }
                self.i += 1;
            }
            if (!any) return error.InvalidNumber;
        }
        if (self.i < self.s.len and (self.s[self.i] == 'e' or self.s[self.i] == 'E')) {
            is_float = true;
            self.i += 1;
            var eneg = false;
            if (self.i < self.s.len and (self.s[self.i] == '+' or self.s[self.i] == '-')) {
                eneg = self.s[self.i] == '-';
                self.i += 1;
            }
            var any_e = false;
            var ev: i32 = 0;
            while (self.i < self.s.len and isDigit(self.s[self.i])) {
                any_e = true;
                if (ev < 100000) ev = ev * 10 + (self.s[self.i] - '0');
                self.i += 1;
            }
            if (!any_e) return error.InvalidNumber;
            dec_exp += if (eneg) -ev else ev;
        }

        const span = self.s[start..self.i];
        if (!is_float) {
            // exact integer path — the source span is never stored, so
            // never copied.
            var acc: i64 = 0;
            var k: usize = if (neg) 1 else 0;
            var overflow = false;
            while (k < span.len) : (k += 1) {
                const d: i64 = span[k] - '0';
                const I64_MAX: i64 = 0x7FFF_FFFF_FFFF_FFFF;
                if (acc > @divFloor(I64_MAX - d, 10)) {
                    overflow = true;
                    break;
                }
                acc = acc * 10 + d;
            }
            if (!overflow) return .{ .int = if (neg) -acc else acc };
            // fall through to float for i64-overflowing integers
        }
        var v: f64 = @floatFromInt(mant);
        var e = dec_exp;
        while (e > 0) {
            v *= 10.0;
            e -= 1;
        }
        while (e < 0) {
            v /= 10.0;
            e += 1;
        }
        if (neg) v = -v;
        // Float output reprints `raw` verbatim and the line buffer is
        // reused: copy it, unless scratch mode may alias into the line
        // (deepCopy re-copies on the way into the persistent arena).
        const raw = if (self.alias) span else try self.arena.dupe(span);
        return .{ .float = .{ .v = v, .raw = raw } };
    }
};

fn isDigit(c: u8) bool {
    return c >= '0' and c <= '9';
}

fn stdEql(a: []const u8, b: []const u8) bool {
    if (a.len != b.len) return false;
    for (a, b) |x, y| {
        if (x != y) return false;
    }
    return true;
}

fn utf8Encode(cp: u21, out: *[4]u8) usize {
    if (cp < 0x80) {
        out[0] = @intCast(cp);
        return 1;
    } else if (cp < 0x800) {
        out[0] = @intCast(0xC0 | (cp >> 6));
        out[1] = @intCast(0x80 | (cp & 0x3F));
        return 2;
    } else if (cp < 0x10000) {
        out[0] = @intCast(0xE0 | (cp >> 12));
        out[1] = @intCast(0x80 | ((cp >> 6) & 0x3F));
        out[2] = @intCast(0x80 | (cp & 0x3F));
        return 3;
    } else {
        out[0] = @intCast(0xF0 | (cp >> 18));
        out[1] = @intCast(0x80 | ((cp >> 12) & 0x3F));
        out[2] = @intCast(0x80 | ((cp >> 6) & 0x3F));
        out[3] = @intCast(0x80 | (cp & 0x3F));
        return 4;
    }
}

// ---------------------------------------------------------------- lists

const ValList = struct {
    items: []Val = &.{},
    len: usize = 0,
    arena: *Arena,

    fn init(arena: *Arena) ValList {
        return .{ .arena = arena };
    }

    fn push(self: *ValList, v: Val) !void {
        if (self.len == self.items.len) {
            const newcap = @max(self.items.len * 2, 8);
            const grown = try self.arena.alloc(newcap * @sizeOf(Val));
            const grown_vals: []Val = @alignCast(@ptrCast(grown));
            if (self.len > 0) @memcpy(grown_vals[0..self.len], self.items[0..self.len]);
            self.items = grown_vals;
        }
        self.items[self.len] = v;
        self.len += 1;
    }

    fn slice(self: *ValList) []Val {
        return self.items[0..self.len];
    }
};

const MemberList = struct {
    items: []Member = &.{},
    len: usize = 0,
    arena: *Arena,

    fn init(arena: *Arena) MemberList {
        return .{ .arena = arena };
    }

    fn push(self: *MemberList, m: Member) !void {
        if (self.len == self.items.len) {
            const newcap = @max(self.items.len * 2, 8);
            const grown = try self.arena.alloc(newcap * @sizeOf(Member));
            const grown_ms: []Member = @alignCast(@ptrCast(grown));
            if (self.len > 0) @memcpy(grown_ms[0..self.len], self.items[0..self.len]);
            self.items = grown_ms;
        }
        self.items[self.len] = m;
        self.len += 1;
    }

    fn slice(self: *MemberList) []Member {
        return self.items[0..self.len];
    }
};

// ------------------------------------------------------------ stringify

pub fn writeVal(out: *Arena.Buf, arena: *Arena, v: Val) !void {
    switch (v) {
        .null => try out.append(arena, "null"),
        .boolean => |b| try out.append(arena, if (b) "true" else "false"),
        .int => |i| try out.appendInt(arena, i),
        .float => |f| try out.append(arena, f.raw),
        .str => |s| try writeString(out, arena, s),
        .arr => |items| {
            try out.appendByte(arena, '[');
            for (items, 0..) |item, idx| {
                if (idx != 0) try out.appendByte(arena, ',');
                try writeVal(out, arena, item);
            }
            try out.appendByte(arena, ']');
        },
        .obj => |members| {
            try out.appendByte(arena, '{');
            for (members, 0..) |m, idx| {
                if (idx != 0) try out.appendByte(arena, ',');
                try writeString(out, arena, m.key);
                try out.appendByte(arena, ':');
                try writeVal(out, arena, m.val);
            }
            try out.appendByte(arena, '}');
        },
    }
}

pub fn writeString(out: *Arena.Buf, arena: *Arena, s: []const u8) !void {
    try out.appendByte(arena, '"');
    for (s) |c| {
        switch (c) {
            '"' => try out.append(arena, "\\\""),
            '\\' => try out.append(arena, "\\\\"),
            0x08 => try out.append(arena, "\\b"),
            0x0c => try out.append(arena, "\\f"),
            '\n' => try out.append(arena, "\\n"),
            '\r' => try out.append(arena, "\\r"),
            '\t' => try out.append(arena, "\\t"),
            else => {
                if (c < 0x20) {
                    const hex = "0123456789abcdef";
                    try out.append(arena, "\\u00");
                    try out.appendByte(arena, hex[c >> 4]);
                    try out.appendByte(arena, hex[c & 0xF]);
                } else {
                    try out.appendByte(arena, c);
                }
            },
        }
    }
    try out.appendByte(arena, '"');
}


/// Mechanical mirror of `P`'s grammar: every accept/reject decision is the
/// same expression with the Val construction removed. Kept side by side
/// with `parse` on purpose — the smoke suite pins their acceptance to each
/// other on malformed inputs.
const W = struct {
    s: []const u8,
    i: usize,

    fn skipWs(self: *W) void {
        while (self.i < self.s.len) : (self.i += 1) {
            const c = self.s[self.i];
            if (c != ' ' and c != '\t' and c != '\n' and c != '\r') return;
        }
    }

    fn peek(self: *W) ?u8 {
        if (self.i >= self.s.len) return null;
        return self.s[self.i];
    }

    fn value(self: *W, depth: usize) bool {
        if (depth > MAX_DEPTH) return false;
        const c = self.peek() orelse return false;
        switch (c) {
            '{' => return self.object(depth),
            '[' => return self.array(depth),
            '"' => return self.string(),
            't' => return self.keyword("true"),
            'f' => return self.keyword("false"),
            'n' => return self.keyword("null"),
            '-', '0'...'9' => return self.number(),
            else => return false,
        }
    }

    fn keyword(self: *W, kw: []const u8) bool {
        if (self.i + kw.len > self.s.len) return false;
        if (!stdEql(self.s[self.i..][0..kw.len], kw)) return false;
        self.i += kw.len;
        return true;
    }

    fn object(self: *W, depth: usize) bool {
        self.i += 1; // '{'
        self.skipWs();
        if (self.peek() == '}') {
            self.i += 1;
            return true;
        }
        while (true) {
            self.skipWs();
            if (self.peek() != '"') return false;
            if (!self.string()) return false;
            self.skipWs();
            if (self.peek() != ':') return false;
            self.i += 1;
            self.skipWs();
            if (!self.value(depth + 1)) return false;
            self.skipWs();
            const n = self.peek() orelse return false;
            if (n == ',') {
                self.i += 1;
                continue;
            } else if (n == '}') {
                self.i += 1;
                return true;
            } else return false;
        }
    }

    fn array(self: *W, depth: usize) bool {
        self.i += 1; // '['
        self.skipWs();
        if (self.peek() == ']') {
            self.i += 1;
            return true;
        }
        while (true) {
            self.skipWs();
            if (!self.value(depth + 1)) return false;
            self.skipWs();
            const n = self.peek() orelse return false;
            if (n == ',') {
                self.i += 1;
                continue;
            } else if (n == ']') {
                self.i += 1;
                return true;
            } else return false;
        }
    }

    fn string(self: *W) bool {
        self.i += 1; // opening quote
        while (self.i < self.s.len) {
            const c = self.s[self.i];
            if (c == '"') {
                self.i += 1;
                return true;
            }
            if (c == '\\') {
                self.i += 1;
                if (self.i >= self.s.len) return false;
                const e = self.s[self.i];
                self.i += 1;
                switch (e) {
                    '"', '\\', '/', 'b', 'f', 'n', 'r', 't' => {},
                    'u' => {
                        const cp = self.hex4() orelse return false;
                        if (cp >= 0xD800 and cp <= 0xDBFF) {
                            if (self.i + 1 < self.s.len and self.s[self.i] == '\\' and self.s[self.i + 1] == 'u') {
                                self.i += 2;
                                const lo = self.hex4() orelse return false;
                                if (lo < 0xDC00 or lo > 0xDFFF) return false;
                            } else return false;
                        } else if (cp >= 0xDC00 and cp <= 0xDFFF) return false;
                    },
                    else => return false,
                }
                continue;
            }
            self.i += 1;
        }
        return false; // unterminated
    }

    fn hex4(self: *W) ?u32 {
        if (self.i + 4 > self.s.len) return null;
        var v: u32 = 0;
        for (0..4) |_| {
            const c = self.s[self.i];
            self.i += 1;
            const d: u32 = switch (c) {
                '0'...'9' => c - '0',
                'a'...'f' => c - 'a' + 10,
                'A'...'F' => c - 'A' + 10,
                else => return null,
            };
            v = (v << 4) | d;
        }
        return v;
    }

    fn number(self: *W) bool {
        if (self.peek() == '-') self.i += 1;
        var any = false;
        while (self.i < self.s.len and isDigit(self.s[self.i])) {
            any = true;
            self.i += 1;
        }
        if (!any) return false;
        if (self.i < self.s.len and self.s[self.i] == '.') {
            self.i += 1;
            any = false;
            while (self.i < self.s.len and isDigit(self.s[self.i])) {
                any = true;
                self.i += 1;
            }
            if (!any) return false;
        }
        if (self.i < self.s.len and (self.s[self.i] == 'e' or self.s[self.i] == 'E')) {
            self.i += 1;
            if (self.i < self.s.len and (self.s[self.i] == '+' or self.s[self.i] == '-')) self.i += 1;
            var any_e = false;
            while (self.i < self.s.len and isDigit(self.s[self.i])) {
                any_e = true;
                self.i += 1;
            }
            if (!any_e) return false;
        }
        return true;
    }
};
