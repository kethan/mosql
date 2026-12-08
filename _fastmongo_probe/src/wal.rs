//! Crash-safe single-file storage: 32-byte header + columnar snapshot +
//! append-only WAL tail of self-delimiting, checksummed transaction frames.
//!
//! Frame layout (little endian):
//!   [MAGIC "TFM1"][len: u32][fnv1a: u32][payload]
//! payload: [BEGIN][txid u64][op][coll][doc]... [COMMIT]
//!
//! A frame is replayed only if all `len` bytes are present, the checksum
//! matches, and the payload starts with BEGIN and ends with COMMIT. A torn
//! tail (short read) or a corrupt checksum stops recovery at the previous
//! frame: committed transactions survive, the torn one never appears.

use crate::columns::Collection;
use crate::json::{self, Json};

pub const FRAME_MAGIC: u32 = 0x314d_4654; // "TFM1" LE
pub const TX_BEGIN: u8 = 1;
pub const TX_COMMIT: u8 = 0xFF;

pub fn fnv1a(bytes: &[u8]) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    for b in bytes {
        h ^= *b as u32;
        h = h.wrapping_mul(0x0100_0193);
    }
    h
}

/// Serialize a transaction's staged ops into one self-delimited frame.
pub fn encode_frame(txid: u64, ops: &[(u8, String, Json)]) -> Vec<u8> {
    let mut payload = Vec::with_capacity(64);
    payload.push(TX_BEGIN);
    payload.extend_from_slice(&txid.to_le_bytes());
    for (op, coll, doc) in ops {
        payload.push(*op);
        payload.push(coll.len() as u8);
        payload.extend_from_slice(coll.as_bytes());
        write_json_le(&mut payload, doc);
    }
    payload.push(TX_COMMIT);
    let mut frame = Vec::with_capacity(12 + payload.len());
    frame.extend_from_slice(&FRAME_MAGIC.to_le_bytes());
    frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    frame.extend_from_slice(&fnv1a(&payload).to_le_bytes());
    frame.extend_from_slice(&payload);
    frame
}

/// Structural check used before a frame is allowed onto disk.
pub fn frame_is_valid(frame: &[u8]) -> bool {
    if frame.len() < 12 {
        return false;
    }
    let magic = u32::from_le_bytes([frame[0], frame[1], frame[2], frame[3]]);
    let len = u32::from_le_bytes([frame[4], frame[5], frame[6], frame[7]]) as usize;
    let crc = u32::from_le_bytes([frame[8], frame[9], frame[10], frame[11]]);
    if magic != FRAME_MAGIC || frame.len() != 12 + len {
        return false;
    }
    let payload = &frame[12..];
    fnv1a(payload) == crc
        && payload.first() == Some(&TX_BEGIN)
        && payload.last() == Some(&TX_COMMIT)
}

pub struct ReplayReport {
    pub frames: usize,
    pub torn_or_bad_tail: usize,
    /// Bytes of the tail covered by complete, valid frames.
    pub bytes_valid: usize,
}

/// Replay complete, valid frames into `colls`; stop at the first torn frame.
pub fn replay(
    mut tail: &[u8],
    colls: &mut std::collections::HashMap<String, Collection>,
) -> ReplayReport {
    let mut rep = ReplayReport { frames: 0, torn_or_bad_tail: 0, bytes_valid: 0 };
    loop {
        if tail.is_empty() {
            break;
        }
        if tail.len() < 12 {
            rep.torn_or_bad_tail += 1;
            break;
        }
        let magic = u32::from_le_bytes([tail[0], tail[1], tail[2], tail[3]]);
        let len = u32::from_le_bytes([tail[4], tail[5], tail[6], tail[7]]) as usize;
        let crc = u32::from_le_bytes([tail[8], tail[9], tail[10], tail[11]]);
        if magic != FRAME_MAGIC || tail.len() < 12 + len {
            rep.torn_or_bad_tail += 1;
            break;
        }
        let payload = &tail[12..12 + len];
        if fnv1a(payload) != crc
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

fn apply_payload(
    payload: &[u8],
    colls: &mut std::collections::HashMap<String, Collection>,
) -> Result<(), String> {
    let mut i = 1 + 8; // BEGIN + txid
    loop {
        let op = *payload.get(i).ok_or("truncated op")?;
        i += 1;
        if op == TX_COMMIT {
            return Ok(());
        }
        let klen = *payload.get(i).ok_or("truncated coll name")? as usize;
        i += 1;
        let name = std::str::from_utf8(payload.get(i..i + klen).ok_or("truncated coll name")?)
            .map_err(|_| "bad utf8 in coll name")?
            .to_string();
        i += klen;
        let (doc, used) = read_json_le(&payload[i..])?;
        i += used;
        let coll = colls
            .entry(name.clone())
            .or_insert_with(|| Collection::new(&name));
        match op {
            1 => {
                coll.insert(&doc).map_err(|e| format!("wal insert: {}", e))?;
            }
            2 => {
                let id = doc.get("id").cloned().ok_or("wal update: no id")?;
                let sets = match doc.get("sets") {
                    Some(Json::Arr(a)) if a.len() % 2 == 0 => a
                        .chunks_exact(2)
                        .map(|p| {
                            Ok((
                                p[0].as_str().ok_or("update: field name")?.to_string(),
                                p[1].clone(),
                            ))
                        })
                        .collect::<Result<Vec<_>, String>>()?,
                    _ => return Err("wal update: bad sets".into()),
                };
                coll.update_one(&id, &sets).map_err(|e| format!("wal update: {}", e))?;
            }
            3 => {
                let id = doc.get("id").cloned().ok_or("wal delete: no id")?;
                coll.delete_one(&id).map_err(|e| format!("wal delete: {}", e))?;
            }
            _ => return Err("wal: unknown op".into()),
        }
    }
}

// ---------------------------------------------------------------------------
// Self-describing binary JSON used in WAL payloads and snapshots.
//   0=null 1=false 2=true 3=i64 4=f64 5=str 6=array 7=object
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

pub fn read_json_le(b: &[u8]) -> Result<(Json, usize), String> {
    let tag = *b.first().ok_or("truncated json")?;
    let mut i = 1usize;
    macro_rules! need {
        ($n:expr) => {
            b.get(i..i + $n).ok_or("truncated json")?
        };
    }
    match tag {
        0 => Ok((Json::Null, i)),
        1 => Ok((Json::Bool(false), i)),
        2 => Ok((Json::Bool(true), i)),
        3 => {
            let v = i64::from_le_bytes(need!(8).try_into().map_err(|_| "bad i64")?);
            i += 8;
            Ok((Json::Int(v), i))
        }
        4 => {
            let v = f64::from_bits(u64::from_le_bytes(need!(8).try_into().map_err(|_| "bad f64")?));
            i += 8;
            Ok((Json::Float(v), i))
        }
        5 => {
            let l = u32::from_le_bytes(need!(4).try_into().map_err(|_| "bad len")?) as usize;
            i += 4;
            let s = need!(l);
            let st = std::str::from_utf8(s).map_err(|_| "bad utf8")?.to_string();
            i += l;
            Ok((Json::Str(st), i))
        }
        6 => {
            let n = u32::from_le_bytes(need!(4).try_into().map_err(|_| "bad len")?) as usize;
            i += 4;
            let mut a = Vec::with_capacity(n.min(1024));
            for _ in 0..n {
                let (x, used) = read_json_le(&b[i..])?;
                i += used;
                a.push(x);
            }
            Ok((Json::Arr(a), i))
        }
        7 => {
            let n = u32::from_le_bytes(need!(4).try_into().map_err(|_| "bad len")?) as usize;
            i += 4;
            let mut kv = Vec::with_capacity(n.min(1024));
            for _ in 0..n {
                let kl = u32::from_le_bytes(need!(4).try_into().map_err(|_| "bad len")?) as usize;
                i += 4;
                let k = std::str::from_utf8(need!(kl)).map_err(|_| "bad utf8")?.to_string();
                i += kl;
                let (x, used) = read_json_le(&b[i..])?;
                i += used;
                kv.push((k, x));
            }
            Ok((Json::Obj(kv), i))
        }
        _ => Err("bad json tag".into()),
    }
}

// ---------------------------------------------------------------------------
// Snapshot encode/decode (raw little-endian column payloads).
// ---------------------------------------------------------------------------

pub struct Snapshot {
    pub collections: Vec<Collection>,
}

pub fn encode_snapshot(colls: &[Collection]) -> Vec<u8> {
    let mut out = Vec::with_capacity(colls.iter().map(|c| c.rows).sum::<usize>() * 24 + 4096);
    out.extend_from_slice(&(colls.len() as u32).to_le_bytes());
    for c in colls {
        out.extend_from_slice(&(c.name.len() as u16).to_le_bytes());
        out.extend_from_slice(c.name.as_bytes());
        out.extend_from_slice(&(c.rows as u32).to_le_bytes());
        out.extend_from_slice(&(c.live as u32).to_le_bytes());
        out.extend_from_slice(&(c.deleted.len() as u32).to_le_bytes());
        for w in &c.deleted {
            out.extend_from_slice(&w.to_le_bytes());
        }
        let names: Vec<&String> =
            c.order.iter().filter(|n| c.cols.contains_key(n.as_str())).collect();
        out.extend_from_slice(&(names.len() as u32).to_le_bytes());
        for name in names {
            out.extend_from_slice(&(name.len() as u8).to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            if let Some(col) = c.cols.get(name.as_str()) {
                crate::columns::write_col(&mut out, col, c.rows);
            }
        }
    }
    out
}

pub fn decode_snapshot(b: &[u8]) -> Result<Snapshot, String> {
    let mut i = 0usize;
    let ncoll = le32(b, &mut i)?;
    if ncoll > 1_000_000 {
        return Err("absurd collection count".into());
    }
    let mut out = Vec::with_capacity(ncoll as usize);
    for _ in 0..ncoll {
        let nl = le16(b, &mut i)? as usize;
        let name = std::str::from_utf8(b.get(i..i + nl).ok_or("truncated name")?)
            .map_err(|_| "bad utf8")?
            .to_string();
        i += nl;
        let rows = le32(b, &mut i)? as usize;
        let live = le32(b, &mut i)? as usize;
        let delw = le32(b, &mut i)? as usize;
        let mut deleted = Vec::with_capacity(delw.min(1 << 20));
        for _ in 0..delw {
            deleted.push(le64(b, &mut i)?);
        }
        let ncols = le32(b, &mut i)?;
        let mut coll = Collection::new(&name);
        coll.rows = rows;
        coll.live = live;
        coll.deleted = deleted;
        for _ in 0..ncols {
            let cl = *b.get(i).ok_or("truncated col name")? as usize;
            i += 1;
            let cname = std::str::from_utf8(b.get(i..i + cl).ok_or("truncated col name")?)
                .map_err(|_| "bad utf8")?
                .to_string();
            i += cl;
            let (col, used) = crate::columns::read_col(&b[i..])?;
            i += used;
            coll.order.push(cname.clone());
            coll.cols.insert(cname, col);
        }
        if coll.rows > rows {
            return Err("column longer than declared row count".into());
        }
        crate::columns::rebuild_pk(&mut coll)?;
        out.push(coll);
    }
    Ok(Snapshot { collections: out })
}

fn le16(b: &[u8], i: &mut usize) -> Result<u16, String> {
    let s = b.get(*i..*i + 2).ok_or("truncated u16")?;
    *i += 2;
    Ok(u16::from_le_bytes(s.try_into().map_err(|_| "bad u16")?))
}
fn le32(b: &[u8], i: &mut usize) -> Result<u32, String> {
    let s = b.get(*i..*i + 4).ok_or("truncated u32")?;
    *i += 4;
    Ok(u32::from_le_bytes(s.try_into().map_err(|_| "bad u32")?))
}
fn le64(b: &[u8], i: &mut usize) -> Result<u64, String> {
    let s = b.get(*i..*i + 8).ok_or("truncated u64")?;
    *i += 8;
    Ok(u64::from_le_bytes(s.try_into().map_err(|_| "bad u64")?))
}

// ---------------------------------------------------------------------------
// 32-byte file header: magic, version, snapshot end offset, header CRC.
// A corrupt header is fatal (no snapshot can be located); a corrupt tail is
// not (frames are individually checksummed).
// ---------------------------------------------------------------------------

pub const MAGIC: &[u8; 4] = b"FDB1";

pub fn encode_header(snapshot_end: u64) -> [u8; 32] {
    let mut h = [0u8; 32];
    h[0..4].copy_from_slice(MAGIC);
    h[4..8].copy_from_slice(&1u32.to_le_bytes());
    h[8..16].copy_from_slice(&snapshot_end.to_le_bytes());
    let crc = fnv1a(&h[0..28]);
    h[28..32].copy_from_slice(&crc.to_le_bytes());
    h
}

pub fn decode_header(h: &[u8; 32]) -> Result<u64, String> {
    if &h[0..4] != MAGIC {
        return Err("not an FDB1 file".into());
    }
    let version = u32::from_le_bytes([h[4], h[5], h[6], h[7]]);
    if version != 1 {
        return Err(format!("unsupported version {}", version));
    }
    let want = u32::from_le_bytes([h[28], h[29], h[30], h[31]]);
    if fnv1a(&h[0..28]) != want {
        return Err("header checksum mismatch".into());
    }
    Ok(u64::from_le_bytes(h[8..16].try_into().map_err(|_| "bad offset")?))
}

/// Parse an NDJSON buffer into documents.
pub fn parse_ndjson(bytes: &[u8]) -> Result<Vec<Json>, json::JsonError> {
    let mut out = Vec::new();
    for line in bytes.split(|b| *b == b'\n') {
        if line.iter().all(|b| b.is_ascii_whitespace()) {
            continue;
        }
        out.push(json::parse(line)?);
    }
    Ok(out)
}
