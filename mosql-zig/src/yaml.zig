// YAML subset — reader + writer (extension format, BATTLE.md
// checkpoint #8; mosql-file has no YAML support at all).
//
// Supported (a pragmatic YAML 1.2 core subset):
//   block mappings and sequences (arbitrary consistent indentation),
//   flow collections ([...] / {...}, single line), plain / single- /
//   double-quoted scalars, '|' and '>' block scalars with clip/strip/
//   keep chomping, full-line and trailing comments, `---` document
//   start, core-schema types (null/bool/int/float; `.inf`/`.nan`
//   decode to null — the JSON data model has no infinities).
//
// Rejected with a clear message (never silently): anchors/aliases
// (`&a` / `*a`), tags (`!!...`), merge keys (`<<`), complex keys
// (`? ...`), multiple documents, multi-line flow collections.
const json = @import("json.zig");
const Arena = @import("mem.zig").Arena;

pub const EncodeError = error{OutOfMemory};
pub const DecodeError = error{ BadYaml, OutOfMemory };

pub var derr_line: usize = 0;
pub var derr_msg: []const u8 = "";

fn allocSlice(arena: *Arena, comptime T: type, n: usize) ![]T {
    if (n == 0) return &.{};
    const bytes = try arena.alloc(n * @sizeOf(T));
    return @alignCast(@ptrCast(bytes));
}

fn bad(line: usize, msg: []const u8) DecodeError {
    derr_line = line;
    derr_msg = msg;
    return error.BadYaml;
}

fn eql(a: []const u8, b: []const u8) bool {
    if (a.len != b.len) return false;
    for (a, b) |x, y| {
        if (x != y) return false;
    }
    return true;
}

fn trim(s: []const u8) []const u8 {
    var a: usize = 0;
    while (a < s.len and (s[a] == ' ' or s[a] == '\t')) a += 1;
    var b = s.len;
    while (b > a and (s[b - 1] == ' ' or s[b - 1] == '\t')) b -= 1;
    return s[a..b];
}

// ---------------------------------------------------------------------------
// Reader
// ---------------------------------------------------------------------------

const Line = struct {
    s: []const u8, // content after indentation, trailing comment stripped
    ind: usize, // leading space count
    orig: usize, // 1-based source line
};

const P = struct {
    arena: *Arena,
    lines: []Line,
    i: usize,

    fn peek(self: *P) ?Line {
        if (self.i < self.lines.len) return self.lines[self.i];
        return null;
    }
};

/// Strip one trailing `#` comment (quote-aware), then blank lines.
fn stripComment(row: []const u8) []const u8 {
    var in_s = false; // single quote
    var in_d = false; // double quote
    var esc = false;
    var i: usize = 0;
    while (i < row.len) : (i += 1) {
        const c = row[i];
        if (in_d) {
            if (esc) {
                esc = false;
            } else if (c == '\\') {
                esc = true;
            } else if (c == '"') {
                in_d = false;
            }
            continue;
        }
        if (in_s) {
            if (c == '\'') {
                if (i + 1 < row.len and row[i + 1] == '\'') {
                    i += 1; // escaped '' inside single quotes
                } else in_s = false;
            }
            continue;
        }
        if (c == '\'') {
            in_s = true;
            continue;
        }
        if (c == '"') {
            in_d = true;
            continue;
        }
        if (c == '#' and (i == 0 or row[i - 1] == ' ' or row[i - 1] == '\t')) {
            return row[0..i];
        }
    }
    return row;
}

fn prepare(arena: *Arena, text: []const u8) DecodeError![]Line {
    var body = text;
    if (body.len >= 3 and body[0] == 0xEF and body[1] == 0xBB and body[2] == 0xBF) body = body[3..];
    var list: []Line = &.{};
    var cap: usize = 0;
    var orig: usize = 0;
    var start: usize = 0;
    while (start <= body.len) {
        var end = start;
        while (end < body.len and body[end] != '\n') : (end += 1) {}
        orig += 1;
        var row = body[start..end];
        if (row.len > 0 and row[row.len - 1] == '\r') row = row[0 .. row.len - 1];
        row = stripComment(row);
        while (row.len > 0 and row[row.len - 1] == ' ') row = row[0 .. row.len - 1];
        if (row.len > 0) {
            var ind: usize = 0;
            while (ind < row.len and row[ind] == ' ') : (ind += 1) {}
            if (ind < row.len and row[ind] == '\t') return bad(orig, "tab in indentation");
            if (row.len == ind) {
                // spaces-only line: blank, drop
            } else {
                if (list.len == cap) {
                    const ncap = if (cap == 0) 64 else cap * 2;
                    const grown = try allocSlice(arena, Line, ncap);
                    if (list.len > 0) @memcpy(grown[0..list.len], list);
                    list = grown[0..list.len];
                    cap = ncap;
                }
                const used = list.len;
                list = list[0 .. used + 1];
                list[used] = .{ .s = row[ind..], .ind = ind, .orig = orig };
            }
        }
        if (end >= body.len) break;
        start = end + 1;
    }
    return list;
}

pub fn parse(arena: *Arena, text: []const u8) DecodeError!json.Val {
    const lines = try prepare(arena, text);
    var p = P{ .arena = arena, .lines = lines, .i = 0 };
    if (lines.len == 0) return .{ .arr = &.{} };
    // optional single document start / end markers
    if (eql(lines[0].s, "---")) p.i = 1;
    if (p.i >= lines.len) return .{ .arr = &.{} };
    const first = p.lines[p.i];
    if (first.ind != 0) return bad(first.orig, "first line must not be indented");
    if (eql(first.s, "...")) return .{ .obj = &.{} };
    var v: json.Val = undefined;
    if (isSeqLine(first.s)) {
        v = try parseSeq(&p, 0);
    } else if (findKeyColon(first.s) != null) {
        v = try parseMap(&p, 0);
    } else if (lines.len - p.i == 1) {
        v = try parseScalar(&p, first.orig, first.s);
    } else {
        return bad(first.orig, "expected a mapping or sequence");
    }
    if (p.peek()) |rest| {
        if (eql(rest.s, "...")) {
            p.i += 1;
            if (p.peek()) |r2| return bad(r2.orig, "content after document end marker");
        } else if (eql(rest.s, "---")) {
            return bad(rest.orig, "multiple YAML documents are not supported");
        } else return bad(rest.orig, "content after the document");
    }
    return v;
}

fn isSeqLine(s: []const u8) bool {
    if (s.len == 0 or s[0] != '-') return false;
    return s.len == 1 or s[1] == ' ';
}

/// First `: ` (colon+space) or trailing colon outside quotes/flow.
fn findKeyColon(s: []const u8) ?usize {
    var in_s = false;
    var in_d = false;
    var esc = false;
    var i: usize = 0;
    while (i < s.len) : (i += 1) {
        const c = s[i];
        if (in_d) {
            if (esc) esc = false else if (c == '\\') esc = true else if (c == '"') in_d = false;
            continue;
        }
        if (in_s) {
            if (c == '\'') {
                if (i + 1 < s.len and s[i + 1] == '\'') i += 1 else in_s = false;
            }
            continue;
        }
        if (c == '\'') {
            in_s = true;
            continue;
        }
        if (c == '"') {
            in_d = true;
            continue;
        }
        if (c == ':' and (i + 1 == s.len or s[i + 1] == ' ')) return i;
    }
    return null;
}

fn parseMap(p: *P, ind: usize) DecodeError!json.Val {
    var out: []json.Member = &.{};
    var cap: usize = 0;
    while (p.peek()) |l| {
        if (l.ind < ind) break;
        if (l.ind > ind) return bad(l.orig, "over-indented line");
        if (isSeqLine(l.s)) return bad(l.orig, "sequence item where a mapping key was expected");
        if (eql(l.s, "---") or eql(l.s, "...")) break;
        const ci = findKeyColon(l.s) orelse return bad(l.orig, "expected 'key: value'");
        const rawk = trim(l.s[0..ci]);
        if (rawk.len == 0) return bad(l.orig, "empty mapping key");
        if (rawk[0] == '?' and (rawk.len == 1 or rawk[1] == ' ')) return bad(l.orig, "complex keys are not supported");
        if (rawk[0] == '{' or rawk[0] == '[') return bad(l.orig, "complex keys are not supported");
        const key = try parseScalarKey(p, l.orig, rawk);
        if (eql(key, "<<")) return bad(l.orig, "merge keys are not supported");
        p.i += 1;
        const rest = trim(l.s[ci + 1 ..]);
        var val: json.Val = undefined;
        if (rest.len == 0) {
            const nxt = p.peek();
            if (nxt) |nl| {
                if (nl.ind > ind) {
                    val = try parseBlockAt(p, nl.ind);
                } else if (nl.ind == ind and isSeqLine(nl.s)) {
                    // block sequence at the mapping's own indentation
                    val = try parseSeq(p, ind);
                } else val = .{ .null = {} };
            } else val = .{ .null = {} };
        } else if (rest[0] == '|' or rest[0] == '>') {
            val = try parseBlockScalar(p, ind, rest, l.orig);
        } else {
            val = try parseScalar(p, l.orig, rest);
        }
        for (out) |m| {
            if (eql(m.key, key)) return bad(l.orig, "duplicate mapping key");
        }
        if (out.len == cap) {
            const ncap = if (cap == 0) 8 else cap * 2;
            const grown = try allocSlice(p.arena, json.Member, ncap);
            if (out.len > 0) @memcpy(grown[0..out.len], out);
            out = grown[0..out.len];
            cap = ncap;
        }
        out[out.len] = .{ .key = key, .val = val };
        out = out[0 .. out.len + 1];
    }
    return .{ .obj = out };
}

fn parseSeq(p: *P, ind: usize) DecodeError!json.Val {
    var items: []json.Val = &.{};
    var cap: usize = 0;
    while (p.peek()) |l| {
        if (l.ind < ind) break;
        if (l.ind > ind) return bad(l.orig, "over-indented line");
        if (!isSeqLine(l.s)) break;
        if (eql(l.s, "---") or eql(l.s, "...")) break;
        // content column after "- "
        var rest = l.s[1..];
        var col = l.ind + 1;
        var sp: usize = 0;
        while (sp < rest.len and rest[sp] == ' ') : (sp += 1) {}
        rest = rest[sp..];
        col += sp;
        p.i += 1;
        var val: json.Val = undefined;
        if (rest.len == 0) {
            const nxt = p.peek();
            if (nxt) |nl| {
                if (nl.ind > l.ind) {
                    val = try parseBlockAt(p, nl.ind);
                } else val = .{ .null = {} };
            } else val = .{ .null = {} };
        } else if (findKeyColon(rest) != null) {
            // compact mapping: the rest of the line is its first key —
            // step back so parseMap re-reads the rewritten line
            p.lines[p.i - 1].s = rest;
            p.lines[p.i - 1].ind = col;
            p.i -= 1;
            val = try parseMap(p, col);
        } else if (isSeqLine(rest)) {
            // compact nested sequence (same step-back)
            p.lines[p.i - 1].s = rest;
            p.lines[p.i - 1].ind = col;
            p.i -= 1;
            val = try parseSeq(p, col);
        } else if (rest[0] == '|' or rest[0] == '>') {
            val = try parseBlockScalar(p, l.ind, rest, l.orig);
        } else {
            val = try parseScalar(p, l.orig, rest);
        }
        if (items.len == cap) {
            const ncap = if (cap == 0) 8 else cap * 2;
            const grown = try allocSlice(p.arena, json.Val, ncap);
            if (items.len > 0) @memcpy(grown[0..items.len], items);
            items = grown[0..items.len];
            cap = ncap;
        }
        items[items.len] = val;
        items = items[0 .. items.len + 1];
    }
    return .{ .arr = items };
}

/// Parse a nested block (mapping or sequence) starting at `ind`.
fn parseBlockAt(p: *P, ind: usize) DecodeError!json.Val {
    const l = p.peek() orelse return .{ .null = {} };
    if (isSeqLine(l.s)) return parseSeq(p, ind);
    return parseMap(p, ind);
}

/// `|` / `>` block scalar with `+`/`-`/none chomping.
fn parseBlockScalar(p: *P, key_ind: usize, header: []const u8, line_no: usize) DecodeError!json.Val {
    const style = header[0]; // '|' or '>'
    var chomp: u8 = 'c'; // 'c'lip (default), '-' strip, '+' keep
    if (header.len > 1) {
        if (header[1] == '-') chomp = '-' else if (header[1] == '+') chomp = '+' else return bad(line_no, "malformed block scalar header");
        if (header.len > 2) return bad(line_no, "malformed block scalar header");
    }
    // collect following lines more indented than the key
    var content_ind: usize = 0;
    var have_ind = false;
    var rows: [][]const u8 = &.{};
    var cap: usize = 0;
    while (p.peek()) |l| {
        if (l.ind <= key_ind) break;
        if (!have_ind) {
            content_ind = l.ind;
            have_ind = true;
        } else if (l.ind < content_ind) return bad(l.orig, "block scalar line under-indented");
        // stored s begins at absolute col l.ind; slice from content_ind on
        const off = content_ind - l.ind;
        const piece = if (off <= l.s.len) l.s[off..] else "";
        if (rows.len == cap) {
            const ncap = if (cap == 0) 8 else cap * 2;
            const grown = try allocSlice(p.arena, []const u8, ncap);
            if (rows.len > 0) @memcpy(grown[0..rows.len], rows);
            rows = grown[0..rows.len];
            cap = ncap;
        }
        rows[rows.len] = piece;
        rows = rows[0 .. rows.len + 1];
        p.i += 1;
    }
    if (!have_ind) return .{ .str = if (chomp == '-') "" else "\n" };
    // join per style
    var out = Arena.Buf{};
    if (style == '|') {
        for (rows, 0..) |r, i| {
            try out.append(p.arena, r);
            if (i + 1 < rows.len) try out.appendByte(p.arena, '\n');
        }
    } else {
        // folded: join non-empty consecutive lines with a space
        var first = true;
        for (rows) |r| {
            if (r.len == 0) {
                try out.append(p.arena, "\n");
                first = true;
                continue;
            }
            if (!first) try out.appendByte(p.arena, ' ');
            try out.append(p.arena, r);
            first = false;
        }
    }
    var text = out.slice();
    if (chomp == '-') {
        while (text.len > 0 and text[text.len - 1] == '\n') text = text[0 .. text.len - 1];
    } else if (text.len == 0 or text[text.len - 1] != '\n') {
        // clip: exactly one trailing newline; keep ('+') of an empty-grown
        // block lands here too (documented simplification for '+')
        try out.appendByte(p.arena, '\n');
        text = out.slice();
    }
    return .{ .str = text };
}

/// Key token: quoted (unescaped) or plain.
fn parseScalarKey(p: *P, line: usize, raw: []const u8) DecodeError![]const u8 {
    if (raw[0] == '"') return unquote(p, line, raw);
    if (raw[0] == '\'') return unquoteSingle(p, line, raw);
    if (raw[0] == '&' or raw[0] == '*') return bad(line, "anchors/aliases are not supported");
    if (raw[0] == '!') return bad(line, "tags are not supported");
    return raw;
}

fn parseScalar(p: *P, line: usize, raw: []const u8) DecodeError!json.Val {
    const s = raw; // already trimmed by callers
    if (s.len == 0) return .{ .null = {} };
    if (s[0] == '&') return bad(line, "anchors/aliases are not supported");
    if (s[0] == '*') return bad(line, "anchors/aliases are not supported");
    if (s[0] == '!') return bad(line, "tags are not supported");
    if (s[0] == '"') {
        const str = try unquote(p, line, s);
        return .{ .str = str };
    }
    if (s[0] == '\'') {
        const str = try unquoteSingle(p, line, s);
        return .{ .str = str };
    }
    if (s[0] == '[' or s[0] == '{') {
        var i: usize = 0;
        return try parseFlow(p, line, s, &i);
    }
    if (s[0] == '?' and (s.len == 1 or s[1] == ' ')) return bad(line, "complex keys are not supported");
    return resolvePlain(p, line, s);
}

/// Core-schema resolution for plain scalars (YAML 1.2 core + mosql notes).
fn resolvePlain(p: *P, line: usize, s: []const u8) DecodeError!json.Val {
    if (eql(s, "") or eql(s, "null") or eql(s, "Null") or eql(s, "NULL") or eql(s, "~")) return .{ .null = {} };
    if (eql(s, "true") or eql(s, "True") or eql(s, "TRUE")) return .{ .boolean = true };
    if (eql(s, "false") or eql(s, "False") or eql(s, "FALSE")) return .{ .boolean = false };
    if (eql(s, ".inf") or eql(s, ".Inf") or eql(s, ".INF") or eql(s, "+.inf") or eql(s, "-.inf") or eql(s, ".nan") or eql(s, ".NaN") or eql(s, ".NAN")) {
        return .{ .null = {} }; // JSON data model: no infinities (documented)
    }
    // hex / octal ints
    if (s.len > 2 and s[0] == '0' and (s[1] == 'x' or s[1] == 'X')) {
        var v: i64 = 0;
        for (s[2..]) |c| {
            const d: i64 = switch (c) {
                '0'...'9' => c - '0',
                'a'...'f' => c - 'a' + 10,
                'A'...'F' => c - 'A' + 10,
                else => return .{ .str = s },
            };
            v = v * 16 + d;
        }
        return .{ .int = v };
    }
    if (s.len > 2 and s[0] == '0' and (s[1] == 'o' or s[1] == 'O')) {
        var v: i64 = 0;
        for (s[2..]) |c| {
            if (c < '0' or c > '7') return .{ .str = s };
            v = v * 8 + (c - '0');
        }
        return .{ .int = v };
    }
    // JSON-number grammar (fast path, keeps raw for round-trip)
    if (json.isNumToken(s)) return json.numToken(p.arena, s) catch return bad(line, "invalid number");
    // YAML decimal int (leading zeros allowed, e.g. `05`)
    if (isDecInt(s)) {
        const v = decIntToI64(s) orelse {
            // i64 overflow -> float approximation via json token
            return json.numToken(p.arena, s) catch return .{ .str = s };
        };
        return .{ .int = v };
    }
    // YAML float with a decimal point and/or exponent (e.g. `.5`, `1.`, `1e5`)
    if (isYamlFloat(s)) {
        const v = yamlFloatToF64(s) orelse return .{ .str = s };
        return .{ .float = .{ .v = v, .raw = s } };
    }
    return .{ .str = s };
}

fn isDecInt(s: []const u8) bool {
    var i: usize = 0;
    if (i < s.len and (s[i] == '+' or s[i] == '-')) i += 1;
    if (i >= s.len) return false;
    while (i < s.len) : (i += 1) {
        if (s[i] < '0' or s[i] > '9') return false;
    }
    return true;
}

fn decIntToI64(s: []const u8) ?i64 {
    var i: usize = 0;
    var neg = false;
    if (i < s.len and (s[i] == '+' or s[i] == '-')) {
        neg = s[i] == '-';
        i += 1;
    }
    var v: i64 = 0;
    while (i < s.len) : (i += 1) {
        const d: i64 = s[i] - '0';
        if (v > @divTrunc(std_max_i64 - d, 10)) return null;
        v = v * 10 + d;
    }
    return if (neg) -v else v;
}

const std_max_i64: i64 = 9223372036854775807;

fn isYamlFloat(s: []const u8) bool {
    var i: usize = 0;
    if (i < s.len and (s[i] == '+' or s[i] == '-')) i += 1;
    var int_digits: usize = 0;
    while (i < s.len and s[i] >= '0' and s[i] <= '9') : (i += 1) int_digits += 1;
    var frac_digits: usize = 0;
    var has_dot = false;
    if (i < s.len and s[i] == '.') {
        has_dot = true;
        i += 1;
        while (i < s.len and s[i] >= '0' and s[i] <= '9') : (i += 1) frac_digits += 1;
    }
    if (int_digits == 0 and frac_digits == 0) return false;
    var has_exp = false;
    if (i < s.len and (s[i] == 'e' or s[i] == 'E')) {
        has_exp = true;
        i += 1;
        if (i < s.len and (s[i] == '+' or s[i] == '-')) i += 1;
        var ed: usize = 0;
        while (i < s.len and s[i] >= '0' and s[i] <= '9') : (i += 1) ed += 1;
        if (ed == 0) return false;
    }
    if (i != s.len) return false;
    // require a dot or an exponent (so `123` stays an int, `1_000` a string)
    return has_dot or has_exp;
}

fn yamlFloatToF64(s: []const u8) ?f64 {
    // Reuse the JSON token parser when the spelling fits JSON; otherwise
    // hand-roll the leading-dot / trailing-dot forms.
    if (json.isNumToken(s)) {
        // handled by caller via numToken; here we only get non-JSON forms
    }
    var i: usize = 0;
    var neg = false;
    if (i < s.len and (s[i] == '+' or s[i] == '-')) {
        neg = s[i] == '-';
        i += 1;
    }
    var mant: u64 = 0;
    var digits: u32 = 0;
    var dec_exp: i32 = 0;
    var any = false;
    while (i < s.len and s[i] >= '0' and s[i] <= '9') : (i += 1) {
        any = true;
        if (digits < 19) {
            mant = mant * 10 + (s[i] - '0');
            digits += 1;
        }
    }
    if (i < s.len and s[i] == '.') {
        i += 1;
        while (i < s.len and s[i] >= '0' and s[i] <= '9') : (i += 1) {
            any = true;
            if (digits < 19) {
                mant = mant * 10 + (s[i] - '0');
                digits += 1;
                dec_exp -= 1;
            }
        }
    }
    if (!any) return null;
    if (i < s.len and (s[i] == 'e' or s[i] == 'E')) {
        i += 1;
        var eneg = false;
        if (i < s.len and (s[i] == '+' or s[i] == '-')) {
            eneg = s[i] == '-';
            i += 1;
        }
        var e: i32 = 0;
        var ed = false;
        while (i < s.len and s[i] >= '0' and s[i] <= '9') : (i += 1) {
            ed = true;
            if (e < 100000) e = e * 10 + (s[i] - '0');
        }
        if (!ed) return null;
        dec_exp += if (eneg) -e else e;
    }
    if (i != s.len) return null;
    var v: f64 = @floatFromInt(mant);
    var e2 = dec_exp;
    while (e2 > 0) {
        v *= 10.0;
        e2 -= 1;
    }
    while (e2 < 0) {
        v /= 10.0;
        e2 += 1;
    }
    if (neg) v = -v;
    return v;
}

fn unquote(p: *P, line: usize, tok: []const u8) DecodeError![]const u8 {
    if (tok.len < 2 or tok[0] != '"') return bad(line, "expected double-quoted scalar");
    var out: []u8 = &.{};
    var cap: usize = 0;
    var i: usize = 1;
    while (i < tok.len) {
        const c = tok[i];
        if (c == '"') {
            if (i != tok.len - 1) return bad(line, "content after closing quote");
            return out;
        }
        var chunk: [4]u8 = undefined;
        var n: usize = 1;
        if (c == '\\') {
            i += 1;
            if (i >= tok.len) return bad(line, "unterminated escape");
            const e = tok[i];
            switch (e) {
                '\\' => chunk[0] = '\\',
                '"' => chunk[0] = '"',
                'n' => chunk[0] = '\n',
                'r' => chunk[0] = '\r',
                't' => chunk[0] = '\t',
                '0' => chunk[0] = 0,
                '/' => chunk[0] = '/',
                'u' => {
                    if (i + 4 >= tok.len) return bad(line, "truncated \\u escape");
                    var cp: u32 = 0;
                    var k: usize = 0;
                    while (k < 4) : (k += 1) {
                        const h = tok[i + 1 + k];
                        const dv: u32 = switch (h) {
                            '0'...'9' => h - '0',
                            'a'...'f' => h - 'a' + 10,
                            'A'...'F' => h - 'A' + 10,
                            else => return bad(line, "invalid \\u escape"),
                        };
                        cp = (cp << 4) | dv;
                    }
                    i += 4;
                    // YAML double-quoted allows surrogate PAIRS; lone -> FFFFD
                    if (cp >= 0xD800 and cp <= 0xDBFF) {
                        // look for a paired \uDC00-\uDFFF
                        if (i + 6 < tok.len and tok[i + 1] == '\\' and tok[i + 2] == 'u') {
                            var lo: u32 = 0;
                            var k2: usize = 0;
                            var ok = true;
                            while (k2 < 4) : (k2 += 1) {
                                const h = tok[i + 3 + k2];
                                const dv: u32 = switch (h) {
                                    '0'...'9' => h - '0',
                                    'a'...'f' => h - 'a' + 10,
                                    'A'...'F' => h - 'A' + 10,
                                    else => {
                                        ok = false;
                                        break;
                                    },
                                };
                                lo = (lo << 4) | dv;
                            }
                            if (ok and lo >= 0xDC00 and lo <= 0xDFFF) {
                                cp = 0x10000 + ((cp - 0xD800) << 10) + (lo - 0xDC00);
                                i += 6;
                            } else cp = 0xFFFD;
                        } else cp = 0xFFFD;
                    } else if (cp >= 0xDC00 and cp <= 0xDFFF) cp = 0xFFFD;
                    if (cp < 0x80) {
                        n = 1;
                        chunk[0] = @intCast(cp);
                    } else if (cp < 0x800) {
                        n = 2;
                        chunk[0] = @intCast(0xC0 | (cp >> 6));
                        chunk[1] = @intCast(0x80 | (cp & 0x3F));
                    } else if (cp < 0x10000) {
                        n = 3;
                        chunk[0] = @intCast(0xE0 | (cp >> 12));
                        chunk[1] = @intCast(0x80 | ((cp >> 6) & 0x3F));
                        chunk[2] = @intCast(0x80 | (cp & 0x3F));
                    } else {
                        n = 4;
                        chunk[0] = @intCast(0xF0 | (cp >> 18));
                        chunk[1] = @intCast(0x80 | ((cp >> 12) & 0x3F));
                        chunk[2] = @intCast(0x80 | ((cp >> 6) & 0x3F));
                        chunk[3] = @intCast(0x80 | (cp & 0x3F));
                    }
                },
                else => return bad(line, "unsupported escape in double-quoted scalar"),
            }
        } else {
            chunk[0] = c;
        }
        if (out.len + n > cap) {
            const ncap = if (cap == 0) 16 else @max(cap * 2, out.len + n);
            const grown = try allocSlice(p.arena, u8, ncap);
            if (out.len > 0) @memcpy(grown[0..out.len], out);
            out = grown[0..out.len];
            cap = ncap;
        }
        @memcpy(out[out.len..][0..n], chunk[0..n]);
        out = out[0 .. out.len + n];
        i += 1;
    }
    return bad(line, "unterminated double-quoted scalar");
}

fn unquoteSingle(p: *P, line: usize, tok: []const u8) DecodeError![]const u8 {
    if (tok.len < 2 or tok[0] != '\'') return bad(line, "expected single-quoted scalar");
    var out: []u8 = &.{};
    var cap: usize = 0;
    var i: usize = 1;
    while (i < tok.len) {
        const c = tok[i];
        if (c == '\'') {
            if (i + 1 < tok.len and tok[i + 1] == '\'') {
                // escaped quote
            } else {
                if (i != tok.len - 1) return bad(line, "content after closing quote");
                return out;
            }
        }
        if (out.len + 1 > cap) {
            const ncap = if (cap == 0) 16 else cap * 2;
            const grown = try allocSlice(p.arena, u8, ncap);
            if (out.len > 0) @memcpy(grown[0..out.len], out);
            out = grown[0..out.len];
            cap = ncap;
        }
        out[out.len] = c;
        out = out[0 .. out.len + 1];
        i += if (c == '\'' and i + 1 < tok.len and tok[i + 1] == '\'') 2 else 1;
    }
    return bad(line, "unterminated single-quoted scalar");
}

/// Single-line flow collection: [...] or {...}.
fn parseFlow(p: *P, line: usize, s: []const u8, i: *usize) DecodeError!json.Val {
    if (i.* >= s.len) return bad(line, "unterminated flow collection");
    const open = s[i.*];
    if (open == '[') {
        i.* += 1;
        var items: []json.Val = &.{};
        var cap: usize = 0;
        skipFlowWs(s, i);
        if (i.* < s.len and s[i.*] == ']') {
            i.* += 1;
            return .{ .arr = items };
        }
        while (true) {
            skipFlowWs(s, i);
            const v = try parseFlowValue(p, line, s, i);
            if (items.len == cap) {
                const ncap = if (cap == 0) 8 else cap * 2;
                const grown = try allocSlice(p.arena, json.Val, ncap);
                if (items.len > 0) @memcpy(grown[0..items.len], items);
                items = grown[0..items.len];
                cap = ncap;
            }
            items[items.len] = v;
            items = items[0 .. items.len + 1];
            skipFlowWs(s, i);
            if (i.* >= s.len) return bad(line, "unterminated flow sequence");
            if (s[i.*] == ',') {
                i.* += 1;
                continue;
            }
            if (s[i.*] == ']') {
                i.* += 1;
                return .{ .arr = items };
            }
            return bad(line, "expected ',' or ']' in flow sequence");
        }
    } else if (open == '{') {
        i.* += 1;
        var out: []json.Member = &.{};
        var cap: usize = 0;
        skipFlowWs(s, i);
        if (i.* < s.len and s[i.*] == '}') {
            i.* += 1;
            return .{ .obj = out };
        }
        while (true) {
            skipFlowWs(s, i);
            const key = try flowToken(p, line, s, i, true);
            skipFlowWs(s, i);
            if (i.* >= s.len or s[i.*] != ':') return bad(line, "expected ':' in flow mapping");
            i.* += 1;
            skipFlowWs(s, i);
            const v = try parseFlowValue(p, line, s, i);
            for (out) |m| {
                if (eql(m.key, key)) return bad(line, "duplicate mapping key");
            }
            if (out.len == cap) {
                const ncap = if (cap == 0) 8 else cap * 2;
                const grown = try allocSlice(p.arena, json.Member, ncap);
                if (out.len > 0) @memcpy(grown[0..out.len], out);
                out = grown[0..out.len];
                cap = ncap;
            }
            out[out.len] = .{ .key = key, .val = v };
            out = out[0 .. out.len + 1];
            skipFlowWs(s, i);
            if (i.* >= s.len) return bad(line, "unterminated flow mapping");
            if (s[i.*] == ',') {
                i.* += 1;
                continue;
            }
            if (s[i.*] == '}') {
                i.* += 1;
                return .{ .obj = out };
            }
            return bad(line, "expected ',' or '}' in flow mapping");
        }
    }
    return bad(line, "expected a flow collection");
}

fn skipFlowWs(s: []const u8, i: *usize) void {
    while (i.* < s.len and (s[i.*] == ' ' or s[i.*] == '\t')) i.* += 1;
}

fn parseFlowValue(p: *P, line: usize, s: []const u8, i: *usize) DecodeError!json.Val {
    if (i.* >= s.len) return bad(line, "unexpected end of flow value");
    const c = s[i.*];
    if (c == '[' or c == '{') return parseFlow(p, line, s, i);
    if (c == '"' or c == '\'') {
        const tok = try flowToken(p, line, s, i, false);
        // flowToken already decoded? it returns the DECODED string for
        // quoted, or the raw slice for plain — re-dispatch:
        return .{ .str = tok };
    }
    // plain token up to , ] } or :
    const start = i.*;
    while (i.* < s.len and s[i.*] != ',' and s[i.*] != ']' and s[i.*] != '}' and !(s[i.*] == ':' and (i.* + 1 >= s.len or s[i.* + 1] == ' '))) i.* += 1;
    const tok = trim(s[start..i.*]);
    if (tok.len == 0) return bad(line, "empty flow value");
    // typed resolution — reuse parseScalar on a temp position
    return resolvePlain(p, line, tok);
}

/// Flow token: quoted (decoded) or plain key slice (trimmed).
fn flowToken(p: *P, line: usize, s: []const u8, i: *usize, is_key: bool) DecodeError![]const u8 {
    _ = is_key;
    if (i.* >= s.len) return bad(line, "unexpected end of flow token");
    if (s[i.*] == '"') {
        const start = i.*;
        i.* += 1;
        var esc = false;
        while (i.* < s.len) {
            const c = s[i.*];
            if (esc) {
                esc = false;
            } else if (c == '\\') {
                esc = true;
            } else if (c == '"') {
                i.* += 1;
                break;
            }
            i.* += 1;
        }
        if (i.* > s.len or s[i.* - 1] != '"' or i.* - 1 == start) return bad(line, "unterminated quoted flow token");
        return unquote(p, line, s[start..i.*]);
    }
    if (s[i.*] == '\'') {
        const start = i.*;
        i.* += 1;
        while (i.* < s.len) {
            if (s[i.*] == '\'') {
                if (i.* + 1 < s.len and s[i.* + 1] == '\'') {
                    i.* += 2;
                    continue;
                }
                i.* += 1;
                break;
            }
            i.* += 1;
        }
        if (i.* > s.len or s[i.* - 1] != '\'') return bad(line, "unterminated quoted flow token");
        return unquoteSingle(p, line, s[start..i.*]);
    }
    const start = i.*;
    while (i.* < s.len and s[i.*] != ':' and s[i.*] != ',' and s[i.*] != ']' and s[i.*] != '}') i.* += 1;
    const tok = trim(s[start..i.*]);
    if (tok.len == 0) return bad(line, "empty flow token");
    return tok;
}

// ---------------------------------------------------------------------------
// Writer
// ---------------------------------------------------------------------------

pub fn stringify(arena: *Arena, v: json.Val) EncodeError![]const u8 {
    var out = Arena.Buf{};
    switch (v) {
        .arr => |items| try writeSeq(&out, arena, items, 0),
        .obj => |members| {
            if (members.len == 0) {
                try out.append(arena, "{}");
                return out.slice();
            }
            try writeMap(&out, arena, members, 0);
        },
        else => try writeScalar(&out, arena, v),
    }
    return out.slice();
}

fn isContainer(v: json.Val) bool {
    return v == .arr or v == .obj;
}

fn writeMap(out: *Arena.Buf, arena: *Arena, members: []const json.Member, ind: usize) EncodeError!void {
    for (members, 0..) |m, i| {
        _ = i;
        try indentN(out, arena, ind);
        try writeYamlKey(out, arena, m.key);
        try out.append(arena, ":");
        try writeMapValue(out, arena, m.val, ind);
    }
}

fn writeMapValue(out: *Arena.Buf, arena: *Arena, v: json.Val, ind: usize) EncodeError!void {
    switch (v) {
        .obj => |members| {
            if (members.len == 0) {
                try out.append(arena, " {}\n");
            } else {
                try out.appendByte(arena, '\n');
                try writeMap(out, arena, members, ind + 1);
            }
        },
        .arr => |items| {
            if (items.len == 0) {
                try out.append(arena, " []\n");
            } else {
                try out.appendByte(arena, '\n');
                try writeSeq(out, arena, items, ind + 1);
            }
        },
        else => {
            try out.append(arena, " ");
            try writeScalar(out, arena, v);
            try out.appendByte(arena, '\n');
        },
    }
}

fn writeSeq(out: *Arena.Buf, arena: *Arena, items: []const json.Val, ind: usize) EncodeError!void {
    for (items) |item| {
        try indentN(out, arena, ind);
        try out.append(arena, "-");
        switch (item) {
            .obj => |members| {
                if (members.len == 0) {
                    try out.append(arena, " {}\n");
                } else {
                    try out.append(arena, " ");
                    // first key on the dash line, rest at ind+1
                    try writeKeyInline(out, arena, members, ind + 1);
                }
            },
            .arr => |sub| {
                if (sub.len == 0) {
                    try out.append(arena, " []\n");
                } else {
                    try out.append(arena, "\n");
                    try writeSeq(out, arena, sub, ind + 1);
                }
            },
            else => {
                try out.append(arena, " ");
                try writeScalar(out, arena, item);
                try out.appendByte(arena, '\n');
            },
        }
    }
}

/// Map as a list item: first entry on the dash line, continuation indented.
fn writeKeyInline(out: *Arena.Buf, arena: *Arena, members: []const json.Member, ind: usize) EncodeError!void {
    // first member inline after "- "
    const m0 = members[0];
    try writeYamlKey(out, arena, m0.key);
    try out.append(arena, ":");
    try writeMapValue(out, arena, m0.val, ind);
    if (members.len > 1) try writeMap(out, arena, members[1..], ind);
}

fn indentN(out: *Arena.Buf, arena: *Arena, n: usize) EncodeError!void {
    var i: usize = 0;
    while (i < n) : (i += 1) try out.append(arena, "  ");
}

/// YAML plain-scalar quoting rules (writer side).
fn yamlNeedsQuote(s: []const u8) bool {
    if (s.len == 0) return true;
    if (s[0] == ' ' or s[s.len - 1] == ' ' or s[0] == '\t' or s[s.len - 1] == '\t') return true;
    // would resolve to a non-string?
    if (eql(s, "null") or eql(s, "Null") or eql(s, "NULL") or eql(s, "~")) return true;
    if (eql(s, "true") or eql(s, "True") or eql(s, "TRUE")) return true;
    if (eql(s, "false") or eql(s, "False") or eql(s, "FALSE")) return true;
    if (json.isNumToken(s) or isDecInt(s) or isYamlFloat(s)) return true;
    if (eql(s, ".inf") or eql(s, ".nan") or eql(s, "-.inf")) return true;
    if (s[0] == '-' or s[0] == '?' or s[0] == ':' or s[0] == ',' or s[0] == '[' or s[0] == ']' or s[0] == '{' or s[0] == '}' or s[0] == '#' or s[0] == '&' or s[0] == '*' or s[0] == '!' or s[0] == '|' or s[0] == '>' or s[0] == '\'' or s[0] == '"' or s[0] == '%' or s[0] == '@' or s[0] == '`' or s[0] == '~') return true;
    if (s[0] == '-' and (s.len == 1 or s[1] == ' ')) return true;
    if (s.len > 1 and s[0] == '-' and s[1] == ' ') return true;
    for (s, 0..) |c, i| {
        if (c < 0x20) return true;
        if (c == ':' and (i + 1 == s.len or s[i + 1] == ' ')) return true;
        if (c == '#' and i > 0 and s[i - 1] == ' ') return true;
        if (c == '\n') return true;
    }
    return false;
}

fn writeYamlKey(out: *Arena.Buf, arena: *Arena, k: []const u8) EncodeError!void {
    if (yamlNeedsQuote(k)) try json.writeString(out, arena, k) else try out.append(arena, k);
}

fn writeScalar(out: *Arena.Buf, arena: *Arena, v: json.Val) EncodeError!void {
    switch (v) {
        .null => try out.append(arena, "null"),
        .boolean => |b| try out.append(arena, if (b) "true" else "false"),
        .int => |i| try out.appendInt(arena, i),
        .float => |f| {
            const val = f.v;
            if (val == @floor(val) and val >= -9.0e15 and val <= 9.0e15) {
                const i: i64 = @intFromFloat(val);
                try out.appendInt(arena, i);
                return;
            }
            if (f.raw.len > 0) {
                var has_dot = false;
                for (f.raw) |c| {
                    if (c == '.') {
                        has_dot = true;
                        break;
                    }
                }
                if (has_dot) {
                    var end = f.raw.len;
                    while (end > 0 and f.raw[end - 1] == '0') end -= 1;
                    if (end > 0 and f.raw[end - 1] == '.') end -= 1;
                    if (end > 0 and end < f.raw.len) {
                        try out.append(arena, f.raw[0..end]);
                        return;
                    } else if (end == 0) {
                        try out.append(arena, "0");
                        return;
                    }
                }
                try out.append(arena, f.raw);
                return;
            }
            try json.writeNumber(out, arena, val);
        },
        .str => |s| {
            if (yamlNeedsQuote(s)) try json.writeString(out, arena, s) else try out.append(arena, s);
        },
        else => try out.append(arena, "null"),
    }
}
