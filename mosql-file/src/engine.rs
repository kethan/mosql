//! MongoDB-style query filter, update modifiers and aggregation pipeline.
//!
//! This mirrors `mosql`'s in-memory `CollectionApi` 1:1:
//!
//! * comparisons `$eq $ne $gt $gte $lt $lte $in $nin $exists $type $size`,
//!   logical `$and $or $nor $not`, field-to-field `$expr`, and the compact
//!   wildcard `$regex` matcher from [`crate::pattern`];
//! * updates `$set $unset $inc $mul $min $max $rename $push $pull $addToSet`;
//! * stages `$match $project $group $sort $skip $limit $unwind $count`.

use alloc::collections::BTreeMap;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

use crate::json::{self, Obj, Val};
use crate::pattern;

// ---------------------------------------------------------------------------
// Path helpers (dot notation, array indexes)
// ---------------------------------------------------------------------------

/// Read `path` (dot notation) from `v`. Numeric segments index into arrays.
pub fn get_path<'a>(v: &'a Val, path: &str) -> Option<&'a Val> {
    if path.is_empty() {
        return Some(v);
    }
    let mut cur = v;
    for seg in path.split('.') {
        cur = match cur {
            Val::Obj(map) => map.get(seg)?,
            Val::Arr(items) => {
                let idx: usize = seg.parse().ok()?;
                items.get(idx)?
            }
            _ => return None,
        };
    }
    Some(cur)
}

/// `get_path` for an already-split path (used by the sort comparator).
fn get_segments<'a>(v: &'a Val, segs: &[String]) -> Option<&'a Val> {
    let mut cur = v;
    for seg in segs {
        cur = match cur {
            Val::Obj(map) => map.get(seg.as_str())?,
            Val::Arr(items) => items.get(seg.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    Some(cur)
}

/// Write `val` at `path`, creating intermediate objects/arrays as needed.
pub fn set_path(v: &mut Val, path: &str, val: Val) {
    let segs: Vec<&str> = path.split('.').collect();
    set_path_segments(v, &segs, val);
}

fn set_path_segments(v: &mut Val, segs: &[&str], val: Val) {
    if segs.is_empty() {
        *v = val;
        return;
    }
    let seg = segs[0];
    match v {
        Val::Obj(map) => {
            if segs.len() == 1 {
                map.insert(String::from(seg), val);
                return;
            }
            let next_is_index = segs[1].bytes().all(|b| b.is_ascii_digit());
            let entry = map.get_or_insert(String::from(seg), || {
                if next_is_index {
                    Val::Arr(Vec::new())
                } else {
                    Val::Obj(Obj::new())
                }
            });
            if !matches!(entry, Val::Obj(_) | Val::Arr(_)) {
                *entry = if next_is_index {
                    Val::Arr(Vec::new())
                } else {
                    Val::Obj(Obj::new())
                };
            }
            set_path_segments(entry, &segs[1..], val);
        }
        Val::Arr(items) => {
            let idx = seg.parse::<usize>().unwrap_or(0);
            while items.len() <= idx {
                items.push(Val::Null);
            }
            if segs.len() == 1 {
                items[idx] = val;
            } else {
                if !matches!(items[idx], Val::Obj(_) | Val::Arr(_)) {
                    items[idx] = Val::Obj(Obj::new());
                }
                set_path_segments(&mut items[idx], &segs[1..], val);
            }
        }
        other => {
            // Scalar container: replace with an object and continue.
            *other = Val::Obj(Obj::new());
            set_path_segments(other, segs, val);
        }
    }
}

/// Remove `path`; returns the removed value.
pub fn unset_path(v: &mut Val, path: &str) -> Option<Val> {
    if path.is_empty() {
        return None;
    }
    let (head, rest) = match path.find('.') {
        Some(i) => (&path[..i], Some(&path[i + 1..])),
        None => (path, None),
    };
    match v {
        Val::Obj(map) => match rest {
            None => map.remove(head),
            Some(rest) => map.get_mut(head).and_then(|child| unset_path(child, rest)),
        },
        Val::Arr(items) => {
            let idx: usize = head.parse().ok()?;
            match rest {
                None => {
                    if idx < items.len() {
                        Some(items.remove(idx))
                    } else {
                        None
                    }
                }
                Some(rest) => items.get_mut(idx).and_then(|child| unset_path(child, rest)),
            }
        }
        _ => None,
    }
}

/// Structural equality with numeric comparison across int/float (all `Num`).
pub fn values_equal(a: &Val, b: &Val) -> bool {
    match (a, b) {
        (Val::Num(x), Val::Num(y)) => x == y || (x.is_nan() && y.is_nan()),
        (Val::Arr(x), Val::Arr(y)) => x.len() == y.len() && x.iter().zip(y.iter()).all(|(l, r)| values_equal(l, r)),
        (Val::Obj(x), Val::Obj(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(k, v)| y.get(k).map(|o| values_equal(v, o)).unwrap_or(false))
        }
        _ => a == b,
    }
}

/// Compare two documents on pre-split sort keys (shared by sort and top-k).
fn cmp_docs(a: &Val, b: &Val, key_paths: &[(Vec<String>, bool)]) -> core::cmp::Ordering {
    for (segs, desc) in key_paths {
        let av = get_segments(a, segs);
        let bv = get_segments(b, segs);
        let ord = match (av, bv) {
            (None, None) => core::cmp::Ordering::Equal,
            (None, Some(_)) => core::cmp::Ordering::Greater,
            (Some(_), None) => core::cmp::Ordering::Less,
            (Some(x), Some(y)) => compare_values(x, y),
        };
        if ord != core::cmp::Ordering::Equal {
            return if *desc { ord.reverse() } else { ord };
        }
    }
    core::cmp::Ordering::Equal
}

/// Keep only the first `k` documents under `keys`, in sorted order.
///
/// A bounded max-heap of size `k` turns "sort everything, keep 5" from
/// O(n log n) comparisons plus O(n) retained documents into O(n log k) and
/// O(k) memory — the common `--sort … --limit N` shape on large files.
pub fn top_k(docs: &mut Vec<Val>, keys: &[(String, bool)], k: usize) {
    if keys.is_empty() || docs.len() <= k {
        sort_docs(docs, keys);
        if docs.len() > k {
            docs.truncate(k);
        }
        return;
    }
    let key_paths: Vec<(Vec<String>, bool)> = keys
        .iter()
        .map(|(field, desc)| (field.split('.').map(String::from).collect(), *desc))
        .collect();

    // `heap` is a max-heap by sort order: its root is the worst document kept.
    // `heap_filled` tracks how much of the first `k` slots is a valid heap, so
    // repeated calls on a partially filled buffer (the streaming path shrinks
    // `rows` to `k` after every batch) cannot read uninitialised entries.
    let heap_filled = docs.len().min(k);
    let mut heap: Vec<Val> = Vec::with_capacity(k + 1);
    let sift = |heap: &mut Vec<Val>| {
        let mut i = 0usize;
        while 2 * i + 1 < heap.len() {
            let mut child = 2 * i + 1;
            if child + 1 < heap.len()
                && cmp_docs(&heap[child + 1], &heap[child], &key_paths) == core::cmp::Ordering::Greater
            {
                child += 1;
            }
            if cmp_docs(&heap[child], &heap[i], &key_paths) == core::cmp::Ordering::Greater {
                heap.swap(i, child);
                i = child;
            } else {
                break;
            }
        }
    };
    for doc in docs.drain(..) {
        if heap.len() < heap_filled {
            heap.push(doc);
            // bubble up
            let mut i = heap.len() - 1;
            while i > 0 {
                let parent = (i - 1) / 2;
                if cmp_docs(&heap[i], &heap[parent], &key_paths) == core::cmp::Ordering::Greater {
                    heap.swap(i, parent);
                    i = parent;
                } else {
                    break;
                }
            }
        } else if let Some(root) = heap.first() {
            if cmp_docs(&doc, root, &key_paths) == core::cmp::Ordering::Less {
                heap[0] = doc;
                sift(&mut heap);
            }
        }
    }
    heap.sort_by(|a, b| cmp_docs(a, b, &key_paths));
    *docs = heap;
}

/// Ordering used by `$sort` / `$min` / `$max`: numbers, then strings, then
/// booleans; null sorts last (like MongoDB's ascending null placement).
pub fn compare_values(a: &Val, b: &Val) -> core::cmp::Ordering {
    use core::cmp::Ordering;
    let rank = |v: &Val| match v {
        Val::Null => 5,
        Val::Num(_) => 0,
        Val::Str(_) => 1,
        Val::Bool(_) => 2,
        Val::Arr(_) => 3,
        Val::Obj(_) => 4,
    };
    let (ra, rb) = (rank(a), rank(b));
    if ra != rb {
        return ra.cmp(&rb);
    }
    match (a, b) {
        (Val::Num(x), Val::Num(y)) => x.partial_cmp(y).unwrap_or(Ordering::Equal),
        (Val::Str(x), Val::Str(y)) => x.cmp(y),
        (Val::Bool(x), Val::Bool(y)) => x.cmp(y),
        _ => Ordering::Equal,
    }
}

// ---------------------------------------------------------------------------
// Query filters
// ---------------------------------------------------------------------------

/// Errors thrown while evaluating a query (unknown operator, bad shape…).
pub type EngineResult<T> = Result<T, String>;

/// Top-level query keys that are logical operators (everything else starting
/// with `$` — e.g. the `$1`/`$2` columns of headerless CSV/TXT rows — is a
/// field name).
/// Sort `$1`-style numbered fields numerically; plain names stay alphabetical.
pub fn sort_numbered_keys(names: &mut [String]) {
    names.sort_by(|a, b| {
        let na = a.strip_prefix('$').and_then(|r| r.parse::<u64>().ok());
        let nb = b.strip_prefix('$').and_then(|r| r.parse::<u64>().ok());
        match (na, nb) {
            (Some(x), Some(y)) => x.cmp(&y),
            (Some(_), None) => core::cmp::Ordering::Less,
            (None, Some(_)) => core::cmp::Ordering::Greater,
            (None, None) => a.cmp(b),
        }
    });
}

fn is_logical_operator(key: &str) -> bool {
    matches!(key, "$and" | "$or" | "$nor" | "$not" | "$expr" | "$where" | "$comment")
}

/// Operator names allowed inside a field condition object.
fn is_field_operator(op: &str) -> bool {
    matches!(
        op,
        "$eq"
            | "$ne"
            | "$gt"
            | "$gte"
            | "$lt"
            | "$lte"
            | "$in"
            | "$nin"
            | "$exists"
            | "$type"
            | "$size"
            | "$regex"
            | "$options"
            | "$not"
            | "$elemMatch"
            | "$all"
    )
}

fn guard_operator(op: &str) -> EngineResult<()> {
    match op {
        "$eq" | "$ne" | "$gt" | "$gte" | "$lt" | "$lte" | "$in" | "$nin" | "$exists" | "$type" | "$size" | "$regex"
        | "$options" | "$not" | "$elemMatch" | "$all" | "$and" | "$or" | "$nor" | "$expr" | "$where" => Ok(()),
        other => Err(alloc::format!("unknown query operator {}", other)),
    }
}

/// True when a filter cannot reject anything (`{}`, `null`, `{"$and":[]}`,
/// `{"$expr":true}` …), so callers may skip per-document matching.
pub fn is_match_all(query: &Val) -> bool {
    match query {
        Val::Null => true,
        Val::Obj(map) if map.is_empty() => true,
        Val::Obj(map) if map.len() == 1 => match map.iter().next() {
            Some((k, Val::Bool(true))) if k == "$expr" => true,
            Some((k, Val::Arr(items))) if k == "$and" => items.is_empty(),
            _ => false,
        },
        _ => false,
    }
}

/// Evaluate a query against a document.
pub fn matches(doc: &Val, query: &Val) -> EngineResult<bool> {
    let map = match query {
        Val::Null => return Ok(true),
        Val::Obj(m) => m,
        _ => return Err(String::from("query must be a JSON object")),
    };
    if map.is_empty() {
        return Ok(true);
    }
    for (key, cond) in map {
        if is_logical_operator(key) {
            let ok = match key.as_str() {
                "$and" => {
                    let clauses = cond.as_arr().ok_or_else(|| String::from("$and requires an array"))?;
                    let mut ok = true;
                    for clause in clauses {
                        if !matches(doc, clause)? {
                            ok = false;
                            break;
                        }
                    }
                    ok
                }
                "$or" => {
                    let clauses = cond.as_arr().ok_or_else(|| String::from("$or requires an array"))?;
                    let mut ok = false;
                    for clause in clauses {
                        if matches(doc, clause)? {
                            ok = true;
                            break;
                        }
                    }
                    ok
                }
                "$nor" => {
                    let clauses = cond.as_arr().ok_or_else(|| String::from("$nor requires an array"))?;
                    let mut ok = true;
                    for clause in clauses {
                        if matches(doc, clause)? {
                            ok = false;
                            break;
                        }
                    }
                    ok
                }
                "$not" => !matches(doc, cond)?,
                "$expr" => eval_expr_cond(doc, cond)?,
                "$where" => return Err(String::from("$where is not supported by mosql-file")),
                other => return Err(alloc::format!("unknown query operator {}", other)),
            };
            if !ok {
                return Ok(false);
            }
            continue;
        }
        let actual = get_path(doc, key);
        if !match_condition(actual, cond, doc)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Convert a query into the `field: value` prefix used by `--upsert`.
pub fn query_to_doc(query: &Val) -> Val {
    let mut out = Obj::new();
    collect_query_fields(query, &mut out);
    Val::Obj(out)
}

fn collect_query_fields(query: &Val, out: &mut Obj) {
    let map = match query.as_obj() {
        Some(m) => m,
        None => return,
    };
    for (key, cond) in map {
        if key == "$and" {
            if let Some(clauses) = cond.as_arr() {
                for clause in clauses {
                    collect_query_fields(clause, out);
                }
            }
            continue;
        }
        if key.starts_with('$') {
            continue;
        }
        // `{field: {$eq: 3}}` contributes field=3; ranges do not.
        if let Some(obj) = cond.as_obj() {
            if obj.len() == 1 {
                if let Some(eq) = obj.get("$eq") {
                    set_path(&mut Val::Obj(out.clone()), key, eq.clone());
                    out.insert(String::from(key), eq.clone());
                    continue;
                }
            }
            continue;
        }
        out.insert(String::from(key), cond.clone());
    }
}

fn match_condition(actual: Option<&Val>, cond: &Val, doc: &Val) -> EngineResult<bool> {
    // Operator object (any key starting with `$`)?
    if let Some(obj) = cond.as_obj() {
        if obj.keys().any(|k| k.starts_with('$')) {
            let mut options: Option<&str> = None;
            if let Some(opt) = obj.get("$options") {
                options = opt.as_str();
            }
            for (op, arg) in obj {
                if op == "$options" {
                    continue;
                }
                guard_operator(op)?;
                let ok = match op.as_str() {
                    "$eq" => compare_eq(actual, arg),
                    "$ne" => !compare_eq(actual, arg),
                    "$gt" => compare_cmp(actual, arg, |o| o == core::cmp::Ordering::Greater),
                    "$gte" => compare_cmp(actual, arg, |o| o != core::cmp::Ordering::Less),
                    "$lt" => compare_cmp(actual, arg, |o| o == core::cmp::Ordering::Less),
                    "$lte" => compare_cmp(actual, arg, |o| o != core::cmp::Ordering::Greater),
                    "$in" => in_list(actual, arg),
                    "$nin" => !in_list(actual, arg),
                    "$exists" => {
                        let want = arg.truthy();
                        let exists = actual.map(|v| !v.is_null()).unwrap_or(false);
                        exists == want
                    }
                    "$type" => type_match(actual, arg),
                    "$size" => match (actual, arg.as_f64()) {
                        (Some(Val::Arr(items)), Some(n)) => items.len() as f64 == n,
                        _ => false,
                    },
                    "$regex" => regex_match(actual, arg, options, obj)?,
                    "$not" => {
                        // `{field: {$not: {$gt: 5}}}` and `{$not: "pattern"}`
                        if let Some(inner) = arg.as_obj() {
                            if inner.keys().any(|k| is_field_operator(k)) {
                                let mut merged = inner.clone();
                                if let Some(o) = options {
                                    merged.insert(String::from("$options"), Val::Str(String::from(o)));
                                }
                                !match_condition(actual, &Val::Obj(merged), doc)?
                            } else {
                                !match_condition(actual, arg, doc)?
                            }
                        } else if let Some(pat) = arg.as_str() {
                            !pattern::is_match(pat, &text_of(actual), options == Some("i"))
                        } else {
                            !match_condition(actual, arg, doc)?
                        }
                    }
                    "$elemMatch" => match actual {
                        Some(Val::Arr(items)) => {
                            let mut any = false;
                            for item in items {
                                let hit = if arg
                                    .as_obj()
                                    .map(|o| o.keys().any(|k| is_field_operator(k)))
                                    .unwrap_or(false)
                                {
                                    match_condition(Some(item), arg, item)?
                                } else {
                                    matches(item, arg)?
                                };
                                if hit {
                                    any = true;
                                    break;
                                }
                            }
                            any
                        }
                        _ => false,
                    },
                    "$all" => match (actual, arg.as_arr()) {
                        (Some(Val::Arr(items)), Some(wanted)) => {
                            wanted.iter().all(|w| items.iter().any(|i| values_equal(i, w)))
                        }
                        _ => false,
                    },
                    other => return Err(alloc::format!("unknown query operator {}", other)),
                };
                if !ok {
                    return Ok(false);
                }
            }
            return Ok(true);
        }
        return Ok(actual.map(|a| values_equal(a, cond)).unwrap_or(false));
    }
    if cond.is_null() {
        // MongoDB matches missing fields with null as well.
        return Ok(actual.map(|v| v.is_null()).unwrap_or(true));
    }
    if let Val::Arr(_) = cond {
        return Ok(actual.map(|a| values_equal(a, cond)).unwrap_or(false));
    }
    Ok(actual.map(|a| values_equal(a, cond)).unwrap_or(false))
}

fn compare_eq(actual: Option<&Val>, wanted: &Val) -> bool {
    match actual {
        None => wanted.is_null(),
        Some(a) => values_equal(a, wanted),
    }
}

fn compare_cmp<F: Fn(core::cmp::Ordering) -> bool>(actual: Option<&Val>, wanted: &Val, ok: F) -> bool {
    match actual {
        None | Some(Val::Null) => false,
        Some(a) => {
            // Only comparable values participate in range checks.
            match (&a_is_num(a), wanted.as_f64().is_some()) {
                (true, true) => {}
                (false, false) => {
                    if !matches!((a, wanted), (Val::Str(_), Val::Str(_)) | (Val::Bool(_), Val::Bool(_))) {
                        return false;
                    }
                }
                _ => return false,
            }
            ok(compare_values(a, wanted))
        }
    }
}

fn a_is_num(v: &Val) -> bool {
    matches!(v, Val::Num(_))
}

fn in_list(actual: Option<&Val>, arg: &Val) -> bool {
    let list = match arg.as_arr() {
        Some(l) => l,
        None => return false,
    };
    match actual {
        None => list.iter().any(|v| v.is_null()),
        Some(a) => list.iter().any(|v| values_equal(a, v)),
    }
}

fn type_match(actual: Option<&Val>, arg: &Val) -> bool {
    let want = match arg.as_str() {
        Some(s) => s,
        None => return false,
    };
    let name = match actual {
        None => "undefined",
        Some(v) => v.type_name(),
    };
    match want {
        "number" => name == "number",
        "string" => name == "string",
        "bool" | "boolean" => name == "bool",
        "array" => name == "array",
        "object" => name == "object",
        "null" => name == "null",
        "undefined" => name == "undefined",
        // Support the numeric BSON type aliases people paste from Mongo docs.
        "double" | "int" | "long" | "decimal" => name == "number",
        _ => false,
    }
}

fn regex_match(actual: Option<&Val>, arg: &Val, options: Option<&str>, whole: &Obj) -> EngineResult<bool> {
    let ignore_case = match options {
        Some(o) => o.contains('i'),
        None => false,
    };
    match arg.as_str() {
        Some(pat) => Ok(pattern::is_match(pat, &text_of(actual), ignore_case)),
        None => {
            if let Some(obj) = arg.as_obj() {
                // {field: {$regex: "x", $options: "i"}} handled above, but some
                // callers nest the options inside the regex argument object.
                let pat = obj.get("$regex").and_then(|v| v.as_str()).unwrap_or("");
                let ic = obj
                    .get("$options")
                    .and_then(|v| v.as_str())
                    .map(|o| o.contains('i'))
                    .unwrap_or(ignore_case);
                let _ = whole;
                Ok(pattern::is_match(pat, &text_of(actual), ic))
            } else {
                Ok(false)
            }
        }
    }
}

/// Text representation used by `$regex`/`$like` comparisons.
pub fn text_of(actual: Option<&Val>) -> String {
    match actual {
        None | Some(Val::Null) => String::new(),
        Some(Val::Str(s)) => s.clone(),
        Some(Val::Num(n)) => {
            let mut out = String::new();
            json::write_number(&mut out, *n);
            out
        }
        Some(Val::Bool(b)) => String::from(if *b { "true" } else { "false" }),
        Some(other) => json::serialize(other),
    }
}

// ---------------------------------------------------------------------------
// Expressions ($expr, $project, $group)
// ---------------------------------------------------------------------------

fn eval_expr_cond(doc: &Val, expr: &Val) -> EngineResult<bool> {
    let obj = expr.as_obj().ok_or_else(|| String::from("$expr requires an object"))?;
    let op = obj
        .keys()
        .next()
        .ok_or_else(|| String::from("$expr requires an operator"))?;
    let args = match obj.get(op) {
        Some(v) => v,
        None => return Err(alloc::format!("unknown operator {}", op)),
    };
    match op.as_str() {
        "$eq" | "$ne" | "$gt" | "$gte" | "$lt" | "$lte" => {
            let (a, b) = two_args(args)?;
            let l = eval_value(doc, a)?;
            let r = eval_value(doc, b)?;
            let ord = compare_values(&l, &r);
            let eq = values_equal(&l, &r);
            Ok(match op.as_str() {
                "$eq" => eq,
                "$ne" => !eq,
                "$gt" => ord == core::cmp::Ordering::Greater,
                "$gte" => ord != core::cmp::Ordering::Less,
                "$lt" => ord == core::cmp::Ordering::Less,
                "$lte" => ord != core::cmp::Ordering::Greater,
                _ => false,
            })
        }
        "$and" | "$or" => {
            let list = args
                .as_arr()
                .ok_or_else(|| alloc::format!("{} requires an array", op))?;
            let mut acc = op == "$and";
            for item in list {
                let v = eval_expr_cond(doc, item)?;
                if op == "$and" {
                    acc &= v;
                } else {
                    acc |= v;
                }
            }
            Ok(acc)
        }
        "$not" => Ok(!eval_expr_cond(doc, args)?),
        _ => {
            // Fall back to scalar truthiness of the computed value.
            Ok(eval_value(doc, expr)?.truthy())
        }
    }
}

fn two_args(args: &Val) -> EngineResult<(&Val, &Val)> {
    let list = args
        .as_arr()
        .ok_or_else(|| String::from("comparison requires a two-element array"))?;
    if list.len() < 2 {
        return Err(String::from("comparison requires two operands"));
    }
    Ok((&list[0], &list[1]))
}

/// Evaluate an aggregation expression against `doc`.
pub fn eval_value(doc: &Val, expr: &Val) -> EngineResult<Val> {
    match expr {
        // `$$3` addresses the field literally named `$3`. TXT rows are keyed
        // `$0` (raw line), `$1`, `$2`, ..., and a single `$` would be stripped
        // to the path "3" -- a field that does not exist. Doubling escapes the
        // dollar so positional columns are reachable from `$group`, `$project`
        // and every other expression (`"_id": "$$3"`).
        Val::Str(s) if s.starts_with("$$") => Ok(get_path(doc, &s[1..]).cloned().unwrap_or(Val::Null)),
        Val::Str(s) if s.starts_with('$') => Ok(get_path(doc, &s[1..]).cloned().unwrap_or(Val::Null)),
        Val::Arr(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(eval_value(doc, item)?);
            }
            Ok(Val::Arr(out))
        }
        Val::Obj(map) => {
            let key = match map.keys().next() {
                Some(k) => k,
                None => return Ok(Val::Obj(Obj::new())),
            };
            if !key.starts_with('$') {
                // Literal object: evaluate each field.
                let mut out = Obj::new();
                for (k, v) in map {
                    out.insert(k.clone(), eval_value(doc, v)?);
                }
                return Ok(Val::Obj(out));
            }
            let arg = match map.get(key) {
                Some(v) => v,
                None => return Err(alloc::format!("missing key {}", key)),
            };
            let num = |x: &Val| match x {
                Val::Num(n) => Some(*n),
                _ => None,
            };
            let arglist = |a: &Val| -> Vec<Val> {
                match a {
                    Val::Arr(items) => items.clone(),
                    other => vec![other.clone()],
                }
            };
            match key.as_str() {
                "$concat" => {
                    let mut out = String::new();
                    for item in arglist(arg) {
                        let v = eval_value(doc, &item)?;
                        out.push_str(&text_of(Some(&v)));
                    }
                    Ok(Val::Str(out))
                }
                "$toLower" => {
                    let v = eval_value(doc, first_arg(arg)?)?;
                    Ok(Val::Str(text_of(Some(&v)).to_lowercase()))
                }
                "$toUpper" => {
                    let v = eval_value(doc, first_arg(arg)?)?;
                    Ok(Val::Str(text_of(Some(&v)).to_uppercase()))
                }
                "$add" | "$subtract" | "$multiply" | "$divide" | "$mod" => {
                    let list = arglist(arg);
                    let mut nums = Vec::new();
                    for item in &list {
                        let v = eval_value(doc, item)?;
                        nums.push(num(&v));
                    }
                    match key.as_str() {
                        "$add" => Ok(Val::Num(nums.iter().map(|n| n.unwrap_or(0.0)).sum())),
                        "$subtract" => {
                            let a = nums.first().copied().flatten().unwrap_or(0.0);
                            let b = nums.get(1).copied().flatten().unwrap_or(0.0);
                            Ok(Val::Num(a - b))
                        }
                        "$multiply" => {
                            let mut acc = 1.0;
                            for n in &nums {
                                acc *= n.unwrap_or(0.0);
                            }
                            Ok(Val::Num(acc))
                        }
                        "$divide" => {
                            let a = nums.first().copied().flatten().unwrap_or(0.0);
                            let b = nums.get(1).copied().flatten().unwrap_or(0.0);
                            if b == 0.0 {
                                Ok(Val::Null)
                            } else {
                                Ok(Val::Num(a / b))
                            }
                        }
                        "$mod" => {
                            let a = nums.first().copied().flatten().unwrap_or(0.0);
                            let b = nums.get(1).copied().flatten().unwrap_or(0.0);
                            if b == 0.0 {
                                Ok(Val::Null)
                            } else {
                                Ok(Val::Num(a % b))
                            }
                        }
                        _ => Ok(Val::Null),
                    }
                }
                "$cond" => {
                    // Array form [$cond, then, else] or object {if, then, else}.
                    if let Some(obj) = arg.as_obj() {
                        let if_ = obj
                            .get("if")
                            .map(|v| eval_value(doc, v).map(|x| x.truthy()))
                            .transpose()?
                            .unwrap_or(false);
                        return if if_ {
                            eval_value(doc, obj.get("then").unwrap_or(&Val::Null))
                        } else {
                            eval_value(doc, obj.get("else").unwrap_or(&Val::Null))
                        };
                    }
                    let list = arg
                        .as_arr()
                        .ok_or_else(|| String::from("$cond requires [$cond, then, else]"))?;
                    if list.len() < 3 {
                        return Err(String::from("$cond requires [$cond, then, else]"));
                    }
                    if eval_value(doc, &list[0])?.truthy() {
                        eval_value(doc, &list[1])
                    } else {
                        eval_value(doc, &list[2])
                    }
                }
                "$ifNull" => {
                    let list = arglist(arg);
                    let v = eval_value(doc, list.first().unwrap_or(&Val::Null))?;
                    if v.is_null() {
                        eval_value(doc, list.get(1).unwrap_or(&Val::Null))
                    } else {
                        Ok(v)
                    }
                }
                "$size" => match eval_value(doc, first_arg(arg)?)? {
                    Val::Arr(items) => Ok(Val::int(items.len() as i64)),
                    _ => Ok(Val::Null),
                },
                "$literal" => Ok(arg.clone()),
                "$eq" | "$ne" | "$gt" | "$gte" | "$lt" | "$lte" => {
                    let (a, b) = two_args(arg)?;
                    let l = eval_value(doc, a)?;
                    let r = eval_value(doc, b)?;
                    let eq = values_equal(&l, &r);
                    let ord = compare_values(&l, &r);
                    Ok(Val::Bool(match key.as_str() {
                        "$eq" => eq,
                        "$ne" => !eq,
                        "$gt" => ord == core::cmp::Ordering::Greater,
                        "$gte" => ord != core::cmp::Ordering::Less,
                        "$lt" => ord == core::cmp::Ordering::Less,
                        _ => ord != core::cmp::Ordering::Greater,
                    }))
                }
                "$and" | "$or" => {
                    let list = arglist(arg);
                    let mut acc = key == "$and";
                    for item in list {
                        let v = eval_value(doc, &item)?.truthy();
                        if key == "$and" {
                            acc &= v;
                        } else {
                            acc |= v;
                        }
                    }
                    Ok(Val::Bool(acc))
                }
                "$not" => Ok(Val::Bool(!eval_value(doc, first_arg(arg)?)?.truthy())),
                other => Err(alloc::format!("unsupported expression operator {}", other)),
            }
        }
        other => Ok(other.clone()),
    }
}

fn first_arg(arg: &Val) -> EngineResult<&Val> {
    if let Val::Arr(list) = arg {
        list.first()
            .ok_or_else(|| String::from("expression requires an argument"))
    } else {
        Ok(arg)
    }
}

// ---------------------------------------------------------------------------
// Projection
// ---------------------------------------------------------------------------

/// Copy the value at dotted `path` into `out`, creating nested containers.
fn copy_path_into(doc: &Val, path: &str, out: &mut Obj) {
    if !path.contains('.') {
        if let Some(found) = get_path(doc, path) {
            out.insert(String::from(path), found.clone());
        }
        return;
    }
    // Build {"a":{"b":{"c": value}}} then deep-merge into `out`.
    let mut nested = match get_path(doc, path) {
        Some(found) => found.clone(),
        None => return,
    };
    let segs: Vec<&str> = path.split('.').collect();
    for seg in segs.iter().rev() {
        let mut wrapper = Obj::new();
        wrapper.insert(String::from(*seg), nested);
        nested = Val::Obj(wrapper);
    }
    if let Val::Obj(src) = &nested {
        merge_into(out, src);
    }
}

/// Recursively merge `src` into `dst` (objects only; other values overwrite).
fn merge_into(dst: &mut Obj, src: &Obj) {
    for (k, v) in src {
        match (dst.get_mut(k), v) {
            (Some(Val::Obj(existing)), Val::Obj(incoming)) => merge_into(existing, incoming),
            _ => {
                dst.insert(k.clone(), v.clone());
            }
        }
    }
}

/// Apply a projection (`{"a":1,"b":0}`, `["a","b"]`, `"a,b"` are normalized by
/// the CLI before they reach this function).
pub fn project(doc: &Val, projection: &Val) -> EngineResult<Val> {
    let spec = match projection {
        Val::Null => return Ok(doc.clone()),
        Val::Obj(m) => m,
        Val::Arr(list) => {
            // Arrays are ordered, so apply each entry in sequence to keep the
            // caller's field order (`["age","name"]` → age before name).
            let mut out = Val::obj();
            for item in list {
                let spec = match item {
                    Val::Str(name) => Val::object(vec![(name, Val::int(1))]),
                    Val::Obj(o) => Val::Obj(o.clone()),
                    _ => continue,
                };
                let part = project(doc, &spec)?;
                if let (Val::Obj(dst), Val::Obj(src)) = (&mut out, &part) {
                    for (k, v) in src {
                        dst.insert(k.clone(), v.clone());
                    }
                }
            }
            // Re-insert in requested order (merge above is alphabetical).
            let mut ordered: Vec<(String, Val)> = Vec::new();
            if let Val::Obj(map) = &out {
                for item in list {
                    if let Some(name) = item.as_str() {
                        if let Some(v) = map.get(name) {
                            ordered.push((String::from(name), v.clone()));
                        }
                    } else if let Val::Obj(o) = item {
                        for k in o.keys() {
                            if let Some(v) = map.get(k) {
                                ordered.push((k.clone(), v.clone()));
                            }
                        }
                    }
                }
                for (k, v) in map {
                    if !ordered.iter().any(|(name, _)| name == k) {
                        ordered.push((k.clone(), v.clone()));
                    }
                }
            }
            let mut final_map = Obj::new();
            for (k, v) in ordered {
                final_map.insert(k, v);
            }
            return Ok(Val::Obj(final_map));
        }
        Val::Str(s) => {
            let mut m = Obj::new();
            for part in s.split(',') {
                let name = part.trim();
                if !name.is_empty() {
                    m.insert(String::from(name), Val::int(1));
                }
            }
            return project(doc, &Val::Obj(m));
        }
        _ => return Err(String::from("projection must be an object, array or comma list")),
    };
    if spec.is_empty() {
        return Ok(doc.clone());
    }
    // Computed / rename entries: {"alias": "$field"} or {"alias": <expr>}
    let has_computed = spec.values().any(|v| !matches!(v, Val::Num(_) | Val::Bool(_)));
    let mut include_id = true;
    if let Some(v) = spec.get("_id") {
        if !v.truthy() {
            include_id = false;
        }
    }
    let has_inclusion = spec
        .iter()
        .any(|(k, v)| k != "_id" && ((matches!(v, Val::Num(n) if *n != 0.0)) || matches!(v, Val::Bool(true))));

    if !has_inclusion && !has_computed {
        // Pure exclusion.
        let mut out = doc.clone();
        for (k, v) in spec {
            if !v.truthy() {
                unset_path(&mut out, k);
            }
        }
        return Ok(out);
    }

    let mut out = Obj::new();
    if include_id {
        if let Some(id) = get_path(doc, "_id") {
            out.insert(String::from("_id"), id.clone());
        }
    }
    for (k, v) in spec {
        if k == "_id" {
            continue;
        }
        match v {
            Val::Num(n) if *n != 0.0 => {
                if let Some(found) = get_path(doc, k) {
                    // Keep the dotted structure: `{"nested.c": 1}` → `{nested:{c:…}}`.
                    copy_path_into(doc, k, &mut out);
                    let _ = found;
                }
            }
            Val::Bool(true) => {
                copy_path_into(doc, k, &mut out);
            }
            Val::Num(_) | Val::Bool(false) => {}
            other => {
                let computed = eval_value(doc, other)?;
                out.insert(k.clone(), computed);
            }
        }
    }
    Ok(Val::Obj(out))
}

/// Reorder an object's keys: `preferred` names first (in that order), then the
/// remaining keys in their existing (alphabetical) order.
pub fn reorder_keys(doc: &mut Val, preferred: &[String]) {
    if let Val::Obj(map) = doc {
        let mut ordered: Vec<(String, Val)> = Vec::with_capacity(map.len());
        for name in preferred {
            if let Some(v) = map.get(name) {
                ordered.push((name.clone(), v.clone()));
            }
        }
        // New columns introduced by the projection (computed/rename) keep their
        // insertion order as recorded in `preferred`.
        for (k, v) in map.iter() {
            if !ordered.iter().any(|(name, _)| name == k) {
                ordered.push((k.clone(), v.clone()));
            }
        }
        map.clear();
        for (k, v) in ordered {
            map.insert(k, v);
        }
    }
}

// ---------------------------------------------------------------------------
// Updates
// ---------------------------------------------------------------------------

/// Apply an update document (`{$set: {...}, $inc: {...}}` or a whole-object
/// replacement) to `doc` in place. Returns `true` when something changed.
pub fn apply_update(doc: &mut Val, update: &Val) -> EngineResult<bool> {
    let spec = update
        .as_obj()
        .ok_or_else(|| String::from("update must be a JSON object"))?;
    let all_ops = !spec.is_empty() && spec.keys().all(|k| k.starts_with('$'));
    if !all_ops {
        if let Val::Obj(map) = update {
            let prev = doc.clone();
            let mut replacement = map.clone();
            if let Some(id) = get_path(&prev, "_id") {
                replacement.get_or_insert(String::from("_id"), || id.clone());
            }
            *doc = Val::Obj(replacement);
            return Ok(*doc != prev);
        }
    }
    let before = doc.clone();
    for (op, arg) in spec {
        let fields = arg
            .as_obj()
            .ok_or_else(|| alloc::format!("{} requires an object", op))?;
        match op.as_str() {
            "$set" => {
                for (k, v) in fields {
                    set_path(doc, k, v.clone());
                }
            }
            "$unset" => {
                for k in fields.keys() {
                    unset_path(doc, k);
                }
            }
            "$inc" | "$mul" => {
                for (k, v) in fields {
                    let delta = v
                        .as_f64()
                        .ok_or_else(|| alloc::format!("{} value for '{}' must be numeric", op, k))?;
                    // numeric_value, not as_f64: a --raw cell is a string and
                    // as_f64 would report it absent, resetting the column.
                    let current = get_path(doc, k).and_then(|c| c.numeric_value()).unwrap_or(0.0);
                    let next = if op == "$inc" { current + delta } else { current * delta };
                    set_path(doc, k, Val::Num(next));
                }
            }
            "$min" | "$max" => {
                for (k, v) in fields {
                    let current = get_path(doc, k).cloned();
                    let replace = match &current {
                        None | Some(Val::Null) => true,
                        Some(c) => {
                            let ord = compare_values(c, v);
                            if op == "$min" {
                                ord == core::cmp::Ordering::Greater
                            } else {
                                ord == core::cmp::Ordering::Less
                            }
                        }
                    };
                    if replace {
                        set_path(doc, k, v.clone());
                    }
                }
            }
            "$rename" => {
                for (from, to) in fields {
                    let target = to
                        .as_str()
                        .ok_or_else(|| String::from("$rename target must be a string"))?;
                    if let Some(v) = unset_path(doc, from) {
                        set_path(doc, target, v);
                    }
                }
            }
            "$push" => {
                for (k, v) in fields {
                    let mut arr = match get_path(doc, k) {
                        Some(Val::Arr(items)) => items.clone(),
                        Some(Val::Null) | None => Vec::new(),
                        Some(_) => return Err(alloc::format!("field '{}' is not an array", k)),
                    };
                    if let Some(obj) = v.as_obj() {
                        if let Some(each) = obj.get("$each") {
                            let items = each.as_arr().ok_or_else(|| String::from("$each requires an array"))?;
                            let position = obj.get("$position").and_then(|p| p.as_i64());
                            match position {
                                Some(pos) if pos >= 0 => {
                                    let at = (pos as usize).min(arr.len());
                                    let tail = arr.split_off(at);
                                    arr.extend(items.iter().cloned());
                                    arr.extend(tail);
                                }
                                _ => arr.extend(items.iter().cloned()),
                            }
                            if let Some(slice) = obj.get("$slice").and_then(|s| s.as_i64()) {
                                if slice >= 0 {
                                    arr.truncate(slice as usize);
                                } else {
                                    let keep = (-slice) as usize;
                                    if arr.len() > keep {
                                        let cut = arr.len() - keep;
                                        arr.drain(0..cut);
                                    }
                                }
                            }
                            set_path(doc, k, Val::Arr(arr));
                            continue;
                        }
                    }
                    arr.push(v.clone());
                    set_path(doc, k, Val::Arr(arr));
                }
            }
            "$pull" => {
                for (k, cond) in fields {
                    if let Some(Val::Arr(items)) = get_path(doc, k) {
                        let mut kept = Vec::new();
                        for item in items {
                            let remove = if cond
                                .as_obj()
                                .map(|o| o.keys().any(|kk| is_field_operator(kk)))
                                .unwrap_or(false)
                            {
                                match_condition(Some(item), cond, doc)?
                            } else {
                                values_equal(item, cond)
                            };
                            if !remove {
                                kept.push(item.clone());
                            }
                        }
                        set_path(doc, k, Val::Arr(kept));
                    }
                }
            }
            "$addToSet" => {
                for (k, v) in fields {
                    let mut arr = match get_path(doc, k) {
                        Some(Val::Arr(items)) => items.clone(),
                        Some(Val::Null) | None => Vec::new(),
                        Some(_) => return Err(alloc::format!("field '{}' is not an array", k)),
                    };
                    let candidates: Vec<Val> = if let Some(obj) = v.as_obj() {
                        match obj.get("$each") {
                            Some(each) => each.as_arr().cloned().unwrap_or_default(),
                            None => vec![v.clone()],
                        }
                    } else {
                        vec![v.clone()]
                    };
                    for candidate in candidates {
                        if !arr.iter().any(|i| values_equal(i, &candidate)) {
                            arr.push(candidate);
                        }
                    }
                    set_path(doc, k, Val::Arr(arr));
                }
            }
            other => return Err(alloc::format!("unknown update operator {}", other)),
        }
    }
    Ok(*doc != before)
}

/// Build the document inserted by `--upsert` from the query + update spec.
pub fn build_upsert_doc(query: &Val, update: &Val) -> EngineResult<Val> {
    let mut doc = query_to_doc(query);
    if update
        .as_obj()
        .map(|o| o.keys().all(|k| !k.starts_with('$')))
        .unwrap_or(false)
    {
        let mut merged = update.clone();
        if let (Val::Obj(q), Val::Obj(u)) = (&doc, &mut merged) {
            for (k, v) in q {
                u.get_or_insert(k.clone(), || v.clone());
            }
        }
        return Ok(merged);
    }
    apply_update(&mut doc, update)?;
    Ok(doc)
}

// ---------------------------------------------------------------------------
// Sorting
// ---------------------------------------------------------------------------

/// Parse a sort spec: `{"age": -1}` or `[["age", -1], ["name", 1]]`.
pub fn parse_sort(spec: &Val) -> EngineResult<Vec<(String, bool)>> {
    let mut keys = Vec::new();
    match spec {
        Val::Null => {}
        Val::Obj(map) => {
            for (k, v) in map {
                keys.push((k.clone(), is_desc(v)?));
            }
        }
        Val::Arr(list) => {
            for item in list {
                if let Val::Arr(pair) = item {
                    if pair.len() == 2 {
                        if let Some(name) = pair[0].as_str() {
                            keys.push((String::from(name), is_desc(&pair[1])?));
                            continue;
                        }
                    }
                    return Err(String::from("sort array entries must be [field, 1|-1]"));
                }
                return Err(String::from("sort array entries must be [field, 1|-1]"));
            }
        }
        Val::Str(s) => {
            for part in s.split(',') {
                let part = part.trim();
                if part.is_empty() {
                    continue;
                }
                let (name, desc) = match part.strip_prefix('-') {
                    Some(rest) => (rest.trim(), true),
                    None => (part.strip_prefix('+').unwrap_or(part).trim(), false),
                };
                keys.push((String::from(name), desc));
            }
        }
        _ => return Err(String::from("sort must be an object or array")),
    }
    Ok(keys)
}

fn is_desc(v: &Val) -> EngineResult<bool> {
    match v {
        Val::Num(n) => Ok(*n < 0.0),
        Val::Str(s) => match s.to_ascii_lowercase().as_str() {
            "desc" | "descending" | "-1" => Ok(true),
            "asc" | "ascending" | "1" => Ok(false),
            other => Err(alloc::format!("invalid sort direction '{}'", other)),
        },
        Val::Bool(b) => Ok(!*b),
        _ => Err(String::from("sort direction must be 1/-1/asc/desc")),
    }
}

/// Stable multi-key sort.
pub fn sort_docs(docs: &mut [Val], keys: &[(String, bool)]) {
    if keys.is_empty() {
        return;
    }
    let key_paths: Vec<(Vec<String>, bool)> = keys
        .iter()
        .map(|(field, desc)| (field.split('.').map(String::from).collect(), *desc))
        .collect();
    docs.sort_by(|a, b| cmp_docs(a, b, &key_paths));
}

/// Stable multi-key sort.

// ---------------------------------------------------------------------------
// Aggregation
// ---------------------------------------------------------------------------

/// Execute an aggregation pipeline with no external collections available.
///
/// `$lookup` fails rather than returning empty arrays: a silent no-op would
/// look like a correct empty join and hide a missing `listCollections` wiring.
pub fn aggregate(docs: Vec<Val>, pipeline: &Val) -> EngineResult<Vec<Val>> {
    aggregate_with(docs, pipeline, None::<fn(&str) -> EngineResult<Vec<Val>>>)
}

/// Execute an aggregation pipeline over `docs`.
///
/// `join` resolves a `$lookup`'s `from` collection to its documents. It is a
/// closure rather than a path because only the store knows how to turn a
/// collection name into a readable file. Passing `None` (the default used by
/// [`aggregate`]) makes `$lookup` an error instead of silently returning
/// empty arrays, so a caller that forgot to wire the join is told so.
pub fn aggregate_with<F>(docs: Vec<Val>, pipeline: &Val, mut join: Option<F>) -> EngineResult<Vec<Val>>
where
    F: FnMut(&str) -> EngineResult<Vec<Val>>,
{
    let stages = pipeline
        .as_arr()
        .ok_or_else(|| String::from("pipeline must be a JSON array"))?;
    let mut current = docs;
    for stage in stages {
        let obj = stage
            .as_obj()
            .ok_or_else(|| String::from("each pipeline stage must be an object"))?;
        if obj.is_empty() {
            return Err(String::from("empty pipeline stage"));
        }
        let (op, arg) = obj.iter().next().unwrap();
        current = match op.as_str() {
            "$match" => {
                let mut out = Vec::new();
                for doc in current {
                    if matches(&doc, arg)? {
                        out.push(doc);
                    }
                }
                out
            }
            "$project" => {
                let mut out = Vec::with_capacity(current.len());
                for doc in &current {
                    out.push(project(doc, arg)?);
                }
                out
            }
            "$addFields" | "$set" => {
                let fields = arg
                    .as_obj()
                    .ok_or_else(|| alloc::format!("{} requires an object", op))?;
                let mut out = Vec::with_capacity(current.len());
                for doc in &current {
                    let mut next = doc.clone();
                    for (k, expr) in fields {
                        let v = eval_value(doc, expr)?;
                        set_path(&mut next, k, v);
                    }
                    out.push(next);
                }
                out
            }
            "$unset" => {
                let names: Vec<String> = match arg {
                    Val::Arr(list) => list.iter().filter_map(|v| v.as_str().map(String::from)).collect(),
                    Val::Str(s) => alloc::vec![s.clone()],
                    _ => return Err(String::from("$unset requires a field name or array")),
                };
                let mut out = Vec::with_capacity(current.len());
                for doc in &current {
                    let mut next = doc.clone();
                    for name in &names {
                        unset_path(&mut next, name);
                    }
                    out.push(next);
                }
                out
            }
            "$group" => group_stage(&current, arg)?,
            "$sort" => {
                let keys = parse_sort(arg)?;
                sort_docs(&mut current, &keys);
                current
            }
            "$skip" => {
                let n = arg.as_i64().ok_or_else(|| String::from("$skip requires an integer"))?;
                let n = n.max(0) as usize;
                current.into_iter().skip(n).collect()
            }
            "$limit" => {
                let n = arg.as_i64().ok_or_else(|| String::from("$limit requires an integer"))?;
                let n = n.max(0) as usize;
                current.into_iter().take(n).collect()
            }
            "$unwind" => unwind_stage(&current, arg)?,
            "$lookup" => {
                // `{from, localField, foreignField, as}` — the equality form.
                // `let`/`pipeline` sub-lookups would need a nested pipeline run
                // per document; that is a different feature and is rejected
                // explicitly rather than half-implemented.
                let spec = arg.as_obj().ok_or_else(|| String::from("$lookup requires an object"))?;
                if spec.contains_key("pipeline") || spec.contains_key("let") {
                    return Err(String::from(
                        "$lookup supports {from, localField, foreignField, as}; the `let`/`pipeline` form is not implemented",
                    ));
                }
                let from = spec
                    .get("from")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| String::from("$lookup requires a `from` collection name"))?;
                let local = spec
                    .get("localField")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| String::from("$lookup requires a `localField`"))?;
                let foreign = spec
                    .get("foreignField")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| String::from("$lookup requires a `foreignField`"))?;
                let as_field = spec
                    .get("as")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| String::from("$lookup requires an `as` field name"))?;
                let resolver = join
                    .as_mut()
                    .ok_or_else(|| String::from("$lookup needs a collection to read from (use --db <dir>)"))?;
                // Resolve `from` once, then index it by the foreign key: O(n+m)
                // rather than scanning the foreign table per document.
                let foreign_docs = resolver(from)?;
                let mut index: BTreeMap<String, Vec<Val>> = BTreeMap::new();
                for fdoc in foreign_docs {
                    // Serialise the key before moving `fdoc` into the index:
                    // `get_path` borrows the document it reads from.
                    let key = match get_path(&fdoc, foreign) {
                        Some(k) => k.to_json(),
                        None => continue,
                    };
                    index.entry(key).or_default().push(fdoc);
                }
                let mut out = Vec::with_capacity(current.len());
                for doc in &current {
                    let hits: Vec<Val> = match get_path(doc, local) {
                        Some(key) => index.get(&key.to_json()).cloned().unwrap_or_default(),
                        None => Vec::new(),
                    };
                    let mut next = doc.clone();
                    set_path(&mut next, as_field, Val::Arr(hits));
                    out.push(next);
                }
                out
            }
            "$count" => {
                let field = arg
                    .as_str()
                    .ok_or_else(|| String::from("$count requires a field name string"))?;
                if field.is_empty() {
                    return Err(String::from("$count field name must not be empty"));
                }
                if current.is_empty() {
                    Vec::new()
                } else {
                    vec![Val::object(vec![(field, Val::int(current.len() as i64))])]
                }
            }
            other => return Err(alloc::format!("unsupported pipeline stage {}", other)),
        };
    }
    Ok(current)
}

fn group_stage(docs: &[Val], spec: &Val) -> EngineResult<Vec<Val>> {
    let spec = spec.as_obj().ok_or_else(|| String::from("$group requires an object"))?;
    let id_expr = spec.get("_id").ok_or_else(|| String::from("$group requires an _id"))?;

    // Accumulators are validated once, then folded document by document: the
    // previous implementation kept every input document alive and rescanned the
    // group list for each row (O(docs × groups)).
    let mut states: Vec<AccState> = Vec::new();
    for (name, acc) in spec {
        if name == "_id" {
            continue;
        }
        let acc_obj = acc
            .as_obj()
            .ok_or_else(|| alloc::format!("accumulator '{}' must be an object", name))?;
        if acc_obj.is_empty() {
            return Err(alloc::format!("accumulator '{}' is empty", name));
        }
        let (op, arg) = acc_obj.iter().next().unwrap();
        states.push(AccState::new(name.clone(), op, arg)?);
    }

    // Preserve first-seen group order (MongoDB does not guarantee order, but
    // stable output makes CLI use pleasant).
    let mut groups: Vec<(Val, Vec<Val>)> = Vec::new();
    let mut index: BTreeMap<String, usize> = BTreeMap::new();
    for doc in docs {
        let key = eval_value(doc, id_expr)?;
        let slot = match index.get(&key.to_json()) {
            Some(i) => *i,
            None => {
                let i = groups.len();
                index.insert(key.to_json(), i);
                groups.push((key, states.iter().map(|s| s.initial()).collect()));
                i
            }
        };
        let row = &mut groups[slot].1;
        for (i, state) in states.iter().enumerate() {
            state.fold(&mut row[i], doc)?;
        }
    }

    let mut out = Vec::with_capacity(groups.len());
    for (key, values) in groups {
        let mut row = Obj::new();
        row.insert(String::from("_id"), key);
        for (i, state) in states.iter().enumerate() {
            row.insert(state.name.clone(), state.finish(&values[i]));
        }
        out.push(Val::Obj(row));
    }
    Ok(out)
}

/// Incremental `$group` executor used by the streaming scan path.
pub struct GroupFolder {
    id_expr: Val,
    states: Vec<AccState>,
    groups: Vec<(Val, Vec<Val>)>,
    index: BTreeMap<String, usize>,
}

impl GroupFolder {
    pub fn new(spec: &Val) -> EngineResult<GroupFolder> {
        let spec = spec.as_obj().ok_or_else(|| String::from("$group requires an object"))?;
        let id_expr = spec
            .get("_id")
            .ok_or_else(|| String::from("$group requires an _id"))?
            .clone();
        let mut states: Vec<AccState> = Vec::new();
        for (name, acc) in spec {
            if name == "_id" {
                continue;
            }
            let acc_obj = acc
                .as_obj()
                .ok_or_else(|| alloc::format!("accumulator '{}' must be an object", name))?;
            if acc_obj.is_empty() {
                return Err(alloc::format!("accumulator '{}' is empty", name));
            }
            let (op, arg) = acc_obj.iter().next().unwrap();
            states.push(AccState::new(name.clone(), op, arg)?);
        }
        Ok(GroupFolder {
            id_expr,
            states,
            groups: Vec::new(),
            index: BTreeMap::new(),
        })
    }

    pub fn feed(&mut self, doc: &Val) -> EngineResult<()> {
        let key = eval_value(doc, &self.id_expr)?;
        // Look up with a borrowed rendering first: existing groups (the common
        // case after the first few documents) need no allocation at all.
        if let Some(i) = self.index_get(&key) {
            let row = &mut self.groups[i].1;
            for (j, state) in self.states.iter().enumerate() {
                state.fold(&mut row[j], doc)?;
            }
            return Ok(());
        }
        let rendered = key.to_json();
        let i = self.groups.len();
        self.index.insert(rendered, i);
        self.groups
            .push((key, self.states.iter().map(|s| s.initial()).collect()));
        let row = &mut self.groups[i].1;
        for (j, state) in self.states.iter().enumerate() {
            state.fold(&mut row[j], doc)?;
        }
        Ok(())
    }

    /// Index lookup without materialising the key when it is a plain string.
    fn index_get(&self, key: &Val) -> Option<usize> {
        match key {
            Val::Str(s) => {
                let quoted = {
                    let mut buf = String::with_capacity(s.len() + 2);
                    crate::json::write_string(&mut buf, s);
                    buf
                };
                self.index.get(&quoted).copied()
            }
            _ => self.index.get(&key.to_json()).copied(),
        }
    }

    pub fn finish(self) -> EngineResult<Vec<Val>> {
        let mut out = Vec::with_capacity(self.groups.len());
        for (key, values) in self.groups {
            let mut row = Obj::new();
            row.insert(String::from("_id"), key);
            for (i, state) in self.states.iter().enumerate() {
                row.insert(state.name.clone(), state.finish(&values[i]));
            }
            out.push(Val::Obj(row));
        }
        Ok(out)
    }
}

/// Accumulator state carried while a `$group` stage folds its input.
struct AccState {
    name: String,
    op: String,
    arg: Val,
}

impl AccState {
    fn new(name: String, op: &str, arg: &Val) -> EngineResult<AccState> {
        match op {
            "$sum" | "$avg" | "$min" | "$max" | "$count" | "$first" | "$last" | "$push" | "$addToSet" => {}
            other => return Err(alloc::format!("unsupported accumulator {}", other)),
        }
        Ok(AccState {
            name,
            op: String::from(op),
            arg: arg.clone(),
        })
    }

    fn initial(&self) -> Val {
        match self.op.as_str() {
            "$sum" => Val::Num(0.0),
            "$avg" => Val::object(vec![("sum", Val::Num(0.0)), ("count", Val::int(0))]),
            "$count" => Val::int(0),
            "$push" | "$addToSet" => Val::Arr(Vec::new()),
            _ => Val::Null,
        }
    }

    fn fold(&self, state: &mut Val, doc: &Val) -> EngineResult<()> {
        match self.op.as_str() {
            "$sum" => {
                let n = eval_value(doc, &self.arg)?.as_f64().unwrap_or(0.0);
                *state = Val::Num(state.as_f64().unwrap_or(0.0) + n);
            }
            "$avg" => {
                let v = eval_value(doc, &self.arg)?;
                if let Some(n) = v.as_f64() {
                    let mut sum = 0.0;
                    let mut count = 0i64;
                    if let Val::Obj(map) = &*state {
                        sum = map.get("sum").and_then(|x| x.as_f64()).unwrap_or(0.0);
                        count = map.get("count").and_then(|x| x.as_i64()).unwrap_or(0);
                    }
                    *state = Val::object(vec![("sum", Val::Num(sum + n)), ("count", Val::int(count + 1))]);
                }
            }
            "$min" | "$max" => {
                let v = eval_value(doc, &self.arg)?;
                if v.is_null() {
                    return Ok(());
                }
                let replace = match &*state {
                    Val::Null => true,
                    current => {
                        let ord = compare_values(&v, current);
                        if self.op == "$min" {
                            ord == core::cmp::Ordering::Less
                        } else {
                            ord == core::cmp::Ordering::Greater
                        }
                    }
                };
                if replace {
                    *state = v;
                }
            }
            "$count" => {
                *state = Val::int(state.as_i64().unwrap_or(0) + 1);
            }
            "$first" => {
                if state.is_null() {
                    *state = eval_value(doc, &self.arg)?;
                }
            }
            "$last" => {
                *state = eval_value(doc, &self.arg)?;
            }
            "$push" => {
                let v = eval_value(doc, &self.arg)?;
                if let Val::Arr(items) = state {
                    items.push(v);
                }
            }
            "$addToSet" => {
                let v = eval_value(doc, &self.arg)?;
                if let Val::Arr(items) = state {
                    if !items.iter().any(|x| values_equal(x, &v)) {
                        items.push(v);
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn finish(&self, state: &Val) -> Val {
        match self.op.as_str() {
            "$avg" => {
                let (sum, count) = match state {
                    Val::Obj(map) => (
                        map.get("sum").and_then(|x| x.as_f64()).unwrap_or(0.0),
                        map.get("count").and_then(|x| x.as_i64()).unwrap_or(0),
                    ),
                    _ => (0.0, 0),
                };
                if count == 0 {
                    Val::Null
                } else {
                    Val::Num(sum / count as f64)
                }
            }
            _ => state.clone(),
        }
    }
}

fn unwind_stage(docs: &[Val], arg: &Val) -> EngineResult<Vec<Val>> {
    let (path, preserve, index_field) = match arg {
        Val::Str(s) => (s.trim_start_matches('$').to_string(), false, None),
        Val::Obj(map) => {
            let path = map
                .get("path")
                .and_then(|p| p.as_str())
                .ok_or_else(|| String::from("$unwind requires {path: \"$field\"}"))?;
            let preserve = map
                .get("preserveNullAndEmptyArrays")
                .map(|v| v.truthy())
                .unwrap_or(false);
            let index_field = map.get("includeArrayIndex").and_then(|v| v.as_str()).map(String::from);
            (path.trim_start_matches('$').to_string(), preserve, index_field)
        }
        _ => return Err(String::from("$unwind requires a field name")),
    };
    let mut out = Vec::new();
    for doc in docs {
        match get_path(doc, &path) {
            Some(Val::Arr(items)) if !items.is_empty() => {
                for (i, item) in items.iter().enumerate() {
                    let mut next = doc.clone();
                    set_path(&mut next, &path, item.clone());
                    if let Some(field) = &index_field {
                        set_path(&mut next, field, Val::int(i as i64));
                    }
                    out.push(next);
                }
            }
            Some(Val::Arr(_)) | None => {
                if preserve {
                    let mut next = doc.clone();
                    set_path(&mut next, &path, Val::Null);
                    out.push(next);
                }
            }
            Some(_) => {
                // Scalar values pass through as a single row.
                out.push(doc.clone());
            }
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Distinct
// ---------------------------------------------------------------------------

/// Flattened distinct values for `field` (array values contribute elements).
/// Values contributed by a single document for `distinct` (arrays flattened).
pub fn distinct_one(doc: &Val, field: &str) -> Vec<Val> {
    let mut out: Vec<Val> = Vec::new();
    match get_path(doc, field) {
        Some(Val::Arr(items)) => out.extend(items.iter().cloned()),
        Some(v) => out.push(v.clone()),
        None => {}
    }
    out
}

pub fn distinct(docs: &[Val], field: &str) -> Vec<Val> {
    let mut out: Vec<Val> = Vec::new();
    for doc in docs {
        match get_path(doc, field) {
            Some(Val::Arr(items)) => {
                for item in items {
                    if !out.iter().any(|x| values_equal(x, item)) {
                        out.push(item.clone());
                    }
                }
            }
            Some(v) => {
                if !out.iter().any(|x| values_equal(x, v)) {
                    out.push(v.clone());
                }
            }
            None => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(json_text: &str) -> Val {
        json::parse(json_text).unwrap()
    }

    fn check(query: &str, doc_text: &str) -> bool {
        matches(&doc(doc_text), &doc(query)).unwrap()
    }

    #[test]
    fn dot_notation_and_comparisons() {
        let d = r#"{"user":{"address":{"city":"Chennai"}},"items":[{"price":5},{"price":9}],"age":30}"#;
        assert!(check(r#"{"user.address.city":"Chennai"}"#, d));
        assert!(check(r#"{"items.1.price":9}"#, d));
        assert!(check(r#"{"age":{"$gte":30,"$lt":40}}"#, d));
        assert!(!check(r#"{"age":{"$gt":30}}"#, d));
        assert!(check(r#"{"age":{"$ne":31}}"#, d));
    }

    #[test]
    fn in_nin_exists_type_size() {
        let d = r#"{"status":"ACTIVE","tags":["a","b"],"age":30,"meta":{},"missing":null}"#;
        assert!(check(r#"{"status":{"$in":["ACTIVE","PENDING"]}}"#, d));
        assert!(!check(r#"{"status":{"$nin":["ACTIVE"]}}"#, d));
        assert!(check(r#"{"status":{"$exists":true}}"#, d));
        assert!(check(r#"{"nope":{"$exists":false}}"#, d));
        assert!(check(r#"{"age":{"$type":"number"}}"#, d));
        assert!(check(r#"{"tags":{"$type":"array"}}"#, d));
        assert!(check(r#"{"meta":{"$type":"object"}}"#, d));
        assert!(check(r#"{"missing":{"$type":"null"}}"#, d));
        assert!(check(r#"{"tags":{"$size":2}}"#, d));
        assert!(!check(r#"{"tags":{"$size":3}}"#, d));
    }

    #[test]
    fn logical_operators() {
        let d = r#"{"age":25,"role":"admin"}"#;
        assert!(check(r#"{"$and":[{"age":{"$gte":18}},{"role":"admin"}]}"#, d));
        assert!(check(r#"{"$or":[{"role":"user"},{"age":25}]}"#, d));
        assert!(!check(r#"{"$nor":[{"role":"admin"}]}"#, d));
        assert!(check(r#"{"role":{"$not":{"$eq":"user"}}}"#, d));
    }

    #[test]
    fn regex_and_options() {
        assert!(check(
            r#"{"status":{"$regex":"^act","$options":"i"}}"#,
            r#"{"status":"ACTIVE"}"#
        ));
        assert!(!check(r#"{"status":{"$regex":"^act"}}"#, r#"{"status":"ACTIVE"}"#));
        assert!(check(r#"{"name":{"$regex":"^a.*z$"}}"#, r#"{"name":"abcz"}"#));
        assert!(check(r#"{"name":{"$not":{"$regex":"^a"}}}"#, r#"{"name":"zzz"}"#));
    }

    #[test]
    fn expr_field_comparisons() {
        assert!(check(
            r#"{"$expr":{"$gt":["$spent","$budget"]}}"#,
            r#"{"spent":120,"budget":100}"#
        ));
        assert!(!check(
            r#"{"$expr":{"$lt":["$spent","$budget"]}}"#,
            r#"{"spent":120,"budget":100}"#
        ));
        assert!(check(r#"{"$expr":{"$eq":["$a",3]}}"#, r#"{"a":3}"#));
    }

    #[test]
    fn update_modifiers() {
        let mut d = doc(r#"{"_id":"x","count":1,"tags":["a"],"old":"v","score":10}"#);
        let upd = doc(
            r#"{"$set":{"name":"Ann"},"$inc":{"count":2},"$mul":{"score":2},"$push":{"tags":"b"},"$addToSet":{"tags":"a"},"$rename":{"old":"renamed"},"$unset":{"score":""}}"#,
        );
        apply_update(&mut d, &upd).unwrap();
        assert_eq!(d.as_obj().unwrap()["name"].as_str(), Some("Ann"));
        assert_eq!(d.as_obj().unwrap()["count"].as_f64(), Some(3.0));
        assert_eq!(d.as_obj().unwrap()["tags"].as_arr().unwrap().len(), 2);
        assert_eq!(d.as_obj().unwrap()["renamed"].as_str(), Some("v"));
        assert!(d.as_obj().unwrap().get("old").is_none());
    }

    #[test]
    fn pull_removes_matching_items() {
        let mut d = doc(r#"{"tags":["a","b","c"]}"#);
        apply_update(&mut d, &doc(r#"{"$pull":{"tags":"b"}}"#)).unwrap();
        let tags = d.as_obj().unwrap()["tags"].as_arr().unwrap();
        assert_eq!(tags.len(), 2);
        assert_eq!(tags[0].as_str(), Some("a"));
    }

    #[test]
    fn min_max_update() {
        let mut d = doc(r#"{"low":5,"high":5}"#);
        apply_update(&mut d, &doc(r#"{"$min":{"low":3},"$max":{"high":8}}"#)).unwrap();
        assert_eq!(d.as_obj().unwrap()["low"].as_f64(), Some(3.0));
        assert_eq!(d.as_obj().unwrap()["high"].as_f64(), Some(8.0));
    }

    #[test]
    fn upsert_document_from_query_and_set() {
        let query = doc(r#"{"email":"a@b.c","age":{"$gte":18}}"#);
        let update = doc(r#"{"$set":{"name":"Ann"},"$inc":{"logins":1}}"#);
        let built = build_upsert_doc(&query, &update).unwrap();
        let obj = built.as_obj().unwrap();
        assert_eq!(obj["email"].as_str(), Some("a@b.c"));
        assert_eq!(obj["name"].as_str(), Some("Ann"));
        assert_eq!(obj["logins"].as_f64(), Some(1.0));
        assert!(obj.get("age").is_none());
    }

    #[test]
    fn projection_inclusion_exclusion_rename() {
        let d = doc(r#"{"_id":"1","a":1,"b":2,"nested":{"c":3}}"#);
        let inc = project(&d, &doc(r#"{"a":1,"nested.c":1}"#)).unwrap();
        let obj = inc.as_obj().unwrap();
        assert!(obj.get("b").is_none());
        assert_eq!(obj["_id"].as_str(), Some("1"));
        assert_eq!(obj["nested"].as_obj().unwrap()["c"].as_f64(), Some(3.0));

        let exc = project(&d, &doc(r#"{"b":0}"#)).unwrap();
        assert!(exc.as_obj().unwrap().get("b").is_none());
        assert_eq!(exc.as_obj().unwrap()["a"].as_f64(), Some(1.0));

        let renamed = project(&d, &doc(r#"{"alias":"$a","_id":0}"#)).unwrap();
        assert!(renamed.as_obj().unwrap().get("_id").is_none());
        assert_eq!(renamed.as_obj().unwrap()["alias"].as_f64(), Some(1.0));
    }

    #[test]
    fn projection_computed_expressions() {
        let d = doc(r#"{"first":"Ann","last":"Lee","price":100,"qty":3}"#);
        let proj = doc(
            r#"{"name":{"$concat":["$first"," ","$last"]},"upper":{"$toUpper":"$first"},"total":{"$multiply":["$price","$qty"]},"share":{"$divide":["$qty","$price"]},"big":{"$cond":[{"$gt":["$price",50]},"yes","no"]}}"#,
        );
        let out = project(&d, &proj).unwrap().as_obj().unwrap().clone();
        assert_eq!(out["name"].as_str(), Some("Ann Lee"));
        assert_eq!(out["upper"].as_str(), Some("ANN"));
        assert_eq!(out["total"].as_f64(), Some(300.0));
        assert_eq!(out["share"].as_f64(), Some(0.03));
        assert_eq!(out["big"].as_str(), Some("yes"));
    }

    #[test]
    fn multi_stage_aggregation() {
        let docs = vec![
            doc(r#"{"role":"dev","salary":100,"year":2024}"#),
            doc(r#"{"role":"dev","salary":150,"year":2024}"#),
            doc(r#"{"role":"ops","salary":120,"year":2024}"#),
            doc(r#"{"role":"dev","salary":999,"year":2023}"#),
        ];
        let pipeline = doc(r#"[{"$match":{"year":2024}},
                {"$group":{"_id":"$role","total":{"$sum":"$salary"},"avg":{"$avg":"$salary"},"count":{"$sum":1}}},
                {"$sort":{"total":-1}},
                {"$limit":1}]"#);
        let out = aggregate(docs, &pipeline).unwrap();
        assert_eq!(out.len(), 1);
        let row = out[0].as_obj().unwrap();
        assert_eq!(row["_id"].as_str(), Some("dev"));
        assert_eq!(row["total"].as_f64(), Some(250.0));
        assert_eq!(row["avg"].as_f64(), Some(125.0));
        assert_eq!(row["count"].as_f64(), Some(2.0));
    }

    #[test]
    fn group_composite_key_and_more_accumulators() {
        let docs = vec![
            doc(r#"{"year":2024,"role":"dev","name":"a","score":2}"#),
            doc(r#"{"year":2024,"role":"dev","name":"b","score":5}"#),
            doc(r#"{"year":2024,"role":"ops","name":"c","score":1}"#),
        ];
        let pipeline = doc(r#"[{"$group":{"_id":{"year":"$year","role":"$role"},
                 "first":{"$first":"$name"},"last":{"$last":"$name"},
                 "names":{"$push":"$name"},"roles":{"$addToSet":"$role"},
                 "min":{"$min":"$score"},"max":{"$max":"$score"}}}]"#);
        let out = aggregate(docs, &pipeline).unwrap();
        assert_eq!(out.len(), 2);
        let dev = out
            .iter()
            .find(|r| r.as_obj().unwrap()["_id"].as_obj().unwrap()["role"].as_str() == Some("dev"))
            .unwrap();
        let row = dev.as_obj().unwrap();
        assert_eq!(row["first"].as_str(), Some("a"));
        assert_eq!(row["last"].as_str(), Some("b"));
        assert_eq!(row["names"].as_arr().unwrap().len(), 2);
        assert_eq!(row["min"].as_f64(), Some(2.0));
        assert_eq!(row["max"].as_f64(), Some(5.0));
    }

    #[test]
    fn unwind_and_count_stages() {
        let docs = vec![
            doc(r#"{"tags":["a","b"]}"#),
            doc(r#"{"tags":[]}"#),
            doc(r#"{"other":1}"#),
        ];
        let out = aggregate(docs, &doc(r#"[{"$unwind":"$tags"},{"$count":"total"}]"#)).unwrap();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].as_obj().unwrap()["total"].as_f64(), Some(2.0));
    }

    #[test]
    fn skip_limit_and_sort_directions() {
        let docs = vec![doc(r#"{"n":1}"#), doc(r#"{"n":3}"#), doc(r#"{"n":2}"#)];
        let out = aggregate(docs, &doc(r#"[{"$sort":{"n":"desc"}},{"$skip":1},{"$limit":1}]"#)).unwrap();
        assert_eq!(out[0].as_obj().unwrap()["n"].as_f64(), Some(2.0));
    }

    #[test]
    fn distinct_flattens_arrays() {
        let docs = vec![doc(r#"{"tags":["a","b"]}"#), doc(r#"{"tags":["b","c"]}"#)];
        let vals = distinct(&docs, "tags");
        assert_eq!(vals.len(), 3);
    }

    #[test]
    fn unknown_operators_are_errors() {
        assert!(matches(&doc("{}"), &doc(r#"{"a":{"$nope":1}}"#)).is_err());
        assert!(aggregate(vec![], &doc(r#"[{"$wat":{}}]"#)).is_err());
    }
}
