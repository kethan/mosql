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
pub const MAGIC: &[u8; 4] = b"FDB1";

// ---------------------------------------------------------------------------
// CRC32C (Castagnoli), table-free bit loop. One pass per frame; frames are
// small compared to the snapshot, so a table would only add 1 KB of binary
// for no measurable gain (SPEC §10 size budget).
// ---------------------------------------------------------------------------

pub fn crc32c(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in bytes {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 == 1 { (crc >> 1) ^ 0x82f6_3b78 } else { crc >> 1 };
        }
    }
    !crc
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
    h[4..8].copy_from_slice(&1u32.to_le_bytes());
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
    if version != 1 {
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
    }
    out
}

pub fn decode_snapshot(b: &[u8]) -> Result<Vec<Collection>, DbError> {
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
            let (col, used) = crate::store::read_col(b.get(i..).unwrap_or_default())?;
            i += used;
            if std::env::var_os("FM_PROFILE").is_some() {
                let kind = match &col {
                    crate::columns::Col::Int { .. } => "int",
                    crate::columns::Col::Float { .. } => "float",
                    crate::columns::Col::Bool { .. } => "bool",
                    crate::columns::Col::Dict { .. } => "dict",
                };
                eprintln!(
                    "  col {:<8} {:<6} rows {:>8} {:>7.1} ms",
                    cname,
                    kind,
                    col.rows(),
                    t_col.elapsed().as_secs_f64() * 1000.0
                );
            }
            coll.order.push(cname.clone());
            coll.cols.insert(cname, col);
        }
        if coll.rows > rows {
            return Err(corrupt("column longer than declared row count"));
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
