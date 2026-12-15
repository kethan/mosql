//! Schemaless columnar store (SPEC §3).
//!
//! One typed contiguous vector per field, a 1-bit-per-row null mask, a
//! collection-wide tombstone mask, and a flat `_id` index. Scans produce
//! 1,024-bit masks (SPEC §5.1) — no per-row allocation, no document decode
//! until a row survives.

use crate::json::Json;
use std::collections::HashMap;

/// Rows per vectorized chunk. The mask is exactly this many bits.
pub const VECTOR_SIZE: usize = 1024;
pub const VECTOR_WORDS: usize = VECTOR_SIZE / 64; // 16

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CmpOp {
    Eq,
    Gt,
    Gte,
    Lt,
    Lte,
}

/// 1,024-bit selection mask. Chunk-sized so it stays in L1.
#[derive(Clone, Copy)]
pub struct Mask(pub [u64; VECTOR_WORDS]);

impl Mask {
    pub const fn zero() -> Mask {
        Mask([0; VECTOR_WORDS])
    }
    pub const fn all() -> Mask {
        Mask([u64::MAX; VECTOR_WORDS])
    }

    /// Clear bits at/after `n` (`n <= VECTOR_SIZE`).
    /// Clear bits at/after `n` (`n <= VECTOR_SIZE`). Word `n / 64` keeps its
    /// first `n % 64` bits; everything above it is zeroed.
    pub fn clear_beyond(&mut self, n: usize) {
        if n >= VECTOR_SIZE {
            return;
        }
        let full = n / 64;
        let rem = n % 64;
        // Zero whole words strictly after the partial one first, then mask the
        // partial word. Doing it in the other order wipes the bits we keep.
        let start = if rem == 0 { full } else { full + 1 };
        for w in start..VECTOR_WORDS {
            self.0[w] = 0;
        }
        if rem != 0 {
            if let Some(word) = self.0.get_mut(full) {
                *word &= (1u64 << rem) - 1;
            }
        }
    }

    pub fn and(&mut self, o: &Mask) {
        let mut w = 0;
        while w < VECTOR_WORDS {
            self.0[w] &= o.0[w];
            w += 1;
        }
    }
    pub fn or(&mut self, o: &Mask) {
        let mut w = 0;
        while w < VECTOR_WORDS {
            self.0[w] |= o.0[w];
            w += 1;
        }
    }
    /// `self = !o & live` — the `$ne` / `$exists:false` complement (SPEC §5.2).
    pub fn not_within(&mut self, o: &Mask, live: &Mask, n: usize) {
        for w in 0..VECTOR_WORDS {
            self.0[w] = !o.0[w] & live.0[w];
        }
        self.clear_beyond(n);
    }
    pub fn bit(&self, i: usize) -> bool {
        self.0.get(i >> 6).map(|w| (w >> (i & 63)) & 1 == 1).unwrap_or(false)
    }
    pub fn set(&mut self, i: usize, on: bool) {
        if let Some(w) = self.0.get_mut(i >> 6) {
            if on {
                *w |= 1u64 << (i & 63);
            } else {
                *w &= !(1u64 << (i & 63));
            }
        }
    }
    pub fn popcount(&self) -> u32 {
        self.0.iter().map(|w| w.count_ones()).sum()
    }
    pub fn is_empty(&self) -> bool {
        self.0.iter().all(|w| *w == 0)
    }
}

#[cfg(test)]
mod mask_tests {
    use super::*;

    #[test]
    fn clear_beyond_keeps_exactly_n_bits() {
        for n in [0usize, 1, 63, 64, 65, 100, 447, 448, 452, 1023, 1024] {
            let mut m = Mask::all();
            m.clear_beyond(n);
            assert_eq!(m.popcount() as usize, n, "n = {}", n);
            for bit in 0..VECTOR_SIZE {
                assert_eq!(m.bit(bit), bit < n, "n = {}, bit {}", n, bit);
            }
        }
    }

    #[test]
    fn window_word_reads_unaligned() {
        let bits = [0b1011_0000u64, 0b0000_0001];
        // Window starting at bit 4 of word 0: low bits = 0b1011.
        assert_eq!(window_word(&bits, 0, 4) & 0xF, 0b1011);
    }
}

// ---------------------------------------------------------------------------
// Bit accessors. Every one is bounds-safe: out-of-range reads are 0 (absent)
// and out-of-range writes grow the bitmap. SPEC §2 C3 forbids slice indexing
// on any path fed by external input, and these are that path.
// ---------------------------------------------------------------------------

pub fn get_bit(words: &[u64], i: usize) -> bool {
    words.get(i >> 6).map(|w| (w >> (i & 63)) & 1 == 1).unwrap_or(false)
}

pub fn set_bit(words: &mut Vec<u64>, i: usize, on: bool) {
    let word = i >> 6;
    if word >= words.len() {
        words.resize(word + 1, 0);
    }
    if let Some(w) = words.get_mut(word) {
        if on {
            *w |= 1u64 << (i & 63);
        } else {
            *w &= !(1u64 << (i & 63));
        }
    }
}

/// Word `w` of a bitmap seen through a `shift`-bit window, for chunk masks
/// whose base is not 64-aligned. This is the UB-prone spot called out in
/// SPEC §11; the `if shift == 0` arm exists because Rust's `<< 64` is UB.
pub fn window_word(words: &[u64], w: usize, shift: usize) -> u64 {
    let lo = words.get(w).copied().unwrap_or(0);
    if shift == 0 {
        return lo;
    }
    let hi = words.get(w + 1).copied().unwrap_or(0);
    // `shift` is in 1..=63 here, so `64 - shift` is in 1..=63: no UB.
    (lo >> shift) | (hi << (64 - shift))
}

/// Read `VECTOR_SIZE` bits starting at `start` from a bitmap and return them
/// as a chunk-relative mask. `start` need not be 64-aligned.
pub fn read_window(words: &[u64], start: usize) -> Mask {
    let mut m = Mask::zero();
    let shift = start % 64;
    for (w, slot) in m.0.iter_mut().enumerate() {
        *slot = window_word(words, start / 64 + w, shift);
    }
    m
}

/// A column: contiguous typed values plus a 1-bit-per-row "field absent" mask.
pub enum Col {
    Int { v: Vec<i64>, null: Vec<u64> },
    Float { v: Vec<f64>, null: Vec<u64> },
    /// `len` is the true row count: `bits`/`null` are word-granular, so
    /// `null.len() * 64` is capacity, not rows. Treating capacity as the row
    /// count made `push_null` write at slot 64*rows and grow the column 64x.
    Bool { bits: Vec<u64>, len: usize, null: Vec<u64> },
    Dict { ids: Vec<u32>, dict: Vec<String>, lookup: HashMap<String, u32>, null: Vec<u64> },
    /// A variable-length list of scalars: row `r` owns
    /// `child[start[r]..start[r+1]]`.
    ///
    /// Stored as offsets rather than a per-row `Vec`, so the whole column is
    /// two contiguous buffers and row `r`'s elements are a slice, not an
    /// allocation. `start` has `rows + 1` entries, so the last row's end is
    /// the child length with no special case.
    ///
    /// The child is an ordinary `Col`, which is what makes arrays of ints,
    /// strings, floats and bools all work without new code -- and an empty
    /// array is `start[r] == start[r+1]`, distinct from a null cell.
    Arr { start: Vec<u32>, child: Box<Col>, null: Vec<u64> },
    /// List-of-structs: parent row `r` owns object elements in
    /// `start[r]..start[r+1]`; every child field column is aligned to that
    /// element row space. Field paths are flattened relative to each object.
    ObjArr { start: Vec<u32>, fields: Vec<(String, Col)>, null: Vec<u64> },
}

impl Col {
    pub fn rows(&self) -> usize {
        match self {
            Col::Int { v, .. } => v.len(),
            Col::Float { v, .. } => v.len(),
            Col::Bool { len, .. } => *len,
            Col::Dict { ids, .. } => ids.len(),
            // `start` holds rows+1 offsets, so the row count is len-1.
            Col::Arr { start, .. } | Col::ObjArr { start, .. } => start.len().saturating_sub(1),
        }
    }
    pub fn null_mask(&self) -> &[u64] {
        match self {
            Col::Int { null, .. } | Col::Float { null, .. } => null,
            Col::Bool { null, .. } => null,
            Col::Dict { null, .. } => null,
            Col::Arr { null, .. } | Col::ObjArr { null, .. } => null,
        }
    }
    pub fn is_null(&self, row: usize) -> bool {
        get_bit(self.null_mask(), row)
    }

    /// Rebuild the string->id map if it was skipped at decode time
    /// (SPEC §6.5: it is a write/filter-only structure, and it costs one
    /// HashMap entry per distinct string).
    pub(crate) fn ensure_lookup(&mut self) {
        match self {
            Col::Dict { dict, lookup, .. } => {
                if lookup.len() != dict.len() {
                    lookup.clear();
                    lookup.reserve(dict.len());
                    for (i, s) in dict.iter().enumerate() {
                        lookup.insert(s.clone(), i as u32);
                    }
                }
            }
            Col::ObjArr { fields, .. } => {
                for (_, field) in fields {
                    field.ensure_lookup();
                }
            }
            _ => {}
        }
    }

    /// Is the string->id map built? Public so a test can assert the fast path
    /// exists rather than trusting a timing threshold.
    pub fn lookup_is_populated(&self) -> bool {
        match self {
            Col::Dict { dict, lookup, .. } => !dict.is_empty() && lookup.len() == dict.len(),
            _ => true,
        }
    }

    /// Resolve a string to its dict id, materialising the map if needed.
    pub fn lookup_id(&self, s: &str) -> Option<u32> {
        match self {
            Col::Dict { lookup, dict, .. } => match lookup.get(s) {
                Some(id) => Some(*id),
                None if lookup.is_empty() => {
                    dict.iter().position(|d| d == s).map(|i| i as u32)
                }
                None => None,
            },
            _ => None,
        }
    }
    /// Column payload bytes. Lower bound; RSS is the number that matters
    /// (SPEC §3.3).
    pub fn heap_bytes(&self) -> usize {
        let nulls = self.null_mask().len() * 8;
        match self {
            Col::Int { v, .. } => v.len() * 8 + nulls,
            Col::Float { v, .. } => v.len() * 8 + nulls,
            Col::Bool { bits, .. } => bits.len() * 8 + nulls,
            Col::Dict { ids, dict, .. } => {
                ids.len() * 4 + nulls + dict.iter().map(|s| s.len() + 24).sum::<usize>()
            }
            Col::Arr { start, child, .. } => start.len() * 4 + child.heap_bytes() + nulls,
            Col::ObjArr { start, fields, .. } => {
                start.len() * 4 + nulls + fields.iter().map(|(n, c)| n.len() + c.heap_bytes()).sum::<usize>()
            }
        }
    }
}

/// Flat open-addressing `hash(_id) -> row` index (SPEC §3.5).
#[derive(Clone)]
pub struct PkIndex {
    keys: Vec<u64>,
    rows: Vec<u32>,
    len: usize,
}

impl Default for PkIndex {
    fn default() -> Self {
        PkIndex { keys: Vec::new(), rows: Vec::new(), len: 0 }
    }
}

impl PkIndex {
    pub fn new() -> PkIndex {
        Self::default()
    }

    /// Pre-sized table for a known number of keys: grows to the next power of
    /// two that keeps load under 70%, so bulk fills never rehash.
    pub fn with_capacity(n: usize) -> PkIndex {
        let mut cap = 1024usize;
        while (n + 1) * 10 > cap * 7 {
            cap *= 2;
        }
        PkIndex { keys: vec![0u64; cap], rows: vec![0u32; cap], len: 0 }
    }
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    pub fn heap_bytes(&self) -> usize {
        self.keys.len() * 8 + self.rows.len() * 4
    }
    fn mix(mut h: u64) -> u64 {
        h ^= h >> 30;
        h = h.wrapping_mul(0xbf58_476d_1ce4_e5b9);
        h ^= h >> 27;
        h = h.wrapping_mul(0x94d0_49bb_1331_11eb);
        h ^= h >> 31;
        h | 1 // 0 marks an empty slot
    }
    fn grow(&mut self) {
        let newcap = if self.keys.is_empty() { 1024 } else { self.keys.len() * 2 };
        let old_keys = std::mem::replace(&mut self.keys, vec![0u64; newcap]);
        let old_rows = std::mem::replace(&mut self.rows, vec![0u32; newcap]);
        self.len = 0;
        for (i, k) in old_keys.iter().enumerate() {
            if *k == 0 {
                continue;
            }
            let mut slot = (*k as usize) & (newcap - 1);
            while self.keys.get(slot).copied().unwrap_or(1) != 0 {
                slot = (slot + 1) & (newcap - 1);
            }
            if let (Some(dst), Some(row)) = (self.keys.get_mut(slot), old_rows.get(i)) {
                *dst = *k;
                if let Some(r) = self.rows.get_mut(slot) {
                    *r = *row;
                }
                self.len += 1;
            }
        }
    }
    /// Insert; false on duplicate key (SPEC §3.5: tombstones keep their key).
    pub fn insert(&mut self, hash: u64, row: u32) -> bool {
        if self.keys.is_empty() || (self.len + 1) * 10 > self.keys.len() * 7 {
            self.grow();
        }
        let k = Self::mix(hash);
        let cap = self.keys.len();
        if cap == 0 {
            return false;
        }
        let mut slot = (k as usize) & (cap - 1);
        loop {
            match self.keys.get(slot).copied() {
                None => return false,
                Some(0) => {
                    if let Some(s) = self.keys.get_mut(slot) {
                        *s = k;
                    }
                    if let Some(r) = self.rows.get_mut(slot) {
                        *r = row;
                    }
                    self.len += 1;
                    return true;
                }
                Some(cur) if cur == k => return false,
                Some(_) => slot = (slot + 1) & (cap - 1),
            }
        }
    }
    /// Remove a key. Used only to roll back a rejected insert, so the
    /// tombstone left behind is an empty slot marker, not a live key.
    pub fn remove(&mut self, hash: u64) {
        let cap = self.keys.len();
        if cap == 0 {
            return;
        }
        let k = Self::mix(hash);
        let mut slot = (k as usize) & (cap - 1);
        loop {
            match self.keys.get(slot).copied() {
                None | Some(0) => return,
                Some(cur) if cur == k => {
                    // Backward-shift the following cluster so lookups that
                    // probed past this slot still find their keys.
                    let mut hole = slot;
                    let mut probe = (slot + 1) & (cap - 1);
                    loop {
                        let key = match self.keys.get(probe).copied() {
                            None | Some(0) => break,
                            Some(key) => key,
                        };
                        let ideal = (key as usize) & (cap - 1);
                        let fits = if hole <= probe {
                            ideal <= hole || ideal > probe
                        } else {
                            ideal <= hole && ideal > probe
                        };
                        if fits {
                            if let (Some(k), Some(r)) = (
                                self.keys.get_mut(hole),
                                self.rows.get(probe).copied(),
                            ) {
                                *k = key;
                                self.rows[hole] = r;
                            }
                            hole = probe;
                        }
                        probe = (probe + 1) & (cap - 1);
                    }
                    if let Some(k) = self.keys.get_mut(hole) {
                        *k = 0;
                    }
                    self.len = self.len.saturating_sub(1);
                    return;
                }
                Some(_) => slot = (slot + 1) & (cap - 1),
            }
        }
    }

    pub fn get(&self, hash: u64) -> Option<u32> {
        let cap = self.keys.len();
        if cap == 0 {
            return None;
        }
        let k = Self::mix(hash);
        let mut slot = (k as usize) & (cap - 1);
        loop {
            match self.keys.get(slot).copied() {
                None | Some(0) => return None,
                Some(cur) if cur == k => return self.rows.get(slot).copied(),
                Some(_) => slot = (slot + 1) & (cap - 1),
            }
        }
    }
}

/// FNV-1a over a typed `_id`, the pk key (u64 space; collisions are handled by
/// the full-value check in the caller, SPEC §3.5).
pub fn id_hash(v: &Json) -> u64 {
    match v {
        Json::Int(i) => id_hash_int(*i),
        Json::Str(s) => id_hash_str(s),
        Json::Float(f) => id_hash_bytes(3, &f.to_bits().to_le_bytes()),
        Json::Bool(b) => id_hash_bytes(4 + u8::from(*b), &[]),
        _ => id_hash_bytes(9, &[]),
    }
}

#[inline]
fn id_hash_bytes(tag: u8, bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    h ^= tag as u64;
    h = h.wrapping_mul(0x100_0000_01b3);
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    h
}

/// Same digest as `id_hash(&Json::Int(i))`, without constructing the `Json`.
/// Snapshot open hashes one `_id` per row and this is on that path.
/// Can this field name be stored?
///
/// Flattening makes `.` the path separator, so a key that *contains* a dot is
/// ambiguous: `{"a.b": 1}` and `{"a": {"b": 1}}` would both become column
/// `a.b` and could never be told apart on read. Reject rather than guess.
pub fn field_name_is_valid(name: &str) -> bool {
    !name.is_empty() && name.len() <= 255 && !name.contains('.')
}

/// Flatten a document into `(column name, scalar)` pairs.
///
/// This is the whole nested-object feature: `{"user": {"name": "Ann"}}` becomes
/// `("user.name", Str("Ann"))`. The column store is untouched -- nesting is a
/// *naming* problem, not a layout one, which is why it costs no format change.
///
/// Arrays stay as whole values here: the collection insertion path decides
/// whether a field uses the scalar-array or object-array column variant.
///
/// An empty object contributes no columns, so `{"a": {}}` is indistinguishable
/// from `{}` after a round trip. That is a documented lossy case.
pub fn flatten(
    out: &mut Vec<(String, Json)>,
    prefix: &str,
    doc: &Json,
) -> Result<(), crate::DbError> {
    let kv = match doc {
        Json::Obj(kv) => kv,
        _ => {
            return Err(crate::DbError::UnsupportedField(
                "document must be an object".into(),
            ))
        }
    };
    for (k, v) in kv {
        if !field_name_is_valid(k) {
            return Err(crate::DbError::UnsupportedField(if k.contains('.') {
                format!("{}: keys may not contain '.' (it is the path separator)", k)
            } else if k.is_empty() {
                "empty field name".into()
            } else {
                format!("field name longer than 255: {}", k)
            }));
        }
        // `_id` is the primary key, not a namespace: flattening it would
        // produce a column called "_id.a", leave the document with no `_id`
        // key, and make a row nothing can look up.
        if prefix.is_empty() && k == "_id" && !id_is_valid(v) {
            return Err(crate::DbError::UnsupportedField(
                "_id must be a string, int, float, or bool".into(),
            ));
        }
        let name = if prefix.is_empty() {
            k.clone()
        } else {
            let mut n = String::with_capacity(prefix.len() + 1 + k.len());
            n.push_str(prefix);
            n.push('.');
            n.push_str(k);
            n
        };
        match v {
            Json::Obj(_) => flatten(out, &name, v)?,
            // Arrays are stored as Col::Arr or Col::ObjArr (snapshot format 3).
            Json::Arr(_) => out.push((name, v.clone())),
            scalar => out.push((name, scalar.clone())),
        }
    }
    Ok(())
}

/// Flatten one object-array element to scalar child fields. Nested objects are
/// flattened relative to the element; arrays are deliberately unsupported in
/// this first object-array format.
pub(crate) fn flatten_object_element(out: &mut Vec<(String, Json)>, prefix: &str, doc: &Json) -> Result<(), crate::DbError> {
    let kv = match doc {
        Json::Obj(kv) => kv,
        _ => return Err(crate::DbError::UnsupportedField("array element must be an object".into())),
    };
    if kv.len() > 255 {
        return Err(crate::DbError::UnsupportedField("object-array element has more than 255 fields".into()));
    }
    for (key, value) in kv {
        if !field_name_is_valid(key) {
            return Err(crate::DbError::UnsupportedField(format!("{}: invalid object-array field name", key)));
        }
        let path = if prefix.is_empty() { key.clone() } else { format!("{}.{}", prefix, key) };
        if path.len() > 255 {
            return Err(crate::DbError::UnsupportedField("object-array field path longer than 255 bytes".into()));
        }
        match value {
            Json::Obj(_) => flatten_object_element(out, &path, value)?,
            Json::Arr(_) => return Err(crate::DbError::UnsupportedField(format!("{}: arrays inside object arrays are not supported", path))),
            scalar => {
                if out.iter().any(|(existing, _)| existing == &path) {
                    return Err(crate::DbError::UnsupportedField(format!("{}: duplicate flattened field", path)));
                }
                out.push((path, scalar.clone()));
            }
        }
    }
    Ok(())
}

/// Validate that a document can be stored.
///
/// `flatten` is the authority on what "storable" means, but it builds a `Vec`
/// of column names. `validate_ops` runs once per op on every commit -- a
/// 10,000-doc ingest frame included -- so paying an allocation per document
/// there would show up in the ingest benchmark. This walks the same rules and
/// returns the same errors with no allocation except while checking object
/// arrays, whose values are an uncommon schema extension.
///
/// Keep this in step with `flatten`: same conditions, same messages.
pub fn validate_storable(doc: &Json, prefix: &str) -> Result<(), crate::DbError> {
    let kv = match doc {
        Json::Obj(kv) => kv,
        _ => {
            return Err(crate::DbError::UnsupportedField(
                "document must be an object".into(),
            ))
        }
    };
    for (k, v) in kv {
        if !field_name_is_valid(k) {
            return Err(crate::DbError::UnsupportedField(if k.contains('.') {
                format!("{}: keys may not contain '.' (it is the path separator)", k)
            } else if k.is_empty() {
                "empty field name".into()
            } else {
                format!("field name longer than 255: {}", k)
            }));
        }
        if prefix.is_empty() && k == "_id" && !id_is_valid(v) {
            return Err(crate::DbError::UnsupportedField(
                "_id must be a string, int, float, or bool".into(),
            ));
        }
        match v {
            Json::Obj(_) => {
                if prefix.is_empty() {
                    validate_storable(v, k)?;
                } else {
                    // The joined name is only needed for the error message,
                    // and only on the error path.
                    let joined = format!("{}.{}", prefix, k);
                    validate_storable(v, &joined)?;
                }
            }
            Json::Arr(items) => {
                let name = if prefix.is_empty() { k.clone() } else { format!("{}.{}", prefix, k) };
                let has_object = items.iter().any(|i| matches!(i, Json::Obj(_)));
                if has_object {
                    if items.iter().any(|i| !matches!(i, Json::Obj(_))) {
                        return Err(crate::DbError::UnsupportedField(format!(
                            "{}: object arrays cannot mix objects with scalars or nested arrays", name
                        )));
                    }
                    for item in items {
                        let mut fields = Vec::new();
                        flatten_object_element(&mut fields, "", item)?;
                    }
                } else if items.iter().any(|i| matches!(i, Json::Arr(_))) {
                    return Err(crate::DbError::UnsupportedField(format!(
                        "{}: nested arrays are not supported", name
                    )));
                }
            }
            scalar => {
                // Only a top-level `_id` is the primary key; a nested key
                // named `_id` is an ordinary field.
                if prefix.is_empty() && k == "_id" && !id_is_valid(scalar) {
                    return Err(crate::DbError::UnsupportedField(
                        "_id must be a string, int, float, or bool".into(),
                    ));
                }
            }
        }
    }
    Ok(())
}

/// Is this a legal primary key?
///
/// `_id` is a `Dict` column, and `id_hash` maps *every* object, array and null
/// to the same constant (`id_hash_bytes(9, &[])`). Without this check a nested
/// `_id` passed the (exempt-from-nesting) insert validation, was stored as a
/// null cell, and made the *next* nested `_id` fail with a misleading
/// `DuplicateId` — while neither document could be found by `_id`.
pub fn id_is_valid(v: &Json) -> bool {
    matches!(v, Json::Int(_) | Json::Float(_) | Json::Str(_) | Json::Bool(_))
}

#[inline]
pub fn id_hash_int(i: i64) -> u64 {
    id_hash_bytes(1, &i.to_le_bytes())
}

/// Same digest as `id_hash(&Json::Str(s))`, without the allocation.
#[inline]
pub fn id_hash_str(s: &str) -> u64 {
    id_hash_bytes(2, s.as_bytes())
}

/// Reassemble dotted column names into nested objects.
///
/// The inverse of `flatten`: `("user.name", "Ann")` becomes
/// `{"user": {"name": "Ann"}}`. Order is preserved, so a document round-trips
/// deterministically.
///
/// Deliberately dumb: it rebuilds the tree per row rather than caching a
/// static schema. A cached plan would be faster, but it would be a second
/// source of truth about which paths exist, and the columns *are* that truth.
fn unflatten(flat: &[(&str, Json)]) -> Json {
    fn insert(node: &mut Vec<(String, Json)>, path: &[&str], value: Json) {
        let (head, rest) = match path.split_first() {
            Some(x) => x,
            None => return,
        };
        if rest.is_empty() {
            node.push(((*head).to_string(), value));
            return;
        }
        // Find or create the child object for this segment.
        let child = match node.iter_mut().find(|(k, v)| k == head && matches!(v, Json::Obj(_))) {
            Some((_, Json::Obj(kv))) => kv,
            _ => {
                node.push(((*head).to_string(), Json::Obj(Vec::new())));
                match node.last_mut() {
                    Some((_, Json::Obj(kv))) => kv,
                    _ => return,
                }
            }
        };
        insert(child, rest, value);
    }

    let mut root: Vec<(String, Json)> = Vec::with_capacity(flat.len());
    for (name, value) in flat {
        let path: Vec<&str> = name.split('.').collect();
        insert(&mut root, &path, value.clone());
    }
    Json::Obj(root)
}

/// A collection: schema-ordered columns, tombstones, pk.
pub struct Collection {
    pub name: String,
    pub rows: usize,
    pub live: usize,
    pub order: Vec<String>,
    pub cols: HashMap<String, Col>,
    pub deleted: Vec<u64>,
    pub pk: PkIndex,
    pub type_conflicts: u64,
    /// Secondary equality indexes, by field name. Built on demand by
    /// `ensure_index` and rebuilt on vacuum; see `crate::index`.
    pub indexes: HashMap<String, crate::index::HashIndex>,
    /// Persisted index *definitions* (which fields the user asked to index).
    ///
    /// Separate from `indexes` on purpose: this is what goes in the snapshot at
    /// v3, and it is the only authority on which indexes should exist. The
    /// hash maps are derived state, rebuilt from the columns on open, so they
    /// can never disagree with the data.
    pub index_names: Vec<String>,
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
            indexes: HashMap::new(),
            index_names: Vec::new(),
        }
    }

    /// Build the equality index for `field` if it is not already built.
    ///
    /// Public so a caller can create it explicitly (CREATE INDEX semantics),
    /// and also used lazily by the query planner.
    pub fn ensure_index(&mut self, field: &str) -> bool {
        if self.indexes.contains_key(field) {
            return true;
        }
        let Some(col) = self.cols.get(field) else { return false };
        let idx = crate::index::HashIndex::build(col, &self.deleted, self.rows);
        self.indexes.insert(field.to_string(), idx);
        if !self.index_names.iter().any(|n| n == field) {
            self.index_names.push(field.to_string());
        }
        true
    }

    /// Rebuild every persisted index from the columns.
    ///
    /// Called on open, right after the snapshot decodes. This is the cost that
    /// makes a persisted index an in-memory index: the *definitions* survive,
    /// the hash maps do not, so a cold open still pays O(rows) per index. The
    /// query itself is O(matches), which is the part that had to change.
    pub fn rebuild_declared_indexes(&mut self) {
        let names = self.index_names.clone();
        for name in names {
            let Some(col) = self.cols.get(&name) else { continue };
            let idx = crate::index::HashIndex::build(col, &self.deleted, self.rows);
            self.indexes.insert(name, idx);
        }
    }

    /// Drop an index definition and its map. `false` if it did not exist.
    pub fn drop_index(&mut self, field: &str) -> bool {
        let had = self.index_names.iter().any(|n| n == field);
        self.index_names.retain(|n| n != field);
        self.indexes.remove(field);
        had
    }

    /// Keep every existing index in step with one inserted row.
    ///
    /// Called from the insert path only for fields that already have an index,
    /// so an unindexed collection pays nothing.
    pub fn index_row_inserted(&mut self, row: usize) {
        if self.indexes.is_empty() {
            return;
        }
        let names: Vec<String> = self.indexes.keys().cloned().collect();
        for name in names {
            let (Some(col), Some(idx)) = (self.cols.get(&name), self.indexes.get_mut(&name))
            else {
                continue;
            };
            if col.is_null(row) {
                continue;
            }
            if let Some(v) = col.value_json(row) {
                idx.add(&v, row as u32);
            }
        }
    }

    /// Drop and rebuild one field's index from the current column state.
    ///
    /// Simpler than an incremental remove for updates and deletes: the old
    /// value has to be known, and after a `$set` it no longer is. A rebuild is
    /// O(rows) but deletes are rare relative to reads.
    pub fn refresh_index(&mut self, field: &str) {
        if !self.indexes.contains_key(field) {
            return;
        }
        let Some(col) = self.cols.get(field) else { return };
        let fresh = crate::index::HashIndex::build(col, &self.deleted, self.rows);
        self.indexes.insert(field.to_string(), fresh);
    }

    pub fn refresh_all_indexes(&mut self) {
        let names: Vec<String> = self.indexes.keys().cloned().collect();
        for n in names {
            self.refresh_index(&n);
        }
    }

    /// Invariant checked by tests and compaction (SPEC §3.2).
    pub fn invariant_holds(&self) -> bool {
        let dead = (0..self.rows).filter(|r| get_bit(&self.deleted, *r)).count();
        self.rows.saturating_sub(dead) == self.live
    }

    pub fn heap_bytes(&self) -> usize {
        self.deleted.len() * 8 + self.pk.heap_bytes() + self.cols.values().map(Col::heap_bytes).sum::<usize>()
    }

    pub fn col(&self, name: &str) -> Option<&Col> {
        self.cols.get(name)
    }

    pub fn find_row(&self, id: &Json) -> Option<usize> {
        let row = self.pk.get(id_hash(id))? as usize;
        if get_bit(&self.deleted, row) {
            None
        } else {
            Some(row)
        }
    }

    /// Get or create a column, backfilling nothing (the caller pads to
    /// `self.rows`). Split into two steps so no branch has to conjure a
    /// reference: correctness over cleverness (SPEC §2 C3).
    fn ensure_col(&mut self, name: &str, seed: &Json) {
        if self.cols.contains_key(name) {
            return;
        }
        let col = match seed {
            Json::Int(_) => Col::Int { v: Vec::new(), null: Vec::new() },
            Json::Float(_) => Col::Float { v: Vec::new(), null: Vec::new() },
            Json::Bool(_) => Col::Bool { bits: Vec::new(), len: 0, null: Vec::new() },
            // The child type comes from the first element; a later element of
            // a different type becomes a child null (mixed arrays are typed by
            // their first element, which is a documented v2 limit).
            Json::Arr(a) if matches!(a.first(), Some(Json::Obj(_))) => Col::ObjArr {
                start: Vec::new(),
                fields: Vec::new(),
                null: Vec::new(),
            },
            Json::Arr(a) => Col::Arr {
                start: Vec::new(),
                child: Box::new(match a.first() {
                    Some(Json::Int(_)) => Col::Int { v: Vec::new(), null: Vec::new() },
                    Some(Json::Float(_)) => Col::Float { v: Vec::new(), null: Vec::new() },
                    Some(Json::Bool(_)) => Col::Bool { bits: Vec::new(), len: 0, null: Vec::new() },
                    _ => Col::Dict {
                        ids: Vec::new(),
                        dict: Vec::new(),
                        lookup: HashMap::new(),
                        null: Vec::new(),
                    },
                }),
                null: Vec::new(),
            },
            _ => Col::Dict { ids: Vec::new(), dict: Vec::new(), lookup: HashMap::new(), null: Vec::new() },
        };
        self.order.push(name.to_string());
        self.cols.insert(name.to_string(), col);
    }

    /// Rewrite one array cell by rebuilding the column from its decoded rows.
    ///
    /// O(column) per write, deliberately: offsets are consecutive, so changing
    /// one row's length shifts every later row, and an in-place write cannot be
    /// made correct without doing the same shift. Point writes to array fields
    /// are rare (arrays normally arrive with the document), and this version
    /// cannot corrupt a neighbour. If it ever shows up in a profile the fix is
    /// per-row overflow storage, not a cleverer in-place edit.
    fn rebuild_array_field(&mut self, row: usize, field: &str, value: &Json) -> Result<(), crate::DbError> {
        // Decode every cell first, then build a fresh column from that.
        let mut cells: Vec<Json> = Vec::with_capacity(self.rows);
        for r in 0..self.rows {
            let cell = match self.cols.get(field) {
                Some(c) if !c.is_null(r) => c.value_json(r).unwrap_or(Json::Null),
                _ => Json::Null,
            };
            cells.push(cell);
        }
        if let Some(slot) = cells.get_mut(row) {
            *slot = value.clone();
        }

        // Empty arrays are neutral; the first non-empty array establishes the
        // column's scalar/object shape.
        let first = cells.iter().find_map(|c| match c { Json::Arr(a) => a.first(), _ => None });
        let mut fresh = if matches!(first, Some(Json::Obj(_))) {
            Col::ObjArr { start: vec![0], fields: Vec::new(), null: Vec::new() }
        } else {
            let child = first.map(empty_scalar_col).unwrap_or_else(|| Col::Dict {
                ids: Vec::new(), dict: Vec::new(), lookup: HashMap::new(), null: Vec::new(),
            });
            Col::Arr { start: Vec::with_capacity(self.rows + 1), child: Box::new(child), null: Vec::new() }
        };
        for cell in &cells {
            if matches!(cell, Json::Arr(_)) {
                let before = fresh.rows();
                if !fresh.push_json(cell) {
                    if fresh.rows() == before { fresh.push_null(); }
                    self.type_conflicts += 1;
                }
            } else {
                fresh.push_null();
            }
        }
        self.cols.insert(field.to_string(), fresh);
        Ok(())
    }

    fn backfill(&mut self) {
        let rows = self.rows;
        for name in self.order.clone() {
            if let Some(c) = self.cols.get_mut(&name) {
                while c.rows() < rows {
                    c.push_null();
                }
            }
        }
    }

    /// Append a row's columns; the pk and `live` are the caller's job
    /// (`store::apply_insert`), because they need duplicate detection first.
    pub(crate) fn insert_row(&mut self, doc: &Json) -> Result<usize, crate::DbError> {
        // Flatten first: nested objects become dotted column names. Every
        // validation rule (field-name shape, `_id` type, array rejection)
        // lives in `flatten`, so there is one definition, not four.
        crate::columns::validate_storable(doc, "")?;
        let mut kv: Vec<(String, Json)> = Vec::new();
        crate::columns::flatten(&mut kv, "", doc)?;
        for (k, v) in &kv {
            if k == "_id" {
                // Any non-scalar key collides in the pk index and cannot
                // round-trip, so reject it rather than store an unreachable row.
                if !id_is_valid(v) {
                    return Err(crate::DbError::UnsupportedField(
                        "_id must be a string, int, float, or bool".into(),
                    ));
                }
            }
        }
        if kv.len() > 255 {
            return Err(crate::DbError::UnsupportedField("more than 255 fields".into()));
        }
        self.backfill();
        // Empty arrays have no inherent scalar/object subtype. If earlier
        // rows contributed only empty scalar-shaped arrays, promote that
        // column when the first object array arrives; offsets/nulls remain
        // valid and every prior row is still empty/null.
        for (name, value) in &kv {
            let object_array = matches!(value, Json::Arr(items) if items.iter().any(|v| matches!(v, Json::Obj(_))));
            let promotable = matches!(self.cols.get(name), Some(Col::Arr { child, .. }) if child.rows() == 0);
            if object_array && promotable {
                if let Some(Col::Arr { start, null, .. }) = self.cols.remove(name) {
                    self.cols.insert(name.clone(), Col::ObjArr { start, fields: Vec::new(), null });
                }
            }
        }
        let row = self.rows;
        for name in self.order.clone() {
            let found = kv.iter().find(|(k, _)| *k == name).map(|(_, v)| v);
            let mut conflict = false;
            if let Some(c) = self.cols.get_mut(&name) {
                // The string->id map is not rebuilt at decode time, so an
                // insert must materialise it before appending a new value.
                c.ensure_lookup();
                match found {
                    Some(v) if !matches!(v, Json::Null) => {
                        let before = c.rows();
                        if !c.push_json(v) {
                            if c.rows() == before { c.push_null(); }
                            conflict = true;
                        }
                    }
                    _ => c.push_null(),
                }
            }
            if conflict {
                self.type_conflicts += 1;
            }
        }
        // `kv` is now owned (flatten built it), so `k` is a `String`: the
        // HashMap lookups need a &str view, not the String itself.
        for (k, v) in kv {
            let key = k.as_str();
            if self.cols.contains_key(key) || matches!(v, Json::Null) {
                continue;
            }
            self.ensure_col(key, &v);
            if let Some(c) = self.cols.get_mut(key) {
                while c.rows() < row {
                    c.push_null();
                }
                let before = c.rows();
                if !c.push_json(&v) {
                    if c.rows() == before { c.push_null(); }
                    self.type_conflicts += 1;
                }
            }
        }
        self.rows += 1;
        set_bit(&mut self.deleted, row, false);
        Ok(row)
    }

    /// In-place `$set`/`$unset`. Adding a field materializes a new column
    /// backfilled with nulls (SPEC §4.3).
    pub(crate) fn set_field(&mut self, row: usize, field: &str, value: &Json) -> Result<(), crate::DbError> {
        if field == "_id" {
            return Err(crate::DbError::UnsupportedField("_id is immutable".into()));
        }
        // `$set: {"a": {"b": 1}}` writes column `a.b`, exactly as an insert of
        // the same document would. Without this the object reached set_json,
        // which cannot represent it and stored a silent null.
        if matches!(value, Json::Obj(_)) {
            // No trailing '.': flatten joins with exactly one separator, so
            // `format!("{}.", field)` would produce "a..b".
            let mut flat: Vec<(String, Json)> = Vec::new();
            flatten(&mut flat, field, value)?;
            if flat.is_empty() {
                // `{"a": {}}` sets nothing; it is not an error.
                return Ok(());
            }
            for (name, v) in flat {
                self.set_field(row, &name, &v)?;
            }
            return Ok(());
        }
        if !self.cols.contains_key(field) {
            if matches!(value, Json::Null) {
                return Ok(());
            }
            let seed = value.clone();
            self.ensure_col(field, &seed);
            let target = self.rows;
            if let Some(c) = self.cols.get_mut(field) {
                while c.rows() < target {
                    c.push_null();
                }
            }
        }
        if matches!(value, Json::Arr(_))
            || (matches!(value, Json::Null)
                && matches!(self.cols.get(field), Some(Col::Arr { .. } | Col::ObjArr { .. })))
        {
            self.rebuild_array_field(row, field, value)?;
            return Ok(());
        }
        let mut conflict = false;
        if let Some(c) = self.cols.get_mut(field) {
            if matches!(value, Json::Null) {
                c.unset(row);
            } else if !c.set_json(row, value) {
                conflict = true;
            }
        }
        if conflict {
            self.type_conflicts += 1;
        }
        Ok(())
    }

    pub fn row_json(&self, row: usize) -> Json {
        let mut flat: Vec<(&str, Json)> = Vec::with_capacity(self.order.len());
        for name in &self.order {
            let Some(c) = self.cols.get(name) else { continue };
            if c.is_null(row) {
                continue;
            }
            if let Some(v) = c.value_json(row) {
                flat.push((name.as_str(), v));
            }
        }
        unflatten(&flat)
    }

    /// Drop tombstones, rebuild densely, forget dead dictionary entries.
    /// Rebuild without tombstones, dead dictionary entries or dead pk keys.
    ///
    /// Copies column slots directly. The obvious implementation decodes every
    /// row to a `Json` and re-inserts it, which allocates a document per row
    /// purely to move bytes between columns; on 1M rows that was 2337 ms of a
    /// 2792 ms compaction, with encoding itself only 28 ms.
    pub fn vacuum(&self) -> Collection {
        let mut out = Collection::new(&self.name);
        out.order = self.order.clone();
        // Vacuum builds a fresh Collection, so every derived structure has to
        // be carried across explicitly. `index_names` is a *persisted
        // definition*, not derived, so dropping it here meant createIndex
        // followed by compact -- which is exactly what create_index does --
        // silently erased the index it had just been asked to save.
        out.index_names = self.index_names.clone();
        // Rows that survive, in order, and where each one lands.
        let keep: Vec<usize> = (0..self.rows)
            .filter(|r| !get_bit(&self.deleted, *r))
            .collect();
        let n = keep.len();
        out.rows = n;
        out.live = n;
        let words = (n + 63) / 64;

        // Per column: copy the kept slots and, for dicts, renumber the
        // dictionary so dead entries disappear.
        for name in &self.order {
            let Some(col) = self.cols.get(name) else { continue };
            let null_src = col.null_mask();
            let mut null = vec![0u64; words];
            let newcol = match col {
                Col::Int { v, .. } => {
                    let mut out_v = Vec::with_capacity(n);
                    for (dst, src) in keep.iter().enumerate() {
                        if get_bit(null_src, *src) {
                            set_bit(&mut null, dst, true);
                        }
                        out_v.push(v.get(*src).copied().unwrap_or(0));
                    }
                    Col::Int { v: out_v, null }
                }
                Col::Float { v, .. } => {
                    let mut out_v = Vec::with_capacity(n);
                    for (dst, src) in keep.iter().enumerate() {
                        if get_bit(null_src, *src) {
                            set_bit(&mut null, dst, true);
                        }
                        out_v.push(v.get(*src).copied().unwrap_or(0.0));
                    }
                    Col::Float { v: out_v, null }
                }
                Col::Bool { bits, .. } => {
                    let mut out_bits = vec![0u64; words];
                    for (dst, src) in keep.iter().enumerate() {
                        if get_bit(null_src, *src) {
                            set_bit(&mut null, dst, true);
                        }
                        if get_bit(bits, *src) {
                            set_bit(&mut out_bits, dst, true);
                        }
                    }
                    Col::Bool { bits: out_bits, len: n, null }
                }
                Col::Dict { ids, dict, .. } => {
                    // An id survives only if some kept row uses it.
                    let mut remap = vec![u32::MAX; dict.len()];
                    let mut new_dict: Vec<String> = Vec::new();
                    let mut lookup = std::collections::HashMap::new();
                    let mut out_ids = Vec::with_capacity(n);
                    for (dst, src) in keep.iter().enumerate() {
                        if get_bit(null_src, *src) {
                            set_bit(&mut null, dst, true);
                            out_ids.push(0);
                            continue;
                        }
                        let id = ids.get(*src).copied().unwrap_or(0) as usize;
                        let mapped = match remap.get(id).copied() {
                            Some(m) if m != u32::MAX => m,
                            _ => {
                                let m = new_dict.len() as u32;
                                let s = dict.get(id).cloned().unwrap_or_default();
                                lookup.insert(s.clone(), m);
                                new_dict.push(s);
                                if let Some(slot) = remap.get_mut(id) {
                                    *slot = m;
                                }
                                m
                            }
                        };
                        out_ids.push(mapped);
                    }
                    Col::Dict { ids: out_ids, dict: new_dict, lookup, null }
                }
                Col::Arr { start, child, .. } => {
                    // Arrays are not handled by the slot-copy fast path: their
                    // child buffer has to be re-sliced, because dropping a row
                    // changes which child entries are reachable. Rebuild from
                    // the surviving ranges. This is the one column type where
                    // vacuum is O(children) rather than O(rows), which is
                    // inherent to the representation, not an oversight.
                    let mut out_start: Vec<u32> = Vec::with_capacity(n + 1);
                    let mut new_child: Option<Col> = None;
                    out_start.push(0);
                    for src in &keep {
                        if get_bit(null_src, *src) {
                            set_bit(&mut null, out_start.len() - 1, true);
                            out_start.push(new_child.as_ref().map(|c| c.rows() as u32).unwrap_or(0));
                            continue;
                        }
                        let a = start.get(*src).copied().unwrap_or(0) as usize;
                        let b = start.get(*src + 1).copied().unwrap_or(0) as usize;
                        for i in a..b {
                            let v = child.value_json(i).unwrap_or(Json::Null);
                            match new_child.as_mut() {
                                Some(c) => {
                                    let before = c.rows();
                                    if !c.push_json(&v) && c.rows() == before {
                                        c.push_null();
                                    }
                                }
                                None => {
                                    let mut c = Col::Dict { ids: Vec::new(), dict: Vec::new(), lookup: HashMap::new(), null: Vec::new() };
                                    let before = c.rows();
                                    if !c.push_json(&v) && c.rows() == before {
                                        c.push_null();
                                    }
                                    new_child = Some(c);
                                }
                            }
                        }
                        out_start.push(new_child.as_ref().map(|c| c.rows() as u32).unwrap_or(0));
                    }
                    let child = new_child.unwrap_or(Col::Dict { ids: Vec::new(), dict: Vec::new(), lookup: HashMap::new(), null: Vec::new() });
                    Col::Arr { start: out_start, child: Box::new(child), null }
                }
                Col::ObjArr { .. } => {
                    let mut rebuilt = Col::ObjArr { start: vec![0], fields: Vec::new(), null: Vec::new() };
                    for src in &keep {
                        if get_bit(null_src, *src) {
                            rebuilt.push_null();
                        } else if let Some(value) = col.value_json(*src) {
                            let before = rebuilt.rows();
                            if !rebuilt.push_json(&value) && rebuilt.rows() == before { rebuilt.push_null(); }
                        } else {
                            rebuilt.push_null();
                        }
                    }
                    rebuilt
                }
            };
            out.cols.insert(name.clone(), newcol);
        }

        // Rebuild the pk from the surviving `_id` rows only.
        if let Some(Col::Int { v, null }) = out.cols.get("_id") {
            let mut pk = PkIndex::with_capacity(n);
            for r in 0..n {
                if !get_bit(null, r) {
                    if let Some(id) = v.get(r) {
                        pk.insert(id_hash_int(*id), r as u32);
                    }
                }
            }
            out.pk = pk;
        } else if let Some(Col::Dict { ids, dict, null, .. }) = out.cols.get("_id") {
            let mut pk = PkIndex::with_capacity(n);
            for r in 0..n {
                if !get_bit(null, r) {
                    if let Some(s) = ids.get(r).and_then(|id| dict.get(*id as usize)) {
                        pk.insert(id_hash_str(s), r as u32);
                    }
                }
            }
            out.pk = pk;
        }
        out
    }
}

fn empty_scalar_col(seed: &Json) -> Col {
    match seed {
        Json::Int(_) => Col::Int { v: Vec::new(), null: Vec::new() },
        Json::Float(_) => Col::Float { v: Vec::new(), null: Vec::new() },
        Json::Bool(_) => Col::Bool { bits: Vec::new(), len: 0, null: Vec::new() },
        _ => Col::Dict { ids: Vec::new(), dict: Vec::new(), lookup: HashMap::new(), null: Vec::new() },
    }
}

impl Col {
    pub(crate) fn push_null(&mut self) {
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
            Col::Bool { bits, len, null } => {
                set_bit(bits, n, false);
                set_bit(null, n, true);
                *len += 1;
            }
            Col::Dict { ids, null, .. } => {
                ids.push(0);
                set_bit(null, n, true);
            }
            Col::Arr { start, child, null } => {
                let end = child.rows() as u32;
                if start.len() < n + 2 {
                    start.resize(n + 2, end);
                }
                start[n] = end;
                start[n + 1] = end;
                set_bit(null, n, true);
            }
            Col::ObjArr { start, fields: _, null } => {
                let end = start.last().copied().unwrap_or(0);
                if start.len() < n + 2 {
                    start.resize(n + 2, end);
                }
                start[n] = end;
                start[n + 1] = end;
                set_bit(null, n, true);
            }
        }
    }

    /// Append a value; false means type conflict (stored as null).
    pub(crate) fn push_json(&mut self, j: &Json) -> bool {
        let n = self.rows();
        match self {
            Col::Int { v, null } => match j {
                Json::Int(i) => {
                    v.push(*i);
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
                _ => {
                    v.push(0.0);
                    set_bit(null, n, true);
                    false
                }
            },
            Col::Bool { bits, len, null } => match j {
                Json::Bool(b) => {
                    set_bit(bits, n, *b);
                    set_bit(null, n, false);
                    *len += 1;
                    true
                }
                _ => {
                    set_bit(bits, n, false);
                    set_bit(null, n, true);
                    *len += 1;
                    false
                }
            },
            Col::Arr { start, child, null } => match j {
                Json::Arr(items) => {
                    // Validate the whole array before touching the child
                    // buffer: a partly-pushed array would leave orphan child
                    // rows that no offset range covers.
                    if items.iter().any(|i| matches!(i, Json::Obj(_) | Json::Arr(_))) {
                        return false;
                    }
                    // Every element becomes a child row; the offset for the
                    // *next* row is recorded so the slice is a range.
                    let begin = child.rows() as u32;
                    for item in items {
                        // A type mismatch against the child becomes a child
                        // null, not a refused row: mixed arrays are typed by
                        // their first element (documented v2 limit).
                        let before = child.rows();
                        if !child.push_json(item) && child.rows() == before {
                            child.push_null();
                        }
                    }
                    // `start` holds rows+1 offsets, so writing row n needs
                    // indices n AND n+1: resize to len n+2, not n+1.
                    if start.len() < n + 2 {
                        start.resize(n + 2, begin);
                    }
                    start[n] = begin;
                    start[n + 1] = child.rows() as u32;
                    set_bit(null, n, false);
                    true
                }
                Json::Null => {
                    let end = child.rows() as u32;
                    if start.len() < n + 2 {
                        start.resize(n + 2, end);
                    }
                    start[n] = end;
                    start[n + 1] = end;
                    set_bit(null, n, true);
                    false
                }
                _ => false,
            },
            Col::ObjArr { start, fields, null } => match j {
                Json::Arr(items) => {
                    let mut elements: Vec<Vec<(String, Json)>> = Vec::with_capacity(items.len());
                    for item in items {
                        let mut flat = Vec::new();
                        if flatten_object_element(&mut flat, "", item).is_err() { return false; }
                        elements.push(flat);
                    }
                    let begin = start.last().copied().unwrap_or(0);
                    let mut element_row = begin as usize;
                    let mut conflict = false;
                    for flat in &elements {
                        for (name, col) in fields.iter_mut() {
                            match flat.iter().find(|(k, _)| k.as_str() == name.as_str()).map(|(_, v)| v) {
                                Some(Json::Null) | None => col.push_null(),
                                Some(value) => { if !col.push_json(value) { conflict = true; } }
                            }
                        }
                        for (name, value) in flat {
                            if matches!(value, Json::Null) || fields.iter().any(|(k, _)| k == name) { continue; }
                            let mut col = empty_scalar_col(value);
                            while col.rows() < element_row { col.push_null(); }
                            let _ = col.push_json(value);
                            fields.push((name.clone(), col));
                        }
                        element_row += 1;
                    }
                    let end = element_row as u32;
                    if start.len() < n + 2 { start.resize(n + 2, begin); }
                    start[n] = begin;
                    start[n + 1] = end;
                    set_bit(null, n, false);
                    !conflict
                }
                Json::Null => {
                    let end = start.last().copied().unwrap_or(0);
                    if start.len() < n + 2 { start.resize(n + 2, end); }
                    start[n] = end;
                    start[n + 1] = end;
                    set_bit(null, n, true);
                    false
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
                    ids.push(id);
                    set_bit(null, n, false);
                    true
                }
                _ => {
                    ids.push(0);
                    set_bit(null, n, true);
                    false
                }
            },
        }
    }

    pub(crate) fn set_json(&mut self, row: usize, j: &Json) -> bool {
        match self {
            Col::Int { v, null } => match j {
                Json::Int(i) => {
                    if let Some(s) = v.get_mut(row) {
                        *s = *i;
                    }
                    set_bit(null, row, false);
                    true
                }
                _ => false,
            },
            Col::Float { v, null } => match j {
                Json::Float(f) => {
                    if let Some(s) = v.get_mut(row) {
                        *s = *f;
                    }
                    set_bit(null, row, false);
                    true
                }
                Json::Int(i) => {
                    if let Some(s) = v.get_mut(row) {
                        *s = *i as f64;
                    }
                    set_bit(null, row, false);
                    true
                }
                _ => false,
            },
            Col::Bool { bits, null, .. } => match j {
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
                    if let Some(slot) = ids.get_mut(row) {
                        *slot = id;
                    }
                    set_bit(null, row, false);
                    true
                }
                _ => false,
            },
            // An array needs its offsets rewritten and the child buffer
            // resized, which an in-place slot write cannot do. `set_field`
            // rebuilds the column for this case instead.
            Col::Arr { .. } | Col::ObjArr { .. } => false,
        }
    }

    pub(crate) fn unset(&mut self, row: usize) {
        match self {
            Col::Int { v, null } => {
                if let Some(s) = v.get_mut(row) {
                    *s = 0;
                }
                set_bit(null, row, true);
            }
            Col::Float { v, null } => {
                if let Some(s) = v.get_mut(row) {
                    *s = 0.0;
                }
                set_bit(null, row, true);
            }
            Col::Bool { bits, null, .. } => {
                set_bit(bits, row, false);
                set_bit(null, row, true);
            }
            Col::Dict { ids, null, .. } => {
                if let Some(s) = ids.get_mut(row) {
                    *s = 0;
                }
                set_bit(null, row, true);
            }
            Col::Arr { start, null, .. } | Col::ObjArr { start, null, .. } => {
                // Point the row at an empty range: null, not a stale slice.
                let end = start.get(row).copied().unwrap_or(0);
                if let Some(s) = start.get_mut(row) { *s = end; }
                if let Some(s) = start.get_mut(row + 1) { *s = end; }
                set_bit(null, row, true);
            }
        }
    }

    pub(crate) fn value_json(&self, row: usize) -> Option<Json> {
        match self {
            Col::Int { v, .. } => v.get(row).map(|x| Json::Int(*x)),
            Col::Float { v, .. } => v.get(row).map(|x| Json::Float(*x)),
            Col::Bool { bits, .. } => Some(Json::Bool(get_bit(bits, row))),
            Col::Dict { ids, dict, .. } => Some(Json::Str(
                dict.get(ids.get(row).copied().unwrap_or(0) as usize).cloned().unwrap_or_default(),
            )),
            Col::Arr { start, child, .. } => {
                let a = start.get(row).copied()? as usize;
                let b = start.get(row + 1).copied()? as usize;
                let mut out = Vec::with_capacity(b.saturating_sub(a));
                for i in a..b {
                    out.push(child.value_json(i)?);
                }
                Some(Json::Arr(out))
            }
            Col::ObjArr { start, fields, .. } => {
                let a = start.get(row).copied()? as usize;
                let b = start.get(row + 1).copied()? as usize;
                let mut out = Vec::with_capacity(b.saturating_sub(a));
                for element in a..b {
                    let mut flat: Vec<(&str, Json)> = Vec::new();
                    for (name, col) in fields {
                        if !col.is_null(element) {
                            if let Some(value) = col.value_json(element) {
                                flat.push((name.as_str(), value));
                            }
                        }
                    }
                    out.push(unflatten(&flat));
                }
                Some(Json::Arr(out))
            }
        }
    }
}

impl Collection {
    /// Live row count. Named method so tests can use it via `map`.
    pub fn live_rows(&self) -> usize {
        self.live
    }
}

#[cfg(test)]
mod column_shape_tests {
    use super::*;
    use crate::json;

    /// A bool column's row count is its *rows*, not its word capacity.
    ///
    /// `Col::rows()` used to return `null.len() * 64` for `Bool`, so the first
    /// `push_null` wrote at slot `64 * rows` and every later append treated
    /// the column as 64x longer. A 1M-row collection reported a 64M-row bool
    /// column, and the encode path wrote the padded length.
    #[test]
    fn bool_column_tracks_true_row_count() {
        let mut c = Collection::new("t");
        for i in 0..100 {
            c.insert_row(&json::parse(
                format!(r#"{{"_id":{},"f":{}}}"#, i, i % 2 == 0).as_bytes(),
            )
            .expect("parse"))
            .expect("insert");
        }
        let f = c.col("f").expect("column");
        assert_eq!(f.rows(), 100, "row count, not word capacity");
        assert!(matches!(f, Col::Bool { .. }));
        // And the values are where we put them.
        for i in 0..100 {
            assert!(!f.is_null(i), "row {} must not be null", i);
        }
        assert_eq!(c.rows, 100, "collection agrees");
    }

    #[test]
    fn object_array_validation_rejects_mixed_and_nested_shapes_atomically() {
        let mut c = Collection::new("t");
        let invalid = [
            br#"{"_id":1,"items":[{"x":1},2]}"#.as_slice(),
            br#"{"_id":1,"items":[{"x":[1,2]}]}"#.as_slice(),
            br#"{"_id":1,"items":[[1,2]]}"#.as_slice(),
        ];
        for bytes in invalid {
            let doc = json::parse(bytes).expect("parse");
            assert!(validate_storable(&doc, "").is_err());
            assert!(c.insert_row(&doc).is_err());
            assert_eq!(c.rows, 0, "invalid input must not partially append columns");
        }
    }

    #[test]
    fn object_array_columns_round_trip_promote_empty_and_vacuum() {
        let mut c = Collection::new("t");
        c.insert_row(&json::parse(br#"{"_id":1,"items":[],"tags":["pre"]}"#).expect("parse"))
            .expect("empty array row");
        c.insert_row(&json::parse(br#"{"_id":2,"items":[{"name":"Ada","profile":{"active":true}},{"name":"Lin","age":7}],"tags":["x","y"]}"#).expect("parse"))
            .expect("object array promotes prior empties");
        c.insert_row(&json::parse(br#"{"_id":3,"items":[],"tags":["z"]}"#).expect("parse"))
            .expect("empty object array");
        let items = c.col("items").expect("items column");
        assert!(matches!(items, Col::ObjArr { .. }));
        assert_eq!(items.value_json(0), Some(json::parse(b"[]").expect("parse")));
        assert_eq!(items.value_json(1), Some(json::parse(br#"[{"name":"Ada","profile":{"active":true}},{"name":"Lin","age":7}]"#).expect("parse")));
        assert_eq!(items.value_json(2), Some(json::parse(b"[]").expect("parse")));
        assert_eq!(c.row_json(1).get("tags"), Some(&json::parse(br#"["x","y"]"#).expect("parse")));
        if let Some(Col::ObjArr { fields, .. }) = c.cols.get("items") {
            assert_eq!(fields.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), vec!["name", "profile.active", "age"]);
            assert!(fields.iter().all(|(_, child)| child.rows() == 2));
        }
        set_bit(&mut c.deleted, 0, true);
        c.live = 2;
        let compacted = c.vacuum();
        assert_eq!(compacted.row_json(0).get("items"), Some(&json::parse(br#"[{"name":"Ada","profile":{"active":true}},{"name":"Lin","age":7}]"#).expect("parse")));
        assert_eq!(compacted.row_json(0).get("tags"), Some(&json::parse(br#"["x","y"]"#).expect("parse")));
        assert_eq!(compacted.row_json(1).get("items"), Some(&json::parse(b"[]").expect("parse")));
    }

    #[test]
    fn object_array_set_unset_rebuilds_offsets_without_shifting_neighbours() {
        let mut c = Collection::new("t");
        for bytes in [
            br#"{"_id":1,"items":[{"x":1},{"x":2}]}"#.as_slice(),
            br#"{"_id":2,"items":[{"x":9}]}"#.as_slice(),
        ] {
            c.insert_row(&json::parse(bytes).expect("parse")).expect("insert");
        }
        let replacement = json::parse(br#"[{"x":4}]"#).expect("parse");
        c.set_field(0, "items", &replacement).expect("set array");
        assert_eq!(c.row_json(0).get("items"), Some(&replacement));
        assert_eq!(c.row_json(1).get("items"), Some(&json::parse(br#"[{"x":9}]"#).expect("parse")));
        c.set_field(0, "items", &Json::Null).expect("unset array");
        assert_eq!(c.row_json(0).get("items"), None);
        assert_eq!(c.row_json(1).get("items"), Some(&json::parse(br#"[{"x":9}]"#).expect("parse")));
        let empty = json::parse(b"[]").expect("parse");
        c.set_field(0, "items", &empty).expect("set empty");
        assert_eq!(c.row_json(0).get("items"), Some(&empty));
        assert_eq!(c.row_json(1).get("items"), Some(&json::parse(br#"[{"x":9}]"#).expect("parse")));
    }

    /// Vacuum must preserve every surviving row exactly, and drop the rest.
    ///
    /// It copies column slots directly now instead of decoding each row to a
    /// `Json` and re-inserting, so this is the test that proves the shortcut
    /// is behaviour-preserving.
    #[test]
    fn vacuum_preserves_surviving_rows() {
        let mut c = Collection::new("t");
        for i in 0..50 {
            c.insert_row(&json::parse(
                format!(
                    r#"{{"_id":{},"n":{},"s":"v{}","f":{},"b":{}}}"#,
                    i,
                    i * 10,
                    i % 3,
                    // Always print a fractional part so the parser produces
                    // Json::Float, not Json::Int.
                    format!("{:.1}", i as f64 / 2.0 + 0.5),
                    i % 2 == 0
                )
                .as_bytes(),
            )
            .expect("parse"))
            .expect("insert");
        }
        // Tombstone every third row (the same effect `apply_delete` has).
        // `insert_row` maintains neither the pk nor `live` — that is
        // `apply_insert`'s job — so both are set here by hand.
        let mut expect: Vec<(i64, i64, String, f64, bool)> = Vec::new();
        for i in 0..50usize {
            if i % 3 == 0 {
                set_bit(&mut c.deleted, i, true);
            } else {
                expect.push((
                    i as i64,
                    i as i64 * 10,
                    format!("v{}", i % 3),
                    i as f64 / 2.0 + 0.5,
                    i % 2 == 0,
                ));
            }
        }
        c.live = expect.len();
        assert_eq!(c.live, expect.len());
        // Diagnostic: every field must exist as a column before vacuuming.
        let mut before = c.order.clone();
        before.sort();
        assert_eq!(
            before,
            vec!["_id".to_string(), "b".to_string(), "f".to_string(), "n".to_string(), "s".to_string()],
            "columns created by insert_row"
        );
        let v = c.vacuum();
        let mut after = v.order.clone();
        after.sort();
        assert_eq!(after, before, "vacuum must keep every column");
        assert_eq!(v.live, expect.len(), "live preserved");
        assert_eq!(v.rows, expect.len(), "tombstones dropped");
        assert!(v.invariant_holds());
        for (row, (id, n, s, f, b)) in expect.iter().enumerate() {
            let doc = v.row_json(row);
            assert_eq!(doc.get("_id").and_then(|x| x.as_i64()), Some(*id), "row {}", row);
            assert_eq!(doc.get("n").and_then(|x| x.as_i64()), Some(*n), "row {}", row);
            assert_eq!(
                doc.get("s").and_then(|x| x.as_str()),
                Some(s.as_str()),
                "row {}",
                row
            );
            assert_eq!(doc.get("f").and_then(|x| x.as_f64()), Some(*f), "row {}", row);
            assert_eq!(
                doc.get("b"),
                Some(&Json::Bool(*b)),
                "row {}",
                row
            );
        }
    }

    /// A dict column decodes without its string->id map, and still resolves
    /// literals and accepts new values.
    #[test]
    fn dict_lookup_survives_a_deferred_map() {
        let mut c = Collection::new("t");
        for (i, s) in ["a", "b", "a"].iter().enumerate() {
            c.insert_row(&json::parse(
                format!(r#"{{"_id":{},"k":"{}"}}"#, i, s).as_bytes(),
            )
            .expect("parse"))
            .expect("insert");
        }
        if let Some(Col::Dict { lookup, .. }) = c.cols.get("k") {
            assert_eq!(lookup.len(), 2, "insert keeps the map up to date");
        }
        // Simulate a decode: empty map, populated dict.
        if let Some(Col::Dict { lookup, .. }) = c.cols.get_mut("k") {
            lookup.clear();
        }
        let k = c.col("k").expect("column");
        assert_eq!(k.lookup_id("b"), Some(1), "linear fallback finds the id");
        assert_eq!(k.lookup_id("zzz"), None);
        // And a further insert rebuilds the map rather than duplicating ids.
        c.insert_row(&json::parse(br#"{"_id":9,"k":"a"}"#).expect("parse"))
            .expect("insert");
        match c.cols.get("k") {
            Some(Col::Dict { dict, lookup, .. }) => {
                assert_eq!(dict.len(), 2, "no duplicate dictionary entry");
                assert_eq!(lookup.len(), 2, "map rebuilt");
            }
            _ => panic!("expected dict"),
        }
    }
}
