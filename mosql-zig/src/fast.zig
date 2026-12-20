// fast.zig — zero-alloc validating line scanner for the ndjson hot paths.
//
// The battle suite (2M-row corpus) is dominated by per-line full JSON
// parse + arena deep-copies. This module walks a line once with a tight
// strict-JSON state machine, optionally recording the top-level scalar
// span for one wanted field, so count/find/distinct/sort can decide
// without building a document tree.
//
// Safety rule: a `Scan` may only drive a *cheaper equivalent* of the slow
// path. Whenever the scanner is not certain (escapes near the wanted
// field, duplicate keys, exotic numbers, …) the caller falls back to the
// existing parse pipeline for that line, so outputs stay byte-identical.
// A strict-JSON rejection is also safe: json.parse is rust-lenient, i.e.
// a superset, so `valid == true` implies parse succeeds — rejected lines
// simply take the slow path (which produces rust's exact error text).
const json = @import("json.zig");
const Arena = @import("mem.zig").Arena;

pub const VType = enum { nul, boolean, number, string, object, array };

pub const Scan = struct {
    valid: bool = false,
    obj_root: bool = false,
    nested: bool = false, // any '{' below the root object
    dup: bool = false, // duplicate top-level key
    has_bs: bool = false, // backslash anywhere in the line
    ws: bool = false, // whitespace outside strings (non-canonical)
    badnum: bool = false, // number token not canonically int (./e/+0/-0)
    rec_keys: bool = false, // record top-level keys (find output needs them)
    // fused compaction: when eout is set, skipWs drops whitespace gaps so
    // the compact form is emitted during the single validation walk
    eout: ?[]u8 = null,
    eo: usize = 0, // bytes emitted so far
    e_from: usize = 0, // start of the not-yet-copied range
    nkeys: usize = 0, // top-level keys recorded (cap below)
    keys: [48][]const u8 = undefined, // raw key slices (clean keys only)
    got: bool = false, // wanted field found at top level
    vtype: VType = .nul,
    vs: usize = 0, // wanted value span (inclusive start, exclusive end)
    ve: usize = 0,
};

const KEY_CAP = 48; // beyond this the caller treats the line as unsure
const MAX_DEPTH = 64; // deeper → invalid → slow path decides (no fast loss)

inline fn isDigit(c: u8) bool {
    return c >= '0' and c <= '9';
}

/// Walk one strict-JSON value. Returns false on any strict violation.
/// `top` marks the root value of the line.
fn walk(sc: *Scan, s: []const u8, i: *usize, depth: usize, want: ?[]const u8, top: bool) bool {
    if (depth > MAX_DEPTH) return false;
    if (i.* >= s.len) return false;
    const c = s[i.*];
    switch (c) {
        '{' => {
            if (depth > 0) sc.nested = true;
            if (top) sc.obj_root = true;
            i.* += 1;
            if (!skipWs(sc, s, i)) return false;
            if (i.* < s.len and s[i.*] == '}') {
                i.* += 1;
                return true;
            }
            while (true) {
                if (!skipWs(sc, s, i)) return false;
                if (i.* >= s.len or s[i.*] != '"') return false;
                const kstart = i.*;
                if (!walkString(sc, s, i)) return false;
                const key = s[kstart + 1 .. i.* - 1]; // raw slice; clean keys == decoded
                if (top) {
                    if (sc.rec_keys) {
                        // record for payload-order union / dup detection
                        if (sc.nkeys < sc.keys.len) {
                            for (sc.keys[0..sc.nkeys]) |k| {
                                if (std_eql(k, key)) {
                                    sc.dup = true;
                                    break;
                                }
                            }
                            sc.keys[sc.nkeys] = key;
                            sc.nkeys += 1;
                        } else {
                            sc.dup = true; // over cap → unsure
                        }
                    } else if (sc.got) {
                        // count/distinct don't need the union, but a second
                        // occurrence of the wanted key changes first-vs-last
                        // semantics → flag dup so the caller stays unsure.
                        if (want) |w| {
                            if (std_eql(key, w)) sc.dup = true;
                        }
                    }
                }
                if (!skipWs(sc, s, i)) return false;
                if (i.* >= s.len or s[i.*] != ':') return false;
                i.* += 1;
                if (!skipWs(sc, s, i)) return false;
                const vstart = i.*;
                if (!walk(sc, s, i, depth + 1, want, false)) return false;
                if (want) |w| {
                    if (top and !sc.got and std_eql(key, w)) {
                        sc.got = true;
                        sc.vs = vstart;
                        sc.ve = i.*;
                        sc.vtype = typeOf(s[vstart]);
                    }
                }
                if (!skipWs(sc, s, i)) return false;
                if (i.* >= s.len) return false;
                if (s[i.*] == ',') {
                    i.* += 1;
                    continue;
                }
                if (s[i.*] == '}') {
                    i.* += 1;
                    return true;
                }
                return false;
            }
        },
        '[' => {
            i.* += 1;
            if (!skipWs(sc, s, i)) return false;
            if (i.* < s.len and s[i.*] == ']') {
                i.* += 1;
                return true;
            }
            while (true) {
                if (!skipWs(sc, s, i)) return false;
                if (!walk(sc, s, i, depth + 1, want, false)) return false;
                if (!skipWs(sc, s, i)) return false;
                if (i.* >= s.len) return false;
                if (s[i.*] == ',') {
                    i.* += 1;
                    continue;
                }
                if (s[i.*] == ']') {
                    i.* += 1;
                    return true;
                }
                return false;
            }
        },
        '"' => return walkString(sc, s, i),
        't' => return walkLit(s, i, "true"),
        'f' => return walkLit(s, i, "false"),
        'n' => return walkLit(s, i, "null"),
        '-' => return walkNumber(sc, s, i),
        else => {
            if (isDigit(c)) return walkNumber(sc, s, i);
            return false;
        },
    }
}

inline fn typeOf(c: u8) VType {
    return switch (c) {
        '{' => .object,
        '[' => .array,
        '"' => .string,
        't', 'f' => .boolean,
        'n' => .nul,
        else => .number,
    };
}

inline fn walkLit(s: []const u8, i: *usize, lit: []const u8) bool {
    if (i.* + lit.len > s.len) return false;
    for (lit, 0..) |c, k| {
        if (s[i.* + k] != c) return false;
    }
    i.* += lit.len;
    return true;
}

inline fn walkString(sc: *Scan, s: []const u8, i: *usize) bool {
    // s[i] == '"'
    i.* += 1;
    while (i.* < s.len) {
        const c = s[i.*];
        if (c == '"') {
            i.* += 1;
            return true;
        }
        if (c == '\\') {
            sc.has_bs = true;
            i.* += 1;
            if (i.* >= s.len) return false;
            const e = s[i.*];
            switch (e) {
                '"', '\\', '/', 'b', 'f', 'n', 'r', 't' => i.* += 1,
                'u' => {
                    if (i.* + 4 >= s.len) return false;
                    var k: usize = 1;
                    while (k <= 4) : (k += 1) {
                        const h = s[i.* + k];
                        const ok = isDigit(h) or (h >= 'a' and h <= 'f') or (h >= 'A' and h <= 'F');
                        if (!ok) return false;
                    }
                    i.* += 5;
                },
                else => return false, // strict reject → slow path (lenient parse)
            }
            continue;
        }
        if (c < 0x20) return false; // raw control char: strict reject
        i.* += 1;
    }
    return false; // unterminated
}

inline fn walkNumber(sc: *Scan, s: []const u8, i: *usize) bool {
    const start = i.*;
    if (i.* < s.len and s[i.*] == '-') i.* += 1;
    // integer part: 0 | [1-9][0-9]*
    if (i.* >= s.len or !isDigit(s[i.*])) return false;
    if (s[i.*] == '0') {
        i.* += 1;
        if (i.* < s.len and isDigit(s[i.*])) return false; // leading zero
    } else {
        while (i.* < s.len and isDigit(s[i.*])) i.* += 1;
    }
    var canonical = true; // plain int, no sign-zero → renderer-identical
    if (i.* < s.len and s[i.*] == '.') {
        canonical = false;
        i.* += 1;
        if (i.* >= s.len or !isDigit(s[i.*])) return false;
        while (i.* < s.len and isDigit(s[i.*])) i.* += 1;
    }
    if (i.* < s.len and (s[i.*] == 'e' or s[i.*] == 'E')) {
        canonical = false;
        i.* += 1;
        if (i.* < s.len and (s[i.*] == '+' or s[i.*] == '-')) i.* += 1;
        if (i.* >= s.len or !isDigit(s[i.*])) return false;
        while (i.* < s.len and isDigit(s[i.*])) i.* += 1;
    }
    if (s[start] == '-' and i.* - start == 2 and s[start + 1] == '0') canonical = false;
    if (!canonical) sc.badnum = true;
    return true;
}

inline fn skipWs(sc: *Scan, s: []const u8, i: *usize) bool {
    while (i.* < s.len) {
        const c = s[i.*];
        if (c == ' ' or c == '\t' or c == '\n' or c == '\r') {
            if (sc.eout != null and sc.e_from < i.*) {
                emitRange(sc, s, sc.e_from, i.*);
            }
            sc.ws = true;
            i.* += 1;
            if (sc.eout != null) sc.e_from = i.*;
        } else return true;
    }
    return true; // EOF here is caught by the caller's structural checks
}

inline fn emitRange(sc: *Scan, s: []const u8, from: usize, to: usize) void {
    if (sc.eout) |b| {
        const n = to - from;
        @memcpy(b[sc.eo .. sc.eo + n], s[from..to]);
        sc.eo += n;
    }
}

inline fn std_eql(a: []const u8, b: []const u8) bool {
    if (a.len != b.len) return false;
    for (a, b) |x, y| {
        if (x != y) return false;
    }
    return true;
}

/// Scan a trimmed line into a caller-owned slot (no struct copies).
/// `rec` = record top-level keys (only find output needs the union);
/// count/distinct skip that work and only watch for a repeated want-key.
pub fn scanInto(out: *Scan, s: []const u8, want: ?[]const u8, rec: bool, eout: ?[]u8) void {
    out.* = Scan{ .rec_keys = rec, .eout = eout };
    var i: usize = 0;
    if (s.len == 0) return;
    if (!walk(out, s, &i, 0, want, true)) return;
    if (i != s.len) return; // trailing junk
    out.valid = true;
    // flush the final range (everything since the last whitespace gap)
    if (eout != null) emitRange(out, s, out.e_from, s.len);
}

/// Scan a trimmed line. `want` = top-level field to locate (optional).
pub fn scan(s: []const u8, want: ?[]const u8) Scan {
    var sc = Scan{};
    scanInto(&sc, s, want, true, null);
    return sc;
}

// ---------------------------------------------------------------------------
// Compaction — strip whitespace outside strings for byte-identical output.
// Only called when the caller proved compactOk (no escapes, no bad nums,
// no dup/nested keys, order-compatible): then rust's render == this.
// ---------------------------------------------------------------------------

/// Returns compact length; `out` must be >= s.len.
pub fn compactInto(s: []const u8, out: []u8) usize {
    var i: usize = 0;
    var o: usize = 0;
    while (i < s.len) {
        const c = s[i];
        if (c == '"') {
            const st = i;
            i += 1;
            while (s[i] != '"') : (i += 1) {} // validated: terminates
            i += 1;
            const ln = i - st;
            @memcpy(out[o .. o + ln], s[st..i]);
            o += ln;
            continue;
        }
        if (c == ' ' or c == '\t' or c == '\n' or c == '\r') {
            i += 1;
            continue;
        }
        out[o] = c;
        o += 1;
        i += 1;
    }
    return o;
}

// ---------------------------------------------------------------------------
// Predicates
// ---------------------------------------------------------------------------

pub const Pred = struct {
    pub const Kind = enum { always, cmp };
    pub const Op = enum { eq, gt, gte, lt, lte };
    pub const Lit = enum { nul, boolean, number, string };
    kind: Kind = .always,
    field: []const u8 = "",
    op: Op = .eq,
    lit: Lit = .nul,
    b: bool = false,
    num: f64 = 0,
    str: []const u8 = "",
};

pub const Verdict = enum { yes, no, unsure };

/// Classify a query value for the fast path. Returns null when the query
/// shape is outside the fast grammar (caller stays on the slow engine).
pub fn plan(q: json.Val) ?Pred {
    switch (q) {
        .obj => |members| {
            if (members.len != 1) return null;
            const m = members[0];
            if (m.key.len > 0 and m.key[0] == '$') return null; // query operator ($where/$expr/…) — slow engine owns it
            if (hasDot(m.key)) return null;
            switch (m.val) {
                .null => return .{ .kind = .cmp, .field = m.key, .op = .eq, .lit = .nul },
                .boolean => |b| return .{ .kind = .cmp, .field = m.key, .op = .eq, .lit = .boolean, .b = b },
                .int => |v| {
                    if (!fitsF64(v)) return null;
                    return .{ .kind = .cmp, .field = m.key, .op = .eq, .lit = .number, .num = @floatFromInt(v) };
                },
                .float => |f| {
                    if (!(f.v > -1e308 and f.v < 1e308)) return null; // inf/nan
                    return .{ .kind = .cmp, .field = m.key, .op = .eq, .lit = .number, .num = f.v };
                },
                .str => |sv| return .{ .kind = .cmp, .field = m.key, .op = .eq, .lit = .string, .str = sv },
                .arr => return null,
                .obj => |ov| {
                    if (ov.len != 1) return null;
                    const om = ov[0];
                    const op: ?Pred.Op = blk: {
                        if (std_eql(om.key, "$eq")) break :blk .eq;
                        if (std_eql(om.key, "$gt")) break :blk .gt;
                        if (std_eql(om.key, "$gte")) break :blk .gte;
                        if (std_eql(om.key, "$lt")) break :blk .lt;
                        if (std_eql(om.key, "$lte")) break :blk .lte;
                        break :blk null;
                    };
                    const o = op orelse return null;
                    // ranges require a numeric literal; $eq accepts scalars
                    switch (om.val) {
                        .int => |v| {
                            const n: f64 = @floatFromInt(v);
                            if (o != .eq and !fitsF64(v)) return null;
                            return .{ .kind = .cmp, .field = m.key, .op = o, .lit = .number, .num = n };
                        },
                        .float => |f| {
                            if (!(f.v > -1e308 and f.v < 1e308)) return null;
                            return .{ .kind = .cmp, .field = m.key, .op = o, .lit = .number, .num = f.v };
                        },
                        .str => |sv| {
                            if (o != .eq) return null;
                            return .{ .kind = .cmp, .field = m.key, .op = .eq, .lit = .string, .str = sv };
                        },
                        .boolean => |b| {
                            if (o != .eq) return null;
                            return .{ .kind = .cmp, .field = m.key, .op = .eq, .lit = .boolean, .b = b };
                        },
                        .null => {
                            if (o != .eq) return null;
                            return .{ .kind = .cmp, .field = m.key, .op = .eq, .lit = .nul };
                        },
                        else => return null,
                    }
                },
            }
        },
        else => return null,
    }
}

fn hasDot(k: []const u8) bool {
    for (k) |c| {
        if (c == '.') return true;
    }
    return false;
}

/// i64 values above 2^53 are not exact in f64 — fall back to the slow
/// engine (which compares integer values exactly).
fn fitsF64(v: i64) bool {
    const a: i64 = if (v < 0) -v else v;
    return a <= 9007199254740991;
}

/// Span → f64 for a validator-approved number token. Returns null when
/// the token has more than 15 digits (not exact in f64 → unsure).
pub fn spanNum(s: []const u8, tok: []const u8) ?f64 {
    var digits: usize = 0;
    for (tok) |c| {
        if (c >= '0' and c <= '9') {
            digits += 1;
            if (digits > 15) return null;
        }
    }
    _ = s;
    return atod(tok);
}

/// Minimal JSON-number atof (token already validated).
fn atod(tok: []const u8) f64 {
    var i: usize = 0;
    var neg = false;
    if (i < tok.len and (tok[i] == '+' or tok[i] == '-')) {
        neg = tok[i] == '-';
        i += 1;
    }
    var mant: u64 = 0;
    var digits: u32 = 0;
    var dec_exp: i32 = 0;
    while (i < tok.len and tok[i] >= '0' and tok[i] <= '9') : (i += 1) {
        if (digits < 19) {
            mant = mant * 10 + (tok[i] - '0');
            digits += 1;
        }
    }
    if (i < tok.len and tok[i] == '.') {
        i += 1;
        while (i < tok.len and tok[i] >= '0' and tok[i] <= '9') : (i += 1) {
            if (digits < 19) {
                mant = mant * 10 + (tok[i] - '0');
                digits += 1;
                dec_exp -= 1;
            }
        }
    }
    if (i < tok.len and (tok[i] == 'e' or tok[i] == 'E')) {
        i += 1;
        var eneg = false;
        if (i < tok.len and (tok[i] == '+' or tok[i] == '-')) {
            eneg = tok[i] == '-';
            i += 1;
        }
        var e: i32 = 0;
        while (i < tok.len and tok[i] >= '0' and tok[i] <= '9') : (i += 1) {
            if (e < 100000) e = e * 10 + (tok[i] - '0');
        }
        dec_exp += if (eneg) -e else e;
    }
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
    return if (neg) -v else v;
}

/// Decide the predicate on a scanned line. `.unsure` → caller must run
/// the slow parse for this line.
pub fn judge(sc: *const Scan, s: []const u8, pred: *const Pred) Verdict {
    if (pred.kind == .always) return .yes;
    if (!sc.valid) return .unsure; // slow path owns invalid lines
    if (sc.dup) return .unsure;
    if (sc.nkeys >= sc.keys.len) return .unsure; // key cap hit → unsure
    if (sc.has_bs and (!sc.got or sc.vtype == .string)) return .unsure;
    if (!sc.got) {
        // missing field: matches only a null literal (compare_eq)
        return if (pred.lit == .nul) .yes else .no;
    }
    const tok = s[sc.vs..sc.ve];
    switch (sc.vtype) {
        .number => {
            if (pred.lit != .number) return .no; // cross-type: false
            const n = spanNum(s, tok) orelse return .unsure;
            if (pred.op == .eq) return if (n == pred.num) .yes else .no;
            // numeric range with a numeric literal (type gate passes)
            const r = switch (pred.op) {
                .gt => n > pred.num,
                .gte => n >= pred.num,
                .lt => n < pred.num,
                .lte => n <= pred.num,
                .eq => unreachable,
            };
            return if (r) .yes else .no;
        },
        .string => {
            if (pred.lit != .string) return .no;
            // has_bs ruled out by the unsure check above → raw slice compare
            const inner = tok[1 .. tok.len - 1];
            return if (std_eql(inner, pred.str)) .yes else .no;
        },
        .boolean => {
            if (pred.lit != .boolean) return .no;
            const b = tok[0] == 't';
            return if (b == pred.b) .yes else .no;
        },
        .nul => {
            // found explicit null: eq-null matches, everything else no
            return if (pred.lit == .nul) .yes else .no;
        },
        .object, .array => {
            // containers never equal a scalar literal; ranges type-gate false
            return .no;
        },
    }
}

// ---------------------------------------------------------------------------
// Top-K heap for find + sort + limit (stable: earlier input wins ties)
// ---------------------------------------------------------------------------

pub const Cand = struct {
    key: f64, // direction-adjusted (asc)
    idx: usize, // input order (tie-break, stability)
    line: []const u8, // copied line bytes (arena-owned)
};

/// Min-heap ordered by (key asc, idx desc): the ROOT is the WORST
/// candidate, i.e. what a stable full sort + window would drop first.
pub fn heapWorse(a: Cand, b: Cand) bool {
    if (a.key != b.key) return a.key < b.key;
    return a.idx > b.idx;
}

pub fn heapSift(h: []Cand, start: usize) void {
    var i = start;
    while (true) {
        const l = i * 2 + 1;
        if (l >= h.len) break;
        const r = l + 1;
        var m = l;
        if (r < h.len and heapWorse(h[r], h[l])) m = r;
        if (!heapWorse(h[m], h[i])) break;
        const t = h[i];
        h[i] = h[m];
        h[m] = t;
        i = m;
    }
}

/// Sort heap winners by input index (ascending) so the slow engine's
/// stable re-sort sees them in file order — byte-identical ties.
pub fn sortCandsByIdx(arena: *Arena, a: []Cand) !void {
    if (a.len < 2) return;
    const bytes = try arena.alloc(a.len * @sizeOf(Cand));
    const scratch: []Cand = @alignCast(@ptrCast(bytes));
    var width: usize = 1;
    var src = a;
    var dst = scratch;
    while (width < a.len) {
        var i: usize = 0;
        while (i < a.len) {
            const mid = @min(i + width, a.len);
            const end = @min(i + 2 * width, a.len);
            var l = i;
            var r = mid;
            var o = i;
            while (l < mid and r < end) {
                if (src[l].idx <= src[r].idx) {
                    dst[o] = src[l];
                    l += 1;
                } else {
                    dst[o] = src[r];
                    r += 1;
                }
                o += 1;
            }
            while (l < mid) {
                dst[o] = src[l];
                l += 1;
                o += 1;
            }
            while (r < end) {
                dst[o] = src[r];
                r += 1;
                o += 1;
            }
            i = end;
        }
        const t = src;
        src = dst;
        dst = t;
        width *= 2;
    }
    if (src.ptr != a.ptr) {
        @memcpy(a, src);
    }
}

pub fn heapPush(arena: *Arena, h: []Cand, n: *usize, key: f64, idx: usize, text: []const u8) !void {
    const probe = Cand{ .key = key, .idx = idx, .line = "" };
    if (n.* < h.len) {
        const line = try arena.dupe(text);
        h[n.*] = .{ .key = key, .idx = idx, .line = line };
        var i = n.*;
        n.* += 1;
        while (i > 0) {
            const p = (i - 1) / 2;
            if (!heapWorse(h[i], h[p])) break;
            const t = h[i];
            h[i] = h[p];
            h[p] = t;
            i = p;
        }
    } else if (h.len > 0 and heapWorse(h[0], probe)) {
        const line = try arena.dupe(text);
        h[0] = .{ .key = key, .idx = idx, .line = line };
        heapSift(h, 0);
    }
}
