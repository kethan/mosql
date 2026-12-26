//! Secondary equality indexes (SPEC §5.5).
//!
//! Every non-`_id` query used to be a full scan: `Rows` starts at row 0 and
//! walks. At 1M rows that is 3.2 ms, which is fine; at 100M a point lookup is
//! 320 ms where an indexed store is sub-microsecond. The cost is a complexity
//! class, and no amount of work in the scan loop fixes it.
//!
//! This is deliberately **equality only**. It answers the shape users actually
//! issue — "find the document whose `email` is X" — and it is honest about
//! what it cannot do: ranges still scan. A B-tree would cover ranges, but it
//! is a much larger change (ordering, splits, format) and the equality case is
//! where the orders of magnitude are.
//!
//! The index lives in memory and is rebuilt on open. That is a real trade: a
//! persisted index would remove the rebuild cost, but it would add a second
//! on-disk structure to keep correct, and the current win is that the *query*
//! stops being O(n) — the rebuild is O(n) once per open, not per query. Do not
//! mistake this for a persisted index; the cold-open cost of a session that
//! does one indexed lookup is unchanged.

use std::collections::HashMap;

use crate::columns::{id_hash, Col};
use crate::json::Json;

/// Rows per distinct value, kept as a sorted `Vec<u32>`.
///
/// Sorted because a scan over an index must produce rows in ascending order
/// for the output to be deterministic (and to match the full-scan path's
/// order, which the tests compare against).
pub type RowList = Vec<u32>;

/// One field's equality index: value hash -> the rows that hold that value.
#[derive(Debug, Default, Clone)]
pub struct HashIndex {
    /// Hash of the field value to its rows. Equality is decided on the hash,
    /// not on the original value: the row list is validated against the real
    /// column before use, so a hash collision costs a re-check, never a wrong
    /// row.
    map: HashMap<u64, RowList>,
    /// Rows indexed, for the "is this worth using" decision and for tests.
    entries: usize,
}

impl HashIndex {
    pub fn new() -> HashIndex {
        HashIndex::default()
    }

    pub fn entries(&self) -> usize {
        self.entries
    }

    pub fn is_empty(&self) -> bool {
        self.entries == 0
    }

    /// Build from a column, skipping tombstones and nulls.
    pub fn build(col: &Col, deleted: &[u64], rows: usize) -> HashIndex {
        let mut idx = HashIndex::new();
        for row in 0..rows {
            if crate::columns::get_bit(deleted, row) {
                continue;
            }
            let Some(v) = col.value_json(row) else { continue };
            if col.is_null(row) {
                continue;
            }
            idx.insert_value(&v, row as u32);
        }
        idx
    }

    fn insert_value(&mut self, value: &Json, row: u32) {
        let h = crate::columns::id_hash(value);
        let list = self.map.entry(h).or_default();
        // Keep sorted; appends are the common case (fresh rows at the end).
        match list.last() {
            Some(last) if *last < row => list.push(row),
            _ => {
                if let Err(pos) = list.binary_search(&row) {
                    list.insert(pos, row);
                }
            }
        }
        self.entries += 1;
    }

    /// Candidate rows for `value`. The caller must re-check the column,
    /// because a hash match is not an equality match.
    pub fn probe(&self, value: &Json) -> &[u32] {
        match self.map.get(&crate::columns::id_hash(value)) {
            Some(v) => v.as_slice(),
            None => &[],
        }
    }


    pub fn add(&mut self, value: &Json, row: u32) {
        self.insert_value(value, row);
    }

    pub fn remove(&mut self, value: &Json, row: u32) {
        let h = id_hash(value);
        if let Some(list) = self.map.get_mut(&h) {
            if let Ok(pos) = list.binary_search(&row) {
                list.remove(pos);
                self.entries -= 1;
            }
            if list.is_empty() {
                self.map.remove(&h);
            }
        }
    }

    /// Drop every row >= `first` and renumber. Used by vacuum, which packs
    /// rows densely, so a full rebuild is simpler and cannot drift.
    pub fn rebuild_from(&mut self, col: &Col, deleted: &[u64], rows: usize) {
        *self = HashIndex::build(col, deleted, rows);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::columns::{set_bit, Collection};

    fn coll_with(vals: &[(&str, i64)]) -> Collection {
        let mut c = Collection::new("t");
        for (i, (name, n)) in vals.iter().enumerate() {
            let doc = crate::json::parse(
                format!(r#"{{"_id":{},"name":"{}","n":{}}}"#, i, name, n).as_bytes(),
            )
            .expect("json");
            let row = c.insert_row(&doc).expect("row");
            c.pk.insert(crate::columns::id_hash(&Json::Int(i as i64)), row as u32);
            c.live += 1;
        }
        c
    }

    #[test]
    fn probe_finds_the_indexed_rows() {
        let c = coll_with(&[("ann", 1), ("bob", 2), ("ann", 3)]);
        let col = c.col("name").expect("col");
        let idx = HashIndex::build(col, &c.deleted, c.rows);
        assert_eq!(idx.entries(), 3);
        let rows = idx.probe(&Json::Str("ann".into()));
        assert_eq!(rows, &[0, 2]);
        assert!(idx.probe(&Json::Str("zed".into())).is_empty());
    }

    #[test]
    fn tombstones_are_not_indexed() {
        let mut c = coll_with(&[("ann", 1), ("bob", 2)]);
        set_bit(&mut c.deleted, 0, true);
        let col = c.col("name").expect("col");
        let idx = HashIndex::build(col, &c.deleted, c.rows);
        assert_eq!(idx.entries(), 1);
        assert!(idx.probe(&Json::Str("ann".into())).is_empty());
    }

    #[test]
    fn remove_drops_the_row_and_the_key() {
        let mut idx = HashIndex::new();
        idx.add(&Json::Str("a".into()), 5);
        idx.add(&Json::Str("a".into()), 7);
        idx.remove(&Json::Str("a".into()), 5);
        assert_eq!(idx.probe(&Json::Str("a".into())), &[7]);
        idx.remove(&Json::Str("a".into()), 7);
        assert!(idx.probe(&Json::Str("a".into())).is_empty());
        assert_eq!(idx.entries(), 0);
    }
}
