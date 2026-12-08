//! Schemaless columnar store with typed contiguous vectors, per-column null
//! bitmasks, a collection-wide tombstone mask and a flat `_id` hash index.
//!
//! Probe simplification: a field seen with two different types keeps the first
//! type and stores later mismatches as null (`type_conflicts` counts them).

use crate::json::Json;
use std::collections::HashMap;

pub const VECTOR_SIZE: usize = 1024;
pub const VECTOR_WORDS: usize = VECTOR_SIZE / 64; // 16 words == 1024 bits

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CmpOp {
    Eq,
    Gt,
    Gte,
    Lt,
    Lte,
}

/// 1024-bit selection mask. One chunk of rows at a time, so it stays in L1.
#[derive(Clone, Copy)]
pub struct Mask(pub [u64; VECTOR_WORDS]);

impl Mask {
    pub const fn zero() -> Mask {
        Mask([0u64; VECTOR_WORDS])
    }
    pub const fn all() -> Mask {
        Mask([u64::MAX; VECTOR_WORDS])
    }

    /// Zero every bit at or past `n` (n <= VECTOR_SIZE).
    #[inline]
    pub fn clear_beyond(&mut self, n: usize) {
        if n >= VECTOR_SIZE {
            return;
        }
        let words = n.div_ceil(64);
        let mut w = words;
        while w < VECTOR_WORDS {
            self.0[w] = 0;
            w += 1;
        }
        let rem = n % 64;
        if rem != 0 && words > 0 {
            self.0[words - 1] &= (1u64 << rem) - 1;
        }
    }

    #[inline]
    pub fn and(&mut self, o: &Mask) {
        let mut w = 0;
        while w < VECTOR_WORDS {
            self.0[w] &= o.0[w];
            w += 1;
        }
    }
    #[inline]
    pub fn or(&mut self, o: &Mask) {
        let mut w = 0;
        while w < VECTOR_WORDS {
            self.0[w] |= o.0[w];
            w += 1;
        }
    }
    #[inline]
    pub fn not_of(&mut self, o: &Mask, n: usize) {
        let mut w = 0;
        while w < VECTOR_WORDS {
            self.0[w] = !o.0[w];
            w += 1;
        }
        self.clear_beyond(n);
    }
    #[inline]
    pub fn bit(&self, i: usize) -> bool {
        (self.0[i >> 6] >> (i & 63)) & 1 == 1
    }
    #[inline]
    pub fn set(&mut self, i: usize, on: bool) {
        if on {
            self.0[i >> 6] |= 1u64 << (i & 63);
        } else {
            self.0[i >> 6] &= !(1u64 << (i & 63));
        }
    }
    #[inline]
    pub fn popcount(&self) -> u32 {
        let mut s = 0u32;
        let mut w = 0;
        while w < VECTOR_WORDS {
            s += self.0[w].count_ones();
            w += 1;
        }
        s
    }
}

/// Read word `w` of `words`, shifted left by `shift` bits, so a chunk's
/// tombstone mask can be ANDed without recomputing per row.
#[inline]
pub fn get_bit_word(words: &[u64], w: usize, shift: usize) -> u64 {
    let lo = words.get(w).copied().unwrap_or(0);
    let hi = words.get(w + 1).copied().unwrap_or(0);
    if shift == 0 {
        lo
    } else {
        (lo >> shift) | (hi << (64 - shift))
    }
}

#[inline]
pub fn get_bit(words: &[u64], i: usize) -> bool {
    match words.get(i >> 6) {
        Some(w) => (w >> (i & 63)) & 1 == 1,
        None => false,
    }
}

#[inline]
pub fn set_bit(words: &mut Vec<u64>, i: usize, on: bool) {
    let word = i >> 6;
    if word >= words.len() {
        words.resize(word + 1, 0);
    }
    if on {
        words[word] |= 1u64 << (i & 63);
    } else {
        words[word] &= !(1u64 << (i & 63));
    }
}

/// A column. Values are contiguous typed arrays; `null` is a 1-bit-per-row mask
/// where 1 means "field absent in this document".
pub enum Col {
    Int { v: Vec<i64>, null: Vec<u64> },
    Float { v: Vec<f64>, null: Vec<u64> },
    Bool { bits: Vec<u64>, null: Vec<u64> },
    Dict {
        ids: Vec<u32>,
        dict: Vec<String>,
        lookup: HashMap<String, u32>,
        null: Vec<u64>,
    },
}

impl Col {
    pub fn clone_col(&self) -> Col {
        match self {
            Col::Int { v, null } => Col::Int { v: v.clone(), null: null.clone() },
            Col::Float { v, null } => Col::Float { v: v.clone(), null: null.clone() },
            Col::Bool { bits, null } => Col::Bool { bits: bits.clone(), null: null.clone() },
            Col::Dict { ids, dict, lookup, null } => Col::Dict {
                ids: ids.clone(),
                dict: dict.clone(),
                lookup: lookup.clone(),
                null: null.clone(),
            },
        }
    }

    pub fn rows(&self) -> usize {
        match self {
            Col::Int { v, .. } => v.len(),
            Col::Float { v, .. } => v.len(),
            Col::Bool { null, .. } => null.len() * 64,
            Col::Dict { ids, .. } => ids.len(),
        }
    }
    pub fn null_mask(&self) -> &[u64] {
        match self {
            Col::Int { null, .. } => null,
            Col::Float { null, .. } => null,
            Col::Bool { null, .. } => null,
            Col::Dict { null, .. } => null,
        }
    }
    pub fn is_null(&self, row: usize) -> bool {
        get_bit(self.null_mask(), row)
    }
    pub fn heap_bytes(&self) -> usize {
        // Value payload + null masks + dictionary strings. Deliberately ignores
        // Vec slack; this is a lower bound, and RSS is the real number.
        let nulls = self.null_mask().len() * 8;
        match self {
            Col::Int { v, .. } => v.len() * 8 + nulls,
            Col::Float { v, .. } => v.len() * 8 + nulls,
            Col::Bool { bits, .. } => bits.len() * 8 + nulls,
            Col::Dict { ids, dict, .. } => {
                ids.len() * 4 + nulls + dict.iter().map(|s| s.len() + 24).sum::<usize>()
            }
        }
    }

    fn push_null(&mut self) {
        let n = self.rows();
        match self {
            Col::Int { v, null } => {
                v.push(0);
                set_bit(null, n, true);
            }
            Col::Float { v, null } => {
                v.push(0.0);
                set_bit(null, n, true);
            }
            Col::Bool { bits, null } => {
                set_bit(bits, n, false);
                set_bit(null, n, true);
            }
            Col::Dict { ids, null, .. } => {
                ids.push(0);
                set_bit(null, n, true);
            }
        }
    }

    /// Append a value. Type mismatches become null and bump the conflict count
    /// (returns true when the value was stored).
    fn push_json(&mut self, j: &Json) -> bool {
        let n = self.rows();
        let stored = match self {
            Col::Int { v, null } => match j {
                Json::Int(i) => {
                    v.push(*i);
                    set_bit(null, n, false);
                    true
                }
                Json::Float(f) if f.fract() == 0.0 && f.is_finite() => {
                    v.push(*f as i64);
                    set_bit(null, n, false);
                    true
                }
                Json::Null => {
                    v.push(0);
                    set_bit(null, n, true);
                    false
                }
                _ => {
                    v.push(0);
                    set_bit(null, n, true);
                    false
                }
            },
            Col::Float { v, null } => match j {
                Json::Float(f) => {
                    v.push(*f);
                    set_bit(null, n, false);
                    true
                }
                Json::Int(i) => {
                    v.push(*i as f64);
                    set_bit(null, n, false);
                    true
                }
                Json::Null => {
                    v.push(0.0);
                    set_bit(null, n, true);
                    false
                }
                _ => {
                    v.push(0.0);
                    set_bit(null, n, true);
                    false
                }
            },
            Col::Bool { bits, null } => match j {
                Json::Bool(b) => {
                    set_bit(bits, n, *b);
                    set_bit(null, n, false);
                    true
                }
                Json::Null => {
                    set_bit(bits, n, false);
                    set_bit(null, n, true);
                    false
                }
                _ => {
                    set_bit(bits, n, false);
                    set_bit(null, n, true);
                    false
                }
            },
            Col::Dict { ids, dict, lookup, null } => match j {
                Json::Str(s) => {
                    let id = match lookup.get(s) {
                        Some(id) => *id,
                        None => {
                            let id = dict.len() as u32;
                            dict.push(s.clone());
                            lookup.insert(s.clone(), id);
                            id
                        }
                    };
                    ids.push(id);
                    set_bit(null, n, false);
                    true
                }
                Json::Null => {
                    ids.push(0);
                    set_bit(null, n, true);
                    false
                }
                _ => {
                    ids.push(0);
                    set_bit(null, n, true);
                    false
                }
            },
        };
        stored
    }

    fn set_json(&mut self, row: usize, j: &Json) -> bool {
        match self {
            Col::Int { v, null } => match j {
                Json::Int(i) => {
                    v[row] = *i;
                    set_bit(null, row, false);
                    true
                }
                _ => false,
            },
            Col::Float { v, null } => match j {
                Json::Float(f) => {
                    v[row] = *f;
                    set_bit(null, row, false);
                    true
                }
                Json::Int(i) => {
                    v[row] = *i as f64;
                    set_bit(null, row, false);
                    true
                }
                _ => false,
            },
            Col::Bool { bits, null } => match j {
                Json::Bool(b) => {
                    set_bit(bits, row, *b);
                    set_bit(null, row, false);
                    true
                }
                _ => false,
            },
            Col::Dict { ids, dict, lookup, null } => match j {
                Json::Str(s) => {
                    let id = match lookup.get(s) {
                        Some(id) => *id,
                        None => {
                            let id = dict.len() as u32;
                            dict.push(s.clone());
                            lookup.insert(s.clone(), id);
                            id
                        }
                    };
                    ids[row] = id;
                    set_bit(null, row, false);
                    true
                }
                _ => false,
            },
        }
    }

    fn unset(&mut self, row: usize) {
        match self {
            Col::Int { v, null } => {
                v[row] = 0;
                set_bit(null, row, true);
            }
            Col::Float { v, null } => {
                v[row] = 0.0;
                set_bit(null, row, true);
            }
            Col::Bool { bits, null } => {
                set_bit(bits, row, false);
                set_bit(null, row, true);
            }
            Col::Dict { ids, null, .. } => {
                ids[row] = 0;
                set_bit(null, row, true);
            }
        }
    }
}

/// Flat open-addressing `hash(_id) -> row` index (u64 keys, u32 rows).
/// A std `HashMap<IdKey, usize>` costs roughly 1.5-2x this in RSS; the probe
/// measures the tighter table a production build would ship.
#[derive(Clone, Debug)]
pub struct PkIndex {
    keys: Vec<u64>,
    rows: Vec<u32>,
    len: usize,
}

impl PkIndex {
    pub fn new() -> PkIndex {
        PkIndex { keys: Vec::new(), rows: Vec::new(), len: 0 }
    }
    fn cap(&self) -> usize {
        self.keys.len()
    }
    pub fn heap_bytes(&self) -> usize {
        self.keys.len() * 8 + self.rows.len() * 4
    }
    pub fn len(&self) -> usize {
        self.len
    }
    fn mix(mut h: u64) -> u64 {
        // splitmix64 finalizer: hash the hash, then `| 1` so 0 means empty.
        h ^= h >> 30;
        h = h.wrapping_mul(0xbf58_476d_1ce4_e5b9);
        h ^= h >> 27;
        h = h.wrapping_mul(0x94d0_49bb_1331_11eb);
        h ^= h >> 31;
        h | 1
    }
    fn grow(&mut self) {
        let newcap = if self.cap() == 0 { 1024 } else { self.cap() * 2 };
        let old_keys = std::mem::replace(&mut self.keys, vec![0u64; newcap]);
        let old_rows = std::mem::replace(&mut self.rows, vec![0u32; newcap]);
        let mask = newcap - 1;
        self.len = 0;
        for (i, k) in old_keys.iter().enumerate() {
            if *k != 0 {
                let mut slot = (*k as usize) & mask;
                while self.keys[slot] != 0 {
                    slot = (slot + 1) & mask;
                }
                self.keys[slot] = *k;
                self.rows[slot] = old_rows[i];
                self.len += 1;
            }
        }
    }
    pub fn insert(&mut self, hash: u64, row: u32) -> bool {
        if self.cap() == 0 || (self.len + 1) * 10 > self.cap() * 7 {
            self.grow();
        }
        let k = Self::mix(hash);
        let mask = self.cap() - 1;
        let mut slot = (k as usize) & mask;
        loop {
            let cur = self.keys[slot];
            if cur == 0 {
                self.keys[slot] = k;
                self.rows[slot] = row;
                self.len += 1;
                return true;
            }
            if cur == k {
                return false; // duplicate _id
            }
            slot = (slot + 1) & mask;
        }
    }
    pub fn get(&self, hash: u64) -> Option<u32> {
        if self.cap() == 0 {
            return None;
        }
        let k = Self::mix(hash);
        let mask = self.cap() - 1;
        let mut slot = (k as usize) & mask;
        loop {
            let cur = self.keys[slot];
            if cur == 0 {
                return None;
            }
            if cur == k {
                return Some(self.rows[slot]);
            }
            slot = (slot + 1) & mask;
        }
    }
}

/// FNV-1a over a JSON id value, used as the `_id` index key.
pub fn id_hash(v: &Json) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut feed = |b: u8| {
        h ^= b as u64;
        h = h.wrapping_mul(0x100_0000_01b3);
    };
    match v {
        Json::Int(i) => {
            feed(1);
            for b in i.to_le_bytes() {
                feed(b);
            }
        }
        Json::Str(s) => {
            feed(2);
            for b in s.as_bytes() {
                feed(*b);
            }
        }
        Json::Float(f) => {
            feed(3);
            for b in f.to_bits().to_le_bytes() {
                feed(b);
            }
        }
        Json::Bool(b) => feed(4 + *b as u8),
        _ => feed(9),
    }
    h
}

pub struct Collection {
    pub name: String,
    pub rows: usize,
    pub live: usize,
    pub order: Vec<String>,
    pub cols: HashMap<String, Col>,
    /// 1 = row deleted (tombstone).
    pub deleted: Vec<u64>,
    pub pk: PkIndex,
    pub type_conflicts: u64,
}

impl Collection {
    pub fn new(name: &str) -> Collection {
        Collection {
            name: name.to_string(),
            rows: 0,
            live: 0,
            order: Vec::new(),
            cols: HashMap::new(),
            deleted: Vec::new(),
            pk: PkIndex::new(),
            type_conflicts: 0,
        }
    }

    pub fn heap_bytes(&self) -> usize {
        let mut b = self.deleted.len() * 8 + self.pk.heap_bytes();
        for c in self.values() {
            b += c.heap_bytes();
        }
        b
    }

    pub fn col(&self, name: &str) -> Option<&Col> {
        self.cols.get(name)
    }

    /// Iterate columns in stable schema order (snapshot encoding relies on it).
    pub fn values(&self) -> impl Iterator<Item = &Col> + '_ {
        self.order.iter().filter_map(move |n| self.cols.get(n.as_str()))
    }

    fn ensure_col(&mut self, name: &str, seed: &Json) -> &mut Col {
        if !self.cols.contains_key(name) {
            let c = match seed {
                Json::Int(_) => Col::Int { v: Vec::new(), null: Vec::new() },
                Json::Float(_) => Col::Float { v: Vec::new(), null: Vec::new() },
                Json::Bool(_) => Col::Bool { bits: Vec::new(), null: Vec::new() },
                _ => Col::Dict {
                    ids: Vec::new(),
                    dict: Vec::new(),
                    lookup: HashMap::new(),
                    null: Vec::new(),
                },
            };
            self.order.push(name.to_string());
            self.cols.insert(name.to_string(), c);
        }
        self.cols.get_mut(name).expect("just inserted")
    }

    /// Backfill a freshly created column with nulls for rows that predate it.
    fn backfill(&mut self) {
        let rows = self.rows;
        let names: Vec<String> = self.order.clone();
        for n in names {
            if let Some(c) = self.cols.get_mut(&n) {
                while c.rows() < rows {
                    c.push_null();
                }
            }
        }
    }

    pub fn insert(&mut self, doc: &Json) -> Result<u32, String> {
        let kv = match doc {
            Json::Obj(kv) => kv,
            _ => return Err("insert: document must be an object".into()),
        };
        let id = kv
            .iter()
            .find(|(k, _)| k == "_id")
            .map(|(_, v)| v)
            .ok_or_else(|| "insert: missing _id".to_string())?;
        let h = id_hash(id);
        if self.pk.get(h).is_some() {
            return Err("insert: duplicate _id".into());
        }
        self.backfill();
        let row = self.rows;
        // Every existing column gets a value or a null for the new row.
        for name in self.order.clone() {
            let mut conflict = false;
            if let Some((_, v)) = kv.iter().find(|(k, _)| *k == name) {
                if let Some(c) = self.cols.get_mut(&name) {
                    if !c.push_json(v) && !matches!(v, Json::Null) {
                        conflict = true;
                    } else if matches!(v, Json::Null) {
                        // stored as null on purpose
                    }
                }
            } else if let Some(c) = self.cols.get_mut(&name) {
                c.push_null();
            }
            if conflict {
                self.type_conflicts += 1;
            }
        }
        // Brand-new fields become new columns, backfilled with nulls.
        for (k, v) in kv.iter() {
            if self.cols.contains_key(k) {
                continue;
            }
            if matches!(v, Json::Null) {
                continue;
            }
            let c = self.ensure_col(k, v);
            while c.rows() < row {
                c.push_null();
            }
            if !c.push_json(v) {
                self.type_conflicts += 1;
            }
        }
        self.rows += 1;
        self.live += 1;
        set_bit(&mut self.deleted, row, false);
        if !self.pk.insert(h, row as u32) {
            return Err("insert: duplicate _id".into());
        }
        Ok(row as u32)
    }

    pub fn find_row(&self, id: &Json) -> Option<usize> {
        let h = id_hash(id);
        let row = self.pk.get(h)? as usize;
        if get_bit(&self.deleted, row) {
            None
        } else {
            Some(row)
        }
    }

    /// `$set` (and `$unset` via `Json::Null`) by `_id`. Returns the row updated.
    pub fn update_one(&mut self, id: &Json, sets: &[(String, Json)]) -> Result<usize, String> {
        let row = self.find_row(id).ok_or_else(|| "updateOne: no match".to_string())?;
        for (k, v) in sets {
            if k == "_id" {
                return Err("updateOne: _id is immutable".into());
            }
            let c = match self.cols.get_mut(k) {
                Some(c) => c,
                None => {
                    let seed = v.clone();
                    let target = self.rows;
                    let c = self.ensure_col(k, &seed);
                    while c.rows() < target {
                        c.push_null();
                    }
                    c
                }
            };
            if matches!(v, Json::Null) {
                c.unset(row);
            } else if !c.set_json(row, v) {
                self.type_conflicts += 1;
            }
        }
        Ok(row)
    }

    pub fn delete_one(&mut self, id: &Json) -> Result<usize, String> {
        let row = self.find_row(id).ok_or_else(|| "deleteOne: no match".to_string())?;
        set_bit(&mut self.deleted, row, true);
        self.live -= 1;
        Ok(row)
    }

    pub fn row_json(&self, row: usize) -> Json {
        let mut kv = Vec::with_capacity(self.order.len());
        for name in &self.order {
            if let Some(c) = self.cols.get(name) {
                if c.is_null(row) {
                    continue;
                }
                let v = match c {
                    Col::Int { v, .. } => Json::Int(*v.get(row).unwrap_or(&0)),
                    Col::Float { v, .. } => Json::Float(*v.get(row).unwrap_or(&0.0)),
                    Col::Bool { bits, .. } => Json::Bool(get_bit(bits, row)),
                    Col::Dict { ids, dict, .. } => Json::Str(
                        dict.get(ids.get(row).copied().unwrap_or(0) as usize)
                            .cloned()
                            .unwrap_or_default(),
                    ),
                };
                kv.push((name.clone(), v));
            }
        }
        Json::Obj(kv)
    }
}

// ---------------------------------------------------------------------------
// Vectorized scans: one 1024-row chunk in, one Mask out.
// Comparisons never match a null (absent) field, matching Mongo semantics.
// ---------------------------------------------------------------------------

pub fn scan_dict_eq(ids: &[u32], null: &[u64], base: usize, n: usize, want: u32) -> Mask {
    let mut m = Mask::zero();
    let end = base + n;
    for row in base..end {
        if ids[row] == want && !get_bit(null, row) {
            m.set(row - base, true);
        }
    }
    m
}

pub fn scan_dict_in(ids: &[u32], null: &[u64], base: usize, n: usize, wants: &[u32]) -> Mask {
    let mut m = Mask::zero();
    let end = base + n;
    for row in base..end {
        if !get_bit(null, row) && wants.contains(&ids[row]) {
            m.set(row - base, true);
        }
    }
    m
}

pub fn scan_i64_cmp(v: &[i64], null: &[u64], base: usize, n: usize, op: CmpOp, b: i64) -> Mask {
    let mut m = Mask::zero();
    let end = base + n;
    for row in base..end {
        if get_bit(null, row) {
            continue;
        }
        let x = v[row];
        let hit = match op {
            CmpOp::Eq => x == b,
            CmpOp::Gt => x > b,
            CmpOp::Gte => x >= b,
            CmpOp::Lt => x < b,
            CmpOp::Lte => x <= b,
        };
        if hit {
            m.set(row - base, true);
        }
    }
    m
}

pub fn scan_f64_cmp(v: &[f64], null: &[u64], base: usize, n: usize, op: CmpOp, b: f64) -> Mask {
    let mut m = Mask::zero();
    let end = base + n;
    for row in base..end {
        if get_bit(null, row) {
            continue;
        }
        let x = v[row];
        let hit = match op {
            CmpOp::Eq => x == b,
            CmpOp::Gt => x > b,
            CmpOp::Gte => x >= b,
            CmpOp::Lt => x < b,
            CmpOp::Lte => x <= b,
        };
        if hit {
            m.set(row - base, true);
        }
    }
    m
}

pub fn scan_exists(null: &[u64], base: usize, n: usize) -> Mask {
    let mut m = Mask::all();
    m.clear_beyond(n);
    for i in 0..n {
        if get_bit(null, base + i) {
            m.set(i, false);
        }
    }
    m
}

pub fn scan_bool(bits: &[u64], null: &[u64], base: usize, n: usize, want: bool) -> Mask {
    let mut m = Mask::zero();
    for i in 0..n {
        let row = base + i;
        if !get_bit(null, row) && get_bit(bits, row) == want {
            m.set(i, true);
        }
    }
    m
}

/// Tally `counts[dict_id]` for every set bit in `mask`.
pub fn tally_dict(ids: &[u32], mask: &Mask, base: usize, counts: &mut [u64]) {
    let mut w = 0;
    while w < VECTOR_WORDS {
        let mut bits = mask.0[w];
        while bits != 0 {
            let b = bits.trailing_zeros() as usize;
            let row = base + w * 64 + b;
            if let (Some(id), Some(c)) = (ids.get(row), counts.get_mut(ids[row] as usize)) {
                let _ = id;
                *c += 1;
            }
            bits &= bits - 1;
        }
        w += 1;
    }
}

/// Accumulate a f64 column per group alongside the group's row count.
#[allow(clippy::too_many_arguments)]
pub fn tally_dict_sum(
    ids: &[u32],
    vals: &[f64],
    null: &[u64],
    mask: &Mask,
    base: usize,
    sums: &mut [f64],
    counts: &mut [u64],
) {
    let mut w = 0;
    while w < VECTOR_WORDS {
        let mut bits = mask.0[w];
        while bits != 0 {
            let b = bits.trailing_zeros() as usize;
            let row = base + w * 64 + b;
            let g = ids[row] as usize;
            if g < sums.len() {
                counts[g] += 1;
                if !get_bit(null, row) {
                    sums[g] += vals[row];
                }
            }
            bits &= bits - 1;
        }
        w += 1;
    }
}

// ---------------------------------------------------------------------------
// Snapshot codec for a single column (raw little-endian payloads).
// ---------------------------------------------------------------------------

pub fn write_col(out: &mut Vec<u8>, c: &Col, rows: usize) {
    let _ = rows;
    let tag: u8 = match c {
        Col::Int { .. } => 0,
        Col::Float { .. } => 1,
        Col::Bool { .. } => 2,
        Col::Dict { .. } => 3,
    };
    out.push(tag);
    // The decoder derives `rows` from the null-mask word count, so the payload
    // must be emitted for exactly that many slots. Pad short columns with
    // nulls; a column longer than the mask is a bug and is truncated.
    let slots = c.null_mask().len() * 64;
    let mut nulls = c.null_mask().to_vec();
    if slots > rows {
        // keep the format self-consistent: rows outside the collection are
        // marked null in the emitted mask copy
        for r in rows..slots {
            let w = r >> 6;
            if w >= nulls.len() {
                nulls.resize(w + 1, 0);
            }
            nulls[w] |= 1u64 << (r & 63);
        }
    }
    out.extend_from_slice(&(nulls.len() as u32).to_le_bytes());
    for w in &nulls {
        out.extend_from_slice(&w.to_le_bytes());
    }
    match c {
        Col::Int { v, .. } => {
            for r in 0..slots {
                let x = v.get(r).copied().unwrap_or(0);
                out.extend_from_slice(&x.to_le_bytes());
            }
        }
        Col::Float { v, .. } => {
            for r in 0..slots {
                let x = v.get(r).copied().unwrap_or(0.0);
                out.extend_from_slice(&x.to_bits().to_le_bytes());
            }
        }
        Col::Bool { bits, .. } => {
            out.extend_from_slice(&(bits.len() as u32).to_le_bytes());
            for w in bits {
                out.extend_from_slice(&w.to_le_bytes());
            }
        }
        Col::Dict { ids, dict, .. } => {
            out.extend_from_slice(&(dict.len() as u32).to_le_bytes());
            for s in dict {
                out.extend_from_slice(&(s.len() as u32).to_le_bytes());
                out.extend_from_slice(s.as_bytes());
            }
            for r in 0..slots {
                let id = ids.get(r).copied().unwrap_or(0);
                out.extend_from_slice(&id.to_le_bytes());
            }
        }
    }
}

pub fn read_col(b: &[u8]) -> Result<(Col, usize), String> {
    let tag = *b.first().ok_or("truncated col")?;
    let mut i = 1usize;
    let nw = u32::from_le_bytes(
        b.get(i..i + 4).ok_or("truncated null mask")?.try_into().map_err(|_| "bad len")?,
    ) as usize;
    i += 4;
    let mut null = Vec::with_capacity(nw);
    for _ in 0..nw {
        null.push(u64::from_le_bytes(
            b.get(i..i + 8).ok_or("truncated null mask")?.try_into().map_err(|_| "bad word")?,
        ));
        i += 8;
    }
    let rows = nw * 64;
    let col = match tag {
        0 => {
            let mut v = Vec::with_capacity(rows);
            for _ in 0..rows {
                v.push(i64::from_le_bytes(
                    b.get(i..i + 8).ok_or("truncated i64 col")?.try_into().map_err(|_| "bad i64")?,
                ));
                i += 8;
            }
            Col::Int { v, null }
        }
        1 => {
            let mut v = Vec::with_capacity(rows);
            for _ in 0..rows {
                v.push(f64::from_bits(u64::from_le_bytes(
                    b.get(i..i + 8).ok_or("truncated f64 col")?.try_into().map_err(|_| "bad f64")?,
                )));
                i += 8;
            }
            Col::Float { v, null }
        }
        2 => {
            let nb = u32::from_le_bytes(
                b.get(i..i + 4).ok_or("truncated bool len")?.try_into().map_err(|_| "bad len")?,
            ) as usize;
            i += 4;
            let mut bits = Vec::with_capacity(nb);
            for _ in 0..nb {
                bits.push(u64::from_le_bytes(
                    b.get(i..i + 8).ok_or("truncated bool col")?.try_into().map_err(|_| "bad word")?,
                ));
                i += 8;
            }
            Col::Bool { bits, null }
        }
        3 => {
            let nd = u32::from_le_bytes(
                b.get(i..i + 4).ok_or("truncated dict len")?.try_into().map_err(|_| "bad len")?,
            ) as usize;
            i += 4;
            let mut dict = Vec::with_capacity(nd);
            let mut lookup = HashMap::with_capacity(nd);
            for _ in 0..nd {
                let sl = u32::from_le_bytes(
                    b.get(i..i + 4).ok_or("truncated str len")?.try_into().map_err(|_| "bad len")?,
                ) as usize;
                i += 4;
                let s = std::str::from_utf8(b.get(i..i + sl).ok_or("truncated str")?)
                    .map_err(|_| "bad utf8")?
                    .to_string();
                i += sl;
                lookup.insert(s.clone(), dict.len() as u32);
                dict.push(s);
            }
            let mut ids = Vec::with_capacity(rows);
            for _ in 0..rows {
                ids.push(u32::from_le_bytes(
                    b.get(i..i + 4).ok_or("truncated dict ids")?.try_into().map_err(|_| "bad id")?,
                ));
                i += 4;
            }
            Col::Dict { ids, dict, lookup, null }
        }
        _ => return Err("bad col tag".into()),
    };
    Ok((col, i))
}

/// Rebuild `order`, `_id` pk index and row counters after a snapshot load.
pub fn rebuild_pk(c: &mut Collection) {
    let rows = c.rows;
    let idcol = c.cols.get("_id").map(|col| col.clone_col());
    let mut pk = PkIndex::new();
    if let Some(col) = idcol {
        for row in 0..rows {
            if get_bit(&c.deleted, row) {
                // Deleted rows stay out of the pk index; compaction drops them.
                continue;
            }
            let v = match &col {
                Col::Int { v, null } if !get_bit(null, row) => Json::Int(v[row]),
                Col::Float { v, null } if !get_bit(null, row) => Json::Float(v[row]),
                Col::Dict { ids, dict, null, .. } if !get_bit(null, row) => {
                    Json::Str(dict.get(ids[row] as usize).cloned().unwrap_or_default())
                }
                _ => continue,
            };
            pk.insert(id_hash(&v), row as u32);
        }
    }
    c.pk = pk;
}
