// Command-line grammar and dispatch — mirrors mosql-file's cli.rs:
//
//   mosql-zig <file> <command> [args...] [flags...]
//   mosql-zig --help | --version
//
// exit codes: 0 ok · 1 runtime (engine/IO) · 2 usage (flags, JSON parse)

const sys = @import("sys.zig");
const mem = @import("mem.zig");
const json = @import("json.zig");
const query = @import("query.zig");
const exec = @import("exec.zig");
const codec = @import("codec.zig");
const Arena = mem.Arena;

const VERSION = "mosql-zig 0.1.0";

pub const HELP =
    \\mosql-zig — MongoDB-compatible queries over flat files (pure zig, no std)
\\
\\USAGE
\\  mosql-zig <file> <command> [args...] [flags...]
\\
\\COMMANDS
\\  find [query] [select]        find documents (JSON array on stdout)
\\  find-one [query] [select]    first matching document (null when none)
\\  count [query]                number of matching documents
\\  distinct <field> [query]     distinct values of a field
\\
\\FLAGS
\\  --select <json|a,b>          projection
\\  --sort <json>                sort spec, e.g. {"age":-1}
\\  --skip <n> --limit <n>       windowing
\\  --distinct                   dedupe results (find / count)
\\  --out <json|ndjson>          output encoding (default json)
\\  --pretty                     indented output
\\  --help --version
\\
\\EXIT
\\  0 ok · 1 runtime error · 2 usage error
\\
\\M1 scope: NDJSON/JSON files; $regex/$expr land in later milestones.
\\
;

pub fn run(args: []const []const u8) u8 {
    var arena = Arena.init();
    var line_arena = Arena.init();

    // flags
    var select_flag: ?[]const u8 = null;
    var sort_flag: ?[]const u8 = null;
    var skip: i64 = 0;
    var limit: ?i64 = null;
    var dedupe = false;
    var out_fmt: ?codec.Format = null; // --out (null = json)
    var pretty = false;
    var raw = false;
    var no_header = false;
    var delimiter: ?u8 = null;
    var write_to: ?[]const u8 = null;
    var in_fmt: ?codec.Format = null; // --format / --in
    var pos = ArrayList{};
    var i: usize = 1; // skip argv[0]
    while (i < args.len) : (i += 1) {
        const a = args[i];
        if (eql(a, "--help") or eql(a, "-h")) {
            _ = sys.write(sys.STDOUT, HELP);
            return 0;
        } else if (eql(a, "--version")) {
            _ = sys.write(sys.STDOUT, VERSION ++ "\n");
            return 0;
        } else if (eql(a, "--distinct")) {
            dedupe = true;
        } else if (eql(a, "--pretty")) {
            pretty = true;
        } else if (eql(a, "--select") or eql(a, "--sort") or eql(a, "--skip") or eql(a, "--limit") or eql(a, "--out")) {
            i += 1;
            if (i >= args.len) return usage(a);
            const v = args[i];
            if (eql(a, "--select")) select_flag = v else if (eql(a, "--sort")) sort_flag = v else if (eql(a, "--skip")) {
                skip = parseI64(v) orelse return usage("--skip needs a number");
            } else if (eql(a, "--limit")) {
                limit = parseI64(v) orelse return usage("--limit needs a number");
            } else {
                out_fmt = parseFormat(v) orelse return fail("--out supports json|ndjson|csv|tsv|txt", 2);
            }
        } else if (eql(a, "--raw")) {
            raw = true;
        } else if (eql(a, "--no-header")) {
            no_header = true;
        } else if (eql(a, "-d") or eql(a, "--delim") or eql(a, "--delimiter")) {
            i += 1;
            if (i >= args.len) return usage(a);
            const v = args[i];
            if (v.len != 1) return fail("--delimiter needs a single character", 2);
            delimiter = v[0];
        } else if (eql(a, "--write")) {
            i += 1;
            if (i >= args.len) return usage(a);
            write_to = args[i];
        } else if (eql(a, "--format") or eql(a, "--in")) {
            i += 1;
            if (i >= args.len) return usage(a);
            in_fmt = parseFormat(args[i]) orelse return fail("--format supports ndjson|json|csv|tsv|txt", 2);
        } else if (a.len > 0 and a[0] == '-') {
            return usage("unknown flag");
        } else {
            tryAppend(&pos, &arena, a) catch return oom();
        }
    }

    if (pos.len < 2) return usage("needs <file> <command>");
    const file = pos.slice()[0];
    const cmd = pos.slice()[1];
    const cmdargs = pos.slice()[2..];

    const op: exec.Op = if (eql(cmd, "find"))
        .find
    else if (eql(cmd, "find-one"))
        .find_one
    else if (eql(cmd, "count"))
        .count
    else if (eql(cmd, "distinct"))
        .distinct
    else
        return usage("unknown command");

    // query
    var q: json.Val = .{ .null = {} };
    if (op == .distinct) {
        if (cmdargs.len < 1) return usage("distinct needs <field>");
    }
    const query_pos: usize = if (op == .distinct) 1 else 0;
    if (cmdargs.len > query_pos) {
        q = json.parse(&arena, cmdargs[query_pos]) catch return fail("invalid query JSON", 2);
    }

    // select: positional after query, else --select flag
    var select: ?exec.Select = null;
    const sel_src: ?[]const u8 = blk: {
        if (op == .distinct) break :blk null; // field arg owns projection
        if (cmdargs.len > query_pos + 1) break :blk cmdargs[query_pos + 1];
        break :blk select_flag;
    };
    if (sel_src) |s| {
        select = parseSelect(&arena, s) catch |e| switch (e) {
            error.BadSelect => return fail(select_err, 2),
            error.OutOfMemory => return oom(),
        };
    }

    // sort
    var sort_keys: []const query.SortKey = &.{};
    if (sort_flag) |sf| {
        // rust: the flag parses as JSON when it can, else is a Val::Str
        // ("name", "-age,name") — parse_sort handles all three shapes.
        const spec = json.parse(&arena, sf) catch @as(json.Val, .{ .str = sf }); // argv outlives the run
        sort_keys = query.parseSort(&arena, spec) catch return fail(query.err_msg, 2);
    }

    const opts = exec.Options{
        .skip = skip,
        .limit = limit,
        .dedupe = dedupe,
        .sort = sort_keys,
        .select = select,
        .distinct_field = if (op == .distinct) cmdargs[0] else "",
    };

    const scan = exec.ScanOpts{
        .fmt = in_fmt orelse codec.fromPath(file) orelse .ndjson,
        .ropts = .{ .raw = raw, .no_header = no_header, .delimiter = delimiter },
    };
    const outcome = exec.run(&arena, &line_arena, file, op, q, opts, scan) catch |e| switch (e) {
        error.Io => return fail("cannot open file", 1),
        error.Corrupt => return fail("invalid JSON record (not the final line)", 1),
        error.BadQuery => {
            if (query.err_msg.len > 0) return fail(query.err_msg, 1);
            var buf: [256]u8 = undefined;
            const msg = concat3(&buf, "unknown query operator ", query.lastBadOp());
            return fail(msg, 1);
        },
        error.OutOfMemory => return oom(),
    };

    // payload key order (first-seen union) for output
    var order = OrderList{};
    buildOrder(&order, &arena, outcome.data);

    return emit(&arena, outcome.data, order.slice(), out_fmt, write_to, pretty);
}

// ---------------------------------------------------------- select

var select_err: []const u8 = "";

fn parseSelect(arena: *Arena, src: []const u8) error{ BadSelect, OutOfMemory }!exec.Select {
    const t = trim(src);
    if (t.len == 0) return error.BadSelect;
    if (t[0] == '{') {
        const v = json.parse(arena, t) catch {
            select_err = "invalid select JSON";
            return error.BadSelect;
        };
        switch (v) {
            .obj => |members| {
                if (members.len == 0) {
                    select_err = "select needs at least one field";
                    return error.BadSelect;
                }
                var include = false;
                var mode_set = false;
                for (members) |m| {
                    const truth = truthy(m.val);
                    if (!mode_set) {
                        include = truth;
                        mode_set = true;
                    } else if (include != truth) {
                        select_err = "cannot mix include and exclude in --select";
                        return error.BadSelect;
                    }
                    if (m.key.len > 0 and hasDot(m.key)) {
                        select_err = "nested --select paths land in M2";
                        return error.BadSelect;
                    }
                }
                var keys: []const []const u8 = &.{};
                for (members) |m| {
                    keys = try appendStr(arena, keys, m.key);
                }
                return .{ .mode = if (include) .include else .exclude, .keys = keys };
            },
            else => {
                select_err = "--select must be a JSON object";
                return error.BadSelect;
            },
        }
    }
    // comma list: a,b,c → include
    var keys: []const []const u8 = &.{};
    var start: usize = 0;
    while (start <= t.len) {
        var end = start;
        while (end < t.len and t[end] != ',') end += 1;
        const part = trim(t[start..end]);
        if (part.len > 0) keys = try appendStr(arena, keys, part);
        if (end >= t.len) break;
        start = end + 1;
    }
    if (keys.len == 0) {
        select_err = "select needs at least one field";
        return error.BadSelect;
    }
    return .{ .mode = .include, .keys = keys };
}

fn truthy(v: json.Val) bool {
    return switch (v) {
        .null => false,
        .boolean => |b| b,
        .int => |i| i != 0,
        .float => |f| f.v != 0,
        .str => |s| s.len > 0,
        else => true,
    };
}

fn hasDot(s: []const u8) bool {
    for (s) |c| {
        if (c == '.') return true;
    }
    return false;
}

// ----------------------------------------------------------- output

fn parseFormat(v: []const u8) ?codec.Format {
    if (eql(v, "ndjson")) return .ndjson;
    if (eql(v, "json")) return .json;
    if (eql(v, "csv")) return .csv;
    if (eql(v, "tsv")) return .tsv;
    if (eql(v, "txt")) return .txt;
    return null;
}

fn emit(arena: *Arena, data: json.Val, order: []const []const u8, out_fmt: ?codec.Format, write_to: ?[]const u8, pretty: bool) u8 {
    if (write_to) |dest| {
        // rust emit(): --write takes its format from the destination's
        // extension and refuses to disagree with an explicit --out.
        const dest_fmt = codec.fromPath(dest) orelse
            return fail("--write needs a known extension, got no extension", 2);
        if (out_fmt) |explicit| {
            if (explicit != dest_fmt) {
                var buf: [256]u8 = undefined;
                const msg = concatWriteConflict(&buf, dest, codec.name(explicit));
                return fail(msg, 2);
            }
        }
        const text = renderFmt(arena, data, order, dest_fmt, pretty);
        codec.saveAtomic(dest, text) catch return fail("cannot write destination", 1);
        return 0;
    }
    return renderStdout(arena, data, order, out_fmt, pretty);
}

fn concatWriteConflict(buf: *[256]u8, dest: []const u8, explicit: []const u8) []const u8 {
    var fbs = Fb{ .buf = buf, .len = 0 };
    fbs.append("--write '") catch return "--write/--out conflict";
    fbs.append(dest) catch return "--write/--out conflict";
    fbs.append("' disagrees with --out ") catch return "--write/--out conflict";
    fbs.append(explicit) catch return "--write/--out conflict";
    fbs.append(": drop one of them") catch return "--write/--out conflict";
    return buf[0..fbs.len];
}

const Fb = struct {
    buf: *[256]u8,
    len: usize,
    fn append(self: *Fb, s: []const u8) error{OutOfMemory}!void {
        if (self.len + s.len > self.buf.len) return error.OutOfMemory;
        @memcpy(self.buf[self.len..][0..s.len], s);
        self.len += s.len;
    }
};

/// The exact bytes a command prints (or writes with --write).
fn renderFmt(arena: *Arena, data: json.Val, order: []const []const u8, fmt: codec.Format, pretty: bool) []const u8 {
    switch (fmt) {
        .json, .ndjson => {
            var out = Arena.Buf{};
            if (fmt == .json and pretty) {
                writePretty(&out, arena, data, order, 0) catch return "";
                out.appendByte(arena, '\n') catch return "";
            } else if (fmt == .ndjson) {
                switch (data) {
                    .arr => |items| {
                        for (items) |item| {
                            writeInOrder(&out, arena, item, order) catch return "";
                            out.appendByte(arena, '\n') catch return "";
                        }
                    },
                    else => {
                        writeInOrder(&out, arena, data, order) catch return "";
                        out.appendByte(arena, '\n') catch return "";
                    },
                }
            } else {
                writeInOrder(&out, arena, data, order) catch return "";
                out.appendByte(arena, '\n') catch return "";
            }
            const cp = arena.dupe(out.slice()) catch return "";
            return cp;
        },
        .csv, .tsv, .txt => {
            // Flat output: only an array of documents makes rows; anything
            // else (a count, find-one null) falls back to compact JSON.
            if (data != .arr) {
                var out = Arena.Buf{};
                writeInOrder(&out, arena, data, order) catch return "";
                out.appendByte(arena, '\n') catch return "";
                const cp = arena.dupe(out.slice()) catch return "";
                return cp;
            }
            return codec.encode(arena, data.arr, fmt, &.{}, .{});
        },
    }
}

fn renderStdout(arena: *Arena, data: json.Val, order: []const []const u8, out_fmt: ?codec.Format, pretty: bool) u8 {
    const text = renderFmt(arena, data, order, out_fmt orelse .json, pretty);
    _ = sys.write(sys.STDOUT, text);
    return 0;
}

fn emitOld(arena: *Arena, data: json.Val, order: []const []const u8, ndjson: bool, pretty: bool) u8 {
    var out = Arena.Buf{};
    if (pretty) {
        writePretty(&out, arena, data, order, 0) catch return oom();
        out.appendByte(arena, '\n') catch return oom();
    } else if (ndjson) {
        switch (data) {
            .arr => |items| {
                for (items) |item| {
                    writeInOrder(&out, arena, item, order) catch return oom();
                    out.appendByte(arena, '\n') catch return oom();
                }
            },
            else => {
                writeInOrder(&out, arena, data, order) catch return oom();
                out.appendByte(arena, '\n') catch return oom();
            },
        }
    } else {
        writeInOrder(&out, arena, data, order) catch return oom();
        out.appendByte(arena, '\n') catch return oom();
    }
    _ = sys.write(sys.STDOUT, out.slice());
    return 0;
}

/// serialize_in_order: top-level keys follow `order` (first-seen union),
/// everything else falls back to insertion order (json.rs write_value).
fn writeInOrder(out: *Arena.Buf, arena: *Arena, v: json.Val, order: []const []const u8) !void {
    switch (v) {
        .arr => |items| {
            try out.appendByte(arena, '[');
            for (items, 0..) |item, idx| {
                if (idx != 0) try out.appendByte(arena, ',');
                try writeInOrder(out, arena, item, order);
            }
            try out.appendByte(arena, ']');
        },
        .obj => |members| {
            try out.appendByte(arena, '{');
            var first = true;
            for (order) |key| {
                for (members) |m| {
                    if (eql(m.key, key)) {
                        if (!first) try out.appendByte(arena, ',');
                        first = false;
                        try json.writeString(out, arena, m.key);
                        try out.appendByte(arena, ':');
                        try writeInOrder(out, arena, m.val, order); // nested: insertion
                    }
                }
            }
            // any keys the union missed (defensive)
            for (members) |m| {
                if (!inList(order, m.key)) {
                    if (!first) try out.appendByte(arena, ',');
                    first = false;
                    try json.writeString(out, arena, m.key);
                    try out.appendByte(arena, ':');
                    try writeInOrder(out, arena, m.val, order);
                }
            }
            try out.appendByte(arena, '}');
        },
        else => try json.writeVal(out, arena, v),
    }
}

fn writePretty(out: *Arena.Buf, arena: *Arena, v: json.Val, order: []const []const u8, depth: usize) !void {
    switch (v) {
        .arr => |items| {
            if (items.len == 0) {
                try out.append(arena, "[]");
                return;
            }
            try out.append(arena, "[\n");
            for (items, 0..) |item, idx| {
                try indent(out, arena, depth + 1);
                try writePretty(out, arena, item, order, depth + 1);
                if (idx + 1 < items.len) try out.appendByte(arena, ',');
                try out.appendByte(arena, '\n');
            }
            try indent(out, arena, depth);
            try out.appendByte(arena, ']');
        },
        .obj => |members| {
            if (members.len == 0) {
                try out.append(arena, "{}");
                return;
            }
            try out.append(arena, "{\n");
            var printed: usize = 0;
            const total = members.len;
            for (order) |key| {
                for (members) |m| {
                    if (eql(m.key, key)) {
                        try indent(out, arena, depth + 1);
                        try json.writeString(out, arena, m.key);
                        try out.append(arena, ": ");
                        try writePretty(out, arena, m.val, order, depth + 1);
                        printed += 1;
                        if (printed < total) try out.appendByte(arena, ',');
                        try out.appendByte(arena, '\n');
                    }
                }
            }
            for (members) |m| {
                if (!inList(order, m.key)) {
                    try indent(out, arena, depth + 1);
                    try json.writeString(out, arena, m.key);
                    try out.append(arena, ": ");
                    try writePretty(out, arena, m.val, order, depth + 1);
                    printed += 1;
                    if (printed < total) try out.appendByte(arena, ',');
                    try out.appendByte(arena, '\n');
                }
            }
            try indent(out, arena, depth);
            try out.appendByte(arena, '}');
        },
        else => try json.writeVal(out, arena, v),
    }
}

fn indent(out: *Arena.Buf, arena: *Arena, depth: usize) !void {
    for (0..depth * 2) |_| try out.appendByte(arena, ' ');
}

// ----------------------------------------------------------- helpers

const OrderList = struct {
    items: [256][]const u8 = undefined,
    len: usize = 0,

    fn push(self: *OrderList, k: []const u8) void {
        if (self.len >= self.items.len) return;
        self.items[self.len] = k;
        self.len += 1;
    }

    fn slice(self: *OrderList) []const []const u8 {
        return self.items[0..self.len];
    }
};

fn buildOrder(order: *OrderList, arena: *Arena, data: json.Val) void {
    _ = arena;
    switch (data) {
        .arr => |items| {
            for (items) |item| {
                switch (item) {
                    .obj => |members| {
                        for (members) |m| {
                            if (!orderHas(order, m.key)) order.push(m.key);
                        }
                    },
                    else => {},
                }
            }
        },
        .obj => |members| {
            for (members) |m| {
                if (!orderHas(order, m.key)) order.push(m.key);
            }
        },
        else => {},
    }
}

fn orderHas(order: *OrderList, k: []const u8) bool {
    for (order.slice()) |x| {
        if (eql(x, k)) return true;
    }
    return false;
}

fn inList(list: []const []const u8, k: []const u8) bool {
    for (list) |x| {
        if (eql(x, k)) return true;
    }
    return false;
}

const ArrayList = struct {
    storage: [32][]const u8 = undefined,
    len: usize = 0,

    fn slice(self: *ArrayList) []const []const u8 {
        return self.storage[0..self.len];
    }
};

fn tryAppend(list: *ArrayList, arena: *Arena, s: []const u8) !void {
    _ = arena;
    if (list.len >= list.storage.len) return error.OutOfMemory;
    list.storage[list.len] = s;
    list.len += 1;
}

fn appendStr(arena: *Arena, list: []const []const u8, s: []const u8) ![]const []const u8 {
    const bytes = try arena.alloc((list.len + 1) * @sizeOf([]const u8));
    const out: []const []const u8 = @ptrCast(@alignCast(bytes));
    // const-cast dance: build via non-const view
    const mut: [] []const u8 = @ptrCast(@alignCast(@constCast(out)));
    if (list.len > 0) @memcpy(mut[0..list.len], list);
    mut[list.len] = s;
    return mut[0 .. list.len + 1];
}

fn parseI64(s: []const u8) ?i64 {
    if (s.len == 0) return null;
    var neg = false;
    var i: usize = 0;
    if (s[0] == '-') {
        neg = true;
        i = 1;
        if (s.len == 1) return null;
    }
    var v: i64 = 0;
    while (i < s.len) : (i += 1) {
        const c = s[i];
        if (c < '0' or c > '9') return null;
        v = v * 10 + (c - '0');
        if (v < 0) return null;
    }
    return if (neg) -v else v;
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
    var b: usize = s.len;
    while (a < b and (s[a] == ' ' or s[a] == '\t' or s[a] == '\n' or s[a] == '\r')) a += 1;
    while (b > a and (s[b - 1] == ' ' or s[b - 1] == '\t' or s[b - 1] == '\n' or s[b - 1] == '\r')) b -= 1;
    return s[a..b];
}

fn concat3(buf: []u8, a: []const u8, b: []const u8) []const u8 {
    if (a.len + b.len > buf.len) return a;
    @memcpy(buf[0..a.len], a);
    @memcpy(buf[a.len..][0..b.len], b);
    return buf[0 .. a.len + b.len];
}

fn usage(what: []const u8) u8 {
    var buf: [256]u8 = undefined;
    const msg = concat3(&buf, "usage: ", what);
    // fall back if concat truncated
    _ = fail(msg, 2);
    return 2;
}

fn fail(message: []const u8, code: u8) u8 {
    var buf: [320]u8 = undefined;
    const prefix = "mosql-zig: ";
    var i: usize = 0;
    @memcpy(buf[0..prefix.len], prefix);
    i = prefix.len;
    const n = @min(message.len, buf.len - i - 1);
    @memcpy(buf[i..][0..n], message[0..n]);
    i += n;
    buf[i] = '\n';
    i += 1;
    _ = sys.write(sys.STDERR, buf[0..i]);
    return code;
}

fn oom() u8 {
    _ = fail("out of memory", 1);
    return 1;
}
