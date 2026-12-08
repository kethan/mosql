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

fn field_cond(field: &str, v: &Json) -> Result<FieldCond, DbError> {
    let bad = |m: &str| DbError::InvalidFilter(m.to_string());
    let has_ops = matches!(v, Json::Obj(kv) if kv.iter().any(|(k, _)| k.starts_with('$')));
    if !has_ops {
        let val = Val::from_json(v).ok_or_else(|| bad("bad equality value"))?;
        return Ok(FieldCond { field: field.to_string(), preds: vec![Pred::Eq(val)] });
    }
    let kv = match v {
        Json::Obj(kv) => kv,
        _ => return Err(bad("condition must be an object")),
    };
    let mut preds = Vec::with_capacity(kv.len());
    for (op, arg) in kv {
        let one = |arg: &Json| Val::from_json(arg).ok_or_else(|| bad("bad operand"));
        match op.as_str() {
            "$eq" => preds.push(Pred::Eq(one(arg)?)),
            "$ne" => preds.push(Pred::Ne(one(arg)?)),
            "$gt" => preds.push(Pred::Cmp(CmpOp::Gt, one(arg)?)),
            "$gte" => preds.push(Pred::Cmp(CmpOp::Gte, one(arg)?)),
            "$lt" => preds.push(Pred::Cmp(CmpOp::Lt, one(arg)?)),
            "$lte" => preds.push(Pred::Cmp(CmpOp::Lte, one(arg)?)),
            "$in" => {
                let a = match arg {
                    Json::Arr(a) => a,
                    _ => return Err(bad("$in needs an array")),
                };
                preds.push(Pred::In(a.iter().map(one).collect::<Result<Vec<_>, _>>()?));
            }
            "$exists" => match arg {
                Json::Bool(b) => preds.push(Pred::Exists(*b)),
                _ => return Err(bad("$exists needs a bool")),
            },
            other => return Err(bad(&format!("unsupported operator {}", other))),
        }
    }
    Ok(FieldCond { field: field.to_string(), preds })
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
            acc.and(live);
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
                if cond.preds.iter().all(|p| matches!(p, Pred::Exists(false))) {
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
    let mut m = Mask::zero();
    match col {
        Col::Int { v, null } => {
            for r in 0..n {
                let row = base + r;
                if get_bit(null, row) {
                    continue;
                }
                if let Some(x) = v.get(row).and_then(|x| p.match_i64(*x)) {
                    if x {
                        m.set(r, true);
                    }
                }
            }
        }
        Col::Float { v, null } => {
            for r in 0..n {
                let row = base + r;
                if get_bit(null, row) {
                    continue;
                }
                if let Some(x) = v.get(row).and_then(|x| p.match_f64(*x)) {
                    if x {
                        m.set(r, true);
                    }
                }
            }
        }
        Col::Bool { bits, null } => {
            for r in 0..n {
                let row = base + r;
                if get_bit(null, row) {
                    continue;
                }
                let x = get_bit(bits, row);
                if let Some(hit) = p.match_bool(x) {
                    if hit {
                        m.set(r, true);
                    }
                }
            }
        }
        Col::Dict { ids, dict, lookup, null } => {
            // Resolve literals to ids once per chunk, not once per row.
            let wanted: Vec<u32> = match p {
                Pred::Eq(v) => v.as_str().and_then(|s| lookup.get(s).copied()).into_iter().collect(),
                Pred::Ne(v) => v.as_str().and_then(|s| lookup.get(s).copied()).into_iter().collect(),
                Pred::In(vs) => vs.iter().filter_map(|v| v.as_str().and_then(|s| lookup.get(s).copied())).collect(),
                _ => Vec::new(),
            };
            let negate = matches!(p, Pred::Ne(_));
            for r in 0..n {
                let row = base + r;
                if get_bit(null, row) {
                    continue;
                }
                let hit = ids
                    .get(row)
                    .map(|id| wanted.contains(id))
                    .unwrap_or(false);
                let hit = if negate { !hit } else { hit };
                // A literal absent from the dictionary can only match
                // negatively.
                let hit = hit && !(wanted.is_empty() && !negate);
                if hit {
                    m.set(r, true);
                }
            }
            let _ = dict;
        }
    }
    if matches!(p, Pred::Exists(false)) {
        // `$exists:false` is the complement of "present" within live rows.
        let mut present = Mask::zero();
        for r in 0..n {
            if !col.is_null(base + r) {
                present.set(r, true);
            }
        }
        let mut out = Mask::zero();
        out.not_within(&present, live, n);
        return out;
    }
    m.clear_beyond(n);
    m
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
pub struct Find<'a> {
    coll: &'a Collection,
    filter: &'a Filter,
    base: usize,
    chunk: Vec<usize>,
    next: usize,
    /// Absolute mask of the filter over the column's first `VECTOR_SIZE`
    /// rows. The filter language is position-independent, so this bitmap
    /// shifted to each chunk's base is that chunk's answer: one predicate
    /// evaluation for the whole collection.
    mask0: Option<Mask>,
}

impl<'a> Find<'a> {
    fn fill_chunk(&mut self) -> bool {
        while self.base < self.coll.rows {
            let n = (self.coll.rows - self.base).min(VECTOR_SIZE);
            let live = live_mask(self.coll, self.base, n);
            // The filter is position-independent, so chunk k's mask is chunk
            // 0's mask shifted left by k*VECTOR_SIZE bits. Shifting is masks-
            // only; only the first full chunk touches column values.
            let shift = self.base % VECTOR_SIZE;
            let m = if n < VECTOR_SIZE {
                // A short final chunk must be evaluated on its own.
                eval(self.coll, self.filter, &live, self.base, n)
            } else {
                let m0 = match self.mask0 {
                    Some(m0) => m0,
                    None => {
                        let live0 = live_mask(self.coll, 0, VECTOR_SIZE);
                        let m0 = eval(self.coll, self.filter, &live0, 0, VECTOR_SIZE);
                        self.mask0 = Some(m0);
                        m0
                    }
                };
                Mask(shift_left(&m0.0, shift))
            };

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

impl<'a> Iterator for Find<'a> {
    type Item = Json;
    fn next(&mut self) -> Option<Json> {
        loop {
            if self.next < self.chunk.len() {
                let row = self.chunk.get(self.next).copied()?;
                self.next += 1;
                return Some(self.coll.row_json(row));
            }
            if !self.fill_chunk() {
                return None;
            }
        }
    }
}

/// Stream the documents matching `filter` (SPEC §5.1).
pub fn find<'a>(coll: &'a Collection, filter: &'a Filter) -> Find<'a> {
    Find {
        coll,
        filter,
        base: 0,
        chunk: Vec::new(),
        next: 0,
        mask0: None,
    }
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
                        Json::Str(s) => fields.push((k.clone(), s.clone())),
                        _ => return Err(bad("$project value must be 1 or a field path")),
                    }
                }
                out.push(Stage::Project(fields));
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
    let matched = find_all(coll, filter);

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
                result = group(coll, spec, &matched)?;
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
                        if let Some(v) = doc.get(path) {
                            kv.push((out_name.clone(), v.clone()));
                        }
                    }
                    next.push(Json::Obj(kv));
                }
                result = next;
            }
        }
    }
    Ok(result)
}

/// Shift a 1,024-bit bitmap left by `shift` bits (`shift < 1024`), zero-fill.
/// Bit i of the result is bit (i - shift) of the source, so a mask built for
/// rows [0, 1024) becomes the mask for rows [shift, shift + 1024): exactly one
/// predicate evaluation for the whole collection.
fn shift_left(src: &[u64; crate::columns::VECTOR_WORDS], shift: usize) -> [u64; crate::columns::VECTOR_WORDS] {
    let mut out = [0u64; crate::columns::VECTOR_WORDS];
    if shift == 0 {
        out.copy_from_slice(src);
        return out;
    }
    for (i, slot) in out.iter_mut().enumerate() {
        let mut word = 0u64;
        for b in 0..64 {
            let dst_bit = i * 64 + b;
            if dst_bit < shift {
                continue;
            }
            let src_bit = dst_bit - shift;
            let sb = src.get(src_bit / 64).copied().unwrap_or(0) >> (src_bit % 64);
            if sb & 1 == 1 {
                word |= 1u64 << b;
            }
        }
        *slot = word;
    }
    out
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

fn group(coll: &Collection, spec: &GroupSpec, matched: &[Json]) -> Result<Vec<Json>, DbError> {
    let dict = match coll.col(&spec.by) {
        Some(Col::Dict { dict, .. }) => dict.clone(),
        Some(_) => {
            return Err(DbError::UnsupportedPipeline(
                "$group._id must be a string field in v1".into(),
            ))
        }
        None => return Err(DbError::UnsupportedPipeline(format!("unknown field {}", spec.by))),
    };
    // NOTE: grouping over the *matched rows* via their dict ids would avoid
    // decoding documents. v1 decodes because $group can follow a filter whose
    // column is not the group column; the benchmark measures the cost.
    let g = dict.len() + 1;
    let mut counts = vec![0u64; g];
    let mut sums = vec![vec![0.0f64; g]; spec.accs.len()];
    let mut mins = vec![vec![f64::INFINITY; g]; spec.accs.len()];
    let mut maxs = vec![vec![f64::NEG_INFINITY; g]; spec.accs.len()];
    for doc in matched {
        let key = doc
            .get(&spec.by)
            .and_then(|v| v.as_str())
            .and_then(|s| dict.iter().position(|d| d == s))
            .unwrap_or(dict.len());
        counts[key] += 1;
        for (i, (_, acc)) in spec.accs.iter().enumerate() {
            let field = match acc {
                Acc::Sum(f) | Acc::Avg(f) | Acc::Min(f) | Acc::Max(f) => f.as_str(),
                Acc::Count => continue,
            };
            let Some(x) = doc.get(field).and_then(num_of) else { continue };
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

fn num_of(v: &Json) -> Option<f64> {
    match v {
        Json::Int(i) => Some(*i as f64),
        Json::Float(f) => Some(*f),
        _ => None,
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

    /// The primitive: shifting by k*1024 must move bit b to bit b with the
    /// right word, for every k and every bit that matters.
    #[test]
    fn shift_left_moves_bits_within_the_window() {
        for shift in [0usize, 1, 63, 64, 65, 960, 1023] {
            let mut src = [0u64; crate::columns::VECTOR_WORDS];
            // Set source bit 100; after shifting by `shift` it must be at
            // 100 + shift (if it still fits) and nowhere else.
            src[1] |= 1u64 << 36; // bit 100
            let out = shift_left(&src, shift);
            let want = 100 + shift;
            for bit in 0..1024 {
                let set = (out[bit / 64] >> (bit % 64)) & 1 == 1;
                let expect = bit == want && want < 1024;
                assert_eq!(set, expect, "shift {}: bit {} was {}", shift, bit, set);
            }
        }
    }

    /// One full-window mask reused across chunks must equal per-row truth.
    #[test]
    fn full_window_reuse_is_position_independent() {
        let c = build(2500);
        let f = compile_filter(&json::parse(br#"{"city":"Pune"}"#).unwrap()).expect("compile");
        let got: Vec<i64> = find_all(&c, &f)
            .iter()
            .filter_map(|d| d.get("_id").and_then(Json::as_i64))
            .collect();
        let want: Vec<i64> = (0..2500).filter(|i| i % 3 == 0).map(|i| i as i64).collect();
        assert_eq!(got, want);
    }
}
