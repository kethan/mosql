// Mango query engine — nostd, arena-backed, evaluates parsed Values.
// Mirrors the JS reference (ref/memory-db.mjs) behavior for every operator
// the conformance corpus exercises; see ../README.md for the semantics
// rules (key-order-insensitive equality, missing-vs-null distinction).
const json = @import("json.zig");
const Arena = @import("arena.zig").Arena;
const Value = json.Value;
const Member = json.Member;

// ---------------------------------------------------------------------------
// Small helpers (no std: byte equality, numeric coercion)
// ---------------------------------------------------------------------------

pub fn eqlBytes(a: []const u8, b: []const u8) bool {
    if (a.len != b.len) return false;
    for (a, b) |x, y| if (x != y) return false;
    return true;
}

pub fn isDollar(key: []const u8) bool {
    return key.len > 0 and key[0] == '$';
}

pub fn asNum(v: *const Value) ?f64 {
    return switch (v.*) {
        .int => |i| @floatFromInt(i),
        .float => |f| f,
        else => null,
    };
}

const NIL_DOC = Value{ .nil = {} };

// ---------------------------------------------------------------------------
// Path access: dot notation without allocating
// ---------------------------------------------------------------------------

pub fn getPath(doc: *const Value, path: []const u8) ?*const Value {
    var cur: *const Value = doc;
    var start: usize = 0;
    while (true) {
        const rest = path[start..];
        const seg_len = for (rest, 0..) |c, i| {
            if (c == '.') break i;
        } else rest.len;
        const seg = rest[0..seg_len];
        cur = switch (cur.*) {
            .obj => |members| blk: {
                for (members) |*m| {
                    if (eqlBytes(m.key, seg)) break :blk &m.value;
                }
                return null;
            },
            .arr => |items| blk: {
                // JS-style numeric indexing into arrays.
                if (seg.len == 0 or seg.len > 18) return null;
                var idx: usize = 0;
                for (seg) |c| {
                    if (c < '0' or c > '9') return null;
                    idx = idx * 10 + (c - '0');
                }
                if (idx >= items.len) return null;
                break :blk &items[idx];
            },
            else => return null,
        };
        if (seg_len == rest.len) return cur;
        start += seg_len + 1;
    }
}

// ---------------------------------------------------------------------------
// Deep equality (key-order-insensitive; numeric cross-type)
// ---------------------------------------------------------------------------

pub fn deepEquals(a: *const Value, b: *const Value) bool {
    if (asNum(a)) |x| {
        if (asNum(b)) |y| return x == y;
        return false;
    }
    switch (a.*) {
        .nil => return b.* == .nil,
        .boolean => |x| return b.* == .boolean and b.boolean == x,
        .str => |x| {
            switch (b.*) {
                .str => |y| return eqlBytes(x, y),
                else => return false,
            }
        },
        .arr => |xs| {
            switch (b.*) {
                .arr => |ys| {
                    if (xs.len != ys.len) return false;
                    for (xs, ys) |*x, *y| if (!deepEquals(x, y)) return false;
                    return true;
                },
                else => return false,
            }
        },
        .obj => |xs| {
            switch (b.*) {
                .obj => |ys| {
                    if (xs.len != ys.len) return false;
                    for (xs) |*x| {
                        var found = false;
                        for (ys) |*y| {
                            if (eqlBytes(x.key, y.key)) {
                                if (!deepEquals(&x.value, &y.value)) return false;
                                found = true;
                                break;
                            }
                        }
                        if (!found) return false;
                    }
                    return true;
                },
                else => return false,
            }
        },
        .int, .float => return false, // unreachable: handled by asNum
    }
}

/// Compare two present values: <0, 0, >0. Null/missing sorts last (the
/// reference's ordering). Null on incomparable type pairs (the corpus is
/// type-homogeneous; mixed pairs follow Mongo's type bracketing = never
/// match rather than JS coercion).
pub fn compareValues(a: *const Value, b: *const Value) ?i32 {
    if (asNum(a)) |x| {
        if (asNum(b)) |y| {
            if (x < y) return -1;
            if (x > y) return 1;
            return 0;
        }
        return null;
    }
    if (a.* == .str and b.* == .str) {
        const x = a.str;
        const y = b.str;
        const n = @min(x.len, y.len);
        for (0..n) |i| {
            if (x[i] < y[i]) return -1;
            if (x[i] > y[i]) return 1;
        }
        if (x.len < y.len) return -1;
        if (x.len > y.len) return 1;
        return 0;
    }
    if (a.* == .boolean and b.* == .boolean) {
        if (a.boolean == b.boolean) return 0;
        return if (!a.boolean) -1 else 1;
    }
    if (a.* == .nil and b.* == .nil) return 0;
    return null;
}

fn isNullish(v: ?*const Value) bool {
    return v == null or v.?.* == .nil;
}

// ---------------------------------------------------------------------------
// Glob matching for $like/$ilike (JS reference: % → .*, _ → .)
// ---------------------------------------------------------------------------

fn globMatch(pattern: []const u8, text: []const u8, fold: bool) bool {
    var pi: usize = 0;
    var ti: usize = 0;
    var star: usize = std_max_usize;
    var backup: usize = 0;
    while (ti < text.len) {
        if (pi < pattern.len and matchChar(pattern[pi], text[ti], fold)) {
            pi += 1;
            ti += 1;
        } else if (pi < pattern.len and pattern[pi] == '%') {
            star = pi;
            backup = ti;
            pi += 1;
        } else if (star != std_max_usize) {
            pi = star + 1;
            backup += 1;
            ti = backup;
        } else {
            return false;
        }
    }
    while (pi < pattern.len and pattern[pi] == '%') pi += 1;
    return pi == pattern.len;
}

fn matchChar(p: u8, t: u8, fold: bool) bool {
    if (p == '?') return true;
    if (fold) return lower(p) == lower(t);
    return p == t;
}

fn lower(c: u8) u8 {
    return if (c >= 'A' and c <= 'Z') c + 32 else c;
}

const std_max_usize: usize = ~@as(usize, 0);

// ---------------------------------------------------------------------------
// Filter: match(doc, query)
// ---------------------------------------------------------------------------

pub fn match(doc: *const Value, q: *const Value, arena: *Arena) bool {
    const members = switch (q.*) {
        .obj => |m| m,
        else => return false, // reference throws "Query must be object"
    };
    for (members) |*m| {
        if (isDollar(m.key)) {
            if (isLogicalOp(m.key)) {
                if (!topLevelOp(m.key, &m.value, doc, arena)) return false;
            } else {
                // Reference: a top-level field op compares against the
                // document itself ({$gt: 25} on a scalar doc, and the
                // inside of {$not: {$gt: 25}}).
                if (!fieldOp(m.key, &m.value, doc, arena)) return false;
            }
        } else {
            const value = getPath(doc, m.key);
            if (!evalCond(&m.value, value, arena)) return false;
        }
    }
    return true;
}

fn isLogicalOp(op: []const u8) bool {
    return eqlBytes(op, "$and") or eqlBytes(op, "$or") or eqlBytes(op, "$nor") or
        eqlBytes(op, "$not") or eqlBytes(op, "$expr");
}

fn topLevelOp(op: []const u8, arg: *const Value, doc: *const Value, arena: *Arena) bool {
    if (eqlBytes(op, "$and")) {
        const items = switch (arg.*) { .arr => |a| a, else => return false };
        for (items) |*c| if (!match(doc, c, arena)) return false;
        return true;
    }
    if (eqlBytes(op, "$or")) {
        const items = switch (arg.*) { .arr => |a| a, else => return false };
        for (items) |*c| if (match(doc, c, arena)) return true;
        return false;
    }
    if (eqlBytes(op, "$nor")) {
        const items = switch (arg.*) { .arr => |a| a, else => return false };
        for (items) |*c| if (match(doc, c, arena)) return false;
        return true;
    }
    if (eqlBytes(op, "$not")) return !match(doc, arg, arena);
    if (eqlBytes(op, "$expr")) {
        return truthy(evalExpr(arg, doc));
    }
    return false; // $where and unknown top-level ops
}

fn truthy(v: ?Value) bool {
    const x = v orelse return false;
    return switch (x) {
        .nil => false,
        .boolean => |b| b,
        .int => |i| i != 0,
        .float => |f| f != 0,
        .str => |s| s.len > 0,
        .arr, .obj => true,
    };
}

/// MongoDB equality: a scalar query matches an array field that
/// contains the scalar (compat/array-containment-eq). Direct equality
/// first, then array containment.
pub fn eqMatch(v: *const Value, want: *const Value) bool {
    if (deepEquals(want, v)) return true;
    if (v.* == .arr and want.* != .arr) {
        for (v.arr) |*it| {
            if (deepEquals(want, it)) return true;
        }
    }
    return false;
}

/// Reference semantics: an object condition runs every entry; a non-$
/// entry answers with whole-object equality (immediate), a $ entry with
/// the operator. Missing fields arrive as `null` pointers.
fn evalCond(cond: *const Value, value: ?*const Value, arena: *Arena) bool {
    switch (cond.*) {
        .obj => |entries| {
            for (entries) |*m| {
                if (isDollar(m.key)) {
                    if (!fieldOp(m.key, &m.value, value, arena)) return false;
                } else {
                    // Whole-object literal equality (same answer for
                    // every entry — the reference returns it directly).
                    return if (value) |v| eqMatch(v, cond) else false;
                }
            }
            return true; // empty condition object matches everything
        },
        else => return if (value) |v| eqMatch(v, cond) else false,
    }
}

fn fieldOp(op: []const u8, arg: *const Value, value: ?*const Value, arena: *Arena) bool {
    if (eqlBytes(op, "$eq")) return if (value) |v| eqMatch(v, arg) else false;
    if (eqlBytes(op, "$ne")) return !(if (value) |v| eqMatch(v, arg) else false);

    if (eqlBytes(op, "$gt") or eqlBytes(op, "$gte") or eqlBytes(op, "$lt") or eqlBytes(op, "$lte")) {
        const v = value orelse return false;
        const c = compareValues(v, arg) orelse return false;
        if (eqlBytes(op, "$gt")) return c > 0;
        if (eqlBytes(op, "$gte")) return c >= 0;
        if (eqlBytes(op, "$lt")) return c < 0;
        return c <= 0;
    }

    if (eqlBytes(op, "$in")) {
        const items = switch (arg.*) { .arr => |a| a, else => return false };
        const v = value orelse return false;
        for (items) |*x| if (eqMatch(v, x)) return true;
        return false;
    }
    if (eqlBytes(op, "$nin")) {
        const items = switch (arg.*) { .arr => |a| a, else => return false };
        const v = value orelse return false;
        for (items) |*x| if (eqMatch(v, x)) return false;
        return true;
    }

    if (eqlBytes(op, "$exists")) {
        const want = switch (arg.*) { .boolean => |b| b, else => return false };
        const present = value != null and value.?.* != .nil;
        return present == want;
    }

    if (eqlBytes(op, "$type")) {
        const want = switch (arg.*) { .str => |s| s, else => return false };
        const v = value orelse {
            return eqlBytes(want, "undefined");
        };
        return switch (v.*) {
            .nil => eqlBytes(want, "null"),
            .boolean => eqlBytes(want, "boolean"),
            .int, .float => eqlBytes(want, "number"),
            .str => eqlBytes(want, "string"),
            .arr => eqlBytes(want, "array"),
            .obj => eqlBytes(want, "object"),
        };
    }

    if (eqlBytes(op, "$mod")) {
        const parts = switch (arg.*) { .arr => |a| a, else => return false };
        if (parts.len != 2) return false;
        const v = asNum(value orelse return false) orelse return false;
        const d = asNum(&parts[0]) orelse return false;
        const r = asNum(&parts[1]) orelse return false;
        if (d == 0) return false;
        return @rem(v, d) == r;
    }

    if (eqlBytes(op, "$between")) {
        const parts = switch (arg.*) { .arr => |a| a, else => return false };
        if (parts.len != 2) return false;
        const v = value orelse return false;
        const lo = compareValues(v, &parts[0]) orelse return false;
        const hi = compareValues(v, &parts[1]) orelse return false;
        return lo >= 0 and hi <= 0;
    }

    if (eqlBytes(op, "$elemMatch")) {
        const items = switch ((value orelse return false).*) { .arr => |a| a, else => return false };
        for (items) |*item| if (match(item, arg, arena)) return true;
        return false;
    }

    if (eqlBytes(op, "$all")) {
        const want = switch (arg.*) { .arr => |a| a, else => return false };
        const items = switch ((value orelse return false).*) { .arr => |a| a, else => return false };
        for (want) |*w| {
            var hit = false;
            for (items) |*it| if (deepEquals(w, it)) {
                hit = true;
                break;
            };
            if (!hit) return false;
        }
        return true;
    }

    if (eqlBytes(op, "$size")) {
        const want = switch (arg.*) { .int => |i| i, else => return false };
        const items = switch ((value orelse return false).*) { .arr => |a| a, else => return false };
        return @as(i64, @intCast(items.len)) == want;
    }

    if (eqlBytes(op, "$like") or eqlBytes(op, "$ilike") or eqlBytes(op, "$nlike") or eqlBytes(op, "$nilike")) {
        const pat = switch (arg.*) { .str => |s| s, else => return false };
        const text = switch ((value orelse return false).*) { .str => |s| s, else => return false };
        const fold = eqlBytes(op, "$ilike") or eqlBytes(op, "$nilike");
        const hit = globMatch(pat, text, fold);
        if (eqlBytes(op, "$nlike") or eqlBytes(op, "$nilike")) return !hit;
        return hit;
    }

    if (eqlBytes(op, "$regex")) return false; // skipped by the loader (v1)

    if (eqlBytes(op, "$not")) {
        const doc = value orelse &NIL_DOC;
        return !match(doc, arg, arena);
    }
    if (eqlBytes(op, "$and") or eqlBytes(op, "$or") or eqlBytes(op, "$nor")) {
        const items = switch (arg.*) { .arr => |a| a, else => return false };
        const doc = value orelse &NIL_DOC;
        if (eqlBytes(op, "$and")) {
            for (items) |*c| if (!match(doc, c, arena)) return false;
            return true;
        }
        if (eqlBytes(op, "$or")) {
            for (items) |*c| if (match(doc, c, arena)) return true;
            return false;
        }
        for (items) |*c| if (match(doc, c, arena)) return false;
        return true;
    }
    if (eqlBytes(op, "$expr")) {
        const doc = value orelse &NIL_DOC;
        return truthy(evalExpr(arg, doc));
    }
    return false; // $where, $regex, unknown operators
}

// ---------------------------------------------------------------------------
// Expressions ($expr, projection values): minimal operator set
// ---------------------------------------------------------------------------

fn exprArg(raw: *const Value, i: usize) ?*const Value {
    switch (raw.*) {
        .arr => |items| return if (i < items.len) &items[i] else null,
        else => return if (i == 0) raw else null,
    }
}

/// Evaluate an aggregation-style expression against `doc`. `null` means
/// "unsupported" (the reference would throw).
pub fn evalExpr(e: *const Value, doc: *const Value) ?Value {
    switch (e.*) {
        .str => |s| {
            if (s.len > 0 and s[0] == '$') {
                const path = if (s.len > 1 and s[1] == '$') s[2..] else s[1..];
                return if (getPath(doc, path)) |v| v.* else Value{ .nil = {} };
            }
            return e.*;
        },
        .obj => |members| {
            if (members.len == 0) return e.*;
            const op = members[0].key;
            // Mongo: an object without an operator at the front is a
            // literal (compat/project-literal-object); the JS reference
            // throws instead. Multi-key objects are literals too.
            if (!isDollar(op)) return e.*;
            if (members.len != 1) return null;
            const raw = &members[0].value;

            if (eqlBytes(op, "$literal")) return (exprArg(raw, 0) orelse return null).*;

            // Comparison family
            if (eqlBytes(op, "$eq") or eqlBytes(op, "$ne") or eqlBytes(op, "$gt") or
                eqlBytes(op, "$gte") or eqlBytes(op, "$lt") or eqlBytes(op, "$lte") or
                eqlBytes(op, "$cmp"))
            {
                const a = evalExpr(exprArg(raw, 0) orelse return null, doc) orelse return null;
                const b = evalExpr(exprArg(raw, 1) orelse return null, doc) orelse return null;
                if (eqlBytes(op, "$eq")) return Value{ .boolean = deepEquals(&a, &b) };
                if (eqlBytes(op, "$ne")) return Value{ .boolean = !deepEquals(&a, &b) };
                const c = compareValues(&a, &b) orelse {
                    // JS: any comparison with undefined is false ($cmp → null)
                    if (eqlBytes(op, "$cmp")) return Value{ .nil = {} };
                    return Value{ .boolean = false };
                };
                if (eqlBytes(op, "$gt")) return Value{ .boolean = c > 0 };
                if (eqlBytes(op, "$gte")) return Value{ .boolean = c >= 0 };
                if (eqlBytes(op, "$lt")) return Value{ .boolean = c < 0 };
                if (eqlBytes(op, "$lte")) return Value{ .boolean = c <= 0 };
                return Value{ .int = c };
            }

            // Arithmetic family (missing → 0, like the reference's `|| 0`)
            if (eqlBytes(op, "$add") or eqlBytes(op, "$subtract") or eqlBytes(op, "$multiply") or
                eqlBytes(op, "$divide") or eqlBytes(op, "$mod"))
            {
                const items = switch (raw.*) { .arr => |a| a, else => return null };
                if (items.len == 0) return null;
                var all_int = true;
                var acc: f64 = undefined;
                for (items, 0..) |*it, i| {
                    const v = evalExpr(it, doc) orelse return null;
                    const n = switch (v) {
                        .int => |x| @as(f64, @floatFromInt(x)),
                        .float => |x| x,
                        .nil => 0.0, // reference: `|| 0`
                        else => return null,
                    };
                    if (v != .int) all_int = false;
                    if (i == 0) {
                        acc = n;
                    } else if (eqlBytes(op, "$add")) {
                        acc += n;
                    } else if (eqlBytes(op, "$subtract")) {
                        acc -= n;
                    } else if (eqlBytes(op, "$multiply")) {
                        acc *= n;
                    } else if (eqlBytes(op, "$divide")) {
                        if (n == 0) return Value{ .nil = {} };
                        acc /= n;
                        all_int = false;
                    } else { // $mod
                        if (n == 0) return Value{ .nil = {} };
                        acc = @rem(acc, n);
                    }
                }
                if (all_int and !eqlBytes(op, "$divide")) return Value{ .int = @intFromFloat(acc) };
                return Value{ .float = acc };
            }
            return null;
        },
        else => return e.*, // literal numbers, bools, arrays, null
    }
}

// ---------------------------------------------------------------------------
// Sort (reference: nulls always last; multi-key; insertion sort)
// ---------------------------------------------------------------------------

fn cmpForSort(a: ?*const Value, b: ?*const Value) i32 {
    const an = isNullish(a);
    const bn = isNullish(b);
    if (an and bn) return 0;
    // MongoDB: null is the lowest BSON value — first ascending, last
    // descending (the JS reference pins nulls last in both directions;
    // compat/sort-null-asc pins mongo as the zig target).
    if (an) return -1;
    if (bn) return 1;
    return compareValues(a.?, b.?) orelse 0;
}

pub fn sortDocs(docs: [](*const Value), keys: *const Value) void {
    const members = switch (keys.*) { .obj => |m| m, else => return };
    // Insertion sort — the corpus sorts tiny windows; a heap/top-k lands
    // with the storage work.
    var i: usize = 1;
    while (i < docs.len) : (i += 1) {
        var j = i;
        while (j > 0 and cmpDocs(docs[j - 1], docs[j], members) > 0) : (j -= 1) {
            const tmp = docs[j - 1];
            docs[j - 1] = docs[j];
            docs[j] = tmp;
        }
    }
}

fn cmpDocs(a: *const Value, b: *const Value, keys: []const Member) i32 {
    for (keys) |k| {
        const ord: i32 = switch (k.value) {
            .int => |i| if (i < 0) -1 else 1,
            else => 1,
        };
        const c = cmpForSort(getPath(a, k.key), getPath(b, k.key));
        if (c != 0) return c * ord;
    }
    return 0;
}

// ---------------------------------------------------------------------------
// Projection (reference find(): inclusion / exclusion, dot paths)
// ---------------------------------------------------------------------------

const Pair = struct { path: []const u8, value: *const Value };

pub fn project(doc: *const Value, proj: *const Value, arena: *Arena) error{OutOfMemory}!Value {
    const entries = switch (proj.*) { .obj => |m| m, else => return doc.* };
    var has_inc = false;
    for (entries) |m| {
        if ((m.value == .int and m.value.int == 1) or (m.value == .boolean and m.value.boolean)) {
            has_inc = true;
        }
    }
    if (has_inc) {
        // Inclusion: collect present paths in projection order, then build
        // the nested result tree in the arena.
        var pairs_buf: [128]Pair = undefined;
        var n: usize = 0;
        for (entries) |*m| {
            const one = m.value == .int and m.value.int == 1;
            const truthy_bool = m.value == .boolean and m.value.boolean;
            if (one or truthy_bool) {
                if (getPath(doc, m.key)) |v| {
                    if (n >= pairs_buf.len) return error.OutOfMemory;
                    pairs_buf[n] = .{ .path = m.key, .value = v };
                    n += 1;
                }
            } else if (m.value == .obj or (m.value == .str and isDollar(m.value.str))) {
                if (evalExpr(&m.value, doc)) |ev| {
                    if (n >= pairs_buf.len) return error.OutOfMemory;
                    // Reference assigns the dotted key literally here.
                    const slot = try arena.allocSlice(Value, 1);
                    slot[0] = ev;
                    pairs_buf[n] = .{ .path = try arena.dupe(m.key), .value = &slot[0] };
                    n += 1;
                }
            }
            // other literal values are ignored (as in the reference)
        }
        // _id rule: kept unless explicitly excluded with 0.
        var id_in_proj = false;
        var id_excluded = false;
        for (entries) |m| {
            if (eqlBytes(m.key, "_id")) {
                id_in_proj = true;
                if (m.value == .int and m.value.int == 0) id_excluded = true;
                if (m.value == .boolean and !m.value.boolean) id_excluded = true;
            }
        }
        if (!id_excluded and (doc.* == .obj)) {
            var has_id = false;
            for (doc.obj) |m| if (eqlBytes(m.key, "_id")) {
                has_id = true;
                break;
            };
            if (has_id and !id_in_proj) {
                if (n >= pairs_buf.len) return error.OutOfMemory;
                for (doc.obj) |*m| {
                    if (eqlBytes(m.key, "_id")) {
                        pairs_buf[n] = .{ .path = "_id", .value = &m.value };
                        n += 1;
                        break;
                    }
                }
            }
        }
        return buildTree(pairs_buf[0..n], arena);
    }

    // Exclusion: deep-copy the document, then delete the listed paths.
    var copy = try deepCopy(doc, arena);
    for (entries) |m| {
        const zero = m.value == .int and m.value.int == 0;
        const falseb = m.value == .boolean and !m.value.boolean;
        if (zero or falseb) delPath(&copy, m.key, arena);
    }
    return copy;
}

fn firstSeg(path: []const u8) []const u8 {
    for (path, 0..) |c, i| {
        if (c == '.') return path[0..i];
    }
    return path;
}

fn restSeg(path: []const u8) ?[]const u8 {
    for (path, 0..) |c, i| {
        if (c == '.') return path[i + 1 ..];
    }
    return null;
}

/// Build the nested object for inclusion projections. Groups pairs by
/// their first path segment (first-appearance order); a leaf pair wins
/// over deeper paths sharing its prefix (never exercised by the corpus).
fn buildTree(pairs: []const Pair, arena: *Arena) error{OutOfMemory}!Value {
    if (pairs.len == 0) return Value{ .obj = try arena.allocSlice(Member, 0) };
    var members: [128]Member = undefined;
    var m_count: usize = 0;
    var i: usize = 0;
    while (i < pairs.len) {
        const seg = firstSeg(pairs[i].path);
        var j = i;
        while (j < pairs.len and eqlBytes(firstSeg(pairs[j].path), seg)) j += 1;
        // Leaf within this group?
        var leaf: ?*const Value = null;
        var k = i;
        while (k < j) : (k += 1) {
            if (restSeg(pairs[k].path) == null) leaf = pairs[k].value;
        }
        const member_value: Value = if (leaf) |lv| lv.* else blk: {
            // Strip the prefix and recurse.
            var sub: [128]Pair = undefined;
            var s: usize = 0;
            var t = i;
            while (t < j) : (t += 1) {
                const rest = restSeg(pairs[t].path).?;
                sub[s] = .{ .path = rest, .value = pairs[t].value };
                s += 1;
            }
            break :blk try buildTree(sub[0..s], arena);
        };
        if (m_count >= members.len) return error.OutOfMemory;
        members[m_count] = .{ .key = seg, .value = member_value };
        m_count += 1;
        i = j;
    }
    const out = try arena.allocSlice(Member, m_count);
    @memcpy(out, members[0..m_count]);
    return Value{ .obj = out };
}

/// Reference setPath: walk/create dot-path intermediates (`{}` unless
/// the next segment is numeric, which creates `[]`), then assign.
pub fn setPath(root: *Value, path: []const u8, val: Value, arena: *Arena) error{OutOfMemory}!void {
    var start: usize = 0;
    var curr: *Value = root;
    while (start < path.len) {
        var end = start;
        while (end < path.len and path[end] != '.') : (end += 1) {}
        const seg = path[start..end];
        const is_last = end == path.len;
        if (is_last) {
            switch (curr.*) {
                .obj => |members| {
                    for (members) |*m| {
                        if (eqlBytes(m.key, seg)) {
                            m.value = val;
                            return;
                        }
                    }
                    const grown = try arena.allocSlice(Member, members.len + 1);
                    @memcpy(grown[0..members.len], members);
                    grown[members.len] = .{ .key = seg, .value = val };
                    curr.* = Value{ .obj = grown };
                },
                .arr => |items| {
                    const idx = parseUsizeDec(seg) orelse return; // JS: named prop on array (invisible in JSON)
                    if (idx < items.len) items[idx] = val;
                },
                else => return, // JS would throw; corpus never lands here
            }
            return;
        }
        // Intermediate segment: descend or create.
        const next = path[end + 1];
        const want_arr = next >= '0' and next <= '9';
        var child: ?*Value = null;
        switch (curr.*) {
            .obj => |members| {
                for (members) |*m| {
                    if (eqlBytes(m.key, seg)) {
                        child = &m.value;
                        break;
                    }
                }
                if (child == null) {
                    const grown = try arena.allocSlice(Member, members.len + 1);
                    @memcpy(grown[0..members.len], members);
                    const empty: Value = if (want_arr) Value{ .arr = &.{} } else Value{ .obj = &.{} };
                    grown[members.len] = .{ .key = seg, .value = empty };
                    curr.* = Value{ .obj = grown };
                    child = &grown[members.len].value;
                }
            },
            .arr => |items| {
                const idx = parseUsizeDec(seg) orelse return;
                if (idx < items.len) child = &items[idx];
            },
            else => return,
        }
        const c = child orelse return;
        // Replace non-object intermediates (JS: typeof check).
        switch (c.*) {
            .obj, .arr => {},
            else => {
                c.* = if (want_arr) Value{ .arr = &.{} } else Value{ .obj = &.{} };
            },
        }
        curr = c;
        start = end + 1;
    }
}

fn parseUsizeDec(s: []const u8) ?usize {
    if (s.len == 0) return null;
    var n: usize = 0;
    for (s) |c| {
        if (c < '0' or c > '9') return null;
        n = n * 10 + (c - '0');
    }
    return n;
}

fn writeInt(buf: []u8, v: anytype) []const u8 {
    const T = @TypeOf(v);
    var i: usize = buf.len;
    var neg = false;
    var n: u64 = undefined;
    const info = @typeInfo(T);
    if (info == .int and info.int.signedness == .signed) {
        if (v < 0) {
            neg = true;
            n = @abs(v);
        } else n = @intCast(v);
    } else n = @intCast(v);
    if (n == 0) {
        i -= 1;
        buf[i] = '0';
    } else {
        while (n > 0) : (n /= 10) {
            i -= 1;
            buf[i] = @intCast('0' + (n % 10));
        }
    }
    if (neg) {
        i -= 1;
        buf[i] = '-';
    }
    return buf[i..];
}

fn writeFloatKey(buf: []u8, f: f64) []const u8 {
    // Identity string for grouping only (not display): normalized bit
    // pattern — -0 collapses to 0 like JS stringify; corpus keys are
    // ints/strings anyway.
    const norm: u64 = @bitCast(if (f == 0) @as(f64, 0) else f);
    return writeInt(buf, norm);
}

/// Compact JSON with insertion-ordered keys — the group/set identity
/// string (JS JSON.stringify equivalent for grouping purposes).
pub fn keyString(v: *const Value, buf: []u8) error{BufferTooSmall}![]const u8 {
    var w = KBuf{ .buf = buf };
    try w.value(v);
    return w.buf[0..w.len];
}

const KBuf = struct {
    buf: []u8,
    len: usize = 0,

    fn raw(self: *KBuf, x: []const u8) error{BufferTooSmall}!void {
        if (self.len + x.len > self.buf.len) return error.BufferTooSmall;
        @memcpy(self.buf[self.len..][0..x.len], x);
        self.len += x.len;
    }

    fn value(self: *KBuf, v: *const Value) error{BufferTooSmall}!void {
        switch (v.*) {
            .nil => try self.raw("null"),
            .boolean => |b| try self.raw(if (b) "true" else "false"),
            .int => |i| {
                var tmp: [24]u8 = undefined;
                try self.raw(writeInt(&tmp, i));
            },
            .float => |f| {
                var tmp: [40]u8 = undefined;
                try self.raw(writeFloatKey(&tmp, f));
            },
            .str => |s| {
                try self.raw("\"");
                try self.raw(s);
                try self.raw("\"");
            },
            .arr => |items| {
                try self.raw("[");
                for (items, 0..) |*it, i| {
                    if (i > 0) try self.raw(",");
                    try self.value(it);
                }
                try self.raw("]");
            },
            .obj => |members| {
                try self.raw("{");
                for (members, 0..) |*m, i| {
                    if (i > 0) try self.raw(",");
                    try self.raw("\"");
                    try self.raw(m.key);
                    try self.raw("\":");
                    try self.value(&m.value);
                }
                try self.raw("}");
            },
        }
    }
};

pub fn deepCopy(v: *const Value, arena: *Arena) error{OutOfMemory}!Value {
    switch (v.*) {
        .obj => |members| {
            const out = try arena.allocSlice(Member, members.len);
            for (members, 0..) |m, i| {
                out[i] = .{ .key = m.key, .value = try deepCopy(&m.value, arena) };
            }
            return Value{ .obj = out };
        },
        .arr => |items| {
            const out = try arena.allocSlice(Value, items.len);
            for (items, 0..) |*it, i| out[i] = try deepCopy(it, arena);
            return Value{ .arr = out };
        },
        else => return v.*,
    }
}

/// Delete `path` from a mutable (arena-owned) copy. Missing paths are
/// silently ignored, as in the reference. Removing a member rebuilds the
/// slice — the bump arena never shrinks.
pub fn delPath(v: *Value, path: []const u8, arena: *Arena) void {
    var seg_start: usize = 0;
    var cur = v;
    while (true) {
        const rest = path[seg_start..];
        var seg_len = rest.len;
        var next_start = path.len + 1; // sentinel: no more segments
        for (rest, 0..) |c, idx| {
            if (c == '.') {
                seg_len = idx;
                next_start = seg_start + idx + 1;
                break;
            }
        }
        const seg = rest[0..seg_len];
        if (next_start > path.len) {
            // Last segment: remove `seg` from cur's object members.
            if (cur.* != .obj) return;
            const members = cur.obj;
            var idx: ?usize = null;
            for (members, 0..) |m, i| {
                if (eqlBytes(m.key, seg)) {
                    idx = i;
                    break;
                }
            }
            const remove = idx orelse return;
            const out = arena.allocSlice(Member, members.len - 1) catch return;
            for (members, 0..) |m, i| {
                if (i < remove) out[i] = m else if (i > remove) out[i - 1] = m;
            }
            cur.obj = out;
            return;
        }
        // Intermediate: descend.
        if (cur.* != .obj) return;
        var found = false;
        for (cur.obj) |*m| {
            if (eqlBytes(m.key, seg)) {
                cur = &m.value;
                found = true;
                break;
            }
        }
        if (!found) return;
        seg_start = next_start;
    }
}

// ---------------------------------------------------------------------------
// find(): filter → sort → skip/limit → count/distinct/projection
// ---------------------------------------------------------------------------

pub const FindArgs = struct {
    query: *const Value,
    projection: ?*const Value = null,
    sort: ?*const Value = null,
    skip: usize = 0,
    limit: ?usize = null,
    count: bool = false,
    distinct: ?[]const u8 = null,
};

pub const FindResult = union(enum) {
    docs: []Value,
    values: []Value,
    count: usize,
};

pub fn find(docs: []const Value, args: FindArgs, arena: *Arena) error{OutOfMemory}!FindResult {
    // Two passes: count, then collect (the bump arena cannot grow).
    var n: usize = 0;
    for (docs) |*d| {
        if (match(d, args.query, arena)) n += 1;
    }
    const matched = try arena.allocSlice(*const Value, n);
    var m: usize = 0;
    for (docs) |*d| {
        if (match(d, args.query, arena)) {
            matched[m] = d;
            m += 1;
        }
    }

    if (args.sort) |keys| sortDocs(matched, keys);

    const start = @min(args.skip, matched.len);
    const end = blk: {
        const lim = args.limit orelse matched.len;
        break :blk @min(start + lim, matched.len);
    };
    const window = matched[start..end];

    if (args.count) return FindResult{ .count = window.len };

    if (args.distinct) |field| {
        const out = try arena.allocSlice(Value, window.len);
        var k: usize = 0;
        for (window) |d| {
            if (getPath(d, field)) |v| {
                var dup = false;
                for (out[0..k]) |*prev| if (deepEquals(prev, v)) {
                    dup = true;
                    break;
                };
                if (!dup) {
                    out[k] = v.*;
                    k += 1;
                }
            }
        }
        return FindResult{ .values = out[0..k] };
    }

    const out = try arena.allocSlice(Value, window.len);
    if (args.projection) |proj| {
        for (window, 0..) |d, i| out[i] = try project(d, proj, arena);
    } else {
        for (window, 0..) |d, i| out[i] = d.*;
    }
    return FindResult{ .docs = out };
}
