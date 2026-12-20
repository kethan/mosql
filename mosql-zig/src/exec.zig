// Execution: stream the file, match, window (sort → dedupe → skip →
// limit), shape the outcome. Policies mirror Rust:
//  * torn LAST record (no trailing newline) → dropped with a stderr
//    warning; corruption elsewhere → hard error (recreation.md §formats);
//  * find-one implies limit = min(limit or 1, 1) (store.rs);
//  * count applies skip-then-limit (c569f4f);
//  * --distinct dedupes serialized forms (store::dedupe) / values for
//    the `distinct` op (projection then dedupe).

const sys = @import("sys.zig");
const mem = @import("mem.zig");
const json = @import("json.zig");
const toon = @import("toon.zig");
const fastmod = @import("fast.zig");
const yaml = @import("yaml.zig");
const query = @import("query.zig");
const codec = @import("codec.zig");
const Arena = mem.Arena;
const Val = json.Val;

pub const Op = enum { find, find_one, count, distinct, all };

pub const Select = struct {
    mode: enum { include, exclude },
    keys: []const []const u8,
};

pub const Options = struct {
    skip: i64 = 0,
    limit: ?i64 = null,
    dedupe: bool = false,
    sort: []const query.SortKey = &.{},
    select: ?Select = null,
    distinct_field: []const u8 = "",
};

pub const Outcome = struct {
    data: Val,
    order: []const []const u8 = &.{}, // payload key order for output
    fast: ?*FastOut = null, // pre-scanned find output (see fast.zig)
};

/// One find result: a raw passthrough line (byte-identical to source)
/// or a slow-parsed document. `order` is the payload-order union built
/// during the scan — exactly what cli.buildOrder would have computed.
pub const FastItem = struct {
    raw: []const u8 = "",
    doc: ?Val = null,
};

pub const FastOut = struct {
    items: []FastItem,
    order: [][]const u8,
};

pub const RunError = error{
    Io,
    Corrupt,
    BadQuery,
    OutOfMemory,
};

var read_buf: [1024 * 1024]u8 = undefined;

pub const ScanOpts = struct {
    fmt: codec.Format = .ndjson,
    ropts: codec.ReadOpts = .{},
    // Set only by the CLI for direct file commands whose output is the
    // compact-json/ndjson stdout stream (see cli.zig) — serve/rest/schema
    // keep the slow engine so Outcome.data stays authoritative.
    allow_fast: bool = false,
};

pub fn run(
    arena: *Arena,
    line_arena: *Arena,
    path: []const u8,
    op: Op,
    q: Val,
    opts: Options,
    scan: ScanOpts,
) RunError!Outcome {
    corrupt_pending = false;
    corrupt_msg = "";
    query.err_msg = "";
    switch (scan.fmt) {
        .ndjson => return runNdjson(arena, line_arena, path, op, q, opts, scan),
        .json => return runJson(arena, line_arena, path, op, q, opts, scan),
        .toon => return runToon(arena, line_arena, path, op, q, opts, scan),
        .yaml => return runYaml(arena, line_arena, path, op, q, opts, scan),
        .csv, .tsv, .txt => return runDelimited(arena, line_arena, path, op, q, opts, scan),
    }
}

/// `.json` is one value (array of docs, or a single doc): parse it whole.
fn runJson(
    arena: *Arena,
    line_arena: *Arena,
    path: []const u8,
    op: Op,
    q: Val,
    opts: Options,
    scan: ScanOpts,
) RunError!Outcome {
    _ = line_arena;
    _ = scan;
    const text = codec.readFile(arena, path) catch return error.Io;
    const v = json.parse(arena, text) catch {
        var ln: usize = 1;
        const upto = @min(json.perr_i, text.len);
        for (text[0..upto]) |c| {
            if (c == '\n') ln += 1;
        }
        setCorrupt(ln);
        return error.Corrupt;
    };
    return runWholeDoc(arena, v, op, q, opts);
}

/// Whole-document formats (json/toon/yaml) share the op pipeline once the
/// file has decoded to one value: an array of docs, or a single doc.
fn runWholeDoc(
    arena: *Arena,
    v: Val,
    op: Op,
    q: Val,
    opts: Options,
) RunError!Outcome {
    var docs = ValVec.init(arena);
    var values = ValVec.init(arena);
    var unique: ?*UniqSet = null;
    if (opts.dedupe and op == .count) unique = try UniqSet.init(arena);
    var total: i64 = 0;
    const match_all = query.isMatchAll(q);

    var items: []Val = &.{};
    switch (v) {
        .arr => |xs| items = xs,
        else => {
            const one = try allocVals(arena, 1);
            one[0] = v;
            items = one;
        },
    }
    for (items) |raw_doc| {
        const doc = normalizeDoc(arena, raw_doc);
        const stop = try handleDoc(arena, doc, &docs, &values, &unique, &total, op, q, opts, match_all, true);
        if (stop) break;
    }
    return finish(arena, op, q, opts, docs, values, unique, total);
}

/// `.toon` whole-document decode (extension format, checkpoint #8).
fn runToon(
    arena: *Arena,
    line_arena: *Arena,
    path: []const u8,
    op: Op,
    q: Val,
    opts: Options,
    scan: ScanOpts,
) RunError!Outcome {
    _ = line_arena;
    _ = scan;
    const text = codec.readFile(arena, path) catch return error.Io;
    const v = toon.parse(arena, text) catch |e| switch (e) {
        error.BadToon => {
            setCorruptText(toon.derr_line, toon.derr_msg);
            return error.Corrupt;
        },
        error.OutOfMemory => return error.OutOfMemory,
    };
    return runWholeDoc(arena, v, op, q, opts);
}

/// `.yaml` whole-document decode (extension format, checkpoint #8).
fn runYaml(
    arena: *Arena,
    line_arena: *Arena,
    path: []const u8,
    op: Op,
    q: Val,
    opts: Options,
    scan: ScanOpts,
) RunError!Outcome {
    _ = line_arena;
    _ = scan;
    const text = codec.readFile(arena, path) catch return error.Io;
    const v = yaml.parse(arena, text) catch |e| switch (e) {
        error.BadYaml => {
            setCorruptText(yaml.derr_line, yaml.derr_msg);
            return error.Corrupt;
        },
        error.OutOfMemory => return error.OutOfMemory,
    };
    return runWholeDoc(arena, v, op, q, opts);
}

// ---------------------------------------------------------------------------
// Fast path (fast.zig): validating scan + targeted extraction instead of a
// full parse per line. Byte-identical outputs — every uncertain line falls
// back to the existing engine, and corrupt ordering is preserved because
// every line is still validated (or parsed) in stream order.
// ---------------------------------------------------------------------------

const FastMode = enum { off, filter, distinct, sortk };

const FastState = struct {
    mode: FastMode = .off,
    pred: fastmod.Pred = .{},
    sort_field: []const u8 = "",
    sort_desc: bool = false,
    heap: []fastmod.Cand = &.{},
    hn: usize = 0,
    match_idx: usize = 0,
    items: []FastItem = &.{},
    items_len: usize = 0,
    items_cap: usize = 0,
    order: [256][]const u8 = undefined,
    norder: usize = 0,
    need_restart: bool = false,

    fn want(self: *const FastState) ?[]const u8 {
        return switch (self.mode) {
            .off => null,
            .filter => if (self.pred.kind == .cmp) self.pred.field else null,
            .distinct => self.pred.field,
            .sortk => self.sort_field,
        };
    }

    fn active(self: *const FastState) bool {
        return self.mode != .off;
    }

    fn pushItem(self: *FastState, arena: *Arena, it: FastItem) !void {
        if (self.items_len == self.items_cap) {
            const ncap = if (self.items_cap == 0) 1024 else self.items_cap * 2;
            const grown = try allocSlice(arena, FastItem, ncap);
            if (self.items_len > 0) @memcpy(grown[0..self.items_len], self.items);
            self.items = grown[0..self.items_len];
            self.items_cap = ncap;
        }
        self.items[self.items_len] = it;
        self.items_len += 1;
    }

    /// First-seen key union, capped at 256 with silent drop — byte-for-byte
    /// what cli.OrderList.push does (it drops beyond 256 too).
    fn orderAdd(self: *FastState, arena: *Arena, key: []const u8) !void {
        for (self.order[0..self.norder]) |k| {
            if (codec.eql(k, key)) return;
        }
        if (self.norder >= self.order.len) return;
        self.order[self.norder] = try arena.dupe(key);
        self.norder += 1;
    }
};

fn fastInit(arena: *Arena, op: Op, q: Val, opts: Options, match_all: bool, sc: ScanOpts) FastState {
    var st = FastState{};
    if (!sc.allow_fast) return st;
    if (opts.dedupe or opts.select != null) return st;
    switch (op) {
        // match-all count already skips parsing entirely in handleLine;
        // only filtered counts gain from the scanner.
        .count => {
            if (match_all) return st;
            const p = fastmod.plan(q) orelse return st;
            if (p.kind != .cmp) return st;
            st.pred = p;
            st.mode = .filter;
        },
        .distinct => {
            if (!match_all) return st;
            if (opts.distinct_field.len == 0) return st;
            for (opts.distinct_field) |c| {
                if (c == '.') return st; // dotted path → slow
            }
            st.pred = .{ .kind = .always };
            st.pred.field = opts.distinct_field;
            st.mode = .distinct;
        },
        .find => {
            const p = if (match_all) fastmod.Pred{ .kind = .always } else fastmod.plan(q) orelse return st;
            st.pred = p;
            if (opts.sort.len > 0) {
                if (opts.sort.len != 1) return st;
                const sk = opts.sort[0];
                for (sk.field) |c| {
                    if (c == '.') return st;
                }
                const lim = opts.limit orelse return st; // sort needs a bounded window
                if (lim < 0) return st;
                const skip: usize = if (opts.skip > 0) @intCast(opts.skip) else 0;
                const k = skip + @as(usize, @intCast(lim));
                if (k == 0 or k > 100_000) return st;
                if (p.kind == .cmp and !codec.eql(p.field, sk.field)) return st; // two fields → slow
                st.mode = .sortk;
                st.sort_field = sk.field;
                st.sort_desc = sk.desc;
                st.heap = allocSlice(arena, fastmod.Cand, k) catch return FastState{};
                st.hn = 0;
            } else {
                st.mode = .filter;
            }
        },
        .find_one => {
            if (opts.sort.len > 0 or opts.skip > 0) return st;
            const p = if (match_all) fastmod.Pred{ .kind = .always } else fastmod.plan(q) orelse return st;
            st.pred = p;
            st.mode = .filter;
        },
        .all => return st,
    }
    return st;
}

/// Passthrough eligibility: a flat, canonical, duplicate-free object line
/// renders byte-identically to its source (top-level order = file order,
/// no nested objects to re-sort, no escapes/whitespace/float forms for the
/// renderer to canonicalize).
fn passthroughOk(sc: *const fastmod.Scan) bool {
    return sc.obj_root and !sc.nested and !sc.dup and !sc.has_bs and !sc.ws and !sc.badnum and sc.nkeys < sc.keys.len;
}

/// Passthrough is also only safe when this doc's source key order equals
/// its rendering under the union order: old keys must appear in union
/// order, and once a not-yet-seen key shows up everything after it must
/// be new too (the union appends new keys at the end — future docs can
/// never interleave them). Otherwise the slow renderer must re-sort.
fn orderOk(st: *FastState, keys: []const []const u8) bool {
    var seen_new = false;
    var last_old: i64 = -1;
    for (keys) |k| {
        var pos: i64 = -1;
        for (st.order[0..st.norder], 0..) |u, i| {
            if (codec.eql(u, k)) {
                pos = @intCast(i);
                break;
            }
        }
        if (pos >= 0) {
            if (seen_new) return false;
            if (pos < last_old) return false;
            last_old = pos;
        } else {
            seen_new = true;
        }
    }
    return true;
}

/// orderOk + orderAdd in one pass: check compatibility while queueing
/// not-yet-seen keys, then append them (append-only — safe because the
/// caller only invokes this after the check can still pass).
fn orderOkAdd(st: *FastState, arena: *Arena, keys: []const []const u8) !bool {
    var seen_new = false;
    var last_old: i64 = -1;
    var newk: [48][]const u8 = undefined;
    var nn: usize = 0;
    for (keys) |k| {
        var pos: i64 = -1;
        for (st.order[0..st.norder], 0..) |u, i| {
            if (codec.eql(u, k)) {
                pos = @intCast(i);
                break;
            }
        }
        if (pos >= 0) {
            if (seen_new or pos < last_old) return false;
            last_old = pos;
        } else {
            seen_new = true;
            if (nn < newk.len) {
                newk[nn] = k;
                nn += 1;
            } // beyond 48 new keys: dropped (256-cap parity covers output)
        }
    }
    for (newk[0..nn]) |k| {
        if (st.norder >= st.order.len) break;
        st.order[st.norder] = try arena.dupe(k);
        st.norder += 1;
    }
    return true;
}

/// span → json.Val for the distinct path (arena-owned copies). Null when
/// the value needs the slow engine (containers, oversized numbers).
fn spanToVal(arena: *Arena, text: []const u8, sc: *const fastmod.Scan) !?Val {
    if (!sc.got) return .{ .null = {} };
    const tok = text[sc.vs..sc.ve];
    switch (sc.vtype) {
        .nul => return .{ .null = {} },
        .boolean => return .{ .boolean = tok[0] == 't' },
        .string => return .{ .str = try arena.dupe(tok[1 .. tok.len - 1]) },
        .number => {
            const n = fastmod.spanNum(text, tok) orelse return null;
            _ = n;
            var is_int = true;
            for (tok) |c| {
                if (c == '.' or c == 'e' or c == 'E') {
                    is_int = false;
                    break;
                }
            }
            if (is_int) {
                // ≤15 digits guaranteed by spanNum above
                var v: i64 = 0;
                var i: usize = 0;
                var neg = false;
                if (tok[0] == '-') {
                    neg = true;
                    i = 1;
                }
                while (i < tok.len) : (i += 1) v = v * 10 + (tok[i] - '0');
                return .{ .int = if (neg) -v else v };
            }
            return .{ .float = .{ .v = fastmod.spanNum(text, tok).?, .raw = try arena.dupe(tok) } };
        },
        .object, .array => return null, // containers → slow engine
    }
}

/// Valid line that the fast judge called `.unsure` (or match-all count on
/// the filtered path): parse for real and collect exactly like the slow
/// engine, but into the find item list instead of the docs vec.
fn slowFindItem(
    arena: *Arena,
    line_arena: *Arena,
    text: []const u8,
    line_no: usize,
    q: Val,
    opts: Options,
    match_all: bool,
    op: Op,
    st: *FastState,
    docs: *ValVec,
) RunError!bool {
    const raw_doc = json.parseScratch(line_arena, text) catch {
        setCorrupt(line_no);
        corrupt_pending = true;
        return false;
    };
    const doc = normalizeDoc(line_arena, raw_doc);
    if (!match_all) {
        const ok = query.matches(doc, q) catch return error.BadQuery;
        if (!ok) return false;
    }
    switch (op) {
        .find_one => {
            try docs.push(try deepCopy(arena, doc));
            const want: usize = if (opts.limit) |l| (if (l >= 0) @min(@as(usize, @intCast(l)), @as(usize, 1)) else 1) else 1;
            return want > 0; // docs.len >= want (exactly 1 pushed, skip==0)
        },
        else => { // .find
            try st.pushItem(arena, .{ .doc = try deepCopy(arena, doc) });
            for (doc.obj) |m| try st.orderAdd(arena, m.key);
            if (opts.limit) |l| {
                if (l >= 0) {
                    const sk: usize = if (opts.skip > 0) @intCast(opts.skip) else 0;
                    if (st.items_len >= sk + @as(usize, @intCast(l))) return true;
                }
            }
            return false;
        },
    }
}

/// Per-line fast dispatcher. Mirrors handleLine's prologue exactly
/// (pending flush → trim → blank skip) so corrupt/torn semantics match.
fn fastLine(
    arena: *Arena,
    line_arena: *Arena,
    text: []const u8, // already trimmed by the caller
    docs: *ValVec,
    values: *ValVec,
    unique: *?*UniqSet,
    total: *i64,
    op: Op,
    q: Val,
    opts: Options,
    line_no: *usize,
    match_all: bool,
    count_only: bool,
    st: *FastState,
) RunError!bool {
    if (corrupt_pending) return error.Corrupt;
    if (text.len == 0) return false;

    if (!st.active()) {
        return handleLine(arena, line_arena, text, docs, values, unique, total, op, q, opts, line_no, match_all, count_only);
    }


    var sc: fastmod.Scan = .{};
    // Only the find-filter path needs the key union (order of its output).
    // Fused compaction pays off for match-all find (every line matches →
    // every line needs the compact form); filtered find compacts only its
    // matches in a second pass, sort/find-one parse docs and need neither.
    const passthrough = (op == .find and st.mode == .filter);
    const rec_keys = passthrough;
    const fuse_emit = passthrough and match_all;
    var emit_buf: ?[]u8 = null;
    if (fuse_emit) {
        emit_buf = arena.alloc(text.len) catch null;
    }
    fastmod.scanInto(&sc, text, st.want(), rec_keys, emit_buf);
    if (!sc.valid) {
        if (st.mode == .sortk) {
            st.need_restart = true; // corrupt/odd line: replay as slow (same error)
            return false;
        }
        if (op == .find) {
            // lenient-escape / non-strict lines: parse + collect into the
            // items list (docs would be dropped by finishFast); a parse
            // failure records the corrupt error exactly like handleLine.
            return slowFindItem(arena, line_arena, text, line_no.*, q, opts, match_all, op, st, docs);
        }
        return handleLine(arena, line_arena, text, docs, values, unique, total, op, q, opts, line_no, match_all, count_only);
    }

    switch (st.mode) {
        .off => unreachable,
        .filter => {
            const v = fastmod.judge(&sc, text, &st.pred);
            if (v == .unsure) {
                if (op == .find or op == .find_one) {
                    return slowFindItem(arena, line_arena, text, line_no.*, q, opts, match_all, op, st, docs);
                }
                return handleLine(arena, line_arena, text, docs, values, unique, total, op, q, opts, line_no, match_all, count_only);
            }
            if (v == .no) return false; // validated, no match — nothing to collect
            // yes
            switch (op) {
                .count => {
                    total.* += 1;
                    return false;
                },
                .find_one => {
                    return slowFindItem(arena, line_arena, text, line_no.*, q, opts, match_all, op, st, docs);
                },
                .find => {
                    const shape_ok = sc.obj_root and !sc.nested and !sc.dup and !sc.has_bs and !sc.badnum and sc.nkeys < sc.keys.len;
                    if (shape_ok and try orderOkAdd(st, arena, sc.keys[0..sc.nkeys])) {
                        // compact form (== rust's render): fused during the
                        // walk for match-all, second pass for filtered finds
                        const base: []const u8 = if (emit_buf) |b|
                            (if (sc.eo < b.len) b[0..sc.eo] else b)
                        else if (!sc.ws)
                            try arena.dupe(text)
                        else blk: {
                            const buf = try arena.alloc(text.len);
                            const n = fastmod.compactInto(text, buf);
                            break :blk buf[0..n];
                        };
                        try st.pushItem(arena, .{ .raw = base });
                    } else {
                        // parse + real match (certain, but cheap to re-verify)
                        const raw_doc = json.parseScratch(line_arena, text) catch {
                            setCorrupt(line_no.*);
                            corrupt_pending = true;
                            return false;
                        };
                        const doc = normalizeDoc(line_arena, raw_doc);
                        if (!match_all) {
                            const ok = query.matches(doc, q) catch return error.BadQuery;
                            if (!ok) return false;
                        }
                        try st.pushItem(arena, .{ .doc = try deepCopy(arena, doc) });
                        for (doc.obj) |m| try st.orderAdd(arena, m.key);
                    }
                    if (opts.limit) |l| {
                        if (l >= 0) {
                            const sk: usize = if (opts.skip > 0) @intCast(opts.skip) else 0;
                            if (st.items_len >= sk + @as(usize, @intCast(l))) return true;
                        }
                    }
                    return false;
                },
                else => unreachable,
            }
        },
        .distinct => {
            const uncertain = sc.dup or sc.nkeys >= sc.keys.len or
                (sc.has_bs and (!sc.got or sc.vtype == .string)) or
                (sc.got and (sc.vtype == .object or sc.vtype == .array));
            if (uncertain) {
                return handleLine(arena, line_arena, text, docs, values, unique, total, op, q, opts, line_no, match_all, count_only);
            }
            const v = try spanToVal(arena, text, &sc) orelse {
                return handleLine(arena, line_arena, text, docs, values, unique, total, op, q, opts, line_no, match_all, count_only);
            };
            // spanToVal returns arena-owned copies — push as-is
            try values.push(v);
            return false;
        },
        .sortk => {
            // match gate (always-pred for match-all sort)
            const v = fastmod.judge(&sc, text, &st.pred);
            if (v == .unsure) {
                st.need_restart = true;
                return false;
            }
            if (v == .no) return false;
            // sort key extraction: the first scan already captured the
            // sort field (st.want() returns it for sortk mode)
            const sc2 = &sc;
            if (!sc2.valid or !sc2.got or sc2.vtype != .number) {
                st.need_restart = true;
                return false;
            }
            const n = fastmod.spanNum(text, text[sc2.vs..sc2.ve]) orelse {
                st.need_restart = true;
                return false;
            };
            const eff: f64 = if (st.sort_desc) n else -n;
            // line_no doubles as the stability index (file order) and the
            // error line if a winner ever fails to re-parse.
            try fastmod.heapPush(arena, st.heap, &st.hn, eff, line_no.*, text);
            return false;
        },
    }
}

/// Assemble the fast find outcome (window + order union).
fn finishFast(arena: *Arena, st: *FastState, opts: Options) RunError!Outcome {
    var items = st.items[0..st.items_len];
    if (opts.skip > 0) {
        const sk: usize = @intCast(@min(opts.skip, @as(i64, @intCast(items.len))));
        items = items[sk..];
    }
    if (opts.limit) |l| {
        if (l >= 0) {
            const lim: usize = @intCast(@min(l, @as(i64, @intCast(items.len))));
            items = items[0..lim];
        }
    }
    const fo = try arena.create(FastOut);
    const order = try allocSlice(arena, []const u8, st.norder);
    @memcpy(order, st.order[0..st.norder]);
    fo.* = .{ .items = items, .order = order };
    return .{ .data = .{ .arr = &.{} }, .fast = fo };
}

fn runNdjson(
    arena: *Arena,
    line_arena: *Arena,
    path: []const u8,
    op: Op,
    q: Val,
    opts: Options,
    scan: ScanOpts,
) RunError!Outcome {
    const fd_raw = if (codec.eql(path, "-")) @as(isize, 0) else sys.open(path, sys.O_RDONLY, 0);
    if (fd_raw < 0) return error.Io;
    var fd: i32 = @intCast(fd_raw);
    defer _ = sys.close(fd);

    const match_all = query.isMatchAll(q);

    // --- streaming state -------------------------------------------
    var docs = ValVec.init(arena); // collected matches (find/sort/dedupe paths)
    const count_only = (op == .count);
    var unique: ?*UniqSet = null; // dedupe set (count --distinct / find --distinct)
    var values = ValVec.init(arena); // distinct op: collected field values
    var total: i64 = 0; // matches (or unique count when dedupe)
    var line_no: usize = 0;

    if (opts.dedupe and count_only) {
        unique = try UniqSet.init(arena);
    }

    var line = Arena.Buf{};
    var fs = fastInit(arena, op, q, opts, match_all, scan);

    while (true) {
        const n_raw = sys.read(fd, &read_buf);
        if (n_raw < 0) return error.Io;
        const n: usize = @intCast(n_raw);
        if (n == 0) {
            // EOF: a leftover partial line is the torn final record.
            if (line.len > 0) {
                line_no += 1;
                const tail_text = trimLine(line.slice());
                if (fs.active()) {
                    _ = try fastLine(arena, line_arena, tail_text, &docs, &values, &unique, &total, op, q, opts, &line_no, match_all, count_only, &fs);
                } else {
                    _ = try handleLine(arena, line_arena, tail_text, &docs, &values, &unique, &total, op, q, opts, &line_no, match_all, count_only);
                }
                line_arena.reset();
                line.len = 0;
            }
            if (fs.need_restart) {
                try fastRestart(path, &fd, &fs, &line_no, &line);
                continue;
            }
            break;
        }
        var chunk: usize = 0;
        while (chunk < n) {
            var i = chunk;
            while (i < n and read_buf[i] != '\n') i += 1;
            if (i >= n) {
                try line.append(arena, read_buf[chunk..n]);
                break;
            }
            // Complete line: scan it straight out of the read buffer — the
            // arena Buf is only needed when a record spans two reads.
            line_no += 1;
            const text = trimLine(blk: {
                if (line.len == 0) break :blk read_buf[chunk..i];
                try line.append(arena, read_buf[chunk..i]);
                break :blk line.slice();
            });
            var stop = false;
            if (fs.active()) {
                stop = try fastLine(arena, line_arena, text, &docs, &values, &unique, &total, op, q, opts, &line_no, match_all, count_only, &fs);
                line_arena.reset();
                if (fs.need_restart) {
                    line.len = 0;
                    break;
                }
            } else {
                stop = try handleLine(arena, line_arena, text, &docs, &values, &unique, &total, op, q, opts, &line_no, match_all, count_only);
                line_arena.reset(); // scratch, matched data already copied out
            }
            if (stop) {
                if (fs.mode == .filter and op == .find) return finishFast(arena, &fs, opts);
                return finish(arena, op, q, opts, docs, values, unique, total);
            }
            line.len = 0;
            chunk = i + 1;
        }
        if (fs.need_restart) {
            try fastRestart(path, &fd, &fs, &line_no, &line);
            continue;
        }
    }

    // EOF with a remembered failure and nothing after it: rust treats the
    // failure as the torn final record and drops it silently.
    corrupt_pending = false;
    if (fs.mode == .sortk and op == .find) {
        try sortkCollect(arena, line_arena, &fs, &docs);
        return finish(arena, op, q, opts, docs, values, unique, total);
    }
    if (fs.mode == .filter and op == .find) return finishFast(arena, &fs, opts);
    return finish(arena, op, q, opts, docs, values, unique, total);
}

/// Parse the top-K winners (validated lines only) in file order and hand
/// them to the shared finish() — its stable sort + window then produce
/// byte-identical output to a full slow scan.
fn sortkCollect(arena: *Arena, line_arena: *Arena, st: *FastState, docs: *ValVec) RunError!void {
    const h = st.heap[0..st.hn];
    try fastmod.sortCandsByIdx(arena, h);
    for (h) |c| {
        const raw = json.parseScratch(line_arena, c.line) catch {
            setCorrupt(c.idx);
            return error.Corrupt;
        };
        const doc = normalizeDoc(line_arena, raw);
        try docs.push(try deepCopy(arena, doc));
        line_arena.reset();
    }
}

/// Replay the file from the start with the fast path disabled (used when
/// the sort-key scanner meets something it cannot prove — the slow engine
/// then produces exactly what it would have from byte zero).
fn fastRestart(path: []const u8, fd: *i32, fs: *FastState, line_no: *usize, line: *Arena.Buf) RunError!void {
    _ = sys.close(fd.*);
    const r = sys.open(path, sys.O_RDONLY, 0);
    if (r < 0) return error.Io;
    fd.* = @intCast(r);
    fs.* = FastState{};
    line_no.* = 0;
    line.*.len = 0;
    corrupt_pending = false;
}

/// CSV/TSV/TXT: physical lines frame records (a quoted cell may span
/// lines), rows become docs with coerced cells, then the shared consumer
/// runs. TXT keeps the raw line in `$0` plus `$1..$n` split cells.
fn runDelimited(
    arena: *Arena,
    line_arena: *Arena,
    path: []const u8,
    op: Op,
    q: Val,
    opts: Options,
    scan: ScanOpts,
) RunError!Outcome {
    const fd_raw = if (codec.eql(path, "-")) @as(isize, 0) else sys.open(path, sys.O_RDONLY, 0);
    if (fd_raw < 0) return error.Io;
    const fd: i32 = @intCast(fd_raw);
    defer _ = sys.close(fd);

    const match_all = query.isMatchAll(q);
    const count_fast = (op == .count) and match_all and !opts.dedupe;
    const delim: u8 = switch (scan.fmt) {
        .csv => scan.ropts.delimiter orelse ',',
        else => '\t', // tsv and txt default to tab; txt with -d splits on it
    };

    var docs = ValVec.init(arena);
    var values = ValVec.init(arena);
    var unique: ?*UniqSet = null;
    if (opts.dedupe and op == .count) unique = try UniqSet.init(arena);
    var total: i64 = 0;

    var line = Arena.Buf{};
    var chunk = Arena.Buf{}; // the current csv/tsv record (may span lines)
    var field_names: []const []const u8 = &.{};
    var have_header = false;
    var first_record = true;

    const flush_record = struct {
        fn call(
            a: *Arena,
            la: *Arena,
            chunkp: *Arena.Buf,
            fmt: codec.Format,
            ropts: codec.ReadOpts,
            delim2: u8,
            firstp: *bool,
            havep: *bool,
            field_namesp: *[]const []const u8,
            op2: Op,
            q2: Val,
            opts2: Options,
            match_all2: bool,
            count_fast2: bool,
            docsp: *ValVec,
            valuesp: *ValVec,
            uniquep: *?*UniqSet,
            totalp: *i64,
        ) RunError!bool {
            _ = fmt;
            const text = chunkp.slice();
            if (text.len == 0) return false;
            const rows = codec.parseDelimited(la, text, delim2);
            chunkp.len = 0;
            var ri: usize = 0;
            if (firstp.*) {
                firstp.* = false;
                if (rows.len > 0) {
                    // The header outlives the scratch arena (the caller
                    // resets it after every record) — dup into `a` or the
                    // names alias the next line's bytes.
                    if (!ropts.no_header) {
                        var names = StrList.init(a);
                        for (rows[0]) |cell| {
                            names.push(a.dupe(cell) catch return error.OutOfMemory);
                        }
                        field_namesp.* = names.slice();
                        ri = 1;
                    } else {
                        // headerless: $1..$width from the widest first record
                        var width: usize = 0;
                        for (rows) |r| {
                            if (r.len > width) width = r.len;
                        }
                        var names = StrList.init(a);
                        var k: usize = 1;
                        while (k <= width) : (k += 1) {
                            names.push(keyNum(a, k));
                        }
                        field_namesp.* = names.slice();
                    }
                    havep.* = true;
                }
            }
            while (ri < rows.len) : (ri += 1) {
                const row = rows[ri];
                if (row.len == 1 and row[0].len == 0) continue; // blank row
                if (count_fast2) {
                    totalp.* += 1;
                    continue;
                }
                var members = KeyScratch.init(la); // member list (scratch)
                var mi: usize = 0;
                while (mi < row.len) : (mi += 1) {
                    const key: []const u8 = if (mi < field_namesp.*.len)
                        field_namesp.*[mi]
                    else
                        keyNum(la, mi + 1);
                    const val = codec.coerceCell(la, row[mi], ropts.raw);
                    members.pushMember(.{ .key = key, .val = val });
                }
                const bytes = la.alloc(members.len * @sizeOf(json.Member)) catch return error.OutOfMemory;
                const ms: []json.Member = @alignCast(@ptrCast(bytes));
                for (0..members.len) |i| ms[i] = members.items[i];
                const doc: Val = .{ .obj = ms };
                const stop = try handleDoc(a, doc, docsp, valuesp, uniquep, totalp, op2, q2, opts2, match_all2, false);
                if (stop) return true;
            }
            return false;
        }
    }.call;

    while (true) {
        const n_raw = sys.read(fd, &read_buf);
        if (n_raw < 0) return error.Io;
        const n: usize = @intCast(n_raw);
        if (n == 0) {
            // EOF: whatever framing state remains is the final record.
            if (scan.fmt == .txt) {
                if (line.len > 0) {
                    const stop = try txtLine(arena, line_arena, &line, &docs, &values, &unique, &total, op, q, opts, match_all, scan.ropts, count_fast);
                    line_arena.reset();
                    if (stop) return finish(arena, op, q, opts, docs, values, unique, total);
                    line.len = 0;
                }
            } else if (chunk.len > 0) {
                const stop = try flush_record(arena, line_arena, &chunk, scan.fmt, scan.ropts, delim, &first_record, &have_header, &field_names, op, q, opts, match_all, count_fast, &docs, &values, &unique, &total);
                line_arena.reset();
                if (stop) return finish(arena, op, q, opts, docs, values, unique, total);
            }
            break;
        }
        var ci: usize = 0;
        while (ci < n) {
            var i = ci;
            while (i < n and read_buf[i] != '\n') i += 1;
            if (i >= n) {
                if (scan.fmt == .txt) {
                    try line.append(arena, read_buf[ci..n]);
                } else {
                    try chunk.append(arena, read_buf[ci..n]);
                }
                break;
            }
            // one physical line: read_buf[ci..i] (no newline)
            if (scan.fmt == .txt) {
                try line.append(arena, read_buf[ci..i]);
                const stop = try txtLine(arena, line_arena, &line, &docs, &values, &unique, &total, op, q, opts, match_all, scan.ropts, count_fast);
                line_arena.reset();
                if (stop) return finish(arena, op, q, opts, docs, values, unique, total);
                line.len = 0;
            } else {
                if (chunk.len > 0) try chunk.append(arena, "\n");
                try chunk.append(arena, read_buf[ci..i]);
                if (codec.quotesBalanced(chunk.slice())) {
                    const stop = try flush_record(arena, line_arena, &chunk, scan.fmt, scan.ropts, delim, &first_record, &have_header, &field_names, op, q, opts, match_all, count_fast, &docs, &values, &unique, &total);
                    line_arena.reset();
                    if (stop) return finish(arena, op, q, opts, docs, values, unique, total);
                }
            }
            ci = i + 1;
        }
    }
    return finish(arena, op, q, opts, docs, values, unique, total);
}

/// TXT record: `{"$0": raw line}` + `$1..$n` from the split (whitespace
/// or the `-d` delimiter), values coerced like csv.
fn txtLine(
    arena: *Arena,
    line_arena: *Arena,
    line: *Arena.Buf,
    docs: *ValVec,
    values: *ValVec,
    unique: *?*UniqSet,
    total: *i64,
    op: Op,
    q: Val,
    opts: Options,
    match_all: bool,
    ropts: codec.ReadOpts,
    count_fast: bool,
) RunError!bool {
    const raw = line.slice();
    if (raw.len == 0) return false;
    var text: []const u8 = raw;
    while (text.len > 0 and (text[text.len - 1] == '\r' or text[text.len - 1] == '\n')) text = text[0 .. text.len - 1];
    while (text.len > 0 and (text[0] == '\r' or text[0] == '\n')) text = text[1..];
    if (text.len == 0) return false;
    if (count_fast) {
        total.* += 1;
        return false;
    }
    var members = KeyScratch.init(line_arena);
    members.pushMember(.{ .key = "$0", .val = .{ .str = text } });
    // split: explicit delimiter, else whitespace runs
    var idx: usize = 1;
    if (ropts.delimiter) |d| {
        var start: usize = 0;
        var i: usize = 0;
        while (i <= text.len) {
            if (i == text.len or text[i] == d) {
                const cell = text[start..i];
                members.pushMember(.{ .key = keyNum(line_arena, idx), .val = codec.coerceCell(line_arena, cell, ropts.raw) });
                idx += 1;
                start = i + 1;
            }
            i += 1;
        }
    } else {
        var i: usize = 0;
        while (i < text.len) {
            while (i < text.len and (text[i] == ' ' or text[i] == '\t')) i += 1;
            if (i >= text.len) break;
            const start = i;
            while (i < text.len and !(text[i] == ' ' or text[i] == '\t')) i += 1;
            members.pushMember(.{ .key = keyNum(line_arena, idx), .val = codec.coerceCell(line_arena, text[start..i], ropts.raw) });
            idx += 1;
        }
    }
    const bytes = line_arena.alloc(members.len * @sizeOf(json.Member)) catch return error.OutOfMemory;
    const ms: []json.Member = @alignCast(@ptrCast(bytes));
    for (0..members.len) |i| ms[i] = members.items[i];
    const doc: Val = .{ .obj = ms };
    return handleDoc(arena, doc, docs, values, unique, total, op, q, opts, match_all, false);
}

/// `$1..$n` positional key for a column index.
fn keyNum(a: *Arena, n: usize) []const u8 {
    var buf = Arena.Buf{};
    buf.appendByte(a, '$') catch return "$";
    buf.appendInt(a, @intCast(n)) catch return "$";
    const cp = a.dupe(buf.slice()) catch return "$";
    return cp;
}

const StrList = struct {
    items: []const []const u8 = &.{},
    len: usize = 0,
    arena: *Arena,

    fn init(a: *Arena) StrList {
        return .{ .arena = a };
    }

    fn push(self: *StrList, v: []const u8) void {
        if (self.len == self.items.len) {
            const nc = @max(self.len * 2, 8);
            const bytes = self.arena.alloc(nc * @sizeOf([]const u8)) catch return;
            const sl: [][]const u8 = @alignCast(@ptrCast(bytes));
            if (self.len > 0) @memcpy(sl[0..self.len], self.items[0..self.len]);
            self.items = sl;
        }
        const mut: [][]const u8 = @constCast(self.items);
        mut[self.len] = v;
        self.len += 1;
    }

    fn slice(self: *StrList) []const []const u8 {
        return self.items[0..self.len];
    }
};

const KeyScratch = struct {
    items: []json.Member = &.{},
    len: usize = 0,
    arena: *Arena,

    fn init(a: *Arena) KeyScratch {
        return .{ .arena = a };
    }

    fn pushMember(self: *KeyScratch, m: json.Member) void {
        if (self.len == self.items.len) {
            const nc = @max(self.len * 2, 8);
            const bytes = self.arena.alloc(nc * @sizeOf(json.Member)) catch return;
            const sl: []json.Member = @alignCast(@ptrCast(bytes));
            if (self.len > 0) @memcpy(sl[0..self.len], self.items);
            self.items = sl;
        }
        self.items[self.len] = m;
        self.len += 1;
    }
};

fn window(arena: *Arena, docs_in: []Val, opts: Options) []Val {
    var docs = docs_in;
    if (opts.skip > 0) {
        const s: usize = @intCast(@min(opts.skip, @as(i64, @intCast(docs.len))));
        docs = docs[s..];
    }
    if (opts.limit) |l| {
        if (l >= 0) {
            const lim: usize = @intCast(@min(l, @as(i64, @intCast(docs.len))));
            docs = docs[0..lim];
        }
    }
    _ = arena;
    return docs;
}

fn allocVals(arena: *Arena, n: usize) ![]Val {
    if (n == 0) return &.{};
    const bytes = try arena.alloc(n * @sizeOf(Val));
    return @alignCast(@ptrCast(bytes));
}

fn allocSlice(arena: *Arena, comptime T: type, n: usize) ![]T {
    if (n == 0) return &.{};
    const bytes = try arena.alloc(n * @sizeOf(T));
    return @alignCast(@ptrCast(bytes));
}

/// Non-objects become `{"$0": v}` — rust's normalize_doc, so a bare
/// scalar line is never silently dropped from output or queries.
fn normalizeDoc(a: *Arena, v: Val) Val {
    switch (v) {
        .obj => return v,
        else => {
            const members = [_]json.Member{.{ .key = "$0", .val = v }};
            const bytes = a.alloc(members.len * @sizeOf(json.Member)) catch return v;
            const out: []json.Member = @alignCast(@ptrCast(bytes));
            @memcpy(out, members[0..]);
            return .{ .obj = out };
        },
    }
}

// Rust's corrupt policy: a parse failure only becomes an error once a
// FOLLOWING line exists (rust peeks the next line; EOF means the failure
// was the torn final record, dropped silently). The failure message is
// `line {n}: {json::parse err}` — built the moment parsing fails, while
// json.perr_* still points at this parse.
pub var corrupt_msg: []const u8 = "";
var corrupt_buf: [320]u8 = undefined;
var corrupt_pending: bool = false;

fn setCorrupt(line_no: usize) void {
    var i: usize = 0;
    const put = struct {
        fn f(dst: []u8, at: *usize, bytes: []const u8) void {
            @memcpy(dst[at.*..][0..bytes.len], bytes);
            at.* += bytes.len;
        }
    };
    put.f(&corrupt_buf, &i, "line ");
    var tmp: [24]u8 = undefined;
    put.f(&corrupt_buf, &i, mem.itoa(usize, line_no, &tmp));
    put.f(&corrupt_buf, &i, ": ");
    put.f(&corrupt_buf, &i, "invalid JSON at byte ");
    put.f(&corrupt_buf, &i, mem.itoa(usize, json.perr_i, &tmp));
    put.f(&corrupt_buf, &i, ": ");
    put.f(&corrupt_buf, &i, json.perr_msg);
    corrupt_msg = corrupt_buf[0..i];
}

/// `line {n}: {msg}` for the extension formats (toon/yaml).
pub fn setCorruptText(line_no: usize, msg: []const u8) void {
    var pos: usize = 0;
    const put = struct {
        fn f(dst: []u8, at: *usize, bytes: []const u8) void {
            if (at.* + bytes.len <= dst.len) {
                @memcpy(dst[at.*..][0..bytes.len], bytes);
                at.* += bytes.len;
            }
        }
    };
    put.f(&corrupt_buf, &pos, "line ");
    var tmp: [24]u8 = undefined;
    put.f(&corrupt_buf, &pos, mem.itoa(usize, line_no, &tmp));
    put.f(&corrupt_buf, &pos, ": ");
    put.f(&corrupt_buf, &pos, msg);
    corrupt_msg = corrupt_buf[0..pos];
}

/// Copy a line-arena document into the persistent arena with exact
/// sizing. The arena allocator cannot free, so parse waste (member-list
/// doublings, scratch buffers) must never accumulate across records —
/// rust moves each matched doc onto the heap and drops the line buffer;
/// this is that move. Without it a 2M-row find OOMs at ~4 GB.
fn deepCopy(a: *Arena, v: json.Val) RunError!json.Val {
    switch (v) {
        .str => |s| return .{ .str = a.dupe(s) catch return error.OutOfMemory },
        // Float carries the source spelling — it points into the line
        // buffer and must be copied with the value.
        .float => |f| return .{ .float = .{ .v = f.v, .raw = a.dupe(f.raw) catch return error.OutOfMemory } },
        .arr => |items| {
            const out = allocVals(a, items.len) catch return error.OutOfMemory;
            for (items, 0..) |it, i| out[i] = deepCopy(a, it) catch |e| return e;
            return .{ .arr = out };
        },
        .obj => |ms| {
            const bytes = a.alloc(ms.len * @sizeOf(json.Member)) catch return error.OutOfMemory;
            const out: []json.Member = @alignCast(@ptrCast(bytes));
            for (ms, 0..) |m, i| {
                out[i] = .{
                    .key = a.dupe(m.key) catch return error.OutOfMemory,
                    .val = deepCopy(a, m.val) catch |e| return e,
                };
            }
            return .{ .obj = out };
        },
        else => return v,
    }
}

/// Geometric-growth value vector — the linear +1 append was O(n^2)
/// arena traffic and the OOM killer found it at 20k rows.
const ValVec = struct {
    items: []Val = &.{},
    len: usize = 0,
    arena: *Arena,

    fn init(arena: *Arena) ValVec {
        return .{ .arena = arena };
    }

    fn push(self: *ValVec, v: Val) !void {
        if (self.len == self.items.len) {
            const nc = @max(self.len * 2, 64);
            const bytes = try self.arena.alloc(nc * @sizeOf(Val));
            const sl: []Val = @alignCast(@ptrCast(bytes));
            if (self.len > 0) @memcpy(sl[0..self.len], self.items);
            self.items = sl;
        }
        self.items[self.len] = v;
        self.len += 1;
    }

    fn slice(self: *const ValVec) []Val {
        return self.items[0..self.len];
    }
};

fn handleLine(
    arena: *Arena,
    line_arena: *Arena,
    text: []const u8, // already trimmed by the caller
    docs: *ValVec,
    values: *ValVec,
    unique: *?*UniqSet,
    total: *i64,
    op: Op,
    q: Val,
    opts: Options,
    line_no: *usize,
    match_all: bool,
    count_only: bool,
) RunError!bool {
    // A remembered failure flushes as soon as ANY following line exists —
    // rust peeks the next line; EOF with nothing after means torn tail.
    if (corrupt_pending) return error.Corrupt;
    if (text.len == 0) return false; // blank lines: skipped (checkpoint)

    // `count {}` with no dedupe: rust's count_records counts non-blank
    // lines without parsing them at all — garbage lines are counted too.
    if (count_only and match_all and !opts.dedupe) {
        total.* += 1;
        return false;
    }

    const raw_doc = json.parseScratch(line_arena, text) catch {
        setCorrupt(line_no.*);
        corrupt_pending = true;
        return false;
    };
    const doc = normalizeDoc(line_arena, raw_doc);

    return handleDoc(arena, doc, docs, values, unique, total, op, q, opts, match_all, count_only);
}

/// Match + collect for an already-parsed document (shared by the ndjson
/// reader and the delimited/TXT row builders). `doc` lives in scratch —
/// anything that outlives the line is deep-copied here.
fn handleDoc(
    arena: *Arena,
    doc: Val,
    docs: *ValVec,
    values: *ValVec,
    unique: *?*UniqSet,
    total: *i64,
    op: Op,
    q: Val,
    opts: Options,
    match_all: bool,
    count_only: bool,
) RunError!bool {
    _ = count_only;
    if (!match_all) {
        const ok = query.matches(doc, q) catch return error.BadQuery;
        if (!ok) return false;
    }

    switch (op) {
        .count => {
            if (opts.dedupe) {
                if (unique.*) |set| {
                    if (try set.insertDoc(arena, doc)) total.* += 1;
                } else total.* += 1;
            } else {
                total.* += 1;
            }
            return false;
        },
        .distinct => {
            const v = query.getPath(doc, opts.distinct_field) orelse @as(json.Val, .{ .null = {} });
            try values.push(try deepCopy(arena, v));
            return false;
        },
        .all => {
            try docs.push(try deepCopy(arena, doc));
            return false;
        },
        .find => {
            var d = doc;
            if (opts.select) |sel| d = applySelect(arena, d, sel);
            try docs.push(try deepCopy(arena, d));
            // Unsorted + undeduped + a non-negative limit means the window
            // is file order: stop as soon as skip+limit is satisfied.
            if (opts.sort.len == 0 and !opts.dedupe) {
                if (opts.limit) |l| {
                    if (l >= 0) {
                        const sk: usize = if (opts.skip > 0) @intCast(opts.skip) else 0;
                        if (docs.len >= sk + @as(usize, @intCast(l))) return true;
                    }
                }
            }
            return false;
        },
        .find_one => {
            var d = doc;
            if (opts.select) |sel| d = applySelect(arena, d, sel);
            try docs.push(try deepCopy(arena, d));
            // Without a sort/dedupe the window is file order — once the
            // skip+limit window has its answer, stop reading (rust's
            // find-one is LIMIT 1 OFFSET skip; scanning to EOF is waste).
            if (opts.sort.len == 0 and !opts.dedupe) {
                const want: usize = blk: {
                    const sk: usize = if (opts.skip > 0) @intCast(opts.skip) else 0;
                    const lim: usize = if (opts.limit) |l| (if (l >= 0) @intCast(@min(l, docs.len)) else docs.len) else 1;
                    break :blk sk + @min(lim, 1);
                };
                if (docs.len >= want and want > 0) return true;
            }
            return false;
        },
    }
}

/// Shared tail: window + shape the outcome (used by the early-exit path
/// and the normal end-of-scan fallthrough).
fn finish(
    arena: *Arena,
    op: Op,
    q: Val,
    opts: Options,
    docs_in: ValVec,
    values_in: ValVec,
    unique: ?*UniqSet,
    total: i64,
) RunError!Outcome {
    _ = q;
    _ = unique;
    var docs = docs_in.slice();
    const values = values_in.slice();
    if (op == .count) {
        var n = total;
        if (opts.skip > 0) n -= opts.skip;
        if (n < 0) n = 0;
        if (opts.limit) |l| {
            if (l >= 0 and n > l) n = l;
        }
        return .{ .data = .{ .int = n } };
    }
    if (op == .distinct) {
        var seen = try UniqSet.init(arena);
        var out = ValVec.init(arena);
        for (values) |v| {
            if (try seen.insertVal(arena, v)) try out.push(v);
        }
        // rust parity: the distinct command emits its set ordered by each
        // value's JSON serialization (rust collects into BTreeSet<to_json>),
        // and --sort/--skip/--limit do not apply to it.
        sortValsByJson(arena, out.slice());
        return .{ .data = .{ .arr = out.slice() } };
    }
    if (opts.sort.len > 0) {
        const scratch = try allocVals(arena, docs.len);
        query.sortDocs(docs, opts.sort, scratch);
    }
    if (opts.dedupe) {
        var seen = try UniqSet.init(arena);
        var kept = ValVec.init(arena);
        for (docs) |d| {
            if (try seen.insertDoc(arena, d)) try kept.push(d);
        }
        docs = kept.slice();
    }
    docs = window(arena, docs, opts);
    if (op == .find_one) {
        if (opts.limit) |l| {
            if (l >= 0 and l < 1) return .{ .data = .{ .null = {} } };
        }
        if (docs.len == 0) return .{ .data = .{ .null = {} } };
        return .{ .data = docs[0] };
    }
    return .{ .data = .{ .arr = docs } };
}

fn _arena(a: *Arena) *Arena {
    return a;
}


fn trimLine(s: []const u8) []const u8 {
    var a: usize = 0;
    var b: usize = s.len;
    while (a < b and (s[a] == ' ' or s[a] == '\t' or s[a] == '\r')) a += 1;
    while (b > a and (s[b - 1] == ' ' or s[b - 1] == '\t' or s[b - 1] == '\r')) b -= 1;
    return s[a..b];
}

pub fn applySelect(arena: *Arena, doc: Val, sel: Select) Val {
    switch (doc) {
        .obj => |members| {
            var out: []json.Member = &.{};
            for (members) |m| {
                const listed = contains(sel.keys, m.key);
                const keep = switch (sel.mode) {
                    .include => listed,
                    .exclude => !listed,
                };
                if (keep) {
                    const grown = tryAppendMember(arena, out, m);
                    out = grown;
                }
            }
            return .{ .obj = out };
        },
        else => return doc,
    }
}

fn tryAppendMember(arena: *Arena, list: []json.Member, m: json.Member) []json.Member {
    const bytes = arena.alloc((list.len + 1) * @sizeOf(json.Member)) catch return list;
    const out: []json.Member = @alignCast(@ptrCast(bytes));
    if (list.len > 0) @memcpy(out[0..list.len], list);
    out[list.len] = m;
    return out;
}

fn contains(keys: []const []const u8, k: []const u8) bool {
    for (keys) |x| {
        if (x.len == k.len) {
            var same = true;
            for (x, k) |a, b| {
                if (a != b) {
                    same = false;
                    break;
                }
            }
            if (same) return true;
        }
    }
    return false;
}

// ------------------------------------------------------------- uniq set

/// Exact dedupe on serialized form (find/count --distinct) or on values
/// (the distinct op): open-addressed FNV-1a, full byte compare on hit.

/// Order distinct values exactly like rust's BTreeSet<to_json>: by each
/// value's JSON serialization bytes. Single-threaded CLI; allocation is
/// arena-backed and released with the arena.
const JsonPair = struct { key: []const u8, val: json.Val };

fn sortValsByJson(arena: *Arena, vals: []json.Val) void {
    if (vals.len < 2) return;
    const n = vals.len;
    var pairs: []JsonPair = undefined;
    pairs = allocPairs(arena, n) catch return;
    for (vals, 0..) |v, idx| {
        var b = Arena.Buf{};
        json.writeVal(&b, arena, v) catch {
            pairs[idx] = .{ .key = "", .val = v };
            continue;
        };
        pairs[idx] = .{ .key = b.slice(), .val = v };
    }
    // merge sort on key bytes
    var tmp: []JsonPair = allocPairs(arena, n) catch return;
    var w: usize = 1;
    while (w < n) : (w *%= 2) {
        var i: usize = 0;
        while (i < n) : (i += 2 * w) {
            const mid = @min(i + w, n);
            const end = @min(i + 2 * w, n);
            var a = i;
            var b = mid;
            var k = i;
            while (k < end) : (k += 1) {
                if (a < mid and (b >= end or bytesLe(pairs[a].key, pairs[b].key))) {
                    tmp[k] = pairs[a];
                    a += 1;
                } else {
                    tmp[k] = pairs[b];
                    b += 1;
                }
            }
        }
        @memcpy(pairs[0..n], tmp[0..n]);
    }
    for (pairs, 0..) |p, idx| vals[idx] = p.val;
}

fn bytesLe(a: []const u8, b: []const u8) bool {
    const m = @min(a.len, b.len);
    for (0..m) |i| {
        if (a[i] != b[i]) return a[i] < b[i];
    }
    return a.len <= b.len;
}

fn allocPairs(arena: *Arena, n: usize) ![]JsonPair {
    var l = try mem.List(JsonPair).initCapacity(arena, n);
    for (0..n) |_| try l.append(.{ .key = "", .val = .{ .null = {} } });
    return l.toOwned();
}

pub const UniqSet = struct {
    hashes: []u64 = &.{},
    keys: [][]const u8 = &.{},
    len: usize = 0,
    cap: usize = 0,

    pub fn init(arena: *Arena) !*UniqSet {
        const set = try arena.create(UniqSet);
        set.* = .{};
        try set.grow(arena, 64);
        return set;
    }

    fn grow(self: *UniqSet, arena: *Arena, want: usize) !void {
        const newcap = @max(want, self.cap * 2);
        const h = try arena.alloc(newcap * @sizeOf(u64));
        const k = try arena.alloc(newcap * @sizeOf([]const u8));
        const hashes: []u64 = @alignCast(@ptrCast(h));
        const keys: [][]const u8 = @alignCast(@ptrCast(k));
        @memset(hashes, 0);
        @memset(keys, &.{});
        // rehash
        var i: usize = 0;
        while (i < self.cap) : (i += 1) {
            const key = self.keys[i];
            if (key.len == 0 and self.hashes[i] == 0) continue;
            var idx = @as(usize, @truncate(self.hashes[i])) & (newcap - 1);
            while (keys[idx].len != 0 or hashes[idx] != 0) : (idx = (idx + 1) & (newcap - 1)) {
                // linear probe — slots with empty key AND zero hash are free;
                // empty-string keys carry a nonzero hash marker below
            }
            hashes[idx] = self.hashes[i];
            keys[idx] = key;
        }
        self.hashes = hashes;
        self.keys = keys;
        self.cap = newcap;
    }

    fn slotFor(self: *UniqSet, key: []const u8, h: u64) usize {
        var idx = @as(usize, @truncate(h)) & (self.cap - 1);
        while (true) : (idx = (idx + 1) & (self.cap - 1)) {
            const kh = self.hashes[idx];
            const k = self.keys[idx];
            const empty = (kh == 0 and k.len == 0);
            if (empty) return idx;
            if (kh == h and k.len == key.len) {
                var same = true;
                for (k, key) |a, b| {
                    if (a != b) {
                        same = false;
                        break;
                    }
                }
                if (same) return idx;
            }
        }
    }

    /// Returns true when the key was NEW (inserted).
    pub fn insertKey(self: *UniqSet, arena: *Arena, key: []const u8) !bool {
        if (self.len * 4 >= self.cap * 3) try self.grow(arena, self.cap * 2);
        const h = fnv1a(key) | 1; // never 0 (0 marks empty)
        const idx = self.slotFor(key, h);
        if (self.hashes[idx] != 0 or self.keys[idx].len != 0) {
            // occupied (either real or a prior empty-string entry)
            if (self.keys[idx].len == key.len and self.hashes[idx] == h) {
                var same = true;
                for (self.keys[idx], key) |a, b| {
                    if (a != b) {
                        same = false;
                        break;
                    }
                }
                if (same) return false;
            }
            // probe found a slot where hash differs or key differs — but
            // slotFor only returns empty OR full match, so we never land
            // on a mismatch: unreachable by construction.
            unreachable;
        }
        self.hashes[idx] = h;
        self.keys[idx] = key;
        self.len += 1;
        return true;
    }

    pub fn insertDoc(self: *UniqSet, arena: *Arena, doc: Val) !bool {
        var buf = Arena.Buf{};
        try json.writeVal(&buf, arena, doc);
        const key = try arena.dupe(buf.slice());
        return self.insertKey(arena, key);
    }

    pub fn insertVal(self: *UniqSet, arena: *Arena, v: Val) !bool {
        var buf = Arena.Buf{};
        try json.writeVal(&buf, arena, v);
        const key = try arena.dupe(buf.slice());
        return self.insertKey(arena, key);
    }
};

fn fnv1a(s: []const u8) u64 {
    var h: u64 = 0xcbf29ce484222325;
    for (s) |c| {
        h ^= c;
        h *%= 0x100000001b3;
    }
    return h;
}

/// payload_order — first-seen key union across the result array
/// (store::payload_order), used as the output key order.
pub fn payloadOrder(data: Val) []const []const u8 {
    // Built by the CLI in its arena after outcome assembly.
    _ = data;
    return &.{};
}
