// M2 format layer: extension detection, cell coercion, RFC-4180
// delimited parsing, per-format encoders and atomic file IO. Semantics
// ported from mosql-file's codec.rs — the readers/writers must agree
// row for row and byte for byte.
const json = @import("json.zig");
const toon = @import("toon.zig");
const yamlz = @import("yaml.zig");
const Arena = @import("mem.zig").Arena;
const sys = @import("sys.zig");

pub const Format = enum { ndjson, json, csv, tsv, txt, toon, yaml };

pub fn eql(a: []const u8, b: []const u8) bool {
    if (a.len != b.len) return false;
    for (a, b) |x, y| {
        if (x != y) return false;
    }
    return true;
}

pub fn fromExtension(ext: []const u8) ?Format {
    if (eql(ext, "ndjson") or eql(ext, "jsonl")) return .ndjson;
    if (eql(ext, "json")) return .json;
    if (eql(ext, "csv")) return .csv;
    if (eql(ext, "tsv")) return .tsv;
    if (eql(ext, "txt")) return .txt;
    if (eql(ext, "toon")) return .toon;
    if (eql(ext, "yaml") or eql(ext, "yml")) return .yaml;
    return null;
}

/// Format of a path: its extension, lowercased.
pub fn fromPath(path: []const u8) ?Format {
    var dot: usize = path.len;
    while (dot > 0) : (dot -= 1) {
        if (path[dot - 1] == '/') return null;
        if (path[dot - 1] == '.') break;
    }
    if (dot == 0 or dot == path.len) return null;
    var ext: [16]u8 = undefined;
    const raw = path[dot..];
    if (raw.len > ext.len) return null;
    for (raw, 0..) |c, i| {
        ext[i] = if (c >= 'A' and c <= 'Z') c + 32 else c;
    }
    return fromExtension(ext[0..raw.len]);
}

pub fn extension(f: Format) []const u8 {
    return switch (f) {
        .ndjson => "ndjson",
        .json => "json",
        .csv => "csv",
        .tsv => "tsv",
        .txt => "txt",
        .toon => "toon",
        .yaml => "yaml",
    };
}

pub fn name(f: Format) []const u8 {
    return extension(f);
}

pub fn isFlat(f: Format) bool {
    return f == .csv or f == .tsv or f == .txt;
}

pub const ReadOpts = struct {
    delimiter: ?u8 = null,
    no_header: bool = false,
    raw: bool = false,
};

pub const WriteOpts = struct {
    delimiter: ?u8 = null,
    header: bool = true,
};

// ---------------------------------------------------------------------------
// Cell coercion (csv/tsv/txt) — codec.rs::coerce_cell
// ---------------------------------------------------------------------------

/// Trimmed cell → Null/Bool/Num/Str. `raw` keeps the cell as an
/// untrimmed string. Numbers go through the JSON parser so `1`, `3.5`
/// and `250.00` land exactly where `json::parse_f64` puts them.
pub fn coerceCell(a: *Arena, cell: []const u8, raw: bool) json.Val {
    if (raw) return .{ .str = cell };
    const t = trim(cell);
    if (t.len == 0) return .{ .null = {} };
    if (eqCi(t, "true")) return .{ .boolean = true };
    if (eqCi(t, "false")) return .{ .boolean = false };
    if (eqCi(t, "null")) return .{ .null = {} };
    if (json.parse(a, t)) |v| {
        switch (v) {
            .int, .float => return v,
            else => {},
        }
    } else |_| {}
    return .{ .str = t };
}

fn trim(s: []const u8) []const u8 {
    var b: usize = 0;
    var e: usize = s.len;
    while (b < e and (s[b] == ' ' or s[b] == '\t' or s[b] == '\n' or s[b] == '\r')) b += 1;
    while (e > b and (s[e - 1] == ' ' or s[e - 1] == '\t' or s[e - 1] == '\n' or s[e - 1] == '\r')) e -= 1;
    return s[b..e];
}

fn eqCi(a: []const u8, b: []const u8) bool {
    if (a.len != b.len) return false;
    for (a, b) |x, y| {
        const lx = if (x >= 'A' and x <= 'Z') x + 32 else x;
        const ly = if (y >= 'A' and y <= 'Z') y + 32 else y;
        if (lx != ly) return false;
    }
    return true;
}

// ---------------------------------------------------------------------------
// Delimited parsing — codec.rs::parse_delimited (byte-level, ASCII delims)
// ---------------------------------------------------------------------------

pub fn quotesBalanced(text: []const u8) bool {
    var quoted = false;
    var i: usize = 0;
    while (i < text.len) {
        if (text[i] == '"') {
            if (i + 1 < text.len and text[i + 1] == '"') {
                i += 2;
                continue;
            }
            quoted = !quoted;
        }
        i += 1;
    }
    return !quoted;
}

/// RFC-4180 record splitter over a chunk; cells are slices into `text`
/// (valid as long as `text` is — the scratch arena is reset per line).
pub const Row = []const []const u8;

pub fn parseDelimited(a: *Arena, text: []const u8, delimiter: u8) []Row {
    // Fast path: no quotes and no lone CR → plain split is equivalent
    // (and skips the per-cell state machine for machine-written files).
    if (!containsByte(text, '"') and !hasLoneCr(text)) {
        return splitPlain(a, text, delimiter);
    }
    var rows = RowList.init(a);
    var row = CellList.init(a);
    var cell = Arena.Buf{}; // materialized quoted content (escapes collapsed)
    var span_start: usize = 0; // start of the current unquoted run
    var has_quoted = false;
    var in_quotes = false;
    var after_quote = false; // chars after a closing quote join the cell
    var field_started = false;
    var i: usize = 0;

    const flushCell = struct {
        fn call(
            rowp: *CellList,
            cellp: *Arena.Buf,
            a2: *Arena,
            text2: []const u8,
            span: usize,
            end: usize,
            quoted: *bool,
            started: bool,
        ) void {
            if (!started) {
                rowp.push(text2[span..span]);
            } else if (quoted.*) {
                const cp = a2.dupe(cellp.slice()) catch {
                    rowp.push("");
                    return;
                };
                rowp.push(cp);
                cellp.len = 0;
                quoted.* = false;
            } else {
                rowp.push(text2[span..end]);
            }
        }
    }.call;

    while (i < text.len) {
        const c = text[i];
        if (in_quotes) {
            if (c == '"') {
                if (i + 1 < text.len and text[i + 1] == '"') {
                    cell.appendByte(a, '"') catch {};
                    i += 2;
                    continue;
                }
                in_quotes = false;
                after_quote = true;
                i += 1;
                continue;
            }
            cell.appendByte(a, c) catch {};
            i += 1;
            continue;
        }
        if (c == '"' and !field_started) {
            in_quotes = true;
            field_started = true;
            has_quoted = true;
            cell.len = 0;
            i += 1;
            continue;
        }
        if (c == delimiter) {
            flushCell(&row, &cell, a, text, span_start, i, &has_quoted, field_started or has_quoted);
            span_start = i + 1;
            field_started = false;
            after_quote = false;
            i += 1;
            continue;
        }
        if (c == '\r' or c == '\n') {
            const end = i;
            if (c == '\r' and i + 1 < text.len and text[i + 1] == '\n') i += 1;
            flushCell(&row, &cell, a, text, span_start, end, &has_quoted, field_started or has_quoted);
            rows.push(row.slice());
            row = CellList.init(a);
            span_start = i + 1;
            field_started = false;
            after_quote = false;
            i += 1;
            continue;
        }
        if (after_quote) cell.appendByte(a, c) catch {};
        field_started = true;
        i += 1;
    }
    // trailing flush (split_terminator parity: no empty row after final \n)
    if (field_started or has_quoted or span_start < text.len) {
        flushCell(&row, &cell, a, text, span_start, text.len, &has_quoted, field_started or has_quoted);
        rows.push(row.slice());
    } else if (row.len > 0) {
        rows.push(row.slice());
    }
    return rows.slice();
}

fn splitPlain(a: *Arena, text: []const u8, delimiter: u8) []Row {
    var rows = RowList.init(a);
    var line_start: usize = 0;
    var i: usize = 0;
    while (i <= text.len) {
        const at_end = i == text.len;
        const c = if (at_end) '\n' else text[i];
        if (c == '\n') {
            var end = i;
            if (end > line_start and text[end - 1] == '\r') end -= 1;
            var row = CellList.init(a);
            var cs: usize = line_start;
            var j: usize = line_start;
            while (j <= end) {
                if (j == end) {
                    row.push(text[cs..j]);
                    break;
                }
                if (text[j] == delimiter) {
                    row.push(text[cs..j]);
                    cs = j + 1;
                }
                j += 1;
            }
            rows.push(row.slice());
            line_start = i + 1;
        }
        if (at_end) break;
        i += 1;
    }
    // split_terminator parity: no empty piece after a trailing newline
    if (rows.len > 0 and text.len > 0 and text[text.len - 1] == '\n') {
        const last = rows.slice()[rows.len - 1];
        if (last.len == 1 and last[0].len == 0) rows.len -= 1;
    }
    return rows.slice();
}

fn containsByte(b: []const u8, needle: u8) bool {
    for (b) |c| {
        if (c == needle) return true;
    }
    return false;
}

fn hasLoneCr(bytes: []const u8) bool {
    var i: usize = 0;
    while (i < bytes.len) : (i += 1) {
        if (bytes[i] == '\r' and !(i + 1 < bytes.len and bytes[i + 1] == '\n')) return true;
    }
    return false;
}

const CellList = struct {
    items: []const []const u8 = &.{},
    len: usize = 0,
    arena: *Arena,

    fn init(a: *Arena) CellList {
        return .{ .arena = a };
    }

    fn push(self: *CellList, v: []const u8) void {
        if (self.len == self.items.len) {
            const nc = @max(self.len * 2, 16);
            const bytes = self.arena.alloc(nc * @sizeOf([]const u8)) catch return;
            const sl: [][]const u8 = @alignCast(@ptrCast(bytes));
            if (self.len > 0) @memcpy(sl[0..self.len], self.items[0..self.len]);
            self.items = sl;
        }
        const mut: [][]const u8 = @constCast(self.items);
        mut[self.len] = v;
        self.len += 1;
    }

    fn slice(self: *CellList) []const []const u8 {
        return self.items[0..self.len];
    }
};

const RowList = struct {
    items: []Row = &.{},
    len: usize = 0,
    arena: *Arena,

    fn init(a: *Arena) RowList {
        return .{ .arena = a };
    }

    fn push(self: *RowList, row: Row) void {
        if (self.len == self.items.len) {
            const nc = @max(self.len * 2, 8);
            const bytes = self.arena.alloc(nc * @sizeOf(Row)) catch return;
            const sl: []Row = @alignCast(@ptrCast(bytes));
            if (self.len > 0) @memcpy(sl[0..self.len], self.items[0..self.len]);
            self.items = sl;
        }
        self.items[self.len] = row;
        self.len += 1;
    }

    fn slice(self: *RowList) []Row {
        return self.items[0..self.len];
    }
};

// ---------------------------------------------------------------------------
// Rendering — cell_text / quote_cell / encoders (codec.rs)
// ---------------------------------------------------------------------------

pub fn cellText(a: *Arena, v: ?json.Val) []const u8 {
    const val = v orelse return "";
    switch (val) {
        .null => return "",
        .boolean => |b| return if (b) "true" else "false",
        .int => |n| return intText(a, n),
        .float => |f| return f.raw, // reprints the source spelling, like rust
        .str => |s| return s,
        else => {
            var buf = Arena.Buf{};
            json.writeVal(&buf, a, val) catch return "";
            const cp = a.dupe(buf.slice()) catch return "";
            return cp;
        },
    }
}

fn intText(a: *Arena, n: i64) []const u8 {
    var buf = Arena.Buf{};
    buf.appendInt(a, n) catch return "";
    const cp = a.dupe(buf.slice()) catch return "";
    return cp;
}

pub fn quoteCell(a: *Arena, text: []const u8, delimiter: u8) []const u8 {
    var needs = false;
    for (text) |c| {
        if (c == delimiter or c == '"' or c == '\n' or c == '\r') {
            needs = true;
            break;
        }
    }
    if (!needs) return text;
    var buf = Arena.Buf{};
    buf.appendByte(a, '"') catch return text;
    for (text) |c| {
        if (c == '"') buf.appendByte(a, '"') catch return text;
        buf.appendByte(a, c) catch return text;
    }
    buf.appendByte(a, '"') catch return text;
    const cp = a.dupe(buf.slice()) catch return text;
    return cp;
}

/// First-seen key union: stored header first, then document keys.
pub fn unionHeader(a: *Arena, docs: []const json.Val, stored: []const []const u8) []const []const u8 {
    var out = KeyList.init(a);
    for (stored) |k| {
        if (!keySeen(out.slice(), k)) out.push(k);
    }
    for (docs) |d| {
        if (d == .obj) {
            for (d.obj) |m| {
                if (!keySeen(out.slice(), m.key)) out.push(m.key);
            }
        }
    }
    return out.slice();
}

fn keySeen(keys: []const []const u8, k: []const u8) bool {
    for (keys) |x| {
        if (eql(x, k)) return true;
    }
    return false;
}

const KeyList = struct {
    items: []const []const u8 = &.{},
    len: usize = 0,
    arena: *Arena,

    fn init(a: *Arena) KeyList {
        return .{ .arena = a };
    }

    fn push(self: *KeyList, k: []const u8) void {
        if (self.len == self.items.len) {
            const nc = @max(self.len * 2, 16);
            const bytes = self.arena.alloc(nc * @sizeOf([]const u8)) catch return;
            const sl: [][]const u8 = @alignCast(@ptrCast(bytes));
            if (self.len > 0) @memcpy(sl[0..self.len], self.items[0..self.len]);
            self.items = sl;
        }
        const mut: [] []const u8 = @constCast(self.items);
        mut[self.len] = k;
        self.len += 1;
    }

    fn slice(self: *KeyList) []const []const u8 {
        return self.items[0..self.len];
    }
};

pub fn encode(a: *Arena, docs: []const json.Val, fmt: Format, header: []const []const u8, opts: WriteOpts) []const u8 {
    var out = Arena.Buf{};
    switch (fmt) {
        .ndjson => {
            for (docs) |d| {
                json.writeVal(&out, a, d) catch continue;
                out.appendByte(a, '\n') catch continue;
            }
        },
        .json => {
            if (docs.len == 0) {
                out.append(a, "[]\n") catch {};
                return out.slice();
            }
            out.append(a, "[\n") catch {};
            for (docs, 0..) |d, i| {
                writePretty(&out, a, d, 2) catch continue;
                if (i + 1 < docs.len) out.appendByte(a, ',') catch {};
                out.appendByte(a, '\n') catch {};
            }
            out.append(a, "]\n") catch {};
        },
        .csv => encodeDelimited(&out, a, docs, header, ',', opts),
        .tsv => encodeDelimited(&out, a, docs, header, '\t', opts),
        .txt => encodeTxt(&out, a, docs, opts),
        .toon => {
            const val: json.Val = .{ .arr = @constCast(docs) };
            const t = toon.stringify(a, val) catch return "";
            out.append(a, t) catch {};
            out.appendByte(a, '\n') catch {};
        },
        .yaml => {
            const val: json.Val = .{ .arr = @constCast(docs) };
            const t = yamlz.stringify(a, val) catch return "";
            out.append(a, t) catch {};
            out.appendByte(a, '\n') catch {};
        },
    }
    const cp = a.dupe(out.slice()) catch return "";
    return cp;
}

/// Rows only, for appending to an existing file (header suppressed).
pub fn encodeAppend(a: *Arena, docs: []const json.Val, fmt: Format, header: []const []const u8, opts: WriteOpts) []const u8 {
    var row_opts = opts;
    row_opts.header = false;
    return encode(a, docs, fmt, header, row_opts);
}

fn encodeDelimited(out: *Arena.Buf, a: *Arena, docs: []const json.Val, stored: []const []const u8, delimiter: u8, opts: WriteOpts) void {
    const header = unionHeader(a, docs, stored);
    if (opts.header) {
        for (header, 0..) |h, i| {
            if (i > 0) out.append(a, &[_]u8{delimiter}) catch return;
            const c = quoteCell(a, h, delimiter);
            out.append(a, c) catch return;
        }
        out.appendByte(a, '\n') catch return;
    }
    for (docs) |d| {
        for (header, 0..) |k, i| {
            if (i > 0) out.append(a, &[_]u8{delimiter}) catch return;
            const v = queryGetPath(d, k);
            const c = quoteCell(a, cellText(a, v), delimiter);
            out.append(a, c) catch return;
        }
        out.appendByte(a, '\n') catch return;
    }
}

fn queryGetPath(doc: json.Val, path: []const u8) ?json.Val {
    const q = @import("query.zig");
    return q.getPath(doc, path);
}

fn encodeTxt(out: *Arena.Buf, a: *Arena, docs: []const json.Val, opts: WriteOpts) void {
    const delim: u8 = opts.delimiter orelse ' ';
    for (docs) |d| {
        if (d == .obj) {
            var raw: ?[]const u8 = null;
            for (d.obj) |m| {
                if (eql(m.key, "$0")) {
                    if (m.val == .str) raw = m.val.str;
                    break;
                }
            }
            if (raw) |r| {
                out.append(a, r) catch return;
                out.appendByte(a, '\n') catch return;
                continue;
            }
            var first = true;
            for (d.obj) |m| {
                if (eql(m.key, "$0")) continue;
                if (!isPositionalKey(m.key)) continue;
                if (!first) out.append(a, &[_]u8{delim}) catch return;
                first = false;
                const c = cellText(a, m.val);
                out.append(a, c) catch return;
            }
            out.appendByte(a, '\n') catch return;
        } else {
            const c = cellText(a, d);
            out.append(a, c) catch return;
            out.appendByte(a, '\n') catch return;
        }
    }
}

/// `$` followed by a digit (the TXT positional keys, incl. `$0`).
pub fn isPositionalKey(k: []const u8) bool {
    if (k.len < 2 or k[0] != '$') return false;
    return k[1] >= '0' and k[1] <= '9';
}

/// Minimal pretty writer for `.json` file output (2-space indent).
fn writePretty(out: *Arena.Buf, a: *Arena, v: json.Val, indent: usize) !void {
    switch (v) {
        .obj => |ms| {
            if (ms.len == 0) {
                try out.append(a, "{}");
                return;
            }
            try out.append(a, "{\n");
            for (ms, 0..) |m, i| {
                try indentN(out, a, indent + 2);
                try json.writeString(out, a, m.key);
                try out.append(a, ": ");
                try writePretty(out, a, m.val, indent + 2);
                if (i + 1 < ms.len) try out.appendByte(a, ',');
                try out.appendByte(a, '\n');
            }
            try indentN(out, a, indent);
            try out.append(a, "}");
        },
        .arr => |items| {
            if (items.len == 0) {
                try out.append(a, "[]");
                return;
            }
            try out.append(a, "[\n");
            for (items, 0..) |it, i| {
                try indentN(out, a, indent + 2);
                try writePretty(out, a, it, indent + 2);
                if (i + 1 < items.len) try out.appendByte(a, ',');
                try out.appendByte(a, '\n');
            }
            try indentN(out, a, indent);
            try out.append(a, "]");
        },
        else => try json.writeVal(out, a, v),
    }
}

fn indentN(out: *Arena.Buf, a: *Arena, n: usize) !void {
    var i: usize = 0;
    while (i < n) : (i += 1) try out.appendByte(a, ' ');
}

// ---------------------------------------------------------------------------
// File IO — append / whole-file read / atomic write (store + codec.rs)
// ---------------------------------------------------------------------------

pub const IoError = error{ Io, OutOfMemory };

pub fn writeFile(path: []const u8, bytes: []const u8) IoError!void {
    const fd = sys.open(path, sys.O_WRONLY | sys.O_CREAT | sys.O_TRUNC, 0o644);
    if (fd < 0) return error.Io;
    defer _ = sys.close(@intCast(fd));
    var off: usize = 0;
    while (off < bytes.len) {
        const n = sys.write(@intCast(fd), bytes[off..]);
        if (n <= 0) return error.Io;
        off += @intCast(n);
    }
    _ = sys.fsync(@intCast(fd));
}

pub fn appendFile(path: []const u8, bytes: []const u8) IoError!void {
    const fd = sys.open(path, sys.O_WRONLY | sys.O_CREAT | sys.O_APPEND, 0o644);
    if (fd < 0) return error.Io;
    defer _ = sys.close(@intCast(fd));
    var off: usize = 0;
    while (off < bytes.len) {
        const n = sys.write(@intCast(fd), bytes[off..]);
        if (n <= 0) return error.Io;
        off += @intCast(n);
    }
    _ = sys.fsync(@intCast(fd));
}

/// Whole-file read into the arena (write loads, `.json` inputs).
pub fn readFile(a: *Arena, path: []const u8) IoError![]u8 {
    const fd = sys.open(path, sys.O_RDONLY, 0);
    if (fd < 0) return error.Io;
    defer _ = sys.close(@intCast(fd));
    var cap: usize = 64 * 1024;
    var len: usize = 0;
    var buf = try a.alloc(cap);
    while (true) {
        if (len == cap) {
            const nc = cap * 2;
            const nb = try a.alloc(nc);
            @memcpy(nb[0..len], buf[0..len]);
            buf = nb;
            cap = nc;
        }
        const n = sys.read(@intCast(fd), buf[len..]);
        if (n < 0) return error.Io;
        if (n == 0) break;
        len += @intCast(n);
    }
    return buf[0..len];
}

/// Atomic landing: `<path>.tmp.<pid>` → write → fsync → rename → fsync dir.
pub fn saveAtomic(path: []const u8, bytes: []const u8) IoError!void {
    var tmp_buf: [4200]u8 = undefined;
    const tmp = try tmpName(&tmp_buf, path);
    try writeFile(tmp, bytes);
    if (sys.rename(tmp, path) < 0) {
        _ = sys.unlink(path);
        if (sys.rename(tmp, path) < 0) {
            _ = sys.unlink(tmp);
            return error.Io;
        }
    }
    fsyncDir(path);
}

fn tmpName(buf: *[4200]u8, path: []const u8) IoError![]const u8 {
    var fbs = Fbs{ .buf = buf, .len = 0 };
    fbs.append(path) catch return error.Io;
    fbs.append(".tmp.") catch return error.Io;
    fbs.appendDec(@bitCast(sys.getpid())) catch return error.Io;
    return buf[0..fbs.len];
}

const Fbs = struct {
    buf: *[4200]u8,
    len: usize,

    fn append(self: *Fbs, s: []const u8) error{Io}!void {
        if (self.len + s.len > self.buf.len) return error.Io;
        @memcpy(self.buf[self.len..][0..s.len], s);
        self.len += s.len;
    }

    fn appendDec(self: *Fbs, v: u32) error{Io}!void {
        var tmp: [10]u8 = undefined;
        var n: usize = 0;
        var x = v;
        if (x == 0) {
            tmp[0] = '0';
            n = 1;
        }
        while (x > 0) : (x /= 10) {
            tmp[n] = @intCast('0' + (x % 10));
            n += 1;
        }
        var i: usize = n;
        while (i > 0) {
            i -= 1;
            try self.append(&[_]u8{tmp[i]});
        }
    }
};

/// fsync the directory holding `path` (no-op where dirs cannot sync).
pub fn fsyncDir(path: []const u8) void {
    var dir_buf: [4096]u8 = undefined;
    const dir = parentDir(&dir_buf, path) orelse return;
    const fd = sys.open(dir, sys.O_RDONLY | sys.O_DIRECTORY, 0);
    if (fd < 0) return;
    _ = sys.fsync(@intCast(fd));
    _ = sys.close(@intCast(fd));
}

fn parentDir(buf: *[4096]u8, path: []const u8) ?[]const u8 {
    var slash: isize = @intCast(path.len);
    while (slash > 0) {
        slash -= 1;
        if (path[@intCast(slash)] == '/') break;
    }
    if (slash == 0 and (path.len == 0 or path[0] != '/')) return null;
    if (slash == 0) return "/";
    if (path.len > buf.len) return null;
    @memcpy(buf[0..@intCast(slash)], path[0..@intCast(slash)]);
    return buf[0..@intCast(slash)];
}

/// create -p semantics: every prefix of `dir` gets mkdir'd.
pub fn createDirAll(dir: []const u8) IoError!void {
    var i: usize = 0;
    while (i < dir.len) : (i += 1) {
        if (dir[i] == '/' and i > 0 and !(@import("builtin").os.tag == .windows and i == 2 and dir[1] == ':')) {
            if (sys.mkdir(dir[0..i], 0o755) < 0) {
                if (!sys.is_dir(dir[0..i])) return error.Io;
            }
        }
    }
    if (sys.mkdir(dir, 0o755) < 0 and !sys.is_dir(dir)) return error.Io;
}
