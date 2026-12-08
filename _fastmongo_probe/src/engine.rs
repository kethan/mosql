//! A deliberately narrow filter language, driven by 1024-bit masks:
//!   {"city": "Pune"}
//!   {"age": {"$gte": 30, "$lt": 40}}
//!   {"$and": [ {...}, {"city": {"$in": ["Pune", "Delhi"]}} ]}
//!   {"$or":  [ {...}, {...} ]}
//! Every chunk scan produces a mask that the executor ANDs with the live mask.

use crate::columns::{self, CmpOp, Col, Collection, Mask, VECTOR_SIZE};
use crate::json::Json;

pub struct Query {
    pub field: String,
    pub preds: Vec<Pred>,
}

pub enum Pred {
    Eq(JVal),
    Gt(JVal),
    Gte(JVal),
    Lt(JVal),
    Lte(JVal),
    In(Vec<JVal>),
    Exists(bool),
}

#[derive(Clone, Debug)]
pub enum JVal {
    I(i64),
    F(f64),
    S(String),
    B(bool),
}

impl JVal {
    pub fn from_json(j: &Json) -> Option<JVal> {
        match j {
            Json::Int(i) => Some(JVal::I(*i)),
            Json::Float(f) => Some(JVal::F(*f)),
            Json::Str(s) => Some(JVal::S(s.clone())),
            Json::Bool(b) => Some(JVal::B(*b)),
            _ => None,
        }
    }
    fn cmp_op(&self) -> CmpOp {
        match self {
            JVal::Gt(_) => CmpOp::Gt,
            _ => CmpOp::Eq,
        }
    }
}

#[derive(Clone, Debug)]
enum Node {
    And(Vec<Node>),
    Or(Vec<Node>),
    Field(Query),
}

#[derive(Clone, Debug)]
pub struct Filter(Node);

pub fn compile_filter(j: &Json) -> Result<Filter, String> {
    Ok(Filter(node_from_obj(j)?))
}

fn node_from_obj(j: &Json) -> Result<Node, String> {
    let kv = match j {
        Json::Obj(kv) => kv,
        _ => return Err("filter must be an object".into()),
    };
    let mut parts = Vec::new();
    for (k, v) in kv {
        if k == "$and" || k == "$or" {
            let arr = match v {
                Json::Arr(a) => a,
                _ => return Err(format!("{} needs an array", k)),
            };
            let mut subs = Vec::with_capacity(arr.len());
            for x in arr {
                subs.push(node_from_obj(x)?);
            }
            parts.push(if k == "$and" { Node::And(subs) } else { Node::Or(subs) });
        } else if k.starts_with('$') {
            return Err(format!("unsupported operator {}", k));
        } else {
            parts.push(Node::Field(field_from(k, v)?));
        }
    }
    Ok(Node::And(parts))
}

fn field_from(field: &str, v: &Json) -> Result<Query, String> {
    let mut preds = Vec::new();
    match v {
        Json::Obj(kv) if kv.iter().any(|(k, _)| k.starts_with('$')) => {
            for (op, arg) in kv {
                match op.as_str() {
                    "$eq" => preds.push(Pred::Eq(JVal::from_json(arg).ok_or("$eq arg")?)),
                    "$gt" => preds.push(Pred::Gt(JVal::from_json(arg).ok_or("$gt arg")?)),
                    "$gte" => preds.push(Pred::Gte(JVal::from_json(arg).ok_or("$gte arg")?)),
                    "$lt" => preds.push(Pred::Lt(JVal::from_json(arg).ok_or("$lt arg")?)),
                    "$lte" => preds.push(Pred::Lte(JVal::from_json(arg).ok_or("$lte arg")?)),
                    "$in" => {
                        let a = match arg {
                            Json::Arr(a) => a,
                            _ => return Err("$in needs an array".into()),
                        };
                        let mut vals = Vec::with_capacity(a.len());
                        for x in a {
                            vals.push(JVal::from_json(x).ok_or("$in element")?);
                        }
                        preds.push(Pred::In(vals));
                    }
                    "$exists" => match arg {
                        Json::Bool(b) => preds.push(Pred::Exists(*b)),
                        _ => return Err("$exists needs a bool".into()),
                    },
                    _ => return Err(format!("unsupported operator {}", op)),
                }
            }
        }
        other => preds.push(Pred::Eq(JVal::from_json(other).ok_or("bad equality value")?)),
    }
    Ok(Query { field: field.to_string(), preds })
}

fn dict_id(c: &Col, v: &JVal) -> Option<u32> {
    match (c, v) {
        (Col::Dict { dict, .. }, JVal::S(s)) => dict.iter().position(|d| d == s).map(|p| p as u32),
        _ => None,
    }
}

fn gt_mask(live: &Mask, node: &Node, c: &Col, base: usize, n: usize) -> Result<Mask, String> {
    let mut m = match node {
        Node::And(subs) => {
            if subs.is_empty() {
                *live
            } else {
                let mut acc = gt_mask(live, &subs[0], c, base, n)?;
                for s in &subs[1..] {
                    let x = gt_mask(live, s, c, base, n)?;
                    acc.and(&x);
                }
                acc
            }
        }
        Node::Or(subs) => {
            let mut acc = Mask::zero();
            for s in subs {
                let x = gt_mask(live, s, c, base, n)?;
                acc.or(&x);
            }
            acc
        }
        Node::Field(q) => match c {
            Col::Dict { ids, dict, null, .. } => {
                let mut acc = *live;
                let mut has_exists = false;
                for p in &q.preds {
                    let x = match p {
                        Pred::Eq(v) => match dict_id(c, v) {
                            Some(id) => columns::scan_dict_eq(ids, null, base, n, id),
                            None => Mask::zero(),
                        },
                        Pred::In(vs) => {
                            let ids_wanted: Vec<u32> =
                                vs.iter().filter_map(|v| dict_id(c, v)).collect();
                            let _ = dict;
                            columns::scan_dict_in(ids, null, base, n, &ids_wanted)
                        }
                        Pred::Exists(want) => {
                            has_exists = true;
                            let x = columns::scan_exists(null, base, n);
                            if *want {
                                x
                            } else {
                                let mut y = Mask::zero();
                                y.not_of(&x, n);
                                y
                            }
                        }
                        _ => Mask::zero(),
                    };
                    acc.and(&x);
                }
                let _ = has_exists;
                acc
            }
            Col::Int { v, null } => {
                let mut acc = *live;
                for p in &q.preds {
                    let x = match p {
                        Pred::Eq(JVal::I(b)) => columns::scan_i64_cmp(v, null, base, n, CmpOp::Eq, *b),
                        Pred::Gt(JVal::I(b)) => columns::scan_i64_cmp(v, null, base, n, CmpOp::Gt, *b),
                        Pred::Gte(JVal::I(b)) => columns::scan_i64_cmp(v, null, base, n, CmpOp::Gte, *b),
                        Pred::Lt(JVal::I(b)) => columns::scan_i64_cmp(v, null, base, n, CmpOp::Lt, *b),
                        Pred::Lte(JVal::I(b)) => columns::scan_i64_cmp(v, null, base, n, CmpOp::Lte, *b),
                        Pred::In(vs) => {
                            let mut acc2 = Mask::zero();
                            for x in vs {
                                if let JVal::I(b) = x {
                                    let mm = columns::scan_i64_cmp(v, null, base, n, CmpOp::Eq, *b);
                                    acc2.or(&mm);
                                }
                            }
                            acc2
                        }
                        Pred::Exists(want) => {
                            let x = columns::scan_exists(null, base, n);
                            if *want {
                                x
                            } else {
                                let mut y = Mask::zero();
                                y.not_of(&x, n);
                                y
                            }
                        }
                        _ => Mask::zero(),
                    };
                    acc.and(&x);
                }
                acc
            }
            Col::Float { v, null } => {
                let mut acc = *live;
                for p in &q.preds {
                    let x = match p {
                        Pred::Eq(b) => columns::scan_f64_cmp(v, null, base, n, CmpOp::Eq, num(b)),
                        Pred::Gt(b) => columns::scan_f64_cmp(v, null, base, n, CmpOp::Gt, num(b)),
                        Pred::Gte(b) => columns::scan_f64_cmp(v, null, base, n, CmpOp::Gte, num(b)),
                        Pred::Lt(b) => columns::scan_f64_cmp(v, null, base, n, CmpOp::Lt, num(b)),
                        Pred::Lte(b) => columns::scan_f64_cmp(v, null, base, n, CmpOp::Lte, num(b)),
                        _ => Mask::zero(),
                    };
                    acc.and(&x);
                }
                acc
            }
            Col::Bool { bits, null } => {
                let mut acc = *live;
                for p in &q.preds {
                    let x = match p {
                        Pred::Eq(JVal::B(b)) => columns::scan_bool(bits, null, base, n, *b),
                        _ => Mask::zero(),
                    };
                    acc.and(&x);
                }
                acc
            }
        },
    };
    m.clear_beyond(n);
    Ok(m)
}

fn num(v: &JVal) -> f64 {
    match v {
        JVal::I(i) => *i as f64,
        JVal::F(f) => *f,
        _ => f64::NAN,
    }
}

// ---------------------------------------------------------------------------
// find: chunked mask evaluation + projection to NDJSON
// ---------------------------------------------------------------------------

pub fn find(c: &Collection, f: &Filter) -> Vec<Json> {
    matched_rows(c, &f.0).iter().map(|r| c.row_json(*r)).collect()
}

#[inline]
fn mask_rows(m: &Mask, n: usize) -> Vec<usize> {
    let mut out = Vec::with_capacity(m.popcount() as usize);
    for w in 0..(n + 63) / 64 {
        let mut bits = m.0[w];
        while bits != 0 {
            let b = bits.trailing_zeros() as usize;
            let r = w * 64 + b;
            if r < n {
                out.push(r);
            }
            bits &= bits - 1;
        }
    }
    out
}

fn eval(c: &Collection, node: &Node, live: &Mask, base: usize, n: usize) -> Mask {
    match node {
        Node::And(subs) => {
            if subs.is_empty() {
                return *live;
            }
            let mut acc = eval(c, &subs[0], live, base, n);
            for s in &subs[1..] {
                if acc.popcount() == 0 {
                    break;
                }
                let x = eval(c, s, live, base, n);
                acc.and(&x);
            }
            acc
        }
        Node::Or(subs) => {
            let mut acc = Mask::zero();
            for s in subs {
                let x = eval(c, s, live, base, n);
                acc.or(&x);
            }
            acc.clear_beyond(n);
            acc
        }
        Node::Field(q) => match c.col(q.field.as_str()) {
            Some(col) => {
                let node = Node::Field(q.clone());
                gt_mask(live, &node, col, base, n).unwrap_or_else(|_| Mask::zero())
            }
            None => {
                if q.preds.iter().all(|p| matches!(p, Pred::Exists(false))) {
                    *live
                } else {
                    Mask::zero()
                }
            }
        },
    }
}

// ---------------------------------------------------------------------------
// aggregate: $match, $group, $sort, $limit, $project
// ---------------------------------------------------------------------------

pub enum GroupAcc {
    Sum(String),
    Avg(String),
    Min(String),
    Max(String),
    Count,
}

pub struct GroupSpec {
    pub by: String,
    pub accs: Vec<(String, GroupAcc)>,
}

pub enum Stage {
    Match(Filter),
    Group(GroupSpec),
    Sort { field: String, desc: bool },
    Limit(usize),
    Project(Vec<(String, String)>),
}

pub fn compile_pipeline(j: &Json) -> Result<Vec<Stage>, String> {
    let arr = match j {
        Json::Arr(a) => a,
        _ => return Err("pipeline must be an array".into()),
    };
    let mut out = Vec::new();
    for s in arr {
        let obj = match s {
            Json::Obj(kv) if kv.len() == 1 => &kv[0],
            _ => return Err("each stage is a one-key object".into()),
        };
        match obj.0.as_str() {
            "$match" => out.push(Stage::Match(compile_filter(&obj.1)?)),
            "$group" => {
                let spec = match &obj.1 {
                    Json::Obj(kv) => kv,
                    _ => return Err("$group needs an object".into()),
                };
                let mut by = String::new();
                let mut accs = Vec::new();
                for (k, v) in spec {
                    if k == "_id" {
                        by = match v {
                            Json::Str(s) => s.trim_start_matches('$').to_string(),
                            _ => return Err("$group._id must be a field string".into()),
                        };
                    } else {
                        let inner = match v {
                            Json::Obj(kv) if kv.len() == 1 => &kv[0],
                            _ => return Err("accumulator must be {op: arg}".into()),
                        };
                        let arg = match &inner.1 {
                            Json::Str(s) => s.trim_start_matches('$').to_string(),
                            Json::Int(1) => String::new(),
                            _ => return Err("accumulator arg".into()),
                        };
                        let acc = match inner.0.as_str() {
                            "$sum" if arg.is_empty() => GroupAcc::Count,
                            "$sum" => GroupAcc::Sum(arg),
                            "$avg" => GroupAcc::Avg(arg),
                            "$min" => GroupAcc::Min(arg),
                            "$max" => GroupAcc::Max(arg),
                            other => return Err(format!("unsupported accumulator {}", other)),
                        };
                        accs.push((k.clone(), acc));
                    }
                }
                out.push(Stage::Group(GroupSpec { by, accs }));
            }
            "$sort" => {
                let kv = match &obj.1 {
                    Json::Obj(kv) if kv.len() == 1 => kv,
                    _ => return Err("$sort needs one field".into()),
                };
                let desc = match &kv[0].1 {
                    Json::Int(-1) => true,
                    Json::Int(1) => false,
                    _ => return Err("$sort direction must be 1 or -1".into()),
                };
                out.push(Stage::Sort { field: kv[0].0.clone(), desc });
            }
            "$limit" => match &obj.1 {
                Json::Int(n) if *n >= 0 => out.push(Stage::Limit(*n as usize)),
                _ => return Err("$limit needs a non-negative int".into()),
            },
            "$project" => {
                let mut fields = Vec::new();
                match &obj.1 {
                    Json::Obj(kv) => {
                        for (k, v) in kv {
                            match v {
                                Json::Int(1) => fields.push((k.clone(), k.clone())),
                                Json::Str(s) => fields.push((k.clone(), s.clone())),
                                _ => return Err("$project value must be 1 or a field path".into()),
                            }
                        }
                    }
                    _ => return Err("$project needs an object".into()),
                }
                out.push(Stage::Project(fields));
            }
            other => return Err(format!("unsupported stage {}", other)),
        }
    }
    Ok(out)
}

pub fn aggregate(c: &Collection, stages: &[Stage]) -> Result<Vec<Json>, String> {
    // Rows are carried as row ids (scans) or grouped results, never as decoded
    // documents until the final stage. That is what keeps $match+$group+$sort
    // allocation-free on the 5M-doc path.
    enum Set {
        Rows(Vec<usize>),
        Groups(Vec<Json>),
    }
    let mut set = Set::Rows(Vec::new());
    let mut scanned = false;
    // Leading $match compiles straight to a mask walk.
    let mut start_stage = 0usize;
    if let Some(Stage::Match(f)) = stages.first() {
        set = Set::Rows(matched_rows(c, &f.0));
        scanned = true;
        start_stage = 1;
    }
    for st in &stages[start_stage..] {
        match st {
            Stage::Match(f) => {
                let node = &f.0;
                let mut keep: Vec<usize> = Vec::new();
                match &set {
                    Set::Rows(rows) => {
                        for r in rows {
                            if doc_matches(c, node, *r) {
                                keep.push(*r);
                            }
                        }
                        set = Set::Rows(keep);
                    }
                    Set::Groups(_) => return Err("$match after $group not supported in probe".into()),
                }
            }
            Stage::Group(spec) => {
                if !scanned {
                    set = Set::Rows(matched_rows(c, &Node::And(Vec::new())));
                    scanned = true;
                }
                match set {
                    Set::Rows(rows) => set = Set::Groups(group_rows(c, spec, &rows)?),
                    Set::Groups(_) => return Err("two $group stages not supported in probe".into()),
                }
            }
            Stage::Sort { field, desc } => {
                let fld = field.trim_start_matches('$').to_string();
                let d = *desc;
                match &mut set {
                    Set::Groups(groups) => groups.sort_by(|a, b| {
                        let ord = cmp_opt(a.get(&fld), b.get(&fld));
                        if d { ord.reverse() } else { ord }
                    }),
                    Set::Rows(_) => return Err("$sort before $group not supported in probe".into()),
                }
            }
            Stage::Limit(n) => match &mut set {
                Set::Groups(groups) => groups.truncate(*n),
                Set::Rows(rows) => rows.truncate(*n),
            },
            Stage::Project(fields) => {
                let docs = match &set {
                    Set::Groups(groups) => groups.clone(),
                    Set::Rows(rows) => rows.iter().map(|r| c.row_json(*r)).collect(),
                };
                let mut next = Vec::with_capacity(docs.len());
                for doc in docs {
                    let mut kv = Vec::new();
                    for (out_name, path) in fields {
                        if let Some(v) = doc.get(path) {
                            kv.push((out_name.clone(), v.clone()));
                        }
                    }
                    next.push(Json::Obj(kv));
                }
                set = Set::Groups(next);
            }
        }
    }
    Ok(match set {
        Set::Groups(g) => g,
        Set::Rows(rows) => rows.iter().map(|r| c.row_json(*r)).collect(),
    })
}

fn cmp_opt(a: Option<&Json>, b: Option<&Json>) -> std::cmp::Ordering {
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

/// Mask-driven scan that returns the matching row ids without building docs.
fn matched_rows(c: &Collection, node: &Node) -> Vec<usize> {
    let mut out = Vec::new();
    let mut base = 0usize;
    while base < c.rows {
        let n = (c.rows - base).min(VECTOR_SIZE);
        let mut live = Mask::all();
        live.clear_beyond(n);
        for w in 0..(n + 63) / 64 {
            let word = crate::columns::get_bit_word(&c.deleted, base / 64 + w, base % 64);
            live.0[w] &= !word;
        }
        let m = eval(c, node, &live, base, n);
        for r in mask_rows(&m, n) {
            out.push(base + r);
        }
        base += n;
    }
    out
}

fn dict_id_of(c: &Collection, field: &str, row: usize) -> Option<u32> {
    match c.col(field) {
        Some(Col::Dict { ids, null, .. }) => {
            if crate::columns::get_bit(null, row) {
                None
            } else {
                Some(ids[row])
            }
        }
        _ => None,
    }
}

fn val_f64(c: &Collection, field: &str, row: usize) -> Option<f64> {
    match c.col(field)? {
        Col::Int { v, null } if !crate::columns::get_bit(null, row) => Some(v[row] as f64),
        Col::Float { v, null } if !crate::columns::get_bit(null, row) => Some(v[row]),
        _ => None,
    }
}

/// Evaluate a compiled filter against one row (used post-scan and in $match
/// stages after $group is impossible). Kept simple: comparisons via columns.
fn doc_matches(c: &Collection, node: &Node, row: usize) -> bool {
    match node {
        Node::And(subs) => subs.iter().all(|s| doc_matches(c, s, row)),
        Node::Or(subs) => subs.iter().any(|s| doc_matches(c, s, row)),
        Node::Field(q) => {
            let col = match c.col(q.field.as_str()) {
                Some(col) => col,
                None => return q.preds.iter().all(|p| matches!(p, Pred::Exists(false))),
            };
            if col.is_null(row) {
                return q.preds.iter().all(|p| matches!(p, Pred::Exists(false)));
            }
            q.preds.iter().all(|p| match (p, col) {
                (Pred::Eq(JVal::I(b)), Col::Int { v, .. }) => v[row] == *b,
                (Pred::Gt(JVal::I(b)), Col::Int { v, .. }) => v[row] > *b,
                (Pred::Gte(JVal::I(b)), Col::Int { v, .. }) => v[row] >= *b,
                (Pred::Lt(JVal::I(b)), Col::Int { v, .. }) => v[row] < *b,
                (Pred::Lte(JVal::I(b)), Col::Int { v, .. }) => v[row] <= *b,
                (Pred::Eq(JVal::S(b)), Col::Dict { ids, dict, .. }) => {
                    dict.get(ids[row] as usize).map(|s| s == b).unwrap_or(false)
                }
                (Pred::In(vs), _) => vs.iter().any(|v| cmp_single(col, row, v)),
                (Pred::Exists(true), _) => true,
                (Pred::Exists(false), _) => false,
                _ => false,
            })
        }
    }
}

fn cmp_single(col: &Col, row: usize, v: &JVal) -> bool {
    match (v, col) {
        (JVal::I(b), Col::Int { v, .. }) => v[row] == *b,
        (JVal::S(b), Col::Dict { ids, dict, .. }) => {
            dict.get(ids[row] as usize).map(|s| s == b).unwrap_or(false)
        }
        _ => false,
    }
}

/// $group over an explicit row set: one pass, no documents built until the end.
fn group_rows(c: &Collection, spec: &GroupSpec, rows: &[usize]) -> Result<Vec<Json>, String> {
    let dict = match c.col(&spec.by) {
        Some(Col::Dict { dict, .. }) => dict.clone(),
        Some(_) => return Err("$group._id must be a String field in probe".into()),
        None => {
            if spec.by.is_empty() {
                Vec::new()
            } else {
                return Err(format!("$group: unknown field {}", spec.by));
            }
        }
    };
    let g = dict.len() + 1; // last slot = absent
    let mut counts = vec![0u64; g];
    let mut sums = vec![vec![0.0f64; g]; spec.accs.len()];
    for row in rows {
        let gk = dict_id_of(c, &spec.by, *row).map(|x| x as usize).unwrap_or(dict.len());
        counts[gk] += 1;
        for (i, (_, acc)) in spec.accs.iter().enumerate() {
            let field = match acc {
                GroupAcc::Sum(f) | GroupAcc::Avg(f) | GroupAcc::Min(f) | GroupAcc::Max(f) => f.as_str(),
                GroupAcc::Count => continue,
            };
            if let Some(x) = val_f64(c, field, *row) {
                sums[i][gk] += x;
            }
        }
    }
    let mut out = Vec::new();
    for gk in 0..g {
        if counts[gk] == 0 {
            continue;
        }
        let key = if gk == dict.len() {
            Json::Null
        } else {
            Json::Str(dict[gk].clone())
        };
        let mut kv = vec![("_id".to_string(), key)];
        for (i, (name, acc)) in spec.accs.iter().enumerate() {
            let v = match acc {
                GroupAcc::Count => Json::Int(counts[gk] as i64),
                GroupAcc::Sum(_) => Json::Float(sums[i][gk]),
                GroupAcc::Avg(_) => Json::Float(sums[i][gk] / counts[gk] as f64),
                GroupAcc::Min(_) | GroupAcc::Max(_) => Json::Float(sums[i][gk]),
            };
            kv.push((name.clone(), v));
        }
        out.push(Json::Obj(kv));
    }
    Ok(out)
}
