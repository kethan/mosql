//! WAL frames, replay, snapshot codec and the 32-byte file header (SPEC §6).
//!
//! Frame: `MAGIC "TFM1" | payload_len u32 | crc32c | payload`, payload
//! `BEGIN | txid | op* | COMMIT`. A frame applies iff it is complete, its crc
//! matches, and it is BEGIN..COMMIT-delimited; the first bad frame ends replay.
//! A bad header/snapshot is fatal; a bad tail never is (SPEC §6.4).

use crate::columns::{get_bit, Collection};
use crate::json::Json;
use crate::tx::{OpKind, StagedOp};
use crate::DbError;
use std::collections::HashMap;

pub const FRAME_MAGIC: u32 = 0x314d_4654; // "TFM1" LE
pub const TX_BEGIN: u8 = 0x01;
pub const TX_COMMIT: u8 = 0xFF;
pub const HEADER_LEN: usize = 32;
/// Current WAL/JSON codec. v2 adds column tag 4 (`Col::Arr`); snapshot
/// format v3 independently adds tag 5 for object arrays.
/// Readers accept 1..=this; writers always emit this.
pub const FORMAT_VERSION: u32 = 2;

pub const MAGIC: &[u8; 4] = b"FDB1";

// ---------------------------------------------------------------------------
// CRC32C (Castagnoli), table-free bit loop. One pass per frame; frames are
// small compared to the snapshot, so a table would only add 1 KB of binary
// for no measurable gain (SPEC §10 size budget).
// ---------------------------------------------------------------------------

/// Castagnoli CRC-32C, byte-at-a-time through a 256-entry table.
///
/// The bit-at-a-time version (8 shift/xor rounds per byte) cost 8.9 ms to
/// checksum a 1 MB frame — the second largest cost in a commit after the
/// replay that follows it. The table is built once, at compile time.
pub fn crc32c(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in bytes {
        crc = (crc >> 8) ^ CRC32C_TABLE[((crc ^ b as u32) & 0xFF) as usize];
    }
    !crc
}

static CRC32C_TABLE: [u32; 256] = build_crc32c_table();

const fn build_crc32c_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut crc = i as u32;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 1 == 1 { (crc >> 1) ^ 0x82f6_3b78 } else { crc >> 1 };
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
}

/// Serialize staged ops into exactly one frame (SPEC §6.4).
pub fn encode_frame(txid: u64, ops: &[StagedOp]) -> Vec<u8> {
    let mut payload = Vec::with_capacity(64);
    payload.push(TX_BEGIN);
    payload.extend_from_slice(&txid.to_le_bytes());
    for op in ops {
        payload.push(op.kind as u8);
        let name = op.coll.as_bytes();
        payload.push(name.len().min(255) as u8);
        payload.extend_from_slice(&name[..name.len().min(255)]);
        write_json_le(&mut payload, &op.payload);
    }
    payload.push(TX_COMMIT);
    let mut frame = Vec::with_capacity(12 + payload.len());
    frame.extend_from_slice(&FRAME_MAGIC.to_le_bytes());
    frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    frame.extend_from_slice(&crc32c(&payload).to_le_bytes());
    frame.extend_from_slice(&payload);
    frame
}

/// Structural validity without applying: used before a frame may touch disk.
pub fn frame_is_valid(frame: &[u8]) -> bool {
    let Some(head) = frame.get(0..12) else { return false };
    let magic = u32::from_le_bytes([head[0], head[1], head[2], head[3]]);
    let len = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
    let crc = u32::from_le_bytes([head[8], head[9], head[10], head[11]]);
    if magic != FRAME_MAGIC || frame.len() != 12 + len {
        return false;
    }
    let Some(payload) = frame.get(12..) else { return false };
    crc32c(payload) == crc
        && payload.first() == Some(&TX_BEGIN)
        && payload.last() == Some(&TX_COMMIT)
}

/// Replay outcome. `bytes_valid` is where the truncation cut goes.
#[derive(Debug, Default)]
pub struct ReplayReport {
    pub frames: usize,
    pub torn_or_bad_tail: usize,
    pub bytes_valid: usize,
}

/// Apply every complete, valid frame; stop at the first torn/corrupt one.
pub fn replay(mut tail: &[u8], colls: &mut HashMap<String, Collection>) -> ReplayReport {
    let mut rep = ReplayReport::default();
    loop {
        if tail.is_empty() {
            break;
        }
        let Some(head) = tail.get(0..12) else {
            rep.torn_or_bad_tail += 1;
            break;
        };
        let magic = u32::from_le_bytes([head[0], head[1], head[2], head[3]]);
        let len = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
        let crc = u32::from_le_bytes([head[8], head[9], head[10], head[11]]);
        if magic != FRAME_MAGIC || tail.len() < 12 + len {
            rep.torn_or_bad_tail += 1;
            break;
        }
        let Some(payload) = tail.get(12..12 + len) else {
            rep.torn_or_bad_tail += 1;
            break;
        };
        if crc32c(payload) != crc
            || payload.first() != Some(&TX_BEGIN)
            || payload.last() != Some(&TX_COMMIT)
        {
            rep.torn_or_bad_tail += 1;
            break;
        }
        if apply_payload(payload, colls).is_err() {
            rep.torn_or_bad_tail += 1;
            break;
        }
        rep.frames += 1;
        rep.bytes_valid += 12 + len;
        tail = &tail[12 + len..];
    }
    rep
}

fn apply_payload(payload: &[u8], colls: &mut HashMap<String, Collection>) -> Result<(), DbError> {
    let mut i = 1 + 8; // BEGIN + txid
    loop {
        let op = *payload.get(i).ok_or_else(|| DbError::Corrupt("wal: truncated op".into()))?;
        i += 1;
        if op == TX_COMMIT {
            return Ok(());
        }
        let klen = *payload
            .get(i)
            .ok_or_else(|| DbError::Corrupt("wal: truncated name".into()))? as usize;
        i += 1;
        let name = std::str::from_utf8(
            payload.get(i..i + klen).ok_or_else(|| DbError::Corrupt("wal: truncated name".into()))?,
        )
        .map_err(|_| DbError::Corrupt("wal: bad utf-8 name".into()))?
        .to_string();
        i += klen;
        let (doc, used) = read_json_le(payload.get(i..).unwrap_or_default())?;
        i += used;
        let coll = colls.entry(name.clone()).or_insert_with(|| Collection::new(&name));
        match op {
            x if x == OpKind::Insert as u8 => crate::store::apply_insert(coll, &doc)?,
            x if x == OpKind::UpdateOne as u8 => crate::store::apply_update(coll, &doc)?,
            x if x == OpKind::DeleteOne as u8 => crate::store::apply_delete(coll, &doc)?,
            _ => return Err(DbError::Corrupt(format!("wal: unknown op {}", op))),
        }
        Ok::<(), DbError>(())?;
    }
}

/// Apply staged ops directly, without going through the encoded frame.
///
/// Equivalent to `replay(encode_frame(txid, ops))`, but skips the encode that
/// already happened and the decode of our own bytes. The durable frame on disk
/// is still the source of truth after a crash; this is only the visibility
/// step after a successful fsync (SPEC §4.1 R2).
pub fn apply_ops(ops: &[StagedOp], colls: &mut HashMap<String, Collection>) -> ReplayReport {
    let mut rep = ReplayReport { frames: 1, ..ReplayReport::default() };
    for op in ops {
        let coll = colls
            .entry(op.coll.clone())
            .or_insert_with(|| Collection::new(&op.coll));
        let applied = match op.kind {
            OpKind::Insert => crate::store::apply_insert(coll, &op.payload),
            OpKind::UpdateOne => crate::store::apply_update(coll, &op.payload),
            OpKind::DeleteOne => crate::store::apply_delete(coll, &op.payload),
        };
        if applied.is_err() {
            // Should be unreachable: `validate_ops` ran before the write.
            rep.frames = 0;
            return rep;
        }
    }
    rep
}

// ---------------------------------------------------------------------------
// Binary JSON (SPEC §6.6): tags 0..7, little endian, every read bounds-checked.
// ---------------------------------------------------------------------------

pub fn write_json_le(out: &mut Vec<u8>, v: &Json) {
    match v {
        Json::Null => out.push(0),
        Json::Bool(false) => out.push(1),
        Json::Bool(true) => out.push(2),
        Json::Int(i) => {
            out.push(3);
            out.extend_from_slice(&i.to_le_bytes());
        }
        Json::Float(f) => {
            out.push(4);
            out.extend_from_slice(&f.to_bits().to_le_bytes());
        }
        Json::Str(s) => {
            out.push(5);
            out.extend_from_slice(&(s.len() as u32).to_le_bytes());
            out.extend_from_slice(s.as_bytes());
        }
        Json::Arr(a) => {
            out.push(6);
            out.extend_from_slice(&(a.len() as u32).to_le_bytes());
            for x in a {
                write_json_le(out, x);
            }
        }
        Json::Obj(kv) => {
            out.push(7);
            out.extend_from_slice(&(kv.len() as u32).to_le_bytes());
            for (k, x) in kv {
                out.extend_from_slice(&(k.len() as u32).to_le_bytes());
                out.extend_from_slice(k.as_bytes());
                write_json_le(out, x);
            }
        }
    }
}

pub fn read_json_le(b: &[u8]) -> Result<(Json, usize), DbError> {
    let corrupt = |m: &str| DbError::Corrupt(format!("binjson: {}", m));
    let tag = *b.first().ok_or_else(|| corrupt("empty"))?;
    let mut i = 1usize;
    let take = |i: usize, n: usize| -> Result<&[u8], DbError> {
        b.get(i..i + n).ok_or_else(|| corrupt("truncated"))
    };
    match tag {
        0 => Ok((Json::Null, i)),
        1 => Ok((Json::Bool(false), i)),
        2 => Ok((Json::Bool(true), i)),
        3 => {
            let s = take(i, 8)?;
            i += 8;
            Ok((Json::Int(i64::from_le_bytes(s.try_into().map_err(|_| corrupt("i64"))?)), i))
        }
        4 => {
            let s = take(i, 8)?;
            i += 8;
            let bits = u64::from_le_bytes(s.try_into().map_err(|_| corrupt("f64"))?);
            Ok((Json::Float(f64::from_bits(bits)), i))
        }
        5 => {
            let l = u32::from_le_bytes(take(i, 4)?.try_into().map_err(|_| corrupt("len"))?) as usize;
            i += 4;
            let s = std::str::from_utf8(take(i, l)?)
                .map_err(|_| corrupt("utf-8"))?
                .to_string();
            i += l;
            Ok((Json::Str(s), i))
        }
        6 => {
            let n = u32::from_le_bytes(take(i, 4)?.try_into().map_err(|_| corrupt("len"))?) as usize;
            i += 4;
            let mut a = Vec::with_capacity(n.min(1024));
            for _ in 0..n {
                let (x, used) = read_json_le(b.get(i..).unwrap_or_default())?;
                i += used;
                a.push(x);
            }
            Ok((Json::Arr(a), i))
        }
        7 => {
            let n = u32::from_le_bytes(take(i, 4)?.try_into().map_err(|_| corrupt("len"))?) as usize;
            i += 4;
            let mut kv = Vec::with_capacity(n.min(1024));
            for _ in 0..n {
                let kl =
                    u32::from_le_bytes(take(i, 4)?.try_into().map_err(|_| corrupt("len"))?) as usize;
                i += 4;
                let k = std::str::from_utf8(take(i, kl)?)
                    .map_err(|_| corrupt("utf-8"))?
                    .to_string();
                i += kl;
                let (x, used) = read_json_le(b.get(i..).unwrap_or_default())?;
                i += used;
                kv.push((k, x));
            }
            Ok((Json::Obj(kv), i))
        }
        _ => Err(corrupt("unknown tag")),
    }
}

// ---------------------------------------------------------------------------
// Header: magic | version | snapshot_end | format | crc32c(header[0..28])
// ---------------------------------------------------------------------------

pub fn encode_header(snapshot_end: u64, format: u32) -> [u8; HEADER_LEN] {
    let mut h = [0u8; HEADER_LEN];
    h[0..4].copy_from_slice(MAGIC);
    h[4..8].copy_from_slice(&FORMAT_VERSION.to_le_bytes());
    h[8..16].copy_from_slice(&snapshot_end.to_le_bytes());
    h[16..20].copy_from_slice(&format.to_le_bytes());
    let crc = crc32c(&h[0..28]);
    h[28..32].copy_from_slice(&crc.to_le_bytes());
    h
}

/// Checked before anything else is trusted (SPEC §6.2).
pub fn decode_header(h: &[u8; HEADER_LEN]) -> Result<(u64, u32), DbError> {
    let corrupt = |m: &str| DbError::Corrupt(format!("header: {}", m));
    if &h[0..4] != MAGIC {
        return Err(corrupt("bad magic"));
    }
    let version = u32::from_le_bytes([h[4], h[5], h[6], h[7]]);
    // Dual-read: v1 files still open. The only thing v2 adds is column tag 4
    // (arrays), and a v1 file cannot contain one, so reading it as v2 is
    // safe. Writing always produces v2, so a file upgrades on its first
    // compaction -- no migration step, no user action.
    if !(1..=FORMAT_VERSION).contains(&version) {
        return Err(corrupt("unsupported version"));
    }
    if crc32c(&h[0..28]) != u32::from_le_bytes([h[28], h[29], h[30], h[31]]) {
        return Err(corrupt("checksum mismatch"));
    }
    let snapshot_end = u64::from_le_bytes(
        h[8..16].try_into().map_err(|_| corrupt("snapshot_end"))?,
    );
    let format = u32::from_le_bytes([h[16], h[17], h[18], h[19]]);
    Ok((snapshot_end, format))
}

// ---------------------------------------------------------------------------
// Snapshot codec (SPEC §6.5). Slot count comes from the null mask; every
// length is validated against the remaining buffer.
// ---------------------------------------------------------------------------

pub fn encode_snapshot(colls: &[Collection]) -> Vec<u8> {
    let mut out = Vec::with_capacity(colls.iter().map(|c| c.rows).sum::<usize>() * 24 + 4096);
    out.extend_from_slice(&(colls.len() as u32).to_le_bytes());
    for c in colls {
        let name = c.name.as_bytes();
        out.extend_from_slice(&(name.len().min(u16::MAX as usize) as u16).to_le_bytes());
        out.extend_from_slice(name);
        out.extend_from_slice(&(c.rows as u32).to_le_bytes());
        out.extend_from_slice(&(c.live as u32).to_le_bytes());
        out.extend_from_slice(&(c.deleted.len() as u32).to_le_bytes());
        for w in &c.deleted {
            out.extend_from_slice(&w.to_le_bytes());
        }
        let present: Vec<&String> = c.order.iter().filter(|n| c.cols.contains_key(n.as_str())).collect();
        out.extend_from_slice(&(present.len() as u32).to_le_bytes());
        for name in present {
            let nb = name.as_bytes();
            out.push(nb.len().min(255) as u8);
            out.extend_from_slice(nb);
            if let Some(col) = c.cols.get(name.as_str()) {
                crate::store::write_col(&mut out, col);
            }
        }
        // Snapshot format 2+: indexed field names. Written last in each
        // collection so a format-1 reader never sees it (it stops after columns).
        //
        // `index_names` is the authority, NOT `indexes.keys()`. The map is
        // derived state, and `vacuum` produces a fresh Collection whose map is
        // empty by construction -- so encoding the map wrote an empty index
        // block for every compaction, and createIndex silently persisted
        // nothing. Only names are stored; the maps are rebuilt on open.
        let mut idx: Vec<&String> = c.index_names.iter().collect();
        idx.sort();
        out.extend_from_slice(&(idx.len() as u32).to_le_bytes());
        for name in idx {
            let nb = name.as_bytes();
            out.push(nb.len().min(255) as u8);
            out.extend_from_slice(nb);
        }
    }
    out
}

/// Decode a snapshot. `format` is the snapshot format from the header: 1 has
/// no index block, 2 adds persisted index names, and 3 adds object-array tag 5.
/// Formats 1 and 2 remain readable and upgrade on compaction.
pub fn decode_snapshot(b: &[u8], format: u32) -> Result<Vec<Collection>, DbError> {
    let corrupt = |m: &str| DbError::Corrupt(format!("snapshot: {}", m));
    let mut i = 0usize;
    let u16_at = |i: &mut usize| -> Result<u16, DbError> {
        let s = b.get(*i..*i + 2).ok_or_else(|| corrupt("u16"))?;
        *i += 2;
        Ok(u16::from_le_bytes(s.try_into().map_err(|_| corrupt("u16"))?))
    };
    let u32_at = |i: &mut usize| -> Result<u32, DbError> {
        let s = b.get(*i..*i + 4).ok_or_else(|| corrupt("u32"))?;
        *i += 4;
        Ok(u32::from_le_bytes(s.try_into().map_err(|_| corrupt("u32"))?))
    };
    let u64_at = |i: &mut usize| -> Result<u64, DbError> {
        let s = b.get(*i..*i + 8).ok_or_else(|| corrupt("u64"))?;
        *i += 8;
        Ok(u64::from_le_bytes(s.try_into().map_err(|_| corrupt("u64"))?))
    };
    let n_colls = u32_at(&mut i)?;
    if n_colls > 1_000_000 {
        return Err(corrupt("absurd collection count"));
    }
    let mut out = Vec::with_capacity(n_colls as usize);
    for _ in 0..n_colls {
        let nl = u16_at(&mut i)? as usize;
        let name = std::str::from_utf8(b.get(i..i + nl).ok_or_else(|| corrupt("name"))?)
            .map_err(|_| corrupt("utf-8 name"))?
            .to_string();
        i += nl;
        let rows = u32_at(&mut i)? as usize;
        let live = u32_at(&mut i)? as usize;
        let delw = u32_at(&mut i)? as usize;
        if delw > (1 << 26) {
            return Err(corrupt("absurd mask length"));
        }
        let mut deleted = Vec::with_capacity(delw);
        for _ in 0..delw {
            deleted.push(u64_at(&mut i)?);
        }
        let mut coll = Collection::new(&name);
        coll.rows = rows;
        coll.live = live;
        coll.deleted = deleted;
        let n_cols = u32_at(&mut i)?;
        for _ in 0..n_cols {
            let cl = *b.get(i).ok_or_else(|| corrupt("col name"))? as usize;
            i += 1;
            let cname = std::str::from_utf8(b.get(i..i + cl).ok_or_else(|| corrupt("col name"))?)
                .map_err(|_| corrupt("utf-8 col name"))?
                .to_string();
            i += cl;
            let t_col = std::time::Instant::now();
            let (col, used) = crate::store::read_col(b.get(i..).unwrap_or_default(), format)?;
            i += used;
            if matches!(&col, crate::columns::Col::ObjArr { .. }) && col.rows() != rows {
                return Err(corrupt("object-array parent row count mismatch"));
            }
            if std::env::var_os("FM_PROFILE").is_some() {
                let kind = match &col {
                    crate::columns::Col::Int { .. } => "int",
                    crate::columns::Col::Float { .. } => "float",
                    crate::columns::Col::Bool { .. } => "bool",
                    crate::columns::Col::Dict { .. } => "dict",
                    crate::columns::Col::Arr { .. } => "arr",
                    crate::columns::Col::ObjArr { .. } => "object-array",
                };
                eprintln!(
                    "  col {:<8} {:<6} rows {:>8} {:>7.1} ms",
                    cname,
                    kind,
                    col.rows(),
                    t_col.elapsed().as_secs_f64() * 1000.0
                );
            }
            // Build the string->id map now, not lazily. It used to be built
            // only on the insert path, so every reopened database answered
            // dict-column queries with a linear scan of the whole dictionary.
            // On a 1M-entry `name` column that made one filter take 18.9 s
            // instead of 3.2 ms -- a 5,900x difference, found by timing the
            // scan arm of the index benchmark rather than assuming it was fast.
            let mut col = col;
            col.ensure_lookup();
            coll.order.push(cname.clone());
            coll.cols.insert(cname, col);
        }
        if coll.rows > rows {
            return Err(corrupt("column longer than declared row count"));
        }
        // v3 index definitions, present only when the snapshot format says so.
        // Read *before* `rebuild_pk` so a failed index parse does not leave a
        // half-built collection behind.
        if format >= 2 {
            let n_idx = u32_at(&mut i)?;
            if n_idx > 1024 {
                return Err(corrupt("absurd index count"));
            }
            for _ in 0..n_idx {
                let nl = *b.get(i).ok_or_else(|| corrupt("index name len"))? as usize;
                i += 1;
                let name = std::str::from_utf8(
                    b.get(i..i + nl).ok_or_else(|| corrupt("index name"))?,
                )
                .map_err(|_| corrupt("utf-8 index name"))?
                .to_string();
                i += nl;
                if !coll.cols.contains_key(&name) {
                    return Err(corrupt(&format!("index on missing column {}", name)));
                }
                coll.index_names.push(name);
            }
        }
        crate::store::rebuild_pk(&mut coll);
        if coll.live > coll.rows {
            return Err(corrupt("live > rows"));
        }
        let dead = (0..coll.rows).filter(|r| get_bit(&coll.deleted, *r)).count();
        if coll.rows.saturating_sub(dead) != coll.live {
            return Err(corrupt("live does not match tombstones"));
        }
        out.push(coll);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32c_matches_known_vector() {
        // CRC-32C of "123456789" is 0xE3069283 (Castagnoli).
        assert_eq!(crc32c(b"123456789"), 0xE306_9283);
    }

    #[test]
    fn header_round_trips_and_detects_corruption() {
        let h = encode_header(4096, 0);
        let (end, fmt) = decode_header(&h).expect("valid header");
        assert_eq!((end, fmt), (4096, 0));
        let mut bad = h;
        bad[9] ^= 0x40;
        assert!(decode_header(&bad).is_err());
    }

    /// `apply_ops` must produce exactly the state `replay` would.
    ///
    /// Commit applies staged ops directly (skipping a decode of its own
    /// bytes), so the two paths are only safe if they are interchangeable.
    #[test]
    fn apply_ops_matches_replay() {
        let ops = vec![
            StagedOp {
                kind: OpKind::Insert,
                coll: "t".into(),
                payload: Json::Obj(vec![
                    ("_id".into(), Json::Int(1)),
                    ("v".into(), Json::Str("a".into())),
                ]),
            },
            StagedOp {
                kind: OpKind::Insert,
                coll: "t".into(),
                payload: Json::Obj(vec![("_id".into(), Json::Int(2))]),
            },
            StagedOp {
                kind: OpKind::UpdateOne,
                coll: "t".into(),
                payload: Json::Obj(vec![
                    ("id".into(), Json::Int(1)),
                    ("sets".into(), Json::Arr(vec![Json::Str("v".into()), Json::Str("b".into())])),
                ]),
            },
            StagedOp {
                kind: OpKind::DeleteOne,
                coll: "t".into(),
                payload: Json::Obj(vec![("id".into(), Json::Int(2))]),
            },
        ];

        let mut via_apply = HashMap::new();
        let rep = apply_ops(&ops, &mut via_apply);
        assert_eq!(rep.frames, 1, "apply_ops must report success");

        let frame = encode_frame(1, &ops);
        let mut via_replay = HashMap::new();
        let rep2 = replay(&frame, &mut via_replay);
        assert_eq!(rep2.frames, 1);
        assert_eq!(rep2.bytes_valid, frame.len());

        let a = via_apply.get("t").expect("apply");
        let b = via_replay.get("t").expect("replay");
        assert_eq!(a.live, b.live, "same live rows");
        assert_eq!(a.rows, b.rows, "same row count");
        assert_eq!(a.deleted, b.deleted, "same tombstones");
        assert_eq!(a.order, b.order, "same field order");
        for name in &a.order {
            let ca = a.cols.get(name).expect("a col");
            let cb = b.cols.get(name).expect("b col");
            assert_eq!(ca.rows(), cb.rows(), "column {} rows", name);
        }
        // Row 0 survived and its value was updated.
        assert_eq!(a.live, 1);
        let v = a.row_json(0);
        assert_eq!(v.get("v").and_then(|x| x.as_str()), Some("b"));
    }

    #[test]
    fn crc32c_table_matches_bitwise_result() {
        // The table-driven implementation must agree with the bit-at-a-time
        // reference on inputs that exercise every table index.
        let bitwise = |bytes: &[u8]| -> u32 {
            let mut crc = !0u32;
            for &b in bytes {
                crc ^= b as u32;
                for _ in 0..8 {
                    crc = if crc & 1 == 1 { (crc >> 1) ^ 0x82f6_3b78 } else { crc >> 1 };
                }
            }
            !crc
        };
        for len in [0usize, 1, 2, 7, 64, 255, 256, 1000] {
            let data: Vec<u8> = (0..len).map(|i| (i * 37 + 11) as u8).collect();
            assert_eq!(crc32c(&data), bitwise(&data), "len {}", len);
        }
        assert_eq!(crc32c(b"123456789"), 0xE306_9283);
    }

    #[test]
    fn frame_validation_rejects_every_truncation() {
        let ops = vec![StagedOp {
            kind: OpKind::Insert,
            coll: "t".into(),
            payload: Json::Obj(vec![("_id".into(), Json::Int(1))]),
        }];
        let frame = encode_frame(1, &ops);
        assert!(frame_is_valid(&frame));
        for cut in 0..frame.len() {
            assert!(!frame_is_valid(&frame[..cut]), "cut {} accepted", cut);
        }
        let mut bad = frame.clone();
        if let Some(b) = bad.get_mut(frame.len() / 2) {
            *b ^= 0xFF;
        }
        assert!(!frame_is_valid(&bad));
    }
}
