// The mosql-file query language, ported to zig against the Rust source
// (engine.rs) — semantics mirror-for-mirror: get_path, compare_values
// rank, compare_eq/compare_cmp type gating, in_list, $exists quirk
// (explicit null counts as missing), operator guard list, sort parsing,
// and the stable multi-key comparator (missing sorts greater).

const json = @import("json.zig");
const mem = @import("mem.zig");
const Val = json.Val;
const Arena = mem.Arena;

pub const QError = error{
    BadQuery,
    OutOfMemory,
};

pub const SortKey = struct { field: []const u8, desc: bool };

// ------------------------------------------------------------- path

/// Rust get_path: split on '.', objects key-lookup, arrays numeric index.
pub fn getPath(v: Val, path: []const u8) ?Val {
    if (path.len == 0) return v;
    var cur = v;
    var it = Split.init(path, '.');
    while (it.next()) |seg| {
        switch (cur) {
            .obj => |members| {
                var found = false;
                for (members) |m| {
                    if (eqlBytes(m.key, seg)) {
                        cur = m.val;
                        found = true;
                        break;
                    }
                }
                if (!found) return null;
            },
            .arr => |items| {
                const idx = parseUsize(seg) orelse return null;
                if (idx >= items.len) return null;
                cur = items[idx];
            },
            else => return null,
        }
    }
    return cur;
}

fn getSegments(v: Val, segs: []const []const u8) ?Val {
    var cur = v;
    for (segs) |seg| {
        switch (cur) {
            .obj => |members| {
                var found = false;
                for (members) |m| {
                    if (eqlBytes(m.key, seg)) {
                        cur = m.val;
                        found = true;
                        break;
                    }
                }
                if (!found) return null;
            },
            .arr => |items| {
                const idx = parseUsize(seg) orelse return null;
                if (idx >= items.len) return null;
                cur = items[idx];
            },
            else => return null,
        }
    }
    return cur;
}

fn parseUsize(s: []const u8) ?usize {
    if (s.len == 0) return null;
    var v: usize = 0;
    for (s) |c| {
        if (c < '0' or c > '9') return null;
        v = v * 10 + (c - '0');
        if (v > 0xFFFF) return null; // matches practical array indices
    }
    return v;
}

fn eqlBytes(a: []const u8, b: []const u8) bool {
    if (a.len != b.len) return false;
    for (a, b) |x, y| {
        if (x != y) return false;
    }
    return true;
}

// ---------------------------------------------------------- equality

/// Rust values_equal: numeric across all Num, deep arr, obj key-set
/// equal (order-insensitive), structural otherwise.
pub fn valuesEqual(a: Val, b: Val) bool {
    return switch (a) {
        .int => |x| switch (b) {
            .int => |y| x == y,
            .float => |f| numEqIntF64(x, f.v),
            else => false,
        },
        .float => |f| switch (b) {
            .int => |y| numEqIntF64(y, f.v),
            .float => |g| f.v == g.v,
            else => false,
        },
        .arr => |x| switch (b) {
            .arr => |y| {
                if (x.len != y.len) return false;
                for (x, y) |l, r| {
                    if (!valuesEqual(l, r)) return false;
                }
                return true;
            },
            else => false,
        },
        .obj => |x| switch (b) {
            .obj => |y| {
                if (x.len != y.len) return false;
                for (x) |m| {
                    var found = false;
                    for (y) |n| {
                        if (eqlBytes(m.key, n.key) and valuesEqual(m.val, n.val)) {
                            found = true;
                            break;
                        }
                    }
                    if (!found) return false;
                }
                return true;
            },
            else => false,
        },
        .null => switch (b) {
            .null => true,
            else => false,
        },
        .boolean => |x| switch (b) {
            .boolean => |y| x == y,
            else => false,
        },
        .str => |x| switch (b) {
            .str => |y| eqlBytes(x, y),
            else => false,
        },
    };
}

fn numEqIntF64(i: i64, f: f64) bool {
    if (@as(f64, @floatFromInt(i)) != f) return false;
    // round-trip guard: 2^53+1 collapses; only equal when exact both ways
    const back: i64 = @intFromFloat(f);
    return back == i and @as(f64, @floatFromInt(back)) == f;
}

// ------------------------------------------------------ compare_values

/// Rust compare_values — the sort/$sort rank: Num0 Str1 Bool2 Arr3 Obj4 Null5.
pub fn compareValues(a: Val, b: Val) i8 {
    const ra = rank(a);
    const rb = rank(b);
    if (ra != rb) return if (ra < rb) -1 else 1;
    return switch (a) {
        .int => |x| switch (b) {
            .int => |y| intCmp(x, y),
            .float => |f| f64Cmp(@floatFromInt(x), f.v),
            else => 0,
        },
        .float => |f| switch (b) {
            .int => |y| f64Cmp(f.v, @floatFromInt(y)),
            .float => |g| f64Cmp(f.v, g.v),
            else => 0,
        },
        .str => |x| switch (b) {
            .str => |y| bytesCmp(x, y),
            else => 0,
        },
        .boolean => |x| switch (b) {
            .boolean => |y| boolCmp(x, y),
            else => 0,
        },
        else => 0,
    };
}

pub fn rank(v: Val) u8 {
    return switch (v) {
        .int, .float => 0,
        .str => 1,
        .boolean => 2,
        .arr => 3,
        .obj => 4,
        .null => 5,
    };
}

fn intCmp(a: i64, b: i64) i8 {
    if (a < b) return -1;
    if (a > b) return 1;
    return 0;
}

fn f64Cmp(a: f64, b: f64) i8 {
    if (a < b) return -1;
    if (a > b) return 1;
    return 0; // NaN parity: rust partial_cmp().unwrap_or(Equal)
}

fn boolCmp(a: bool, b: bool) i8 {
    if (a == b) return 0;
    return if (a) 1 else -1;
}

/// Byte-wise (Rust String Ord is byte order) — BATTLE checkpoint #5 ✓.
fn bytesCmp(a: []const u8, b: []const u8) i8 {
    const n = @min(a.len, b.len);
    for (0..n) |i| {
        if (a[i] != b[i]) return if (a[i] < b[i]) -1 else 1;
    }
    if (a.len == b.len) return 0;
    return if (a.len < b.len) -1 else 1;
}

// -------------------------------------------------------------- match

pub fn isLogicalOperator(key: []const u8) bool {
    const list = [_][]const u8{ "$and", "$or", "$nor", "$not", "$expr", "$where", "$comment" };
    for (list) |k| {
        if (eqlBytes(key, k)) return true;
    }
    return false;
}

fn isFieldOperator(op: []const u8) bool {
    const list = [_][]const u8{
        "$eq",  "$ne",  "$gt",  "$gte", "$lt",  "$lte", "$in",  "$nin",
        "$exists", "$type", "$size", "$regex", "$options", "$not", "$elemMatch", "$all",
    };
    for (list) |k| {
        if (eqlBytes(op, k)) return true;
    }
    return false;
}

fn guardOperator(op: []const u8) QError!void {
    if (isFieldOperator(op)) return;
    if (eqlBytes(op, "$and") or eqlBytes(op, "$or") or eqlBytes(op, "$nor") or eqlBytes(op, "$expr") or eqlBytes(op, "$where")) return;
    // rust: Err(format!("unknown query operator {}", other))
    return failWith(op);
}

fn failWith(op: []const u8) QError {
    last_op = op;
    err_msg = "";
    return error.BadQuery;
}

var last_op: []const u8 = "";
/// Full message when the error is self-contained (else CLI formats
/// "unknown query operator {last_op}").
pub var err_msg: []const u8 = "";

pub fn lastBadOp() []const u8 {
    return last_op;
}

fn failMsg(m: []const u8) QError {
    err_msg = m;
    return error.BadQuery;
}

/// Rust is_match_all — skip per-document matching entirely.
pub fn isMatchAll(query: Val) bool {
    switch (query) {
        .null => return true,
        .obj => |m| {
            if (m.len == 0) return true;
            if (m.len == 1) {
                if (eqlBytes(m[0].key, "$and")) {
                    switch (m[0].val) {
                        .arr => |items| return items.len == 0,
                        else => {},
                    }
                }
                if (eqlBytes(m[0].key, "$expr")) {
                    switch (m[0].val) {
                        .boolean => |b| return b,
                        else => {},
                    }
                }
            }
            return false;
        },
        else => return false,
    }
}

pub fn matches(doc: Val, query: Val) QError!bool {
    switch (query) {
        .null => return true,
        .obj => {},
        else => {
            err_msg = "query must be a JSON object";
            return error.BadQuery;
        },
    }
    const map = query.obj;
    if (map.len == 0) return true;
    for (map) |entry| {
        const key = entry.key;
        const cond = entry.val;
        if (isLogicalOperator(key)) {
            const ok = if (eqlBytes(key, "$and")) blk: {
                const clauses = asArr(cond) orelse return error.BadQuery; // "$and requires an array"
                var good = true;
                for (clauses) |c| {
                    if (!try matches(doc, c)) {
                        good = false;
                        break;
                    }
                }
                break :blk good;
            } else if (eqlBytes(key, "$or")) blk: {
                const clauses = asArr(cond) orelse return error.BadQuery;
                var good = false;
                for (clauses) |c| {
                    if (try matches(doc, c)) {
                        good = true;
                        break;
                    }
                }
                break :blk good;
            } else if (eqlBytes(key, "$nor")) blk: {
                const clauses = asArr(cond) orelse return error.BadQuery;
                var good = true;
                for (clauses) |c| {
                    if (try matches(doc, c)) {
                        good = false;
                        break;
                    }
                }
                break :blk good;
            } else if (eqlBytes(key, "$not")) blk: {
                break :blk !(try matches(doc, cond));
            } else if (eqlBytes(key, "$expr")) blk: {
                const agg = @import("agg.zig");
                break :blk agg.evalExprCond(doc, cond) catch |e| switch (e) {
                    error.OutOfMemory => return error.OutOfMemory,
                    error.Msg => return failMsg(agg.err_msg),
                };
            } else if (eqlBytes(key, "$where")) {
                return failMsg("$where is not supported by mosql-file");
            } else {
                // $comment lands here in rust too: unknown query operator
                return failWith(key);
            };
            if (!ok) return false;
            continue;
        }
        const actual = getPath(doc, key);
        if (!try matchCondition(actual, cond)) return false;
    }
    return true;
}

fn asArr(v: Val) ?[]const Val {
    switch (v) {
        .arr => |items| return items,
        else => return null,
    }
}

pub fn matchCondition(actual: ?Val, cond: Val) QError!bool {
    // Operator object: any key starting with '$'.
    switch (cond) {
        .obj => |pairs| {
            var any_op = false;
            for (pairs) |p| {
                if (p.key.len > 0 and p.key[0] == '$') {
                    any_op = true;
                    break;
                }
            }
            if (any_op) {
                // $options is only consumed by $regex (M1.5 port of
                // pattern.rs) — skipped like rust skips it in the op loop.
                for (pairs) |p| {
                    if (eqlBytes(p.key, "$options")) continue;
                    try guardOperator(p.key);
                    const op = p.key;
                    const arg = p.val;
                    const ok = if (eqlBytes(op, "$eq"))
                        compareEq(actual, arg)
                    else if (eqlBytes(op, "$ne"))
                        !compareEq(actual, arg)
                    else if (eqlBytes(op, "$gt"))
                        compareCmp(actual, arg, .gt)
                    else if (eqlBytes(op, "$gte"))
                        compareCmp(actual, arg, .gte)
                    else if (eqlBytes(op, "$lt"))
                        compareCmp(actual, arg, .lt)
                    else if (eqlBytes(op, "$lte"))
                        compareCmp(actual, arg, .lte)
                    else if (eqlBytes(op, "$in"))
                        inList(actual, arg)
                    else if (eqlBytes(op, "$nin"))
                        !inList(actual, arg)
                    else if (eqlBytes(op, "$exists")) blk: {
                        const want = truthy(arg);
                        const exists = if (actual) |v| !isValNull(v) else false;
                        break :blk exists == want;
                    } else if (eqlBytes(op, "$type"))
                        typeMatch(actual, arg)
                    else if (eqlBytes(op, "$size")) blk: {
                        const n = asF64(arg);
                        break :blk if (actual) |v| blk2: {
                            switch (v) {
                                .arr => |items| break :blk2 (n != null and @as(f64, @floatFromInt(items.len)) == n.?),
                                else => break :blk2 false,
                            }
                        } else false;
                    } else if (eqlBytes(op, "$regex")) {
                        return failMsg("$regex (pattern.rs) lands in M1.5");
                    } else if (eqlBytes(op, "$not")) blk: {
                        // field-level $not, rust shape-matching
                        switch (arg) {
                            .obj => |inner_pairs| {
                                var any_fop = false;
                                for (inner_pairs) |ip| {
                                    if (isFieldOperator(ip.key)) {
                                        any_fop = true;
                                        break;
                                    }
                                }
                                if (any_fop) {
                                    break :blk !(try matchCondition(actual, arg));
                                } else {
                                    break :blk !(try matchCondition(actual, arg));
                                }
                            },
                            .str => |pat| {
                                _ = pat;
                                return failMsg("$regex (pattern.rs) lands in M1.5");
                            },
                            else => break :blk !(try matchCondition(actual, arg)),
                        }
                    } else if (eqlBytes(op, "$elemMatch")) blk: {
                        break :blk if (actual) |v| blk2: {
                            switch (v) {
                                .arr => |items| {
                                    for (items) |item| {
                                        var hit = false;
                                        switch (arg) {
                                            .obj => |ap| {
                                                var fop = false;
                                                for (ap) |a| {
                                                    if (isFieldOperator(a.key)) {
                                                        fop = true;
                                                        break;
                                                    }
                                                }
                                                if (fop) {
                                                    hit = try matchCondition(item, arg);
                                                } else {
                                                    hit = try matches(item, arg);
                                                }
                                            },
                                            else => hit = try matches(item, arg),
                                        }
                                        if (hit) break :blk2 true;
                                    }
                                    break :blk2 false;
                                },
                                else => break :blk2 false,
                            }
                        } else false;
                    } else if (eqlBytes(op, "$all")) blk: {
                        break :blk if (actual) |v| blk2: {
                            switch (v) {
                                .arr => |items| {
                                    switch (arg) {
                                        .arr => |wanted| {
                                            for (wanted) |w| {
                                                var found = false;
                                                for (items) |i| {
                                                    if (valuesEqual(i, w)) {
                                                        found = true;
                                                        break;
                                                    }
                                                }
                                                if (!found) break :blk2 false;
                                            }
                                            break :blk2 true;
                                        },
                                        else => break :blk2 false,
                                    }
                                },
                                else => break :blk2 false,
                            }
                        } else false;
                    } else {
                        return failWith(op);
                    };
                    if (!ok) return false;
                }
                return true;
            }
        },
        else => {},
    }
    // Plain equality.
    return compareEq(actual, cond);
}

fn isValNull(v: Val) bool {
    return switch (v) {
        .null => true,
        else => false,
    };
}

fn compareEq(actual: ?Val, wanted: Val) bool {
    if (actual) |a| return valuesEqual(a, wanted);
    return isValNull(wanted); // missing == wanted.is_null()
}

const Cmp = enum { gt, gte, lt, lte };

fn compareCmp(actual: ?Val, wanted: Val, pred: Cmp) bool {
    // None | Null => false — range checks never see null/missing.
    const a = actual orelse return false;
    if (isValNull(a)) return false;
    // Type gate: both numbers, or both Str, or both Bool; mixed → false.
    const a_num = isNum(a);
    const w_num = isNum(wanted);
    if (a_num and w_num) {
        // ok
    } else if (!a_num and !w_num) {
        const ok_types = (isStr(a) and isStr(wanted)) or (isBool(a) and isBool(wanted));
        if (!ok_types) return false;
    } else return false;
    const ord = compareValues(a, wanted);
    return switch (pred) {
        .gt => ord == 1,
        .gte => ord >= 0,
        .lt => ord == -1,
        .lte => ord <= 0,
    };
}

fn isNum(v: Val) bool {
    return switch (v) {
        .int, .float => true,
        else => false,
    };
}
fn isStr(v: Val) bool {
    return switch (v) {
        .str => true,
        else => false,
    };
}
fn isBool(v: Val) bool {
    return switch (v) {
        .boolean => true,
        else => false,
    };
}

fn inList(actual: ?Val, arg: Val) bool {
    const list = asArr(arg) orelse return false;
    if (actual) |a| {
        for (list) |v| {
            if (valuesEqual(a, v)) return true;
        }
        return false;
    }
    // missing: any candidate null
    for (list) |v| {
        if (isValNull(v)) return true;
    }
    return false;
}

fn typeName(v: ?Val) []const u8 {
    if (v == null) return "undefined";
    return switch (v.?) {
        .int, .float => "number",
        .str => "string",
        .boolean => "bool",
        .arr => "array",
        .obj => "object",
        .null => "null",
    };
}

fn typeMatch(actual: ?Val, arg: Val) bool {
    const want = switch (arg) {
        .str => |s| s,
        else => return false,
    };
    const name = typeName(actual);
    if (eqlBytes(want, "number")) return eqlBytes(name, "number");
    if (eqlBytes(want, "string")) return eqlBytes(name, "string");
    if (eqlBytes(want, "bool") or eqlBytes(want, "boolean")) return eqlBytes(name, "bool");
    if (eqlBytes(want, "array")) return eqlBytes(name, "array");
    if (eqlBytes(want, "object")) return eqlBytes(name, "object");
    if (eqlBytes(want, "null")) return eqlBytes(name, "null");
    if (eqlBytes(want, "undefined")) return eqlBytes(name, "undefined");
    if (eqlBytes(want, "double") or eqlBytes(want, "int") or eqlBytes(want, "long") or eqlBytes(want, "decimal"))
        return eqlBytes(name, "number");
    return false;
}

fn truthy(v: Val) bool {
    return switch (v) {
        .null => false,
        .boolean => |b| b,
        .int => |i| i != 0,
        .float => |f| f.v != 0,
        .str => |s| s.len > 0,
        else => true,
    };
}

fn asF64(v: Val) ?f64 {
    return switch (v) {
        .int => |i| @floatFromInt(i),
        .float => |f| f.v,
        else => null,
    };
}

// ------------------------------------------------------------- sort

pub fn parseSort(arena: *Arena, spec: Val) QError![]SortKey {
    var keys: []SortKey = &.{};
    switch (spec) {
        .null => {},
        .obj => |map| {
            for (map) |entry| {
                const d = try isDesc(entry.val);
                keys = try appendKey(arena, keys, .{ .field = entry.key, .desc = d });
            }
        },
        .arr => |list| {
            for (list) |item| {
                switch (item) {
                    .arr => |pair| {
                        if (pair.len == 2) {
                            switch (pair[0]) {
                                .str => |name| {
                                    const d = try isDesc(pair[1]);
                                    keys = try appendKey(arena, keys, .{ .field = name, .desc = d });
                                    continue;
                                },
                                else => {},
                            }
                        }
                        return failMsg("sort array entries must be [field, 1|-1]");
                    },
                    else => {
                        return failMsg("sort array entries must be [field, 1|-1]");
                    },
                }
            }
        },
        .str => |s| {
            var it = Split.init(s, ',');
            while (it.next()) |raw_part| {
                const part = trim(raw_part);
                if (part.len == 0) continue;
                var desc = false;
                var name = part;
                if (part[0] == '-') {
                    desc = true;
                    name = trim(part[1..]);
                } else if (part[0] == '+') {
                    name = trim(part[1..]);
                }
                keys = try appendKey(arena, keys, .{ .field = name, .desc = desc });
            }
        },
        else => {
            return failMsg("sort must be an object or array");
        },
    }
    return keys;
}

fn appendKey(arena: *Arena, keys: []SortKey, k: SortKey) ![]SortKey {
    const out = try arena.alloc((keys.len + 1) * @sizeOf(SortKey));
    const slice: []SortKey = @alignCast(@ptrCast(out));
    if (keys.len > 0) @memcpy(slice[0..keys.len], keys);
    slice[keys.len] = k;
    return slice[0 .. keys.len + 1];
}

fn isDesc(v: Val) QError!bool {
    switch (v) {
        .int => |i| return i < 0,
        .float => |f| return f.v < 0,
        .str => |s| {
            // to_ascii_lowercase
            var lower: [16]u8 = undefined;
            if (s.len > lower.len) {
                return failMsg("invalid sort direction");
            }
            for (s, 0..) |c, i| lower[i] = toLower(c);
            const l = lower[0..s.len];
            if (eqlBytes(l, "desc") or eqlBytes(l, "descending") or eqlBytes(l, "-1")) return true;
            if (eqlBytes(l, "asc") or eqlBytes(l, "ascending") or eqlBytes(l, "1")) return false;
            return failMsg("invalid sort direction");
        },
        .boolean => |b| return !b,
        else => {
            return failMsg("sort direction must be 1/-1/asc/desc");
        },
    }
}

fn toLower(c: u8) u8 {
    if (c >= 'A' and c <= 'Z') return c + 32;
    return c;
}

fn trim(s: []const u8) []const u8 {
    var a: usize = 0;
    var b: usize = s.len;
    while (a < b and (s[a] == ' ' or s[a] == '\t')) a += 1;
    while (b > a and (s[b - 1] == ' ' or s[b - 1] == '\t')) b -= 1;
    return s[a..b];
}

/// cmp_docs — missing sorts GREATER than present (rust (None,Some)=Greater),
/// desc inverts per key, stable.
/// A sort key with its dotted path split ONCE. Re-splitting inside the
/// comparator (Split iterator + static-buffer write per call) dominated
/// the 2M-row `--sort` (20 M comparisons x ~100 ns).
const SplitKey = struct {
    storage: [MAX_SEGS][]const u8 = undefined,
    len: usize = 0,
    fn segs(self: *const SplitKey) []const []const u8 {
        return self.storage[0..self.len];
    }
};

const MAX_SORT_KEYS = 8;
var sort_key_buf: [MAX_SORT_KEYS]SplitKey = undefined;

fn cmpDocsPre(a: Val, b: Val, keys: []const SortKey, pre: []const SplitKey) i8 {
    for (keys, 0..) |k, ki| {
        const segs = pre[ki].segs();
        const av = getSegments(a, segs);
        const bv = getSegments(b, segs);
        var ord: i8 = undefined;
        if (av == null and bv == null) {
            ord = 0;
        } else if (av == null) {
            ord = 1;
        } else if (bv == null) {
            ord = -1;
        } else {
            ord = compareValues(av.?, bv.?);
        }
        if (ord != 0) {
            return if (k.desc) -ord else ord;
        }
    }
    return 0;
}

/// Per-comparison fallback for pathological >8-key sorts (keeps the old
/// split-in-place behavior; normal sorts use cmpDocsPre).
pub fn cmpDocs(a: Val, b: Val, keys: []const SortKey) i8 {
    for (keys) |k| {
        const segs = splitSegs(k.field);
        const av = getSegments(a, segs);
        const bv = getSegments(b, segs);
        var ord: i8 = undefined;
        if (av == null and bv == null) {
            ord = 0;
        } else if (av == null) {
            ord = 1;
        } else if (bv == null) {
            ord = -1;
        } else {
            ord = compareValues(av.?, bv.?);
        }
        if (ord != 0) {
            return if (k.desc) -ord else ord;
        }
    }
    return 0;
}

/// Fixed segment buffer for split paths (M1: depth ≤ 8).
const MAX_SEGS = 8;
const SegBuf = struct {
    storage: [MAX_SEGS][]const u8 = undefined,
    len: usize = 0,
};

var seg_scratch: SegBuf = .{}; // single-threaded build: plain static, no TLS

fn splitSegs(path: []const u8) []const []const u8 {
    seg_scratch.len = 0;
    var it = Split.init(path, '.');
    while (it.next()) |seg| {
        if (seg_scratch.len >= MAX_SEGS) break;
        seg_scratch.storage[seg_scratch.len] = seg;
        seg_scratch.len += 1;
    }
    return seg_scratch.storage[0..seg_scratch.len];
}

/// Stable bottom-up merge sort (rust docs.sort_by is stable).
pub fn sortDocs(docs: []Val, keys: []const SortKey, scratch: []Val) void {
    if (docs.len < 2 or keys.len == 0) return;
    const use_pre = keys.len <= MAX_SORT_KEYS;
    if (use_pre) {
        for (keys, 0..) |k, ki| {
            sort_key_buf[ki] = .{};
            var it = Split.init(k.field, '.');
            while (it.next()) |seg| {
                if (sort_key_buf[ki].len >= MAX_SEGS) break;
                sort_key_buf[ki].storage[sort_key_buf[ki].len] = seg;
                sort_key_buf[ki].len += 1;
            }
        }
    }
    var src = docs;
    var dst = scratch;
    var width: usize = 1;
    while (width < docs.len) {
        var i: usize = 0;
        while (i < docs.len) {
            const mid = @min(i + width, docs.len);
            const end = @min(i + 2 * width, docs.len);
            var l = i;
            var r = mid;
            var o = i;
            while (l < mid and r < end) {
                // <= on equal keeps stability (take from left run first)
                const le = if (use_pre)
                    cmpDocsPre(src[l], src[r], keys, sort_key_buf[0..keys.len])
                else
                    cmpDocs(src[l], src[r], keys);
                if (le <= 0) {
                    dst[o] = src[l];
                    l += 1;
                } else {
                    dst[o] = src[r];
                    r += 1;
                }
                o += 1;
            }
            while (l < mid) : (o += 1) {
                dst[o] = src[l];
                l += 1;
            }
            while (r < end) : (o += 1) {
                dst[o] = src[r];
                r += 1;
            }
            i += 2 * width;
        }
        const t = src;
        src = dst;
        dst = t;
        width *= 2;
    }
    // if ended on dst, copy back
    if (@intFromPtr(src.ptr) != @intFromPtr(docs.ptr)) {
        @memcpy(docs, src);
    }
}

// ------------------------------------------------------------- misc

const Split = struct {
    s: []const u8,
    sep: u8,
    pos: usize = 0,
    done: bool = false,

    fn init(s: []const u8, sep: u8) Split {
        return .{ .s = s, .sep = sep };
    }

    fn next(self: *Split) ?[]const u8 {
        // Mirrors Rust's str::split: yields the trailing empty segment
        // ("a." -> ["a", ""]) and a single "" for the empty string.
        if (self.done) return null;
        if (self.pos > self.s.len) {
            self.done = true;
            return null;
        }
        var i = self.pos;
        while (i < self.s.len and self.s[i] != self.sep) i += 1;
        const part = self.s[self.pos..i];
        if (i == self.s.len) {
            self.done = true;
        } else {
            self.pos = i + 1;
        }
        return part;
    }
};
