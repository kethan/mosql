//! Vectorized filter evaluation and the v1 aggregation pipeline (SPEC §5).
//!
//! `find()` streams: per 1,024-row chunk it builds one `Mask`, iterates set
//! bits, and yields decoded documents. Nothing is materialized wholesale.
//! `aggregate()` runs `$match` on masks and `$group` in one pass over the
//! matched rows, returning only the (small) grouped result.

use crate::columns::{
    get_bit, window_word, CmpOp, Col, Collection, Mask, VECTOR_SIZE,
};
use crate::json::Json;
use crate::DbError;

/// A comparison operand, typed.
#[derive(Debug, Clone, PartialEq)]
pub enum Val {
    Int(i64),
    Float(f64),
    Str(String),
    Bool(bool),
}

impl Val {
    /// The `Json` this literal denotes.
    ///
    /// The index hashes values with `columns::id_hash`, which distinguishes
    /// Int(1) from Float(1.0). Converting the literal the same way means the
    /// probe hash and the stored hash come from one function rather than two
    /// that could drift.
    pub fn to_json(&self) -> Json {
        match self {
            Val::Int(i) => Json::Int(*i),
            Val::Float(f) => Json::Float(*f),
            Val::Str(s) => Json::Str(s.clone()),
            Val::Bool(b) => Json::Bool(*b),
        }
    }
}

impl Val {
    fn from_json(j: &Json) -> Option<Val> {
        match j {
            Json::Int(i) => Some(Val::Int(*i)),
            Json::Float(f) => Some(Val::Float(*f)),
            Json::Str(s) => Some(Val::Str(s.clone())),
            Json::Bool(b) => Some(Val::Bool(*b)),
            _ => None,
        }
    }
    fn as_f64(&self) -> Option<f64> {
        match self {
            Val::Int(i) => Some(*i as f64),
            Val::Float(f) => Some(*f),
            _ => None,
        }
    }
    fn as_i64(&self) -> Option<i64> {
        match self {
            Val::Int(i) => Some(*i),
            Val::Float(f) if f.is_finite() && *f == f.trunc() => Some(*f as i64),
            _ => None,
        }
    }
    fn as_str(&self) -> Option<&str> {
        match self {
            Val::Str(s) => Some(s),
            _ => None,
        }
    }
    fn as_bool(&self) -> Option<bool> {
        match self {
            Val::Bool(b) => Some(*b),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub enum Pred {
    Eq(Val),
    Ne(Val),
    Cmp(CmpOp, Val),
    In(Vec<Val>),
    Exists(bool),
    /// `$size`: exact element count. Matches only arrays.
    Size(i64),
    /// `$all`: the array contains every listed value.
    All(Vec<Val>),
    /// `$elemMatch`: at least one element satisfies the sub-filter.
    ///
    /// The sub-filter is boxed because it is itself a `Filter`, and element
    /// matching has to apply the same per-element predicates as a top-level
    /// query. Keeping it a real `Filter` means `$elemMatch` supports the same
    /// operators as everything else instead of a second, weaker syntax.
    ElemMatch(Box<Filter>),
}

#[derive(Debug, Clone)]
pub struct FieldCond {
    pub field: String,
    pub preds: Vec<Pred>,
}

#[derive(Debug, Clone)]
pub enum Filter {
    And(Vec<Filter>),
    Or(Vec<Filter>),
    Field(FieldCond),
}

/// Compile the v1 filter language (SPEC §5.2). `$not`/`$nor` are deliberately
/// absent and rejected by name so callers get a real explanation.
pub fn compile_filter(j: &Json) -> Result<Filter, DbError> {
    let bad = |m: &str| DbError::InvalidFilter(m.to_string());
    let kv = match j {
        Json::Obj(kv) => kv,
        _ => return Err(bad("filter must be an object")),
    };
    let mut parts = Vec::with_capacity(kv.len());
    for (k, v) in kv {
        match k.as_str() {
            "$and" | "$or" => {
                let arr = match v {
                    Json::Arr(a) if !a.is_empty() => a,
                    Json::Arr(_) => return Err(bad("empty $and/$or array")),
                    _ => return Err(bad("$and/$or need arrays")),
                };
                let subs = arr.iter().map(compile_filter).collect::<Result<Vec<_>, _>>()?;
                parts.push(if k == "$and" { Filter::And(subs) } else { Filter::Or(subs) });
            }
            "$not" | "$nor" => {
                return Err(bad(&format!("{} is v2 (SPEC §5.2); use $ne or $in", k)));
            }
            f if f.starts_with('$') => return Err(bad(&format!("unknown operator {}", f))),
            field => parts.push(Filter::Field(field_cond(field, v)?)),
        }
    }
    Ok(Filter::And(parts))
}

/// Parse a bare operator object (`{"$gt": 3}`) into predicates.
///
/// Shared with `$elemMatch`, which applies operators to a single element
/// rather than to a named field. Keeping one implementation means the two
/// cannot drift into different operator sets.
fn operator_preds(arg: &Json) -> Result<Vec<Pred>, DbError> {
    let bad = |m: &str| DbError::InvalidFilter(m.to_string());
    let kv = match arg {
        Json::Obj(kv) => kv,
        _ => return Err(bad("expected an operator object")),
    };
    if kv.is_empty() {
        return Err(bad("empty operator object"));
    }
    let mut preds = Vec::with_capacity(kv.len());
    for (op, a) in kv {
        if !op.starts_with('$') {
            return Err(bad("$elemMatch takes operators, not field names"));
        }
        preds.push(one_pred(op, a)?);
    }
    Ok(preds)
}

fn field_cond(field: &str, v: &Json) -> Result<FieldCond, DbError> {
    let bad = |m: &str| DbError::InvalidFilter(m.to_string());
    let has_ops = matches!(v, Json::Obj(kv) if kv.iter().any(|(k, _)| k.starts_with('$')));
    if !has_ops {
        let val = Val::from_json(v).ok_or_else(|| bad("bad equality value"))?;
        return Ok(FieldCond { field: field.to_string(), preds: vec![Pred::Eq(val)] });
    }
    // Reuse the same per-operator parser `$elemMatch` uses, so the two cannot
    // drift into different operator sets.
    let preds = operator_preds(v)?;
    Ok(FieldCond { field: field.to_string(), preds })
}

/// One operator to one predicate: the single place an operator name is mapped
/// to its meaning. Shared by `field_cond` (`{n: {$gt: 1}}`) and `$elemMatch`
/// (`{$gt: 1}` against one element).
fn one_pred(op: &str, arg: &Json) -> Result<Pred, DbError> {
    let bad = |m: &str| DbError::InvalidFilter(m.to_string());
    let one = |a: &Json| Val::from_json(a).ok_or_else(|| bad("bad operand"));
    Ok(match op {
        "$eq" => Pred::Eq(one(arg)?),
        "$ne" => Pred::Ne(one(arg)?),
        "$gt" => Pred::Cmp(CmpOp::Gt, one(arg)?),
        "$gte" => Pred::Cmp(CmpOp::Gte, one(arg)?),
        "$lt" => Pred::Cmp(CmpOp::Lt, one(arg)?),
        "$lte" => Pred::Cmp(CmpOp::Lte, one(arg)?),
        "$in" => match arg {
            Json::Arr(a) => Pred::In(a.iter().map(one).collect::<Result<Vec<_>, _>>()?),
            _ => return Err(bad("$in needs an array")),
        },
        "$exists" => match arg {
            Json::Bool(b) => Pred::Exists(*b),
            _ => return Err(bad("$exists needs a bool")),
        },
        "$size" => match arg.as_i64() {
            Some(n) if n >= 0 => Pred::Size(n),
            _ => return Err(bad("$size needs a non-negative integer")),
        },
        "$all" => match arg {
            Json::Arr(a) => Pred::All(a.iter().map(one).collect::<Result<Vec<_>, _>>()?),
            _ => return Err(bad("$all needs an array")),
        },
        "$elemMatch" => {
            let fields = match arg {
                Json::Obj(fields) if !fields.is_empty() => fields,
                _ => return Err(bad("$elemMatch needs a non-empty object")),
            };
            if fields.iter().all(|(name, _)| name.starts_with('$')) {
                // Scalar-array syntax: {values: {$elemMatch: {$gt: 3}}}.
                let ps = operator_preds(arg)?;
                Pred::ElemMatch(Box::new(Filter::And(
                    ps.into_iter()
                        .map(|p| Filter::Field(FieldCond { field: String::new(), preds: vec![p] }))
                        .collect(),
                )))
            } else if fields.iter().any(|(name, _)| name.starts_with('$')) {
                return Err(bad("$elemMatch cannot mix field names and operators"));
            } else {
                // Object-array syntax, preserving all field conditions inside
                // one Filter so every condition is tested against the same element.
                Pred::ElemMatch(Box::new(compile_filter(arg)?))
            }
        }
        other => return Err(bad(&format!("unsupported operator {}", other))),
    })
}

/// Live mask for a chunk: tombstones excluded, tail bits cleared (SPEC §5.1).
fn live_mask(c: &Collection, base: usize, n: usize) -> Mask {
    // Bits are chunk-relative. Each mask word covers rows
    // [base + 64w, base + 64w + 64), which is the deleted bitmap's window at
    // offset base + 64w (word base/64 + w, shifted by base % 64).
    let shift = base % 64;
    let mut live = Mask::all();
    for (w, slot) in live.0.iter_mut().enumerate() {
        *slot &= !window_word(&c.deleted, base / 64 + w, shift);
    }
    live.clear_beyond(n);
    live
}

fn eval(c: &Collection, f: &Filter, live: &Mask, base: usize, n: usize) -> Mask {
    let mut acc = eval_inner(c, f, live, base, n);
    // The last chunk is short; column scans iterate 0..n but `$in`/`$exists`
    // style masks are built from the full 1,024-bit window. Clip once here so
    // every filter shape respects both the chunk length and the tombstones.
    acc.and(live);
    acc.clear_beyond(n);
    acc
}

fn eval_inner(c: &Collection, f: &Filter, live: &Mask, base: usize, n: usize) -> Mask {
    match f {
        Filter::And(subs) => {
            let mut acc = *live;
            for s in subs {
                if acc.is_empty() {
                    break;
                }
                let m = eval(c, s, live, base, n);
                acc.and(&m);
            }
            acc
        }
        Filter::Or(subs) => {
            let mut acc = Mask::zero();
            for s in subs {
                let m = eval(c, s, live, base, n);
                acc.or(&m);
            }
            acc
        }
        Filter::Field(cond) => match c.col(&cond.field) {
            Some(col) => {
                let mut acc = *live;
                for p in &cond.preds {
                    let m = pred_mask(col, p, live, base, n);
                    acc.and(&m);
                }
                acc
            }
            // Missing column: only `$exists:false` matches (SPEC §5.2).
            None => {
                // Dotted paths below an object-array parent are scoped to an
                // explicit `$elemMatch`; outside that operator, child paths
                // are not independent collection-level fields.
                let nested_object_array_path = c.order.iter().any(|name| {
                    cond.field.strip_prefix(name).map(|tail| tail.starts_with('.')) == Some(true)
                        && matches!(c.col(name), Some(Col::ObjArr { .. }))
                });
                if nested_object_array_path {
                    Mask::zero()
                } else if cond.preds.iter().all(|p| matches!(p, Pred::Exists(false))) {
                    *live
                } else {
                    Mask::zero()
                }
            }
        },
    }
}


/// One predicate against one column, over the chunk `[base, base+n)`.
fn pred_mask(col: &Col, p: &Pred, live: &Mask, base: usize, n: usize) -> Mask {
    // Build the answer a *word* at a time. The per-row version
    // (`if hit { m.set(r) }`) scatters one bit per iteration, which is branchy
    // and gives the vectorizer nothing; on the 1M benchmark every filter cost
    // 189 ms regardless of selectivity. Accumulating 64 rows into a register
    // before storing is the vectorization the design is named after.
    let mut m = Mask::zero();
    let words = (n + 63) / 64;
    for (w, slot) in m.0.iter_mut().enumerate().take(words) {
        let start = w * 64;
        let len = (n - start).min(64);
        let mut word: u64 = 0;
        if matches!(p, Pred::Exists(false)) {
            // `$exists:false` is the complement of "present". The condition
            // here read `!col.is_null(..)` -- i.e. it answered present -- so
            // `$exists:false` returned exactly the rows that HAVE the field.
            // No test covered it, which is why it survived.
            //
            // Note this is also why `$exists` is handled before the column
            // match: the answer depends only on the null mask, and every
            // column type has one.
            for b in 0..len {
                if col.is_null(base + start + b) {
                    word |= 1u64 << b;
                }
            }
        } else {
            match col {
                Col::Int { v, null } => {
                    for b in 0..len {
                        let row = base + start + b;
                        if get_bit(null, row) {
                            continue;
                        }
                        if v.get(row).and_then(|x| p.match_i64(*x)).unwrap_or(false) {
                            word |= 1u64 << b;
                        }
                    }
                }
                Col::Float { v, null } => {
                    for b in 0..len {
                        let row = base + start + b;
                        if get_bit(null, row) {
                            continue;
                        }
                        if v.get(row).and_then(|x| p.match_f64(*x)).unwrap_or(false) {
                            word |= 1u64 << b;
                        }
                    }
                }
                Col::Bool { bits: bv, null, .. } => {
                    for b in 0..len {
                        let row = base + start + b;
                        if get_bit(null, row) {
                            continue;
                        }
                        if p.match_bool(get_bit(bv, row)).unwrap_or(false) {
                            word |= 1u64 << b;
                        }
                    }
                }
                Col::Dict { ids, null, .. } => {
                    // Resolve literals to ids ONCE PER QUERY, not once per
                    // chunk and certainly not once per row.
                    //
                    // `lookup_id` falls back to a linear scan of the dictionary
                    // when the id map has not been built. Doing that per chunk
                    // made a 1M-row scan of a 1M-entry dict column take 18.9
                    // seconds instead of 3.2 ms -- measured, because a
                    // benchmark that only timed the indexed path would never
                    // have found it.
                    let wanted: Vec<u32> = match p {
                        Pred::Eq(v) | Pred::Ne(v) => {
                            v.as_str().and_then(|s| col.lookup_id(s)).into_iter().collect()
                        }
                        Pred::In(vs) => vs
                            .iter()
                            .filter_map(|v| v.as_str().and_then(|s| col.lookup_id(s)))
                            .collect(),
                        _ => Vec::new(),
                    };
                    let negate = matches!(p, Pred::Ne(_));
                    if wanted.is_empty() && negate {
                        // A literal absent from the dictionary matches every
                        // live row.
                        for b in 0..len {
                            if !get_bit(null, base + start + b) {
                                word |= 1u64 << b;
                            }
                        }
                    } else if !wanted.is_empty() {
                        for b in 0..len {
                            let row = base + start + b;
                            if get_bit(null, row) {
                                continue;
                            }
                            let hit = ids.get(row).map(|id| wanted.contains(id)).unwrap_or(false);
                            if hit != negate {
                                word |= 1u64 << b;
                            }
                        }
                    }
                }
                // `start` is already bound to the chunk's row offset; the
                // offset table is destructured as `offsets` so it does not
                // shadow it (`base + start + b` below needs the usize).
                Col::Arr { start: offsets, child, null } => {
                    // Array content predicates, Mongo semantics:
                    //   {tags: "rust"}            -> some element equals "rust"
                    //   {tags: {$size: 3}}        -> exactly 3 elements
                    //   {tags: {$all: ["a","b"]}} -> contains all of them
                    //   {tags: {$elemMatch: {...}}} -> some element matches
                    //
                    // An empty array is present (not null), so `$exists: true`
                    // matches it and `$size: 0` matches it.
                    for b in 0..len {
                        let row = base + start + b;
                        if get_bit(null, row) {
                            continue;
                        }
                        let Some((lo, hi)) = arr_range(offsets, row) else { continue };
                        let yes = match p {
                            // Non-`$exists` predicates are rewritten by
                            // `field_cond` into the array-shaped variants, so
                            // only those appear here.
                            Pred::Exists(true) => true,
                            Pred::Exists(false) => false,
                            Pred::Size(n) => (hi - lo) as i64 == *n,
                            Pred::All(vs) => vs.iter().all(|v| elem_any(child, lo..hi, v)),
                            Pred::ElemMatch(f) => elem_match(child, lo, hi, f),
                            Pred::Eq(v) => elem_any(child, lo..hi, v),
                            Pred::In(vs) => vs.iter().any(|v| elem_any(child, lo..hi, v)),
                            // $ne against an array means "no element equals",
                            // matching Mongo: {tags: {$ne: "x"}} is true when
                            // x is absent from the array.
                            Pred::Ne(v) => !elem_any(child, lo..hi, v),
                            // Ranges over array content are not defined as
                            // element-wise in the same way; comparing the
                            // array itself is a type mismatch, so it matches
                            // nothing rather than guessing.
                            Pred::Cmp(..) => false,
                        };
                        if yes {
                            word |= 1u64 << b;
                        }
                    }
                }
                Col::ObjArr { start: offsets, fields, null } => {
                    for b in 0..len {
                        let row = base + start + b;
                        if get_bit(null, row) { continue; }
                        let Some((lo, hi)) = arr_range(offsets, row) else { continue };
                        let yes = match p {
                            Pred::Exists(true) => true,
                            Pred::Exists(false) => false,
                            Pred::Size(n) => (hi - lo) as i64 == *n,
                            Pred::ElemMatch(filter) => {
                                (lo..hi).any(|element| object_filter_matches(fields, element, filter))
                            }
                            // Object equality is outside this scoped query milestone.
                            _ => false,
                        };
                        if yes { word |= 1u64 << b; }
                    }
                }
            }
        }
        *slot = word;
    }
    m.clear_beyond(n);
    m.and(live);
    m
}

// ---------------------------------------------------------------------------
// Array content evaluation.
//
// `Col::Arr` puts row `r`'s elements at `child[start[r]..start[r+1]]`, so every
// predicate here reduces to a range over the child column. That is why there
// is one implementation for arrays of ints, floats, strings and bools: the
// child is an ordinary `Col` and `value_json` does the typing.
// ---------------------------------------------------------------------------

/// The child range owned by `row`, or `None` when the offsets are inconsistent.
///
/// Returns `Option` rather than indexing: a corrupt offset table must produce a
/// wrong answer, not a panic (C3), and `#![deny(clippy::indexing_slicing)]`
/// would reject `start[row]` anyway.
fn arr_range(start: &[u32], row: usize) -> Option<(usize, usize)> {
    let lo = *start.get(row)? as usize;
    let hi = *start.get(row + 1)? as usize;
    if hi < lo {
        return None;
    }
    Some((lo, hi))
}

/// Does any live child element in `range` equal `v`?
fn elem_any(child: &Col, range: std::ops::Range<usize>, v: &Val) -> bool {
    range.into_iter().any(|i| {
        if child.is_null(i) {
            return false;
        }
        child.value_json(i).map(|e| val_eq(&e, v)).unwrap_or(false)
    })
}

/// Does any element satisfy the whole sub-filter?
///
/// `$elemMatch` is evaluated by testing each element on its own, so the
/// sub-filter's field is irrelevant -- Mongo's `$elemMatch` on scalars applies
/// the operators directly to the element.
fn elem_match(child: &Col, lo: usize, hi: usize, f: &Filter) -> bool {
    (lo..hi).any(|i| {
        if child.is_null(i) {
            return false;
        }
        let Some(v) = child.value_json(i) else { return false };
        filter_matches_scalar(f, &v)
    })
}

/// Evaluate an object `$elemMatch` against one flattened object element row.
/// All conditions use the same element index, which prevents predicates on
/// different objects from being combined into a false positive.
fn object_filter_matches(fields: &[(String, Col)], element: usize, filter: &Filter) -> bool {
    match filter {
        Filter::And(parts) => parts.iter().all(|part| object_filter_matches(fields, element, part)),
        Filter::Or(parts) => parts.iter().any(|part| object_filter_matches(fields, element, part)),
        Filter::Field(cond) => {
            let col = fields.iter().find(|(name, _)| name == &cond.field).map(|(_, col)| col);
            cond.preds.iter().all(|pred| match pred {
                Pred::Exists(wanted) => {
                    let exists = col.map(|c| !c.is_null(element)).unwrap_or(false);
                    exists == *wanted
                }
                _ => col
                    .filter(|c| !c.is_null(element))
                    .and_then(|c| c.value_json(element))
                    .map(|value| pred_matches_json(pred, &value))
                    .unwrap_or(false),
            })
        }
    }
}

/// Apply a filter to a single value.
///
/// Only the shapes `$elemMatch` accepts are handled: a `$and` of field
/// conditions whose predicates are all scalar operators.
fn filter_matches_scalar(f: &Filter, v: &Json) -> bool {
    if !is_scalar_elem_filter(f) {
        return false;
    }
    let preds = scalar_preds(f);
    !preds.is_empty() && preds.iter().all(|p| pred_matches_json(p, v))
}

fn is_scalar_elem_filter(filter: &Filter) -> bool {
    match filter {
        Filter::And(parts) => parts.iter().all(is_scalar_elem_filter),
        Filter::Field(cond) => cond.field.is_empty(),
        Filter::Or(_) => false,
    }
}

/// Flatten a filter into predicates that apply to a bare value.
fn scalar_preds(f: &Filter) -> Vec<&Pred> {
    let mut out = Vec::new();
    fn walk<'a>(f: &'a Filter, out: &mut Vec<&'a Pred>) {
        match f {
            Filter::And(v) => {
                for s in v {
                    walk(s, out);
                }
            }
            Filter::Field(c) => {
                for p in &c.preds {
                    out.push(p);
                }
            }
            Filter::Or(_) => {}
        }
    }
    walk(f, &mut out);
    out
}

/// One predicate against one value, for `$elemMatch`.
fn pred_matches_json(p: &Pred, v: &Json) -> bool {
    match p {
        Pred::Eq(w) => val_eq(v, w),
        Pred::Ne(w) => !val_eq(v, w),
        Pred::In(vs) => vs.iter().any(|w| val_eq(v, w)),
        Pred::Cmp(op, w) => match (v.as_i64(), w.as_i64()) {
            (Some(a), Some(b)) => match op {
                CmpOp::Eq => a == b,
                CmpOp::Gt => a > b,
                CmpOp::Gte => a >= b,
                CmpOp::Lt => a < b,
                CmpOp::Lte => a <= b,
            },
            _ => false,
        },
        Pred::Exists(b) => *b,
        Pred::Size(n) => match v {
            Json::Arr(a) => a.len() as i64 == *n,
            _ => false,
        },
        Pred::All(_) | Pred::ElemMatch(_) => false,
    }
}

/// `Val` against `Json` with numeric widening, so `{n: 1}` matches `1.0`.
fn val_eq(v: &Json, w: &Val) -> bool {
    if let (Some(a), Some(b)) = (v.as_i64(), w.as_i64()) {
        return a == b;
    }
    if let (Some(a), Some(b)) = (v.as_f64(), w.as_f64()) {
        return a == b;
    }
    match (v, w) {
        (Json::Str(a), Val::Str(b)) => a == b,
        (Json::Bool(a), Val::Bool(b)) => a == b,
        // Null equals nothing, matching Mongo's `{x: null}` which matches
        // missing-or-null rather than literal null equality.
        _ => false,
    }
}

impl Pred {
    fn match_i64(&self, x: i64) -> Option<bool> {
        match self {
            Pred::Eq(v) => v.as_i64().map(|b| x == b),
            Pred::Ne(v) => v.as_i64().map(|b| x != b),
            Pred::Cmp(op, v) => v.as_i64().map(|b| match op {
                CmpOp::Eq => x == b,
                CmpOp::Gt => x > b,
                CmpOp::Gte => x >= b,
                CmpOp::Lt => x < b,
                CmpOp::Lte => x <= b,
            }),
            Pred::In(vs) => Some(vs.iter().any(|v| v.as_i64() == Some(x))),
            Pred::Exists(true) => Some(true),
            Pred::Exists(false) => Some(false),
            // Array-content predicates have no meaning against a scalar cell;
            // the `Col::Arr` arm of `pred_mask` evaluates them.
            Pred::Size(_) | Pred::All(_) | Pred::ElemMatch(_) => None,
        }
    }
    fn match_f64(&self, x: f64) -> Option<bool> {
        match self {
            Pred::Eq(v) => v.as_f64().map(|b| x == b),
            Pred::Ne(v) => v.as_f64().map(|b| x != b),
            Pred::Cmp(op, v) => v.as_f64().map(|b| match op {
                CmpOp::Eq => x == b,
                CmpOp::Gt => x > b,
                CmpOp::Gte => x >= b,
                CmpOp::Lt => x < b,
                CmpOp::Lte => x <= b,
            }),
            Pred::In(vs) => Some(vs.iter().any(|v| v.as_f64() == Some(x))),
            Pred::Exists(true) => Some(true),
            Pred::Exists(false) => Some(false),
            Pred::Size(_) | Pred::All(_) | Pred::ElemMatch(_) => None,
        }
    }
    fn match_bool(&self, x: bool) -> Option<bool> {
        match self {
            Pred::Eq(v) => v.as_bool().map(|b| x == b),
            Pred::Ne(v) => v.as_bool().map(|b| x != b),
            Pred::In(vs) => Some(vs.iter().any(|v| v.as_bool() == Some(x))),
            _ => None,
        }
    }
}

/// Rows matched by `f`, as a streaming iterator over decoded documents.
/// Streams matching **row indices** chunk by chunk. This is the one scan in
/// the engine: `find` decodes each row, `$group` folds each row. Neither
/// materializes the other's output (SPEC §5.1, §5.4).
pub struct Rows<'a> {
    coll: &'a Collection,
    filter: &'a Filter,
    base: usize,
    chunk: Vec<usize>,
    next: usize,
    /// When the planner found a usable equality index, the candidate rows are
    /// pre-collected here and `base` is set past the end so the scan is
    /// skipped entirely.
    indexed: Option<Vec<usize>>,
    /// Rows this query looked at. Tests assert on it; a claim that "the index
    /// was used" that cannot be checked is exactly the sort of thing that has
    /// been wrong before in this project.
    pub examined: usize,
}

impl<'a> Rows<'a> {
    fn fill_chunk(&mut self) -> bool {
        while self.base < self.coll.rows {
            let n = (self.coll.rows - self.base).min(VECTOR_SIZE);
            let live = live_mask(self.coll, self.base, n);
            // Every chunk is evaluated in place. Cross-chunk mask reuse was
            // tried and removed: `$or`/`$exists` build position-relative
            // masks, so "the filter is position-independent" is false for them
            // and shifting a chunk-relative mask is subtly wrong. §5.1's
            // streaming scan is the measured path; leave it honest.
            let m = eval(self.coll, self.filter, &live, self.base, n);
            // Rows TESTED by the filter, matched or not. That is the metric
            // an index is supposed to reduce; counting yielded rows would
            // measure matches instead and would make an index look useless.
            self.examined += n;

            self.chunk.clear();
            for w in 0..(n + 63) / 64 {
                let mut bits = m.0.get(w).copied().unwrap_or(0);
                while bits != 0 {
                    let b = bits.trailing_zeros() as usize;
                    let row_in_chunk = w * 64 + b;
                    if row_in_chunk < n {
                        self.chunk.push(self.base + row_in_chunk);
                    }
                    bits &= bits - 1;
                }
            }
            self.base += n;
            self.next = 0;
            if !self.chunk.is_empty() {
                return true;
            }
        }
        false
    }
}

impl<'a> Iterator for Rows<'a> {
    type Item = usize;
    fn next(&mut self) -> Option<usize> {
        // Indexed plan: the row list is already filtered and sorted.
        if let Some(rows) = &self.indexed {
            let row = rows.get(self.next).copied();
            if row.is_some() {
                self.next += 1;
                self.examined += 1;
            }
            return row;
        }
        loop {
            if self.next < self.chunk.len() {
                let row = self.chunk.get(self.next).copied()?;
                self.next += 1;
                // Do NOT count here: `fill_chunk` already charged every row in
                // the vector as examined. Counting yielded rows as well double
                // counted matches (200 tested + 2 matched = 202).
                return Some(row);
            }
            if !self.fill_chunk() {
                return None;
            }
        }
    }
}


/// Stream the row indices matching `filter`.
pub fn rows<'a>(coll: &'a Collection, filter: &'a Filter) -> Rows<'a> {
    let mut r = Rows {
        coll,
        filter,
        base: 0,
        chunk: Vec::new(),
        next: 0,
        indexed: None,
        examined: 0,
    };
    // Plan: an equality on an indexed field answers the query from the index.
    // Everything else falls through to the mask scan, unchanged.
    if let Some(rows) = plan_indexed(coll, filter) {
        r.indexed = Some(rows);
        r.base = coll.rows;
    }
    r
}

/// Try to answer `filter` from a secondary index.
///
/// Only a top-level `And` containing a single-field `Eq` (or `$in`) is
/// planned. Anything else — `$or`, ranges, multiple fields — returns `None`
/// and the caller falls back to the full scan. Deliberate: a partial plan that
/// is wrong is far worse than no plan, and this keeps the fallback obvious.
fn plan_indexed(coll: &Collection, filter: &Filter) -> Option<Vec<usize>> {
    if coll.indexes.is_empty() {
        return None;
    }
    let mut best: Option<(usize, Vec<usize>)> = None;
    for part in conjunctions(filter) {
        let Filter::Field(cond) = part else { continue };
        // `continue`, not `?`: the first conjunct being unindexed must not
        // stop the planner from using a later one. `?` here silently disabled
        // indexing for any filter whose first clause was not indexed.
        let Some(idx) = coll.indexes.get(&cond.field) else { continue };
        // Only a lone Eq/In predicate can be answered from the index; the
        // remaining predicates are re-checked against the column below.
        let mut rows: Vec<usize> = Vec::new();
        let mut found_any = false;
        for p in &cond.preds {
            let vals: Vec<&Val> = match p {
                Pred::Eq(v) => {
                    found_any = true;
                    vec![v]
                }
                Pred::In(vs) => {
                    found_any = true;
                    vs.iter().collect()
                }
                _ => continue,
            };
            let Some(col) = coll.col(&cond.field) else { return None };
            for v in vals {
                let want = v.to_json();
                for row in idx.probe(&want) {
                    let row = *row as usize;
                    // A hash match is not an equality match: re-check the real
                    // value, and never return a tombstone or a null.
                    if get_bit(&coll.deleted, row) || col.is_null(row) {
                        continue;
                    }
                    if col.value_json(row).as_ref() == Some(&want) {
                        rows.push(row);
                    }
                }
            }
        }
        if !found_any {
            continue;
        }
        rows.sort_unstable();
        rows.dedup();
        // `is_none_or` is Rust 1.82; the crate's MSRV is 1.75.
        let better = match best.as_ref() {
            Some((n, _)) => rows.len() < *n,
            None => true,
        };
        if better {
            best = Some((rows.len(), rows));
        }
    }
    best.map(|(_, rows)| rows)
}

/// Flatten a top-level `And` into its conjuncts. A nested `And` is folded in;
/// an `Or` is returned as-is so the planner declines it.
fn conjunctions(f: &Filter) -> Vec<&Filter> {
    let mut out = Vec::new();
    fn walk<'a>(f: &'a Filter, out: &mut Vec<&'a Filter>) {
        match f {
            Filter::And(v) => {
                for s in v {
                    walk(s, out);
                }
            }
            other => out.push(other),
        }
    }
    walk(f, &mut out);
    out
}

/// Stream the documents matching `filter` (SPEC §5.1). Decoding happens here,
/// one row at a time, and only for rows the caller actually pulls.
pub struct Find<'a> {
    rows: Rows<'a>,
}

impl<'a> Iterator for Find<'a> {
    type Item = Json;
    fn next(&mut self) -> Option<Json> {
        let row = self.rows.next()?;
        Some(self.rows.coll.row_json(row))
    }
}

/// Stream the documents matching `filter`.
pub fn find<'a>(coll: &'a Collection, filter: &'a Filter) -> Find<'a> {
    Find { rows: rows(coll, filter) }
}

/// `find` + `collect`, for tests and the CLI. Never used on the hot path.
pub fn find_all(coll: &Collection, filter: &Filter) -> Vec<Json> {
    find(coll, filter).collect()
}

// ---------------------------------------------------------------------------
// Aggregation (SPEC §5.4): $match, $group, $sort, $limit, $project.
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub enum Acc {
    Count,
    Sum(String),
    Avg(String),
    Min(String),
    Max(String),
}

#[derive(Debug, Clone)]
pub struct GroupSpec {
    pub by: String,
    pub accs: Vec<(String, Acc)>,
}

#[derive(Debug, Clone)]
pub enum Stage {
    Match(Filter),
    Group(GroupSpec),
    Sort { field: String, desc: bool },
    Limit(usize),
    Project(Vec<(String, String)>),
    Unwind { path: String, preserve_empty: bool },
    Lookup { from: String, local_field: String, foreign_field: String, as_field: String },
}

pub fn compile_pipeline(j: &Json) -> Result<Vec<Stage>, DbError> {
    let bad = |m: &str| DbError::UnsupportedPipeline(m.to_string());
    let arr = match j {
        Json::Arr(a) => a,
        _ => return Err(bad("pipeline must be an array")),
    };
    let mut out = Vec::with_capacity(arr.len());
    for st in arr {
        let (name, body) = match st {
            Json::Obj(kv) if kv.len() == 1 => match kv.first() {
                Some(pair) => (pair.0.as_str(), &pair.1),
                None => return Err(bad("empty stage")),
            },
            _ => return Err(bad("each stage is a one-key object")),
        };
        match name {
            "$match" => out.push(Stage::Match(compile_filter(body)?)),
            "$group" => out.push(Stage::Group(compile_group(body)?)),
            "$sort" => {
                let kv = match body {
                    Json::Obj(kv) if kv.len() == 1 => kv,
                    _ => return Err(bad("$sort needs exactly one field")),
                };
                let (f, dir) = match kv.first() {
                    Some(p) => p,
                    None => return Err(bad("$sort: empty")),
                };
                let desc = match dir {
                    Json::Int(1) => false,
                    Json::Int(-1) => true,
                    _ => return Err(bad("$sort direction must be 1 or -1")),
                };
                out.push(Stage::Sort { field: f.clone(), desc });
            }
            "$limit" => match body {
                Json::Int(n) if *n >= 0 => out.push(Stage::Limit(*n as usize)),
                _ => return Err(bad("$limit needs a non-negative int")),
            },
            "$project" => {
                let kv = match body {
                    Json::Obj(kv) => kv,
                    _ => return Err(bad("$project needs an object")),
                };
                let mut fields = Vec::with_capacity(kv.len());
                for (k, v) in kv {
                    match v {
                        Json::Int(1) => fields.push((k.clone(), k.clone())),
                        Json::Str(s) => fields.push((k.clone(), s.trim_start_matches('$').to_string())),
                        _ => return Err(bad("$project value must be 1 or a field path")),
                    }
                }
                out.push(Stage::Project(fields));
            }
            "$unwind" => {
                let (path, preserve_empty) = match body {
                    Json::Str(path) => (path.as_str(), false),
                    Json::Obj(fields) => {
                        let mut path = None;
                        let mut preserve = false;
                        for (key, value) in fields {
                            match (key.as_str(), value) {
                                ("path", Json::Str(value)) => path = Some(value.as_str()),
                                ("preserveNullAndEmptyArrays", Json::Bool(value)) => preserve = *value,
                                _ => return Err(bad("$unwind supports path and preserveNullAndEmptyArrays")),
                            }
                        }
                        (path.ok_or_else(|| bad("$unwind object requires path"))?, preserve)
                    }
                    _ => return Err(bad("$unwind needs a field path or options object")),
                };
                let path = path.strip_prefix('$').unwrap_or(path);
                if path.is_empty() || path.split('.').any(str::is_empty) {
                    return Err(bad("$unwind path must be a non-empty field path"));
                }
                out.push(Stage::Unwind { path: path.to_string(), preserve_empty });
            }
            "$lookup" => {
                let fields = match body {
                    Json::Obj(fields) => fields,
                    _ => return Err(bad("$lookup needs an object")),
                };
                let string_field = |name: &str| -> Result<String, DbError> {
                    fields.iter().find(|(key, _)| key == name)
                        .and_then(|(_, value)| value.as_str())
                        .map(str::to_string)
                        .ok_or_else(|| bad(&format!("$lookup requires string {}", name)))
                };
                if fields.len() != 4 {
                    return Err(bad("$lookup requires exactly from, localField, foreignField, and as"));
                }
                let from = string_field("from")?;
                let local_field = string_field("localField")?;
                let foreign_field = string_field("foreignField")?;
                let as_field = string_field("as")?;
                if from.is_empty() || local_field.is_empty() || foreign_field.is_empty() || as_field.is_empty()
                    || local_field.split('.').any(str::is_empty)
                    || foreign_field.split('.').any(str::is_empty)
                    || as_field.split('.').any(str::is_empty)
                {
                    return Err(bad("$lookup field names must be non-empty paths"));
                }
                out.push(Stage::Lookup { from, local_field, foreign_field, as_field });
            }
            other => return Err(bad(&format!("unsupported stage {}", other))),
        }
    }
    Ok(out)
}

fn compile_group(body: &Json) -> Result<GroupSpec, DbError> {
    let bad = |m: &str| DbError::UnsupportedPipeline(m.to_string());
    let kv = match body {
        Json::Obj(kv) => kv,
        _ => return Err(bad("$group needs an object")),
    };
    let mut by = String::new();
    let mut accs = Vec::new();
    for (k, v) in kv {
        if k == "_id" {
            by = match v {
                Json::Str(s) => s.trim_start_matches('$').to_string(),
                _ => return Err(bad("$group._id must be a field string")),
            };
            continue;
        }
        let (op, arg) = match v {
            Json::Obj(inner) if inner.len() == 1 => match inner.first() {
                Some(p) => (p.0.as_str(), &p.1),
                None => return Err(bad("empty accumulator")),
            },
            _ => return Err(bad("accumulator must be {op: arg}")),
        };
        let field = match arg {
            Json::Str(s) if s.starts_with('$') => s.trim_start_matches('$').to_string(),
            Json::Int(1) => String::new(), // $sum: 1 == count
            _ => return Err(bad("accumulator arg")),
        };
        let acc = match op {
            "$sum" if field.is_empty() => Acc::Count,
            "$sum" => Acc::Sum(field),
            "$avg" => Acc::Avg(field),
            "$min" => Acc::Min(field),
            "$max" => Acc::Max(field),
            other => return Err(bad(&format!("unsupported accumulator {}", other))),
        };
        accs.push((k.clone(), acc));
    }
    if by.is_empty() {
        return Err(bad("$group._id is required in v1"));
    }
    Ok(GroupSpec { by, accs })
}

pub fn aggregate(coll: &Collection, stages: &[Stage]) -> Result<Vec<Json>, DbError> {
    aggregate_with_lookup(coll, stages, |_| None)
}

/// Run a pipeline with a resolver for `$lookup` foreign collections.
/// `aggregate` remains convenient for pipelines that do not need cross-collection access.
pub fn aggregate_with_lookup<'a, F>(
    coll: &'a Collection,
    stages: &[Stage],
    lookup: F,
) -> Result<Vec<Json>, DbError>
where
    F: Fn(&str) -> Option<&'a Collection>,
{
    if stages.iter().any(|stage| matches!(stage, Stage::Unwind { .. } | Stage::Lookup { .. })) {
        return aggregate_materialized(coll, stages, &lookup);
    }
    aggregate_legacy(coll, stages)
}

fn aggregate_legacy(coll: &Collection, stages: &[Stage]) -> Result<Vec<Json>, DbError> {
    let bad = |m: &str| DbError::UnsupportedPipeline(m.to_string());
    // §5.4: a leading $match drives masks; without one, every live row is in.
    let empty = Filter::And(Vec::new());
    let mut iter = stages.iter().peekable();
    let filter = match iter.peek() {
        Some(Stage::Match(f)) => {
            iter.next();
            f
        }
        _ => &empty,
    };
    let mut result: Vec<Json> = Vec::new();
    let mut grouped = false;
    for st in iter {
        match st {
            Stage::Match(_) => {
                return Err(bad("$match is only supported as the first stage in v1"))
            }
            Stage::Group(spec) => {
                if grouped {
                    return Err(bad("only one $group stage in v1"));
                }
                result = group(coll, spec, filter)?;
                grouped = true;
            }
            Stage::Sort { field, desc } => {
                if !grouped {
                    return Err(bad("$sort on ungrouped rows is v2 (SPEC §5.4)"));
                }
                let f = field.trim_start_matches('$').to_string();
                let d = *desc;
                result.sort_by(|a, b| {
                    let ord = cmp_json(a.get(&f), b.get(&f));
                    if d {
                        ord.reverse()
                    } else {
                        ord
                    }
                });
            }
            Stage::Limit(n) => result.truncate(*n),
            Stage::Project(fields) => {
                let mut next = Vec::with_capacity(result.len());
                for doc in result {
                    let mut kv = Vec::with_capacity(fields.len());
                    for (out_name, path) in fields {
                        if let Some(v) = json_get_path(&doc, path) {
                            kv.push((out_name.clone(), v.clone()));
                        }
                    }
                    next.push(Json::Obj(kv));
                }
                result = next;
            }
            Stage::Unwind { .. } | Stage::Lookup { .. } => {
                return Err(bad("materialized pipeline stage routing failed"));
            }
        }
    }
    Ok(result)
}

fn aggregate_materialized<'a, F>(
    coll: &Collection,
    stages: &[Stage],
    lookup: &F,
) -> Result<Vec<Json>, DbError>
where
    F: Fn(&str) -> Option<&'a Collection>,
{
    let empty = Filter::And(Vec::new());
    let mut docs: Vec<Json> = rows(coll, &empty).map(|row| coll.row_json(row)).collect();
    for stage in stages {
        match stage {
            Stage::Match(filter) => docs.retain(|doc| json_filter_matches(doc, filter)),
            Stage::Unwind { path, preserve_empty } => {
                let mut expanded = Vec::new();
                for mut doc in docs {
                    match json_get_path(&doc, path).cloned() {
                        Some(Json::Arr(values)) if !values.is_empty() => {
                            for value in values {
                                let mut row = doc.clone();
                                json_set_path(&mut row, path, value);
                                expanded.push(row);
                            }
                        }
                        Some(Json::Arr(_)) if *preserve_empty => {
                            json_remove_path(&mut doc, path);
                            expanded.push(doc);
                        }
                        Some(Json::Null) | None if *preserve_empty => expanded.push(doc),
                        Some(Json::Arr(_)) | Some(Json::Null) | None => {}
                        Some(_) => return Err(DbError::UnsupportedPipeline(format!("$unwind field {} is not an array", path))),
                    }
                }
                docs = expanded;
            }
            Stage::Lookup { from, local_field, foreign_field, as_field } => {
                let foreign = lookup(from).ok_or_else(|| DbError::UnsupportedPipeline(format!("$lookup collection {} does not exist or no resolver was provided", from)))?;
                let empty_filter = Filter::And(Vec::new());
                let foreign_docs: Vec<Json> = rows(foreign, &empty_filter).map(|row| foreign.row_json(row)).collect();
                for doc in &mut docs {
                    let local = json_get_path(doc, local_field);
                    let matches = foreign_docs.iter().filter(|foreign_doc| {
                        let candidate = json_get_path(foreign_doc, foreign_field);
                        lookup_values_match(local, candidate)
                    }).cloned().collect();
                    json_set_path(doc, as_field, Json::Arr(matches));
                }
            }
            Stage::Group(spec) => docs = group_documents(docs, spec),
            Stage::Sort { field, desc } => {
                docs.sort_by(|a, b| {
                    let order = cmp_json(json_get_path(a, field), json_get_path(b, field));
                    if *desc { order.reverse() } else { order }
                });
            }
            Stage::Limit(n) => docs.truncate(*n),
            Stage::Project(fields) => {
                docs = docs.into_iter().map(|doc| {
                    let mut projected = Json::Obj(Vec::new());
                    for (out_name, source) in fields {
                        if let Some(value) = json_get_path(&doc, source) {
                            json_set_path(&mut projected, out_name, value.clone());
                        }
                    }
                    projected
                }).collect();
            }
        }
    }
    Ok(docs)
}

fn json_get_path<'a>(value: &'a Json, path: &str) -> Option<&'a Json> {
    let mut current = value;
    for part in path.split('.') {
        current = current.get(part)?;
    }
    Some(current)
}

fn json_set_path(value: &mut Json, path: &str, replacement: Json) {
    let (head, tail) = match path.split_once('.') {
        Some((head, tail)) => (head, Some(tail)),
        None => (path, None),
    };
    if !matches!(value, Json::Obj(_)) {
        *value = Json::Obj(Vec::new());
    }
    let object = match value {
        Json::Obj(fields) => fields,
        _ => return,
    };
    let index = object.iter().position(|(key, _)| key == head);
    if let Some(tail) = tail {
        let slot = match index {
            Some(i) => object.get_mut(i).map(|(_, child)| child),
            None => { object.push((head.to_string(), Json::Obj(Vec::new()))); object.last_mut().map(|(_, child)| child) }
        };
        if let Some(slot) = slot { json_set_path(slot, tail, replacement); }
    } else if let Some(i) = index {
        if let Some((_, slot)) = object.get_mut(i) { *slot = replacement; }
    } else {
        object.push((head.to_string(), replacement));
    }
}

fn json_remove_path(value: &mut Json, path: &str) {
    let (head, tail) = match path.split_once('.') {
        Some((head, tail)) => (head, Some(tail)),
        None => (path, None),
    };
    if let Json::Obj(fields) = value {
        if let Some(index) = fields.iter().position(|(key, _)| key == head) {
            if let Some(tail) = tail {
                if let Some((_, child)) = fields.get_mut(index) { json_remove_path(child, tail); }
            } else {
                fields.remove(index);
            }
        }
    }
}

fn lookup_values_match(local: Option<&Json>, foreign: Option<&Json>) -> bool {
    let Some(foreign) = foreign else {
        return match local {
            None | Some(Json::Null) => true,
            Some(Json::Arr(items)) => items.iter().any(|item| matches!(item, Json::Null)),
            _ => false,
        };
    };
    let foreign_values: Vec<&Json> = match foreign {
        Json::Arr(items) => items.iter().collect(),
        value => vec![value],
    };
    match local {
        None | Some(Json::Null) => foreign_values.iter().any(|value| matches!(**value, Json::Null)),
        Some(Json::Arr(items)) => items.iter().any(|left| foreign_values.iter().any(|right| json_equal(left, right))),
        Some(left) => foreign_values.iter().any(|right| json_equal(left, right)),
    }
}

fn json_equal(left: &Json, right: &Json) -> bool {
    match (left, right) {
        (Json::Int(a), Json::Float(b)) | (Json::Float(b), Json::Int(a)) => (*a as f64) == *b,
        _ => left == right,
    }
}

fn json_filter_matches(doc: &Json, filter: &Filter) -> bool {
    match filter {
        Filter::And(parts) => parts.iter().all(|part| json_filter_matches(doc, part)),
        Filter::Or(parts) => parts.iter().any(|part| json_filter_matches(doc, part)),
        Filter::Field(cond) => {
            let value = json_get_path(doc, &cond.field);
            cond.preds.iter().all(|pred| json_field_predicate(value, pred))
        }
    }
}

fn json_field_predicate(value: Option<&Json>, pred: &Pred) -> bool {
    match pred {
        Pred::Exists(wanted) => value.map(|v| !matches!(v, Json::Null)).unwrap_or(false) == *wanted,
        Pred::ElemMatch(filter) => match value {
            Some(Json::Arr(items)) => items.iter().any(|item| match item {
                Json::Obj(_) => json_filter_matches(item, filter),
                _ => filter_matches_scalar(filter, item),
            }),
            _ => false,
        },
        Pred::Size(n) => matches!(value, Some(Json::Arr(items)) if items.len() as i64 == *n),
        Pred::All(wanted) => matches!(value, Some(Json::Arr(items)) if wanted.iter().all(|w| items.iter().any(|v| val_eq(v, w)))),
        Pred::Ne(wanted) => match value {
            Some(Json::Arr(items)) => !items.iter().any(|item| val_eq(item, wanted)),
            Some(value) => !val_eq(value, wanted),
            None => true,
        },
        Pred::Eq(wanted) => match value {
            Some(Json::Arr(items)) => items.iter().any(|item| val_eq(item, wanted)),
            Some(value) => val_eq(value, wanted),
            None => false,
        },
        Pred::In(wanted) => match value {
            Some(Json::Arr(items)) => items.iter().any(|item| wanted.iter().any(|w| val_eq(item, w))),
            Some(value) => wanted.iter().any(|w| val_eq(value, w)),
            None => false,
        },
        Pred::Cmp(op, wanted) => match value {
            Some(Json::Arr(items)) => items.iter().any(|item| json_cmp_pred(item, *op, wanted)),
            Some(value) => json_cmp_pred(value, *op, wanted),
            None => false,
        },
    }
}

fn json_cmp_pred(value: &Json, op: CmpOp, wanted: &Val) -> bool {
    match (value.as_f64(), wanted.as_f64()) {
        (Some(left), Some(right)) => match op {
            CmpOp::Eq => left == right,
            CmpOp::Gt => left > right,
            CmpOp::Gte => left >= right,
            CmpOp::Lt => left < right,
            CmpOp::Lte => left <= right,
        },
        _ => false,
    }
}

fn group_documents(docs: Vec<Json>, spec: &GroupSpec) -> Vec<Json> {
    let mut groups: Vec<(Json, Vec<Json>)> = Vec::new();
    for doc in docs {
        let key = json_get_path(&doc, &spec.by).cloned().unwrap_or(Json::Null);
        if let Some((_, rows)) = groups.iter_mut().find(|(known, _)| json_equal(known, &key)) {
            rows.push(doc);
        } else {
            groups.push((key, vec![doc]));
        }
    }
    groups.into_iter().map(|(key, rows)| {
        let mut output = Json::Obj(vec![("_id".to_string(), key)]);
        for (name, acc) in &spec.accs {
            let value = match acc {
                Acc::Count => Json::Int(rows.len() as i64),
                Acc::Sum(path) => Json::Float(rows.iter().filter_map(|row| json_get_path(row, path).and_then(Json::as_f64)).sum()),
                Acc::Avg(path) => {
                    let nums: Vec<f64> = rows.iter().filter_map(|row| json_get_path(row, path).and_then(Json::as_f64)).collect();
                    let sum: f64 = nums.iter().sum();
                    Json::Float(if nums.is_empty() { 0.0 } else { sum / nums.len() as f64 })
                }
                Acc::Min(path) => Json::Float(rows.iter().filter_map(|row| json_get_path(row, path).and_then(Json::as_f64)).reduce(f64::min).unwrap_or(f64::INFINITY)),
                Acc::Max(path) => Json::Float(rows.iter().filter_map(|row| json_get_path(row, path).and_then(Json::as_f64)).reduce(f64::max).unwrap_or(f64::NEG_INFINITY)),
            };
            if let Json::Obj(fields) = &mut output { fields.push((name.clone(), value)); }
        }
        output
    }).collect()
}

fn cmp_json(a: Option<&Json>, b: Option<&Json>) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    match (a, b) {
        (Some(Json::Int(x)), Some(Json::Int(y))) => x.cmp(y),
        (Some(Json::Float(x)), Some(Json::Float(y))) => x.partial_cmp(y).unwrap_or(Ordering::Equal),
        (Some(Json::Str(x)), Some(Json::Str(y))) => x.cmp(y),
        (Some(_), Some(_)) => Ordering::Equal,
        (Some(_), None) => Ordering::Greater,
        (None, Some(_)) => Ordering::Less,
        (None, None) => Ordering::Equal,
    }
}

/// `$group` over the mask scan (SPEC §5.4): one pass over matched **rows**,
/// never documents. The group key is read as a dict *id* (O(1)); accumulators
/// read their columns directly.
fn group(coll: &Collection, spec: &GroupSpec, filter: &Filter) -> Result<Vec<Json>, DbError> {
    let dict = match coll.col(&spec.by) {
        Some(Col::Dict { dict, .. }) => dict.clone(),
        Some(_) => {
            return Err(DbError::UnsupportedPipeline(
                "$group._id must be a string field in v1".into(),
            ))
        }
        None => return Err(DbError::UnsupportedPipeline(format!("unknown field {}", spec.by))),
    };
    let acc_cols: Vec<Option<&Col>> =
        spec.accs.iter().map(|(_, acc)| match acc {
            Acc::Count => None,
            Acc::Sum(f) | Acc::Avg(f) | Acc::Min(f) | Acc::Max(f) => coll.col(f),
        }).collect();

    let g = dict.len() + 1;
    let mut counts = vec![0u64; g];
    let mut sums = vec![vec![0.0f64; g]; spec.accs.len()];
    let mut mins = vec![vec![f64::INFINITY; g]; spec.accs.len()];
    let mut maxs = vec![vec![f64::NEG_INFINITY; g]; spec.accs.len()];
    let by = match coll.col(&spec.by) {
        Some(Col::Dict { ids, .. }) => ids,
        _ => unreachable!("checked above"),
    };

    for row in rows(coll, filter) {
        let key = by.get(row).map(|id| *id as usize).unwrap_or(dict.len());
        counts[key] += 1;
        for (i, (_, acc)) in spec.accs.iter().enumerate() {
            if matches!(acc, Acc::Count) {
                continue;
            }
            let Some(Some(x)) = acc_cols.get(i).and_then(|c| c.map(|c| num_at(c, row))) else {
                continue;
            };
            match acc {
                Acc::Avg(_) | Acc::Sum(_) => sums[i][key] += x,
                Acc::Min(_) if x < mins[i][key] => mins[i][key] = x,
                Acc::Max(_) if x > maxs[i][key] => maxs[i][key] = x,
                _ => {}
            }
        }
    }

    let mut out = Vec::new();
    for key in 0..g {
        if counts[key] == 0 {
            continue;
        }
        let id = if key == dict.len() { Json::Null } else { Json::Str(dict[key].clone()) };
        let mut kv = vec![("_id".to_string(), id)];
        for (i, (name, acc)) in spec.accs.iter().enumerate() {
            let v = match acc {
                Acc::Count => Json::Int(counts[key] as i64),
                Acc::Sum(_) => Json::Float(sums[i][key]),
                Acc::Avg(_) => Json::Float(sums[i][key] / counts[key] as f64),
                Acc::Min(_) => Json::Float(mins[i][key]),
                Acc::Max(_) => Json::Float(maxs[i][key]),
            };
            kv.push((name.clone(), v));
        }
        out.push(Json::Obj(kv));
    }
    Ok(out)
}

/// Read a numeric column at `row` as f64; `None` when null.
fn num_at(col: &Col, row: usize) -> Option<f64> {
    if col.is_null(row) {
        return None;
    }
    match col {
        Col::Int { v, .. } => v.get(row).map(|x| *x as f64),
        Col::Float { v, .. } => v.get(row).copied(),
        Col::Bool { bits, .. } => Some(u64::from(get_bit(bits, row)) as f64),
        // Not a number, and neither is a string: accumulators and sorts treat
        // an array cell the same way they treat a non-numeric scalar.
        Col::Dict { .. } | Col::Arr { .. } | Col::ObjArr { .. } => None,
    }
}



#[cfg(test)]
mod tests {
    use super::*;
    use crate::columns::Collection;
    use crate::json;

    fn build(n: usize) -> Collection {
        let mut c = Collection::new("t");
        for i in 0..n {
            let city = ["Pune", "Delhi", "Mumbai"][i % 3];
            let doc = json::parse(format!(r#"{{"_id":{},"city":"{}","n":{}}}"#, i, city, i).as_bytes())
                .expect("json");
            let row = c.insert_row(&doc).expect("row");
            c.pk.insert(crate::columns::id_hash(doc.get("_id").unwrap_or(&Json::Null)), row as u32);
            c.live += 1;
        }
        c
    }

    /// Find streams chunk by chunk; results must equal per-row truth.
    /// The short final chunk is where naively-word-aligned scans break: `n`
    /// is not a multiple of 64, so the last word is partial.
    #[test]
    fn short_final_chunk_is_exact() {
        let c = build(2500);
        let base = 2048;
        let n = 2500 - base;
        assert!(n % 64 != 0, "test must exercise a partial word");
        let live = super::live_mask(&c, base, n);
        assert_eq!(live.popcount() as usize, n, "live mask must cover exactly n rows");
        let f = compile_filter(&json::parse(br#"{"city":"Pune"}"#).unwrap()).expect("compile");
        let m = super::eval(&c, &f, &live, base, n);
        assert_eq!(m.popcount() as usize, n.div_ceil(3), "predicate count in final chunk");
        for r in 0..n {
            let id = base + r;
            let want = id % 3 == 0;
            assert_eq!(m.bit(r), want, "row {} (chunk bit {})", id, r);
        }
    }

    #[test]
    fn object_array_exists_and_size_use_parent_offsets() {
        let mut c = Collection::new("t");
        for bytes in [
            br#"{"_id":1,"items":[{"x":1},{"x":2}]}"#.as_slice(),
            br#"{"_id":2,"items":[]}"#.as_slice(),
            br#"{"_id":3,"items":null}"#.as_slice(),
        ] {
            c.insert_row(&json::parse(bytes).expect("parse")).expect("insert");
        }
        let size_two = compile_filter(&json::parse(br#"{"items":{"$size":2}}"#).expect("parse"))
            .expect("compile");
        let ids: Vec<i64> = find_all(&c, &size_two).iter().filter_map(|d| d.get("_id").and_then(Json::as_i64)).collect();
        assert_eq!(ids, vec![1]);
        let exists = compile_filter(&json::parse(br#"{"items":{"$exists":true}}"#).expect("parse"))
            .expect("compile");
        let ids: Vec<i64> = find_all(&c, &exists).iter().filter_map(|d| d.get("_id").and_then(Json::as_i64)).collect();
        assert_eq!(ids, vec![1, 2]);
    }

    #[test]
    fn full_window_reuse_is_position_independent() {
        let c = build(2500);
        let f = compile_filter(&json::parse(br#"{"city":"Pune"}"#).unwrap()).expect("compile");
        let got: Vec<i64> = find_all(&c, &f)
            .iter()
            .filter_map(|d| d.get("_id").and_then(Json::as_i64))
            .collect();
        let want: Vec<i64> = (0..2500).filter(|i| i % 3 == 0).map(|i| i as i64).collect();
        if got != want {
            let first_bad = got
                .iter()
                .zip(&want)
                .position(|(a, b)| a != b)
                .unwrap_or(got.len().min(want.len()));
            panic!(
                "counts {} vs {}; first mismatch at index {}: got {:?} want {:?}",
                got.len(),
                want.len(),
                first_bad,
                &got[first_bad.saturating_sub(3)..(first_bad + 4).min(got.len())],
                &want[first_bad.saturating_sub(3)..(first_bad + 4).min(want.len())],
            );
        }
    }
}
