// TOON (toon-format/spec v4.4) — encoder + strict decoder.
// Extension format: mosql-file has no .toon support, so this is a
// documented superset (BATTLE.md checkpoint #8), not a parity surface.
// Strict mode (spec §13 default); blank lines inside header spans are
// tolerated (spec §14.4 recovery 4). Document delimiter: comma.
const json = @import("json.zig");
const Arena = @import("mem.zig").Arena;

pub const EncodeError = error{OutOfMemory};
pub const DecodeError = error{ BadToon, OutOfMemory };

// Decode failure position for the exec runner's `line {n}: {msg}`.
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
    return error.BadToon;
}

fn eql(a: []const u8, b: []const u8) bool {
    if (a.len != b.len) return false;
    for (a, b) |x, y| {
        if (x != y) return false;
    }
    return true;
}

// ---------------------------------------------------------------------------
// Shared token helpers (§7)
// ---------------------------------------------------------------------------

fn isUnquotedKey(k: []const u8) bool {
    if (k.len == 0) return false;
    const c0 = k[0];
    if (!((c0 >= 'A' and c0 <= 'Z') or (c0 >= 'a' and c0 <= 'z') or c0 == '_')) return false;
    for (k[1..]) |c| {
        if (!((c >= 'A' and c <= 'Z') or (c >= 'a' and c <= 'z') or (c >= '0' and c <= '9') or c == '_' or c == '.')) return false;
    }
    return true;
}

/// §7.2 numeric-like test: /^[+-]?[0-9]+(\.[0-9]+)?(e[+-]?[0-9]+)?$/i
fn looksNumeric(s: []const u8) bool {
    var i: usize = 0;
    if (i < s.len and (s[i] == '+' or s[i] == '-')) i += 1;
    var digits: usize = 0;
    while (i < s.len and s[i] >= '0' and s[i] <= '9') : (i += 1) digits += 1;
    if (digits == 0) return false;
    if (i < s.len and s[i] == '.') {
        i += 1;
        digits = 0;
        while (i < s.len and s[i] >= '0' and s[i] <= '9') : (i += 1) digits += 1;
        if (digits == 0) return false;
    }
    if (i < s.len and (s[i] == 'e' or s[i] == 'E')) {
        i += 1;
        if (i < s.len and (s[i] == '+' or s[i] == '-')) i += 1;
        digits = 0;
        while (i < s.len and s[i] >= '0' and s[i] <= '9') : (i += 1) digits += 1;
        if (digits == 0) return false;
    }
    return i == s.len;
}

/// §7.2 quoting predicate for string VALUES (document delimiter: comma).
fn needsQuote(s: []const u8) bool {
    if (s.len == 0) return true;
    if (s[0] == ' ' or s[s.len - 1] == ' ' or s[0] == '\t' or s[s.len - 1] == '\t') return true;
    if (eql(s, "true") or eql(s, "false") or eql(s, "null")) return true;
    if (looksNumeric(s)) return true;
    if (s[0] == '-' or s[0] == '#') return true;
    for (s) |c| {
        if (c == ':' or c == '"' or c == '\\') return true;
        if (c == '[' or c == ']' or c == '{' or c == '}') return true;
        if (c < 0x20 or c == ',') return true;
    }
    return false;
}

/// §7.1 quoted-string writer.
fn writeQuoted(out: *Arena.Buf, arena: *Arena, s: []const u8) EncodeError!void {
    try out.appendByte(arena, '"');
    for (s) |c| {
        switch (c) {
            '\\' => try out.append(arena, "\\\\"),
            '"' => try out.append(arena, "\\\""),
            '\n' => try out.append(arena, "\\n"),
            '\r' => try out.append(arena, "\\r"),
            '\t' => try out.append(arena, "\\t"),
            else => {
                if (c < 0x20) {
                    var buf: [6]u8 = undefined;
                    buf[0] = '\\';
                    buf[1] = 'u';
                    buf[2] = '0';
                    buf[3] = '0';
                    const hex = "0123456789abcdef";
                    buf[4] = hex[c >> 4];
                    buf[5] = hex[c & 0xF];
                    try out.append(arena, &buf);
                } else {
                    try out.appendByte(arena, c);
                }
            },
        }
    }
    try out.appendByte(arena, '"');
}

fn writeKey(out: *Arena.Buf, arena: *Arena, k: []const u8) EncodeError!void {
    if (isUnquotedKey(k)) try out.append(arena, k) else try writeQuoted(out, arena, k);
}

/// Canonical number form (§2): integers without exponent, no trailing
/// fractional zeros; other values keep a plain decimal spelling.
fn writeNum(out: *Arena.Buf, arena: *Arena, f: json.Float) EncodeError!void {
    const v = f.v;
    if (v == @floor(v) and v >= -9.0e15 and v <= 9.0e15) {
        const i: i64 = @intFromFloat(v);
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
    try json.writeNumber(out, arena, v);
}

/// Primitive writer (§2/§7.2). `root` adds the root-primitive BOM rule.
fn writePrim(out: *Arena.Buf, arena: *Arena, v: json.Val, root: bool) EncodeError!void {
    switch (v) {
        .null => try out.append(arena, "null"),
        .boolean => |b| try out.append(arena, if (b) "true" else "false"),
        .int => |i| try out.appendInt(arena, i),
        .float => |f| try writeNum(out, arena, f),
        .str => |s| {
            const bom = root and s.len >= 3 and s[0] == 0xEF and s[1] == 0xBB and s[2] == 0xBF;
            if (needsQuote(s) or bom) try writeQuoted(out, arena, s) else try out.append(arena, s);
        },
        else => try out.append(arena, "null"),
    }
}

fn indent(out: *Arena.Buf, arena: *Arena, depth: usize) EncodeError!void {
    var i: usize = 0;
    while (i < depth) : (i += 1) try out.append(arena, "  ");
}

fn isPrim(v: json.Val) bool {
    return switch (v) {
        .null, .boolean, .int, .float, .str => true,
        else => false,
    };
}

fn keySetsEqual(a: []const json.Member, b: []const json.Member) bool {
    if (a.len != b.len) return false;
    for (a) |m| {
        var found = false;
        for (b) |n| {
            if (eql(m.key, n.key)) {
                found = true;
                break;
            }
        }
        if (!found) return false;
    }
    return true;
}

fn memberOf(members: []const json.Member, key: []const u8) ?json.Val {
    for (members) |m| {
        if (eql(m.key, key)) return m.val;
    }
    return null;
}

// ---------------------------------------------------------------------------
// Tabular machinery (§9.3/§9.5): one info block per encoded table
// ---------------------------------------------------------------------------

const Tab = struct {
    fields: []const json.Member, // first object's members (header order)
    cols: [][]json.Val, // per-field column across elements
    nested: []bool, // per-field: folded into a nested group
    sub: []?*const Tab, // per-field: sub-table when nested
};

const ColInfo = struct { uniform: bool, nested: bool };

fn colClass(arena: *Arena, vals: []const json.Val) EncodeError!ColInfo {
    if (vals.len == 0) return .{ .uniform = false, .nested = false };
    var all_prim = true;
    for (vals) |v| {
        if (!isPrim(v)) {
            all_prim = false;
            break;
        }
    }
    if (all_prim) return .{ .uniform = true, .nested = false };
    // nested-uniform: every value a non-empty object, equal key sets,
    // every sub-column uniform (recursively).
    var first: ?[]const json.Member = null;
    for (vals) |v| {
        switch (v) {
            .obj => |members| {
                if (members.len == 0) return .{ .uniform = false, .nested = false };
                if (first) |f| {
                    if (!keySetsEqual(f, members)) return .{ .uniform = false, .nested = false };
                } else first = members;
            },
            else => return .{ .uniform = false, .nested = false },
        }
    }
    for (first.?) |m| {
        var buf: []json.Val = try allocSlice(arena, json.Val, vals.len);
        var n: usize = 0;
        for (vals) |v| {
            if (memberOf(v.obj, m.key)) |sv| {
                buf[n] = sv;
                n += 1;
            }
        }
        const r = try colClass(arena, buf[0..n]);
        if (!r.uniform) return .{ .uniform = false, .nested = false };
    }
    return .{ .uniform = true, .nested = true };
}

/// Build tab info for an array of objects; null when not tabular (§9.3).
fn tabOf(arena: *Arena, arr: []const json.Val) EncodeError!?*Tab {
    if (arr.len == 0) return null;
    var first: ?[]const json.Member = null;
    for (arr) |v| {
        switch (v) {
            .obj => |members| {
                if (members.len == 0) return null;
                if (first) |f| {
                    if (!keySetsEqual(f, members)) return null;
                } else first = members;
            },
            else => return null,
        }
    }
    const fm = first.?;
    const t = try arena.create(Tab);
    t.fields = fm;
    t.cols = try allocSlice(arena, []json.Val, fm.len);
    t.nested = try allocSlice(arena, bool, fm.len);
    t.sub = try allocSlice(arena, ?*const Tab, fm.len);
    for (fm, 0..) |m, i| {
        var buf = try allocSlice(arena, json.Val, arr.len);
        var n: usize = 0;
        for (arr) |v| {
            if (memberOf(v.obj, m.key)) |sv| {
                buf[n] = sv;
                n += 1;
            }
        }
        t.cols[i] = buf[0..n];
        const r = try colClass(arena, t.cols[i]);
        if (!r.uniform) return null;
        t.nested[i] = r.nested;
        t.sub[i] = null;
        if (r.nested) {
            // column values are objects: recurse for the sub-table
            const st = try tabOf(arena, t.cols[i]) orelse return null;
            t.sub[i] = st;
        }
    }
    return t;
}

/// Same as tabOf but over an object's entry values (keyed tabular §9.5).
fn keyedTabOf(arena: *Arena, members: []const json.Member) EncodeError!?*Tab {
    if (members.len < 2) return null;
    var vals = try allocSlice(arena, json.Val, members.len);
    for (members, 0..) |m, i| {
        switch (m.val) {
            .obj => |sub| {
                if (sub.len == 0) return null;
                vals[i] = m.val;
            },
            else => return null,
        }
    }
    const t = try tabOf(arena, vals) orelse return null;
    return t;
}

/// Field list body WITHOUT the outer braces — every caller writes its own
/// `{…}` around it (header forms `key[N]{…}:`, `key[N:]{…}:`).
fn writeFieldList(out: *Arena.Buf, arena: *Arena, t: *const Tab) EncodeError!void {
    for (t.fields, 0..) |m, i| {
        if (i != 0) try out.appendByte(arena, ',');
        try writeKey(out, arena, m.key);
        if (t.nested[i]) {
            try out.appendByte(arena, '{');
            const st = t.sub[i].?;
            for (st.fields, 0..) |sm, j| {
                if (j != 0) try out.appendByte(arena, ',');
                try writeKey(out, arena, sm.key);
                if (st.nested[j]) {
                    // deeper groups: flatten one level at a time via recursion
                    try out.appendByte(arena, '{');
                    try writeDeeper(out, arena, st.sub[j].?, 1);
                    try out.appendByte(arena, '}');
                }
            }
            try out.appendByte(arena, '}');
        }
    }
}

fn writeDeeper(out: *Arena.Buf, arena: *Arena, t: *const Tab, level: usize) EncodeError!void {
    _ = level;
    for (t.fields, 0..) |m, i| {
        if (i != 0) try out.appendByte(arena, ',');
        try writeKey(out, arena, m.key);
        if (t.nested[i]) {
            try out.appendByte(arena, '{');
            try writeDeeper(out, arena, t.sub[i].?, 1);
            try out.appendByte(arena, '}');
        }
    }
}

/// Row cells: depth-first walk of the field list (§9.3).
fn writeCells(out: *Arena.Buf, arena: *Arena, elem: json.Val, t: *const Tab) EncodeError!void {
    var first = true;
    try cellsInto(out, arena, elem, t, &first);
}

fn cellsInto(out: *Arena.Buf, arena: *Arena, elem: json.Val, t: *const Tab, first: *bool) EncodeError!void {
    for (t.fields, 0..) |m, i| {
        const v = memberOf(elem.obj, m.key) orelse json.Val{ .null = {} };
        if (t.nested[i]) {
            try cellsInto(out, arena, v, t.sub[i].?, first);
        } else {
            if (!first.*) try out.append(arena, ",");
            first.* = false;
            try writePrim(out, arena, v, false);
        }
    }
}

// ---------------------------------------------------------------------------
// Encoder — form selection per §5/§8/§9
// ---------------------------------------------------------------------------

pub fn stringify(arena: *Arena, v: json.Val) EncodeError![]const u8 {
    var out = Arena.Buf{};
    try encRoot(&out, arena, v);
    return out.slice();
}

fn encField(out: *Arena.Buf, arena: *Arena, key: []const u8, v: json.Val, depth: usize) EncodeError!void {
    try indent(out, arena, depth);
    try writeKey(out, arena, key);
    try encFieldValue(out, arena, v, depth);
}

/// The `: …` part after a key (or the whole hyphen-carried first field).
fn encFieldValue(out: *Arena.Buf, arena: *Arena, v: json.Val, depth: usize) EncodeError!void {
    switch (v) {
        .arr => |items| try encArrField(out, arena, items, depth),
        .obj => |members| {
            if (members.len == 0) {
                try out.append(arena, ":\n");
                return;
            }
            const kt = try keyedTabOf(arena, members);
            if (kt) |t| {
                try out.appendByte(arena, '[');
                try out.appendInt(arena, @intCast(members.len));
                try out.append(arena, ":]{");
                try writeFieldList(out, arena, t);
                try out.append(arena, "}:\n");
                for (members) |m| {
                    try indent(out, arena, depth + 1);
                    try writeKey(out, arena, m.key);
                    try out.append(arena, ": ");
                    try writeCells(out, arena, m.val, t);
                    try out.appendByte(arena, '\n');
                }
                return;
            }
            try out.append(arena, ":\n");
            for (members) |m| try encField(out, arena, m.key, m.val, depth + 1);
        },
        else => {
            try out.append(arena, ": ");
            try writePrim(out, arena, v, false);
            try out.appendByte(arena, '\n');
        },
    }
}

fn encArrField(out: *Arena.Buf, arena: *Arena, items: []const json.Val, depth: usize) EncodeError!void {
    if (items.len == 0) {
        try out.append(arena, ": []\n");
        return;
    }
    var all_prim = true;
    for (items) |v| {
        if (!isPrim(v)) {
            all_prim = false;
            break;
        }
    }
    if (all_prim) {
        try out.appendByte(arena, '[');
        try out.appendInt(arena, @intCast(items.len));
        try out.append(arena, "]: ");
        for (items, 0..) |v, i| {
            if (i != 0) try out.append(arena, ", ");
            try writePrim(out, arena, v, false);
        }
        try out.appendByte(arena, '\n');
        return;
    }
    // arrays of primitive arrays → list of inner inline headers
    var all_prim_arr = true;
    for (items) |v| {
        if (v != .arr) {
            all_prim_arr = false;
            break;
        } else {
            for (v.arr) |e| {
                if (!isPrim(e)) {
                    all_prim_arr = false;
                    break;
                }
            }
        }
        if (!all_prim_arr) break;
    }
    if (all_prim_arr) {
        try out.appendByte(arena, '[');
        try out.appendInt(arena, @intCast(items.len));
        try out.append(arena, "]:\n");
        for (items) |v| {
            try indent(out, arena, depth + 1);
            try out.append(arena, "- [");
            try out.appendInt(arena, @intCast(v.arr.len));
            try out.append(arena, "]: ");
            for (v.arr, 0..) |e, i| {
                if (i != 0) try out.append(arena, ", ");
                try writePrim(out, arena, e, false);
            }
            try out.appendByte(arena, '\n');
        }
        return;
    }
    if (try tabOf(arena, items)) |t| {
        try out.appendByte(arena, '[');
        try out.appendInt(arena, @intCast(items.len));
        try out.append(arena, "]{");
        try writeFieldList(out, arena, t);
        try out.append(arena, "}:\n");
        for (items) |elem| {
            try indent(out, arena, depth + 1);
            try writeCells(out, arena, elem, t);
            try out.appendByte(arena, '\n');
        }
        return;
    }
    // list form
    try out.appendByte(arena, '[');
    try out.appendInt(arena, @intCast(items.len));
    try out.append(arena, "]:\n");
    for (items) |v| try encListItem(out, arena, v, depth + 1);
}

/// §9.4/§10 list item at `depth`.
fn encListItem(out: *Arena.Buf, arena: *Arena, v: json.Val, depth: usize) EncodeError!void {
    try indent(out, arena, depth);
    switch (v) {
        .arr => |items| {
            if (items.len == 0) {
                try out.append(arena, "- []\n");
                return;
            }
            var all_prim = true;
            for (items) |e| {
                if (!isPrim(e)) {
                    all_prim = false;
                    break;
                }
            }
            if (all_prim) {
                try out.append(arena, "- [");
                try out.appendInt(arena, @intCast(items.len));
                try out.append(arena, "]: ");
                for (items, 0..) |e, i| {
                    if (i != 0) try out.append(arena, ", ");
                    try writePrim(out, arena, e, false);
                }
                try out.appendByte(arena, '\n');
                return;
            }
            try out.append(arena, "- [");
            try out.appendInt(arena, @intCast(items.len));
            try out.append(arena, "]:\n");
            for (items) |e| try encListItem(out, arena, e, depth + 1);
        },
        .obj => |members| {
            if (members.len == 0) {
                try out.append(arena, "-\n");
                return;
            }
            // §10: first field stands on the hyphen line (no extra indent).
            try out.append(arena, "- ");
            try writeKey(out, arena, members[0].key);
            try encFieldValue(out, arena, members[0].val, depth + 1);
            for (members[1..]) |m| try encField(out, arena, m.key, m.val, depth + 1);
        },
        else => {
            try out.append(arena, "- ");
            try writePrim(out, arena, v, false);
            try out.appendByte(arena, '\n');
        },
    }
}

fn encRoot(out: *Arena.Buf, arena: *Arena, v: json.Val) EncodeError!void {
    switch (v) {
        .arr => |items| try encArrRoot(out, arena, items),
        .obj => |members| {
            if (members.len == 0) return; // empty document (§8)
            const kt = try keyedTabOf(arena, members);
            if (kt) |t| {
                try out.appendByte(arena, '[');
                try out.appendInt(arena, @intCast(members.len));
                try out.append(arena, ":]{");
                try writeFieldList(out, arena, t);
                try out.append(arena, "}:\n");
                for (members) |m| {
                    try indent(out, arena, 1);
                    try writeKey(out, arena, m.key);
                    try out.append(arena, ": ");
                    try writeCells(out, arena, m.val, t);
                    try out.appendByte(arena, '\n');
                }
                return;
            }
            for (members) |m| try encField(out, arena, m.key, m.val, 0);
        },
        else => {
            try writePrim(out, arena, v, true);
            try out.appendByte(arena, '\n');
        },
    }
}

fn encArrRoot(out: *Arena.Buf, arena: *Arena, items: []const json.Val) EncodeError!void {
    if (items.len == 0) {
        try out.append(arena, "[]\n");
        return;
    }
    var all_prim = true;
    for (items) |v| {
        if (!isPrim(v)) {
            all_prim = false;
            break;
        }
    }
    if (all_prim) {
        try out.appendByte(arena, '[');
        try out.appendInt(arena, @intCast(items.len));
        try out.append(arena, "]: ");
        for (items, 0..) |v, i| {
            if (i != 0) try out.append(arena, ", ");
            try writePrim(out, arena, v, false);
        }
        try out.appendByte(arena, '\n');
        return;
    }
    if (try tabOf(arena, items)) |t| {
        try out.appendByte(arena, '[');
        try out.appendInt(arena, @intCast(items.len));
        try out.append(arena, "]{");
        try writeFieldList(out, arena, t);
        try out.append(arena, "}:\n");
        for (items) |elem| {
            try indent(out, arena, 1);
            try writeCells(out, arena, elem, t);
            try out.appendByte(arena, '\n');
        }
        return;
    }
    try out.appendByte(arena, '[');
    try out.appendInt(arena, @intCast(items.len));
    try out.append(arena, "]:\n");
    for (items) |v| try encListItem(out, arena, v, 1);
}

// ---------------------------------------------------------------------------
// Decoder (strict, §4–§14)
// ---------------------------------------------------------------------------

const Line = struct {
    s: []const u8, // content after indentation
    depth: usize,
    orig: usize, // 1-based line number in the source text
};

const D = struct {
    arena: *Arena,
    lines: []Line,
    i: usize,

    fn peek(self: *D) ?Line {
        if (self.i < self.lines.len) return self.lines[self.i];
        return null;
    }
};

/// First unquoted occurrence of `ch`; null when absent (§5.2 quoted spans).
/// First top-level `: ` (colon + space) outside quotes, for splitting a
/// root-level `key: value` line before the structured decoders take over.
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

fn firstUnquoted(s: []const u8, ch: u8) ?usize {
    var in_q = false;
    var esc = false;
    for (s, 0..) |c, i| {
        if (in_q) {
            if (esc) {
                esc = false;
            } else if (c == '\\') {
                esc = true;
            } else if (c == '"') {
                in_q = false;
            }
            continue;
        }
        if (c == '"') {
            in_q = true;
            continue;
        }
        if (c == ch) return i;
    }
    return null;
}

fn hasUnquotedColon(s: []const u8) bool {
    return firstUnquoted(s, ':') != null;
}

/// Class 4 (§5.2): first unquoted `[` precedes first unquoted colon.
fn isHeaderClass(s: []const u8) bool {
    const cb = firstUnquoted(s, '[') orelse return false;
    const cc = firstUnquoted(s, ':') orelse return false;
    return cb < cc;
}

fn isListItem(s: []const u8) bool {
    if (s.len == 0) return false;
    if (s[0] != '-') return false;
    return s.len == 1 or s[1] == ' ' or s[1] == '\t';
}

/// Line preparation (§12): BOM, CRLF, trailing spaces, comments, blanks,
/// indentation (spaces only, multiple of 2).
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
        while (row.len > 0 and row[row.len - 1] == ' ') row = row[0 .. row.len - 1];
        // comment line: only spaces may precede '#'
        var ci: usize = 0;
        while (ci < row.len and row[ci] == ' ') : (ci += 1) {}
        const is_comment = ci < row.len and row[ci] == '#';
        if (!is_comment and row.len > 0) {
            var ind: usize = 0;
            while (ind < row.len and (row[ind] == ' ' or row[ind] == '\t')) : (ind += 1) {
                if (row[ind] == '\t') return bad(orig, "tab in indentation");
            }
            if (ind % 2 != 0) return bad(orig, "indentation must be a multiple of 2");
            if (list.len == cap) {
                const ncap = if (cap == 0) 64 else cap * 2;
                const grown = try allocSlice(arena, Line, ncap);
                if (list.len > 0) @memcpy(grown[0..list.len], list);
                list = grown[0..list.len];
                cap = ncap;
            }
            const used = list.len;
            list = list[0 .. used + 1];
            list[used] = .{ .s = row[ind..], .depth = ind / 2, .orig = orig };
        }
        if (end >= body.len) break;
        start = end + 1;
    }
    return list;
}

pub fn parse(arena: *Arena, text: []const u8) DecodeError!json.Val {
    const lines = try prepare(arena, text);
    if (lines.len == 0) return .{ .arr = &.{} }; // empty document = no records
    var d = D{ .arena = arena, .lines = lines, .i = 0 };
    if (lines[0].depth != 0) return bad(lines[0].orig, "first line must be at depth 0");
    const l0 = lines[0];
    // root [] (§9.1)
    if (eql(l0.s, "[]")) {
        d.i = 1;
        if (d.peek() != null) return bad(d.lines[d.i].orig, "trailing content after root array");
        return .{ .arr = &.{} };
    }
    // keyless header root: `[N…]:` (array) or `[N:]{…}:` (keyed object)
    if (isHeaderClass(l0.s) and firstUnquoted(l0.s, '[').? == 0) {
        const h = try parseHeader(&d, l0);
        d.i = 1; // the header line itself is consumed
        if (h.keyed) {
            const v = try parseKeyedRows(&d, h, 0);
            if (d.peek() != null) return bad(d.lines[d.i].orig, "trailing content after root table");
            return v;
        }
        const v = try arrUnderHeader(&d, h, 0);
        if (d.peek() != null) return bad(d.lines[d.i].orig, "trailing content after root array");
        return v;
    }
    // single scalar root
    if (lines.len == 1 and !hasUnquotedColon(l0.s)) {
        return try parseToken(&d, l0.orig, l0.s);
    }
    // root object
    return try parseObjScope(&d, 0);
}

const Header = struct {
    key: ?[]const u8, // decoded key; null = keyless
    n: usize,
    keyed: bool,
    delim: u8,
    fields: ?[]Fld,
    inline_rest: []const u8,
    line: usize,
};

const Fld = struct {
    name: []const u8,
    kids: []const Fld,
};

/// §6 header grammar, applied to a line classified as a header.
fn parseHeader(d: *D, l: Line) DecodeError!Header {
    const s = l.s;
    const bi = firstUnquoted(s, '[').?;
    // key: exact slice, no whitespace before '[' (§6)
    var key: ?[]const u8 = null;
    if (bi > 0) {
        const rawk = s[0..bi];
        if (rawk[rawk.len - 1] == ' ' or rawk[rawk.len - 1] == '\t') return bad(l.orig, "whitespace before '['");
        if (rawk[0] == '"') {
            const dec = try unquote(d, l.orig, rawk);
            key = dec;
        } else key = rawk;
    }
    // bracket segment
    var j = bi + 1;
    if (j >= s.len) return bad(l.orig, "unterminated bracket segment");
    var n: usize = 0;
    var any = false;
    var overflow = false;
    while (j < s.len and s[j] >= '0' and s[j] <= '9') : (j += 1) {
        any = true;
        const digit: usize = @intCast(s[j] - '0');
        if (!overflow) {
            if (n > (std_max_usize - digit) / 10) {
                overflow = true;
            } else {
                n = n * 10 + digit;
            }
        }
    }
    // `[]` = the empty array (spec §9.1); anything else non-numeric is malformed
    if (!any and !(j == bi + 1 and j < s.len and s[j] == ']')) return bad(l.orig, "missing length in bracket segment");
    // leading zeros: first digit '0' and more digits follow -> malformed
    if (s[bi + 1] == '0' and j > bi + 2) return bad(l.orig, "length has a leading zero");
    if (overflow) n = std_max_usize;
    var keyed = false;
    if (j < s.len and s[j] == ':') {
        keyed = true;
        j += 1;
    }
    var delim: u8 = ',';
    if (j < s.len and (s[j] == '\t' or s[j] == '|')) {
        delim = s[j];
        j += 1;
    }
    if (j >= s.len or s[j] != ']') return bad(l.orig, "malformed bracket segment");
    j += 1;
    if (j >= s.len or (s[j] != '{' and s[j] != ':')) return bad(l.orig, "']' must be followed by '{' or ':'");
    var fields: ?[]Fld = null;
    if (s[j] == '{') {
        // field list to matching brace (quote-aware)
        var k = j + 1;
        var depth_b: usize = 1;
        var in_q = false;
        var esc = false;
        while (k < s.len) {
            const c = s[k];
            if (in_q) {
                if (esc) esc = false else if (c == '\\') esc = true else if (c == '"') in_q = false;
            } else if (c == '"') in_q = true else if (c == '{') depth_b += 1 else if (c == '}') {
                depth_b -= 1;
                if (depth_b == 0) break;
            }
            k += 1;
        }
        if (depth_b != 0) return bad(l.orig, "unmatched '{' in field list");
        fields = try parseFldList(d, l.orig, s[j + 1 .. k], delim);
        j = k + 1;
        if (j >= s.len or s[j] != ':') return bad(l.orig, "field list must be followed by ':'");
        j += 1;
        // no inline content after a fields-bearing header
        var t = j;
        while (t < s.len and (s[t] == ' ' or s[t] == '\t')) t += 1;
        if (t != s.len) return bad(l.orig, "content after fields-bearing header");
        if (keyed == false and key == null) {} // keyless tabular root: fine
        return .{ .key = key, .n = n, .keyed = keyed, .delim = delim, .fields = fields, .inline_rest = "", .line = l.orig };
    }
    // colon path
    j += 1; // skip ':'
    if (keyed) return bad(l.orig, "keyed header requires a field list");
    const rest_raw = s[j..];
    var a: usize = 0;
    while (a < rest_raw.len and (rest_raw[a] == ' ' or rest_raw[a] == '\t')) a += 1;
    const rest = rest_raw[a..];
    // trim trailing spaces (already trimmed by prepare, but tabs remain)
    var b = rest.len;
    while (b > 0 and (rest[b - 1] == ' ' or rest[b - 1] == '\t')) b -= 1;
    return .{ .key = key, .n = n, .keyed = false, .delim = delim, .fields = null, .inline_rest = rest[0..b], .line = l.orig };
}

const std_max_usize: usize = ~@as(usize, 0);

fn parseFldList(d: *D, line: usize, body: []const u8, delim: u8) DecodeError![]Fld {
    if (body.len == 0) return bad(line, "empty field list");
    var out: []Fld = &.{};
    var cap: usize = 0;
    var i: usize = 0;
    var expect_entry = true;
    while (i <= body.len) {
        // entry = up to next top-level delim or end; track brace depth + quotes
        var k = i;
        var depth_b: usize = 0;
        var in_q = false;
        var esc = false;
        var close_at: ?usize = null;
        while (k < body.len) {
            const c = body[k];
            if (in_q) {
                if (esc) esc = false else if (c == '\\') esc = true else if (c == '"') in_q = false;
            } else if (c == '"') in_q = true else if (c == '{') depth_b += 1 else if (c == '}') {
                if (depth_b == 0) break; // stray '}' — unmatched handled below
                depth_b -= 1;
            } else if (depth_b == 0 and c == delim) {
                close_at = k;
                break;
            }
            k += 1;
        }
        if (depth_b != 0) return bad(line, "unmatched braces in field list");
        const end = close_at orelse body.len;
        if (!expect_entry) return bad(line, "empty field entry");
        const entry = body[i..end];
        if (entry.len == 0) return bad(line, "empty field entry");
        // entry = key [nested fields-seg]
        var ek: usize = 0;
        if (entry[0] == '"') {
            var q: usize = 1;
            var e2 = false;
            while (q < entry.len) : (q += 1) {
                if (e2) {
                    e2 = false;
                } else if (entry[q] == '\\') {
                    e2 = true;
                } else if (entry[q] == '"') break;
            }
            if (q >= entry.len) return bad(line, "unterminated quoted field name");
            ek = q + 1;
        } else {
            while (ek < entry.len and entry[ek] != '{') : (ek += 1) {}
        }
        const name_raw = entry[0..ek];
        if (name_raw.len == 0) return bad(line, "nameless field entry");
        const name = if (name_raw[0] == '"') try unquote(d, line, name_raw) else name_raw;
        // duplicate in the same list?
        for (out) |f| {
            if (eql(f.name, name)) return bad(line, "duplicate field name in field list");
        }
        var kids: []Fld = &.{};
        if (ek < entry.len and entry[ek] == '{') {
            var k2 = ek + 1;
            var db: usize = 1;
            var iq = false;
            var es = false;
            while (k2 < entry.len) {
                const c = entry[k2];
                if (iq) {
                    if (es) es = false else if (c == '\\') es = true else if (c == '"') iq = false;
                } else if (c == '"') iq = true else if (c == '{') db += 1 else if (c == '}') {
                    db -= 1;
                    if (db == 0) break;
                }
                k2 += 1;
            }
            if (db != 0) return bad(line, "unmatched '{' in nested field group");
            kids = try parseFldList(d, line, entry[ek + 1 .. k2], delim);
            if (k2 + 1 != entry.len) return bad(line, "trailing content after nested field group");
        }
        if (out.len == cap) {
            const ncap = if (cap == 0) 8 else cap * 2;
            const grown = try allocSlice(d.arena, Fld, ncap);
            if (out.len > 0) @memcpy(grown[0..out.len], out);
            out = grown[0..out.len];
            cap = ncap;
        }
        out[out.len] = .{ .name = name, .kids = kids };
        out = out[0 .. out.len + 1];
        if (close_at) |ca| {
            i = ca + 1;
            expect_entry = true;
            if (i == body.len) return bad(line, "trailing delimiter in field list");
        } else break;
    }
    if (out.len == 0) return bad(line, "empty field list");
    return out;
}

/// §4 value token: quoted-complete | true/false/null | number | string.
fn parseToken(d: *D, line: usize, raw: []const u8) DecodeError!json.Val {
    const s = trimSp(raw);
    if (s.len == 0) return bad(line, "empty value token");
    if (s[0] == '"') {
        const str = try unquote(d, line, s);
        return .{ .str = str };
    }
    if (eql(s, "true")) return .{ .boolean = true };
    if (eql(s, "false")) return .{ .boolean = false };
    if (eql(s, "null")) return .{ .null = {} };
    if (json.isNumToken(s)) return json.numToken(d.arena, s) catch return bad(line, "invalid number");
    return .{ .str = s };
}

fn trimSp(s: []const u8) []const u8 {
    var a: usize = 0;
    while (a < s.len and (s[a] == ' ' or s[a] == '\t')) a += 1;
    var b = s.len;
    while (b > a and (s[b - 1] == ' ' or s[b - 1] == '\t')) b -= 1;
    return s[a..b];
}

/// §7.1 unescape of a complete quoted token; trailing content is an error.
fn unquote(d: *D, line: usize, tok: []const u8) DecodeError![]const u8 {
    if (tok.len < 2 or tok[0] != '"') return bad(line, "expected quoted token");
    // find the closing quote; it must be the token's last character
    var i: usize = 1;
    var out: []u8 = &.{};
    var cap: usize = 0;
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
                    // TOON rejects ALL surrogate escapes (lone or paired)
                    if (cp >= 0xD800 and cp <= 0xDFFF) return bad(line, "surrogate escape rejected");
                    i += 4;
                    if (cp < 0x80) {
                        n = 1;
                        chunk[0] = @intCast(cp);
                    } else if (cp < 0x800) {
                        n = 2;
                        chunk[0] = @intCast(0xC0 | (cp >> 6));
                        chunk[1] = @intCast(0x80 | (cp & 0x3F));
                    } else {
                        n = 3;
                        chunk[0] = @intCast(0xE0 | (cp >> 12));
                        chunk[1] = @intCast(0x80 | ((cp >> 6) & 0x3F));
                        chunk[2] = @intCast(0x80 | (cp & 0x3F));
                    }
                },
                else => return bad(line, "invalid escape sequence"),
            }
        } else {
            chunk[0] = c;
        }
        if (out.len + n > cap) {
            const ncap = if (cap == 0) 16 else @max(cap * 2, out.len + n);
            const grown = try allocSlice(d.arena, u8, ncap);
            if (out.len > 0) @memcpy(grown[0..out.len], out);
            out = grown[0..out.len];
            cap = ncap;
        }
        @memcpy(out[out.len..][0..n], chunk[0..n]);
        out = out[0 .. out.len + n];
        i += 1;
    }
    return bad(line, "unterminated string");
}

/// Split on the active delimiter, quote-aware, preserving empty tokens.
fn splitCells(d: *D, s: []const u8, delim: u8) DecodeError![][]const u8 {
    var out: [][]const u8 = &.{};
    var cap: usize = 0;
    var start: usize = 0;
    var in_q = false;
    var esc = false;
    var i: usize = 0;
    while (i <= s.len) {
        var is_split = false;
        if (i == s.len) {
            is_split = true;
        } else {
            const c = s[i];
            if (in_q) {
                if (esc) esc = false else if (c == '\\') esc = true else if (c == '"') in_q = false;
            } else if (c == '"') {
                in_q = true;
            } else if (c == delim) {
                is_split = true;
            }
        }
        if (is_split) {
            const cell = trimSp(s[start..i]);
            if (out.len == cap) {
                const ncap = if (cap == 0) 8 else cap * 2;
                const grown = try allocSlice(d.arena, []const u8, ncap);
                if (out.len > 0) @memcpy(grown[0..out.len], out);
                out = grown[0..out.len];
                cap = ncap;
            }
            out[out.len] = cell;
            out = out[0 .. out.len + 1];
            start = i + 1;
        }
        i += 1;
    }
    return out;
}

/// Object scope at `depth`; consumes lines until depth decreases (§8).
fn parseObjScope(d: *D, depth: usize) DecodeError!json.Val {
    var out: []json.Member = &.{};
    var cap: usize = 0;
    while (d.peek()) |l| {
        if (l.depth < depth) break;
        if (l.depth > depth) return bad(l.orig, "over-indented line");
        const s = l.s;
        var key: []const u8 = undefined;
        var val: json.Val = undefined;
        d.i += 1;
        if (isHeaderClass(s)) {
            const h = try parseHeader(d, l);
            if (h.key == null) return bad(l.orig, "keyless header in object position");
            key = h.key.?;
            val = if (h.keyed) try parseKeyedRows(d, h, depth) else try arrUnderHeader(d, h, depth);
        } else if (findKeyColon(s)) |ci| {
            key = try decodeKeyToken(d, l.orig, s[0..ci]);
            const rest = trimSp(s[ci + 1 ..]);
            if (rest.len == 0) {
                // nested object scope (or empty)
                const nxt = d.peek();
                if (nxt) |nl| {
                    if (nl.depth == depth + 1) {
                        val = try parseObjScope(d, depth + 1);
                    } else if (nl.depth > depth + 1) {
                        return bad(nl.orig, "depth jump");
                    } else val = .{ .obj = &.{} };
                } else val = .{ .obj = &.{} };
            } else if (eql(rest, "[]")) {
                val = .{ .arr = &.{} };
            } else {
                val = try parseToken(d, l.orig, rest);
            }
        } else {
            return bad(l.orig, "scalar line where a field was expected");
        }
        // duplicate sibling keys (§14.3)
        for (out) |m| {
            if (eql(m.key, key)) return bad(l.orig, "duplicate object key");
        }
        if (out.len == cap) {
            const ncap = if (cap == 0) 8 else cap * 2;
            const grown = try allocSlice(d.arena, json.Member, ncap);
            if (out.len > 0) @memcpy(grown[0..out.len], out);
            out = grown[0..out.len];
            cap = ncap;
        }
        out[out.len] = .{ .key = key, .val = val };
        out = out[0 .. out.len + 1];
    }
    return .{ .obj = out };
}

fn decodeKeyToken(d: *D, line: usize, raw: []const u8) DecodeError![]const u8 {
    const t = trimSp(raw);
    if (t.len == 0) return ""; // empty key: `: 1`
    if (t[0] == '"') return unquote(d, line, t);
    return t;
}

/// §9.3 row disambiguation at row depth.
fn isRow(s: []const u8, delim: u8) bool {
    const cpos = firstUnquoted(s, ':');
    const dpos = firstUnquoted(s, delim);
    if (cpos == null) return true;
    if (dpos) |dp| {
        if (dp < cpos.?) return true;
    }
    return false;
}

/// §9.5 keyed tabular rows at hdepth+1 -> decoded object.
fn parseKeyedRows(d: *D, h: Header, hdepth: usize) DecodeError!json.Val {
    const fields = h.fields.?; // parseHeader enforces fields on keyed headers
    var out: []json.Member = &.{};
    var cap: usize = 0;
    var rows: usize = 0;
    while (d.peek()) |l| {
        if (l.depth != hdepth + 1) break;
        // keyed entry rows carry no list dash (reference CLI confirmed):
        // `entrykey: cell, cell`
        const ci = firstUnquoted(l.s, ':') orelse return bad(l.orig, "expected entry row");
        d.i += 1;
        const ekey = try decodeKeyToken(d, l.orig, l.s[0..ci]);
        const cells = try splitCells(d, l.s[ci + 1 ..], h.delim);
        const obj = try buildRow(d, l.orig, fields, cells);
        for (out) |m| {
            if (eql(m.key, ekey)) return bad(l.orig, "duplicate object key");
        }
        if (out.len == cap) {
            const ncap = if (cap == 0) 8 else cap * 2;
            const grown = try allocSlice(d.arena, json.Member, ncap);
            if (out.len > 0) @memcpy(grown[0..out.len], out);
            out = grown[0..out.len];
            cap = ncap;
        }
        out[out.len] = .{ .key = ekey, .val = obj };
        out = out[0 .. out.len + 1];
        rows += 1;
    }
    if (rows != h.n) return bad(h.line, "entry count does not match declared length");
    return .{ .obj = out };
}

/// Consume an array declared by `h` (header at `hdepth`).
fn arrUnderHeader(d: *D, h: Header, hdepth: usize) DecodeError!json.Val {
    if (h.fields) |fields| {
        // tabular rows at hdepth+1
        var items: []json.Val = &.{};
        var cap: usize = 0;
        var rows: usize = 0;
        while (d.peek()) |l| {
            if (l.depth != hdepth + 1) break;
            if (!isRow(l.s, h.delim)) break;
            d.i += 1;
            const cells = try splitCells(d, l.s, h.delim);
            const obj = try buildRow(d, l.orig, fields, cells);
            if (items.len == cap) {
                const ncap = if (cap == 0) 8 else cap * 2;
                const grown = try allocSlice(d.arena, json.Val, ncap);
                if (items.len > 0) @memcpy(grown[0..items.len], items);
                items = grown[0..items.len];
                cap = ncap;
            }
            items[items.len] = obj;
            items = items[0 .. items.len + 1];
            rows += 1;
        }
        if (rows != h.n) return bad(h.line, "row count does not match declared length");
        return .{ .arr = items };
    }
    if (h.inline_rest.len > 0) {
        const cells = try splitCells(d, h.inline_rest, h.delim);
        if (cells.len != h.n) return bad(h.line, "inline value count does not match declared length");
        var items = try allocSlice(d.arena, json.Val, cells.len);
        for (cells, 0..) |c, i| items[i] = try parseToken(d, h.line, c);
        return .{ .arr = items };
    }
    // list form: items at hdepth+1
    var items: []json.Val = &.{};
    var cap: usize = 0;
    var count: usize = 0;
    while (d.peek()) |l| {
        if (l.depth != hdepth + 1) break;
        if (!isListItem(l.s)) break;
        d.i += 1;
        const item = try parseListItem(d, l, hdepth + 1);
        if (items.len == cap) {
            const ncap = if (cap == 0) 8 else cap * 2;
            const grown = try allocSlice(d.arena, json.Val, ncap);
            if (items.len > 0) @memcpy(grown[0..items.len], items);
            items = grown[0..items.len];
            cap = ncap;
        }
        items[items.len] = item;
        items = items[0 .. items.len + 1];
        count += 1;
    }
    if (count != h.n) return bad(h.line, "list item count does not match declared length");
    return .{ .arr = items };
}

fn buildRow(d: *D, line: usize, fields: []const Fld, cells: [][]const u8) DecodeError!json.Val {
    var idx: usize = 0;
    const members = try buildRowMembers(d, line, fields, cells, &idx);
    if (idx != cells.len) return bad(line, "row width does not match field list");
    return .{ .obj = members };
}

fn buildRowMembers(d: *D, line: usize, fields: []const Fld, cells: [][]const u8, idx: *usize) DecodeError![]json.Member {
    const out = try allocSlice(d.arena, json.Member, fields.len);
    for (fields, 0..) |f, i| {
        if (f.kids.len > 0) {
            const sub = try buildRowMembers(d, line, f.kids, cells, idx);
            out[i] = .{ .key = f.name, .val = .{ .obj = sub } };
        } else {
            if (idx.* >= cells.len) return bad(line, "row width does not match field list");
            out[i] = .{ .key = f.name, .val = try parseToken(d, line, cells[idx.*]) };
            idx.* += 1;
        }
    }
    return out;
}

/// One list item (§9.4/§10) at `depth`.
fn parseListItem(d: *D, l: Line, depth: usize) DecodeError!json.Val {
    const s = l.s;
    if (s.len == 1 and s[0] == '-') return .{ .obj = &.{} }; // bare marker
    const rest = if (s.len >= 2 and s[1] == ' ') s[2..] else return bad(l.orig, "malformed list item");
    if (eql(rest, "[]")) return .{ .arr = &.{} };
    if (isHeaderClass(rest)) {
        // rewrite the hyphen line as plain content at the right depth
        d.lines[d.i - 1].s = rest;
        if (firstUnquoted(rest, '[').? == 0) {
            // keyless header: the item IS the array; header stands at depth
            const h = try parseHeader(d, d.lines[d.i - 1]);
            if (h.key != null) return bad(l.orig, "unexpected key");
            return try arrUnderHeader(d, h, depth);
        }
        // keyed first field on the hyphen line: acts at depth+1
        d.lines[d.i - 1].depth = depth + 1;
        d.i -= 1; // re-read the rewritten line
        return try parseObjScope(d, depth + 1);
    }
    if (hasUnquotedColon(rest)) {
        d.lines[d.i - 1].s = rest;
        d.lines[d.i - 1].depth = depth + 1;
        d.i -= 1; // re-read the rewritten line
        return try parseObjScope(d, depth + 1);
    }
    return try parseToken(d, l.orig, rest);
}
