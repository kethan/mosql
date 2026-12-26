//! The database: open, commit, compact, ingest (SPEC §6).
//!
//! Compaction builds a complete new file (header first, then snapshot) in
//! `app.fdb.tmp`, fsyncs it, renames it over the live file, fsyncs the parent
//! directory, then re-reads and re-validates what it wrote.

use crate::columns::{get_bit, set_bit, Collection, Col, PkIndex};

/// On-disk snapshot format. 1 added an explicit length to bool columns.
/// Bumped whenever the column codec changes shape; readers reject anything
/// they were not built for rather than misinterpreting it.
/// Snapshot format. 1: columns; 2: persisted index names; 3: object-array
/// child columns. The outer codec/WAL version is a separate axis.
pub const SNAPSHOT_FORMAT: u32 = 3;
use crate::json::Json;
use crate::lock::{self, FileLock};
use crate::tx::{OpKind, StagedOp, Transaction};
use crate::wal;
use crate::DbError;
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    ReadOnly,
    ReadWrite,
}

#[derive(Debug, Default)]
pub struct CompactStats {
    pub bytes: u64,
    pub live_rows: u64,
    pub collections: usize,
}

#[derive(Debug, Default)]
pub struct IngestStats {
    pub docs: u64,
    pub errors: u64,
    pub frames: u64,
}

pub struct Db {
    pub colls: HashMap<String, Collection>,
    pub path: PathBuf,
    snapshot_end: u64,
    snapshot_format: u32,
    /// Held for the Db's lifetime: the flock must outlive every write.
    _lock: Option<FileLock>,
    file: File,
    pub wal_frames: usize,
    pub wal_valid_bytes: usize,
    pub torn_bytes: usize,
    write: bool,
}

impl Db {
    /// Open or create. Read-write takes the sidecar flock first, so a second
    /// writer fails before touching a byte (SPEC §6.1).
    pub fn open(path: &Path, mode: Mode) -> Result<Db, DbError> {
        let write = mode == Mode::ReadWrite;
        let lock = if write { Some(FileLock::acquire(&lock::sidecar(path))?) } else { None };
        let mut f = OpenOptions::new()
            .read(true)
            .write(write)
            .create(write)
            .open(path)?;
        let len0 = f.metadata()?.len();
        if len0 == 0 {
            if !write {
                return Err(DbError::Corrupt("cannot create a database read-only".into()));
            }
            let header = wal::encode_header(wal::HEADER_LEN as u64, SNAPSHOT_FORMAT);
            f.write_all(&header)?;
            f.sync_all()?;
            sync_parent(path)?;
        }
        let len = f.metadata()?.len();
        let mut header = [0u8; wal::HEADER_LEN];
        f.seek(SeekFrom::Start(0))?;
        f.read_exact(&mut header)
            .map_err(|_| DbError::Corrupt("short header".into()))?;
        let (snapshot_end, format) = wal::decode_header(&header)?;
        // Dual-read formats 1/2; format 3 adds object-array child columns.
        // Format 0 stays refused: it encoded bool columns without their true
        // length, so the rows are not recoverable from the bytes.
        if !(1..=SNAPSHOT_FORMAT).contains(&format) {
            return Err(DbError::Corrupt(format!(
                "unsupported snapshot format {} (this build reads/writes 1..={})",
                format, SNAPSHOT_FORMAT
            )));
        }
        if snapshot_end < wal::HEADER_LEN as u64 || snapshot_end > len {
            return Err(DbError::Corrupt(format!(
                "snapshot_end {} outside file (len {})",
                snapshot_end, len
            )));
        }
        let t_open = std::time::Instant::now();
        let profile = std::env::var_os("FM_PROFILE").is_some();
        let mut blob = vec![0u8; (snapshot_end - wal::HEADER_LEN as u64) as usize];
        f.read_exact(&mut blob)
            .map_err(|_| DbError::Corrupt("short snapshot".into()))?;
        let t_read = t_open.elapsed();
        let mut colls = HashMap::new();
        if !blob.is_empty() {
            // A corrupt snapshot is fatal: frame checksums cannot repair it
            // (SPEC §6.4).
            for mut c in wal::decode_snapshot(&blob, format)? {
                // Definitions were read from the snapshot; the hash maps are
                // derived, so build them before the Db is handed out.
                c.rebuild_declared_indexes();
                colls.insert(c.name.clone(), c);
            }
        }
        if profile {
            let total = t_open.elapsed();
            let pk_ms = crate::store::PK_BENCH_NS.load(std::sync::atomic::Ordering::Relaxed) as f64 / 1e6;
            eprintln!(
                "open: {} bytes, read {:.1} ms, decode {:.1} ms (of which rebuild_pk {:.1} ms), total {:.1} ms ({:.0} MB/s)",
                blob.len(),
                t_read.as_secs_f64() * 1000.0,
                (total - t_read).as_secs_f64() * 1000.0,
                pk_ms,
                total.as_secs_f64() * 1000.0,
                blob.len() as f64 / 1048576.0 / total.as_secs_f64().max(1e-9)
            );
        }
        let mut tail = Vec::new();
        f.seek(SeekFrom::Start(snapshot_end))?;
        f.read_to_end(&mut tail)?;
        let rep = wal::replay(&tail, &mut colls);
        let valid_end = snapshot_end + rep.bytes_valid as u64;
        if write && valid_end < len {
            // Torn-tail rule (SPEC §6.4): drop the garbage NOW, or a later
            // valid frame appended after it is unreachable forever.
            f.set_len(valid_end)?;
            f.sync_all()?;
        }
        Ok(Db {
            colls,
            path: path.to_path_buf(),
            snapshot_end,
            snapshot_format: format,
            _lock: lock,
            file: f,
            wal_frames: rep.frames,
            wal_valid_bytes: rep.bytes_valid,
            torn_bytes: tail.len().saturating_sub(rep.bytes_valid),
            write,
        })
    }

    /// Stage mutations; nothing is visible until `commit()`.
    pub fn begin(&mut self) -> Transaction<'_> {
        Transaction { db: self, ops: Vec::new(), done: false }
    }

    pub fn coll(&self, name: &str) -> Option<&Collection> {
        self.colls.get(name)
    }

    /// Build and persist an index on one field.
    ///
    /// The definition lives in the snapshot, so this compacts immediately.
    /// That is honest rather than clever: a createIndex that only touched
    /// memory would vanish on the next process, and a CLI user invokes this
    /// once, not in a hot loop.
    pub fn create_index(&mut self, coll: &str, field: &str) -> Result<(), DbError> {
        let c = self
            .colls
            .get_mut(coll)
            .ok_or_else(|| DbError::NotFound(format!("no collection {}", coll)))?;
        if !c.ensure_index(field) {
            return Err(DbError::NotFound(format!(
                "no field {} in {} (indexable columns: {})",
                field,
                coll,
                c.order.join(", ")
            )));
        }
        self.compact()?;
        Ok(())
    }

    /// Remove an index definition and persist the removal.
    pub fn drop_index(&mut self, coll: &str, field: &str) -> Result<bool, DbError> {
        let c = self
            .colls
            .get_mut(coll)
            .ok_or_else(|| DbError::NotFound(format!("no collection {}", coll)))?;
        let had = c.drop_index(field);
        if had {
            self.compact()?;
        }
        Ok(had)
    }

    /// Mutable handle, for building an index (which is a read-side structure
    /// the caller owns deliberately, not a write to the data).
    pub fn coll_mut(&mut self, name: &str) -> Option<&mut Collection> {
        self.colls.get_mut(name)
    }

    /// Commit staged ops as one frame: validate, append, fsync, apply (§4.1).
    pub(crate) fn commit_ops(&mut self, ops: &[StagedOp]) -> Result<usize, DbError> {
        if !self.write {
            return Err(DbError::Io(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "database opened read-only",
            )));
        }
        if ops.is_empty() {
            return Ok(0);
        }
        let t0 = std::time::Instant::now();
        // Structural validation (SPEC §4.1 R3): every op must be applicable
        // against the current state *and* earlier ops in this same frame.
        validate_ops(&self.colls, ops)?;
        // Older readers reject snapshot format 3 before replaying the WAL.
        // Make that marker durable before the first object-array WAL payload,
        // otherwise an old reader could truncate a frame it cannot apply.
        if self.snapshot_format < 3 && ops.iter().any(|op| json_contains_object_array(&op.payload)) {
            self.compact()?;
        }
        let t_validate = t0.elapsed();
        let frame = wal::encode_frame(self.wal_frames as u64 + 1, ops);
        let t_encode = t0.elapsed();
        if !wal::frame_is_valid(&frame) {
            return Err(DbError::Corrupt("commit: frame failed its own checksum".into()));
        }
        let t_valid = t0.elapsed();
        self.file.seek(SeekFrom::End(0))?;
        self.file.write_all(&frame)?;
        let t_write = t0.elapsed();
        self.file.sync_data()?;
        let t_sync = t0.elapsed();
        // Durable. Only now does it become visible.
        //
        // Apply the staged ops we already hold rather than replaying the frame
        // we just encoded. Replay re-decodes every op and re-checksums the
        // payload, which was 28.6 ms of a 54 ms commit for 10,000 ops --
        // paying twice for bytes we produced ourselves. `wal::apply_ops` is
        // proven equivalent to `replay` by a unit test.
        let rep = wal::apply_ops(ops, &mut self.colls);
        let t_replay = t0.elapsed();
        if rep.frames == 0 {
            // The ops are already durable at this point, so this cannot be
            // rolled back -- but reporting success would be a lie and would
            // hide the divergence between the WAL and memory.
            return Err(DbError::Corrupt(
                "commit: frame was durable but an op failed to apply".into(),
            ));
        }
        if std::env::var_os("FM_PROFILE").is_some() && self.wal_frames == 0 {
            // First frame only: 100 near-identical lines bury the rest of the
            // report, and the shape is what matters.
            let ms = |d: std::time::Duration| d.as_secs_f64() * 1000.0;
            eprintln!(
                "  commit[{} ops, first frame] validate/upgrade {:.1} encode {:.1} valid {:.1} write {:.1} sync {:.1} replay {:.1} ms",
                ops.len(),
                ms(t_validate),
                ms(t_encode - t_validate),
                ms(t_valid - t_encode),
                ms(t_write - t_valid),
                ms(t_sync - t_write),
                ms(t_replay - t_sync),
            );
        }
        self.wal_frames += 1;
        self.wal_valid_bytes += frame.len();
        Ok(ops.len())
    }

    /// Crash-safe compaction (SPEC §6.3). Returns the new file size.
    pub fn compact(&mut self) -> Result<CompactStats, DbError> {
        if !self.write {
            return Err(DbError::Io(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "database opened read-only",
            )));
        }
        let dir = self
            .path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        let fname = self
            .path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| DbError::Corrupt("db path has no file name".into()))?
            .to_string();
        let tmp_path = dir.join(format!("{}.tmp", fname));

        let t_c = std::time::Instant::now();
        // 1. Vacuum (drops tombstones, dead dict entries, dead pk keys).
        let mut vacuumed: Vec<Collection> = self
            .colls
            .values()
            .filter(|c| c.live > 0)
            .map(|c| c.vacuum())
            .collect();
        vacuumed.sort_by(|a, b| a.name.cmp(&b.name));
        let live_before: u64 = vacuumed.iter().map(|c| c.live as u64).sum();

        // 2. Whole new file, header first, so snapshot_end always describes
        //    the file it is part of (SPEC §6.3).
        let t_vacuum = t_c.elapsed();
        let blob = wal::encode_snapshot(&vacuumed);
        let t_encode = t_c.elapsed();
        let snapshot_end = wal::HEADER_LEN as u64 + blob.len() as u64;
        let header = wal::encode_header(snapshot_end, SNAPSHOT_FORMAT);
        let mut tmp = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&tmp_path)?;
        tmp.write_all(&header)?;
        tmp.write_all(&blob)?;
        tmp.sync_all()?;
        drop(tmp);

        // 3. Atomic replace + durable directory entry.
        std::fs::rename(&tmp_path, &self.path)?;
        lock::sync_dir(&dir)?;

        // 4. Re-read and re-validate what we wrote; never trust our own write.
        //
        // The OLD handle is dropped first. It still refers to the same inode
        // (rename does not touch inodes) but its write offset is wherever the
        // last WAL append left it — before the snapshot we just wrote. A later
        // commit seeking to End(0) would then land at a stale offset and its
        // frame would be silently overwritten. Never reuse it.
        let t_fsync = t_c.elapsed();
        let file = OpenOptions::new().read(true).write(true).open(&self.path)?;
        let size = file.metadata()?.len();
        // Swap in the fresh handle; the old one is dropped here, closing a
        // descriptor that still points at the pre-compaction file offset.
        self.file = file;
        let mut colls = HashMap::new();
        let mut live_after: u64 = 0;
        for mut c in wal::decode_snapshot(&blob, SNAPSHOT_FORMAT)? {
            live_after += c.live as u64;
            // Same reason as `open`: the definitions came back from the blob,
            // the hash maps did not. Without this, createIndex followed by
            // compact leaves the index declared but not built in this
            // process, so the very next query falls back to a scan.
            c.rebuild_declared_indexes();
            colls.insert(c.name.clone(), c);
        }
        if live_after != live_before {
            return Err(DbError::Corrupt(format!(
                "compaction lost rows: {} -> {}",
                live_before, live_after
            )));
        }
        if std::env::var_os("FM_PROFILE").is_some() {
            let ms = |d: std::time::Duration| d.as_secs_f64() * 1000.0;
            eprintln!(
                "  compact: vacuum {:.1} encode {:.1} write+fsync+rename {:.1} verify {:.1} ms",
                ms(t_vacuum),
                ms(t_encode - t_vacuum),
                ms(t_fsync - t_encode),
                ms(t_c.elapsed() - t_fsync),
            );
        }
        let stats = CompactStats {
            bytes: size,
            live_rows: live_after,
            collections: colls.len(),
        };
        self.colls = colls;
        self.snapshot_end = snapshot_end;
        self.snapshot_format = SNAPSHOT_FORMAT;
        self.wal_frames = 0;
        self.wal_valid_bytes = 0;
        self.torn_bytes = 0;
        Ok(stats)
    }

    /// Bulk NDJSON ingest in batched transactions (SPEC §4.2).
    ///
    /// Documents without `_id` get one derived from their position, which is
    /// what makes ingesting a plain NDJSON export possible at all. A document
    /// that still cannot be applied (duplicate `_id`, nested value) would
    /// poison its whole frame, so it is counted as an error and skipped
    /// *before* the frame is built: one bad row must not roll back 10,000
    /// good ones.
    pub fn ingest(&mut self, coll: &str, ndjson: &[u8]) -> Result<IngestStats, DbError> {
        let profile = std::env::var_os("FM_PROFILE").is_some();
        let t_all = std::time::Instant::now();
        let docs = crate::json::parse_ndjson(ndjson)?;
        let t_parse = t_all.elapsed();
        let mut stats = IngestStats::default();
        let mut next_id: i64 = 0;
        let mut t_validate = std::time::Duration::ZERO;
        let mut t_insert = std::time::Duration::ZERO;
        let mut t_commit = std::time::Duration::ZERO;
        for chunk in docs.chunks(10_000) {
            let mut good = Vec::with_capacity(chunk.len());
            let mut seen: std::collections::HashSet<u64> = std::collections::HashSet::new();
            for doc in chunk {
                let t_v = std::time::Instant::now();
                let doc = with_id(doc, &mut next_id);
                let v = self.would_apply(coll, &seen, &doc);
                t_validate += t_v.elapsed();
                match v {
                    Ok(()) => {
                        if let Some(id) = doc.get("_id") {
                            seen.insert(crate::columns::id_hash(id));
                        }
                        good.push(doc);
                    }
                    Err(_) => stats.errors += 1,
                }
            }
            if good.is_empty() {
                continue;
            }
            let mut tx = self.begin();
            let t_i = std::time::Instant::now();
            for doc in good {
                tx.insert(coll, doc)?;
                stats.docs += 1;
            }
            t_insert += t_i.elapsed();
            let t_c = std::time::Instant::now();
            tx.commit()?;
            t_commit += t_c.elapsed();
            stats.frames += 1;
        }
        // Leave a compacted snapshot behind. Without this the "database" is
        // just 1M WAL ops, and every subsequent open re-applies all of them
        // (~3 us/doc ⇒ 3.2 s per open at 1M docs) instead of decoding
        // columns. Ingest is the bulk-load verb; folding it in is the whole
        // point. A crash before this point is still safe: the frames replay.
        let t_pre_compact = t_all.elapsed();
        if stats.docs > 0 {
            self.compact()?;
        }
        if profile {
            let ms = |d: std::time::Duration| d.as_secs_f64() * 1000.0;
            let rate = |d: std::time::Duration| stats.docs as f64 / d.as_secs_f64().max(1e-9);
            eprintln!(
                "ingest: {} docs\n  parse        {:>8.1} ms ({:>9.0} docs/s)\n  validate+id  {:>8.1} ms\n  stage        {:>8.1} ms\n  commit       {:>8.1} ms ({:>9.0} docs/s)\n  compact      {:>8.1} ms\n  total        {:>8.1} ms ({:>9.0} docs/s)",
                stats.docs,
                ms(t_parse),
                rate(t_parse),
                ms(t_validate),
                ms(t_insert),
                ms(t_commit),
                rate(t_commit),
                ms(t_all.elapsed() - t_pre_compact),
                ms(t_all.elapsed()),
                rate(t_all.elapsed()),
            );
        }
        Ok(stats)
    }

/// Would `doc` apply cleanly against the collection plus the ops queued
    /// for this frame? Mirrors `validate_ops` so ingest cannot build a frame
    /// that is doomed to fail its own commit.
    fn would_apply(
        &self,
        coll: &str,
        seen: &std::collections::HashSet<u64>,
        doc: &Json,
    ) -> Result<(), DbError> {
        let id = doc.get("_id").ok_or_else(|| DbError::NotFound("ingest: missing _id".into()))?;
        // Shape first: every non-scalar id hashes to the same constant, so the
        // duplicate checks below would report a bogus "duplicate _id" for what
        // is really an unsupported key.
        if !crate::columns::id_is_valid(id) {
            return Err(DbError::UnsupportedField(
                "ingest: _id must be a string, int, float, or bool".into(),
            ));
        }
        let hash = crate::columns::id_hash(id);
        if self.colls.get(coll).and_then(|c| c.pk.get(hash)).is_some() {
            return Err(DbError::DuplicateId("ingest: duplicate _id".into()));
        }
        if seen.contains(&hash) {
            return Err(DbError::DuplicateId("ingest: duplicate _id in batch".into()));
        }
        // Same rules as insert_row, without the allocation: ingest calls this
        // once per document, so a Vec of column names here would show up in
        // the ingest benchmark.
        crate::columns::validate_storable(doc, "")?;
        Ok(())
    }

    pub fn snapshot_end(&self) -> u64 {
        self.snapshot_end
    }
}

/// Can these staged ops apply, in order, against `colls`? Errors are the
/// same variants a real replay would produce (SPEC §4.1 R3).
fn validate_ops(
    colls: &HashMap<String, Collection>,
    ops: &[StagedOp],
) -> Result<(), DbError> {
    // Ids created or removed by earlier ops in this frame. A set, not a scan:
    // a 10,000-doc frame is quadratic otherwise, and the benchmark notices
    // (it turned a 40 ms ingest into 40 s).
    let mut touched: std::collections::HashSet<(&str, u64)> = std::collections::HashSet::new();
    for op in ops {
        let (id, is_insert) = match op.kind {
            OpKind::Insert => (
                op.payload
                    .get("_id")
                    .ok_or_else(|| DbError::NotFound("insert: missing _id".into()))?,
                true,
            ),
            _ => (
                op.payload
                    .get("id")
                    .ok_or_else(|| DbError::Corrupt("op: missing id".into()))?,
                false,
            ),
        };
        if is_insert {
            // Checked before the frame is written, not just before it is
            // applied: a frame that cannot apply must never be fsynced.
            // Covers the `_id` type, dotted keys and arrays in one walk, so
            // this gate and `insert_row` cannot drift apart.
            crate::columns::validate_storable(&op.payload, "")?;
        }
        if op.kind == OpKind::UpdateOne {
            let sets = match op.payload.get("sets") {
                Some(Json::Arr(a)) if a.len() % 2 == 0 => a,
                _ => return Err(DbError::Corrupt("update: bad sets".into())),
            };
            validate_sets(sets)?;
        }
        let h = crate::columns::id_hash(id);
        let key = (op.coll.as_str(), h);
        let live_exists = if is_insert {
            colls.get(&op.coll).and_then(|c| c.pk.get(h)).is_some()
        } else {
            colls.get(&op.coll).and_then(|c| c.find_row(id)).is_some()
        };
        let staged_exists = touched.contains(&key);
        if is_insert {
            if live_exists || staged_exists {
                return Err(DbError::DuplicateId(format!("{:?}", id)));
            }
            touched.insert(key);
        } else {
            if !live_exists && !staged_exists {
                return Err(DbError::NotFound(format!("{:?}", id)));
            }
            if op.kind == OpKind::DeleteOne {
                touched.insert(key);
            }
        }
    }
    Ok(())
}

fn json_contains_object_array(value: &Json) -> bool {
    match value {
        Json::Arr(items) => {
            items.iter().any(|item| matches!(item, Json::Obj(_)))
                || items.iter().any(json_contains_object_array)
        }
        Json::Obj(fields) => fields.iter().any(|(_, child)| json_contains_object_array(child)),
        _ => false,
    }
}

fn sync_parent(path: &Path) -> Result<(), DbError> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    lock::sync_dir(&dir)
}

// ---------------------------------------------------------------------------
// Replay-side mutators. These are the only functions that touch collections
// from WAL payloads; they validate and return DbError, never panic.
// ---------------------------------------------------------------------------

pub(crate) fn apply_insert(coll: &mut Collection, doc: &Json) -> Result<(), DbError> {
    let id = doc.get("_id").ok_or_else(|| DbError::NotFound("insert: missing _id".into()))?;
    let hash = crate::columns::id_hash(id);
    if coll.pk.get(hash).is_some() {
        return Err(DbError::DuplicateId(format!("{:?}", id)));
    }
    // Insert into the columns only after the index has accepted the key: the
    // other order leaves a phantom row in every column when the index rejects
    // it, which is how an aborted insert used to corrupt the row count.
    let row = coll.rows;
    if !coll.pk.insert(hash, row as u32) {
        return Err(DbError::DuplicateId(format!("{:?}", id)));
    }
    let inserted = match coll.insert_row(doc) {
        Ok(r) => r,
        Err(e) => {
            coll.pk.remove(hash);
            return Err(e);
        }
    };
    coll.live += 1;
    // Later indexed fields are now in the columns; index this row. This is a
    // no-op unless the collection has indexes, so unindexed writes pay one
    // `is_empty` test.
    coll.index_row_inserted(inserted);
    Ok(())
}

fn validate_array_shape(items: &[Json], field: &str) -> Result<(), DbError> {
    let has_object = items.iter().any(|i| matches!(i, Json::Obj(_)));
    if has_object {
        if items.iter().any(|i| !matches!(i, Json::Obj(_))) {
            return Err(DbError::UnsupportedField(format!(
                "{}: object arrays cannot mix objects with scalars or nested arrays", field
            )));
        }
        for item in items {
            let mut flat = Vec::new();
            crate::columns::flatten_object_element(&mut flat, "", item)?;
        }
    } else if items.iter().any(|i| matches!(i, Json::Arr(_))) {
        return Err(DbError::UnsupportedField(format!("{}: nested arrays are not supported", field)));
    }
    Ok(())
}

/// Can every `$set` pair be stored? `_id` is immutable; nested objects are
/// flattened, and arrays use the same shape validation as insert. The
/// pre-write validator and applier must agree or an unsupported value could
/// become silent null data.
pub(crate) fn validate_sets(sets: &[Json]) -> Result<(), DbError> {
    for pair in sets.chunks_exact(2) {
        let field = pair
            .first()
            .and_then(|f| f.as_str())
            .ok_or_else(|| DbError::Corrupt("update: field name".into()))?;
        let value = pair.get(1).ok_or_else(|| DbError::Corrupt("update: field value".into()))?;
        if field == "_id" {
            return Err(DbError::UnsupportedField("_id is immutable".into()));
        }
        // A `$set` field name is a path, so it obeys the column-name rule,
        // and a nested object is flattened the same way an insert is.
        if !crate::columns::field_name_is_valid(field) {
            return Err(DbError::UnsupportedField(format!(
                "{}: keys may not contain '.' (it is the path separator)",
                field
            )));
        }
        // Keep update validation aligned with insert validation, including
        // arrays nested under an object passed to `$set`.
        match value {
            Json::Arr(items) => validate_array_shape(items, field)?,
            Json::Obj(_) => {
                let mut flat = Vec::new();
                crate::columns::flatten(&mut flat, field, value)?;
                for (path, nested) in flat {
                    if let Json::Arr(items) = nested { validate_array_shape(&items, &path)?; }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

pub(crate) fn apply_update(coll: &mut Collection, doc: &Json) -> Result<(), DbError> {
    let id = doc.get("id").cloned().ok_or_else(|| DbError::Corrupt("update: no id".into()))?;
    let row = coll
        .find_row(&id)
        .ok_or_else(|| DbError::NotFound(format!("update: {:?}", id)))?;
    let sets = match doc.get("sets") {
        Some(Json::Arr(a)) if a.len() % 2 == 0 => a,
        _ => return Err(DbError::Corrupt("update: bad sets".into())),
    };
    // Validate the whole payload before the first mutation, so a bad pair
    // cannot leave the row half-updated.
    validate_sets(sets)?;
    for pair in sets.chunks_exact(2) {
        let field = pair
            .first()
            .and_then(|f| f.as_str())
            .ok_or_else(|| DbError::Corrupt("update: field name".into()))?;
        let value = pair.get(1).ok_or_else(|| DbError::Corrupt("update: field value".into()))?;
        coll.set_field(row, field, value)?;
    }
    // Any indexed field may have changed (including via a dotted path), and
    // the previous value is gone. Rebuild.
    coll.refresh_all_indexes();
    Ok(())
}

pub(crate) fn apply_delete(coll: &mut Collection, doc: &Json) -> Result<(), DbError> {
    let id = doc.get("id").cloned().ok_or_else(|| DbError::Corrupt("delete: no id".into()))?;
    let row = coll
        .find_row(&id)
        .ok_or_else(|| DbError::NotFound(format!("delete: {:?}", id)))?;
    set_bit(&mut coll.deleted, row, true);
    coll.live = coll.live.saturating_sub(1);
    // The old value is not readable after the tombstone, so rebuild rather
    // than remove. Deletes are rare relative to reads; a stale index row is a
    // wrong answer, which is much worse than an O(rows) repair.
    coll.refresh_all_indexes();
    Ok(())
}

// ---------------------------------------------------------------------------
// Column codec (SPEC §6.5). Slot count is derived from the null mask, so the
// payload length is unambiguous; encoders pad short columns with nulls.
// ---------------------------------------------------------------------------

fn trim_scalar_column(col: &mut Col, rows: usize) -> Result<(), DbError> {
    if col.null_mask().len() != rows.saturating_add(63) / 64 {
        return Err(DbError::Corrupt("child null-mask length disagrees with child rows".into()));
    }
    match col {
        Col::Int { v, .. } => { if v.len() < rows { return Err(DbError::Corrupt("short child int column".into())); } v.truncate(rows); }
        Col::Float { v, .. } => { if v.len() < rows { return Err(DbError::Corrupt("short child float column".into())); } v.truncate(rows); }
        Col::Bool { bits, len, .. } => {
            let words = rows.saturating_add(63) / 64;
            if *len < rows || bits.len() < words { return Err(DbError::Corrupt("short child bool column".into())); }
            *len = rows;
            bits.truncate(words);
        }
        Col::Dict { ids, .. } => { if ids.len() < rows { return Err(DbError::Corrupt("short child dict column".into())); } ids.truncate(rows); }
        Col::Arr { .. } | Col::ObjArr { .. } => return Err(DbError::Corrupt("nested arrays in object-array child column".into())),
    }
    Ok(())
}

pub(crate) fn read_col(b: &[u8], snapshot_format: u32) -> Result<(Col, usize), DbError> {
    let corrupt = |m: &str| DbError::Corrupt(format!("col: {}", m));
    let tag = *b.first().ok_or_else(|| corrupt("empty"))?;
    let mut i = 1usize;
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
    let nw = u32_at(&mut i)? as usize;
    if nw > (1 << 26) {
        return Err(corrupt("absurd mask length"));
    }
    let mut null = Vec::with_capacity(nw);
    for _ in 0..nw {
        null.push(u64_at(&mut i)?);
    }
    let slots = nw * 64;
    let col = match tag {
        0 => {
            // Bulk copy: an i64 column is `slots * 8` raw little-endian bytes,
            // and on every platform this runs on the in-memory layout is the
            // same, so one memcpy replaces a per-element bounds-checked decode.
            // (The unchecked path is guarded by a length check first.)
            let bytes = b.get(i..i + slots * 8).ok_or_else(|| corrupt("i64 bulk"))?;
            i += slots * 8;
            Col::Int { v: decode_i64(bytes), null }
        }
        1 => {
            let bytes = b.get(i..i + slots * 8).ok_or_else(|| corrupt("f64 bulk"))?;
            i += slots * 8;
            Col::Float { v: decode_f64(bytes), null }
        }
        2 => {
            // `len` is the true row count; `bits`/`null` are word-granular.
            let len = u32_at(&mut i)? as usize;
            let nb = u32_at(&mut i)? as usize;
            let mut bits = Vec::with_capacity(nb);
            for _ in 0..nb {
                bits.push(u64_at(&mut i)?);
            }
            Col::Bool { bits, len, null }
        }
        3 => {
            // The string->id `lookup` is NOT rebuilt here. It is only needed to
            // resolve a filter literal or to append a new value, and building
            // it means one HashMap entry per distinct string: on the 1M corpus
            // (`name` has 1M distinct values) that alone was 269 ms of a 354 ms
            // open, and its memory. It is rebuilt on first use instead.
            let nd = u32_at(&mut i)? as usize;
            let mut dict = Vec::with_capacity(nd);
            for _ in 0..nd {
                let sl = u32_at(&mut i)? as usize;
                let s = std::str::from_utf8(b.get(i..i + sl).ok_or_else(|| corrupt("str"))?)
                    .map_err(|_| corrupt("utf-8 str"))?
                    .to_string();
                i += sl;
                dict.push(s);
            }
            let bytes = b.get(i..i + slots * 4).ok_or_else(|| corrupt("ids bulk"))?;
            i += slots * 4;
            Col::Dict { ids: decode_u32(bytes), dict, lookup: HashMap::new(), null }
        }
        4 => {
            // Arr is variable width: `rows + 1` offsets, then the child column
            // as its own self-describing record. No `slots` padding here.
            let n_start = u32_at(&mut i)? as usize;
            if n_start > (1 << 26) || n_start == 0 {
                return Err(corrupt("arr offsets"));
            }
            let bytes = b.get(i..i + n_start * 4).ok_or_else(|| corrupt("arr bulk"))?;
            i += n_start * 4;
            let start = decode_u32(bytes);
            if nw != start.len().saturating_sub(1).saturating_add(63) / 64 {
                return Err(corrupt("arr parent null-mask length"));
            }
            // The offsets must be a non-decreasing table: if they are not, a
            // later `value_json` would slice nonsense out of the child. This is
            // cheap (it is already in memory) and it is the check that makes a
            // corrupt file an error instead of a wrong answer.
            if start.first().copied() != Some(0) { return Err(corrupt("arr offsets must start at zero")); }
            let mut prev = 0u32;
            for v in &start {
                if *v < prev {
                    return Err(corrupt("arr offsets not monotonic"));
                }
                prev = *v;
            }
            let child_len = u32_at(&mut i)? as usize;
            if child_len != prev as usize {
                return Err(corrupt("arr offsets disagree with recorded child length"));
            }
            let rest = b.get(i..).ok_or_else(|| corrupt("arr child"))?;
            let (mut child, used) = read_col(rest, snapshot_format)?;
            i += used;
            trim_scalar_column(&mut child, child_len).map_err(|_| corrupt("invalid arr child length"))?;
            Col::Arr { start, child: Box::new(child), null }
        }
        5 => {
            if snapshot_format < 3 { return Err(corrupt("object-array tag requires snapshot format 3")); }
            let n_start = u32_at(&mut i)? as usize;
            if n_start > (1 << 26) || n_start == 0 { return Err(corrupt("object-array offsets")); }
            let bytes = b.get(i..i + n_start * 4).ok_or_else(|| corrupt("object-array offsets bytes"))?;
            i += n_start * 4;
            let start = decode_u32(bytes);
            if nw != start.len().saturating_sub(1).saturating_add(63) / 64 {
                return Err(corrupt("object-array parent null-mask length"));
            }
            if start.first().copied() != Some(0) { return Err(corrupt("object-array offsets must start at zero")); }
            let mut prev = 0u32;
            for offset in &start {
                if *offset < prev { return Err(corrupt("object-array offsets not monotonic")); }
                prev = *offset;
            }
            let child_rows = u32_at(&mut i)? as usize;
            if child_rows != prev as usize { return Err(corrupt("object-array offsets disagree with child row count")); }
            let n_fields = u32_at(&mut i)? as usize;
            if n_fields > 1_000_000 { return Err(corrupt("absurd object-array field count")); }
            let mut fields: Vec<(String, Col)> = Vec::with_capacity(n_fields);
            for _ in 0..n_fields {
                let name_len = *b.get(i).ok_or_else(|| corrupt("object-array field name length"))? as usize;
                i += 1;
                let name = std::str::from_utf8(b.get(i..i + name_len).ok_or_else(|| corrupt("object-array field name"))?)
                    .map_err(|_| corrupt("object-array field utf-8"))?.to_string();
                i += name_len;
                if name.is_empty() || name.split('.').any(|part| part.is_empty()) {
                    return Err(corrupt("invalid object-array field path"));
                }
                if fields.iter().any(|(old, _): &(String, Col)| old == &name) { return Err(corrupt("duplicate object-array field")); }
                let (mut child, used) = read_col(b.get(i..).ok_or_else(|| corrupt("object-array child"))?, snapshot_format)?;
                i += used;
                trim_scalar_column(&mut child, child_rows).map_err(|_| corrupt("invalid object-array child length"))?;
                fields.push((name, child));
            }
            Col::ObjArr { start, fields, null }
        }
        _ => return Err(corrupt("unknown tag")),
    };
    Ok((col, i))
}

pub(crate) fn write_col(out: &mut Vec<u8>, col: &Col) {
    out.reserve(32);
    out.push(match col {
        Col::Int { .. } => 0,
        Col::Float { .. } => 1,
        Col::Bool { .. } => 2,
        Col::Dict { .. } => 3,
        // Tags 4 and 5 are scalar/object arrays; format 3 gates object arrays.
        Col::Arr { .. } => 4,
        Col::ObjArr { .. } => 5,
    });
    let nulls = col.null_mask();
    out.extend_from_slice(&(nulls.len() as u32).to_le_bytes());
    // Null masks are already `u64`s in wire byte order.
    push_u64_slice(out, nulls);
    let slots = nulls.len() * 64;
    match col {
        Col::Int { v, .. } => push_i64_slice(out, v, slots),
        Col::Float { v, .. } => push_f64_slice(out, v, slots),
        Col::Bool { bits, len, .. } => {
            out.extend_from_slice(&(*len as u32).to_le_bytes());
            out.extend_from_slice(&(bits.len() as u32).to_le_bytes());
            push_u64_slice(out, bits);
        }
        Col::Dict { ids, dict, .. } => {
            out.extend_from_slice(&(dict.len() as u32).to_le_bytes());
            for s in dict {
                out.extend_from_slice(&(s.len() as u32).to_le_bytes());
                out.extend_from_slice(s.as_bytes());
            }
            push_u32_slice(out, ids, slots);
        }
        Col::Arr { start, child, .. } => {
            // Variable width, so this column does NOT pad to `slots`: the
            // offset table is exactly rows+1 entries and the child is written
            // as its own self-describing column. A reader must not assume
            // `slots * width` here.
            out.extend_from_slice(&(start.len() as u32).to_le_bytes());
            for v in start {
                out.extend_from_slice(&v.to_le_bytes());
            }
            // The child's true length, not `child.rows()`: a fixed-width child
            // is padded to a whole null word, so rows() would overstate it and
            // the reader could not tell padding from data.
            let child_len = start.last().copied().unwrap_or(0);
            out.extend_from_slice(&child_len.to_le_bytes());
            write_col(out, child);
        }
        Col::ObjArr { start, fields, .. } => {
            out.extend_from_slice(&(start.len() as u32).to_le_bytes());
            for offset in start { out.extend_from_slice(&offset.to_le_bytes()); }
            let child_rows = start.last().copied().unwrap_or(0);
            out.extend_from_slice(&child_rows.to_le_bytes());
            out.extend_from_slice(&(fields.len() as u32).to_le_bytes());
            for (name, child) in fields {
                out.push(name.len().min(255) as u8);
                out.extend_from_slice(name.as_bytes());
                write_col(out, child);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Bulk column encode.
//
// The obvious `for r in 0..slots { out.extend_from_slice(&v[r].to_le_bytes()) }`
// does one 8-byte memcpy per row through a length-checking push: a 1M-row
// column became a million calls, and it dominated both directions (measured
// 377 ms just to *write* the snapshot). These copy the whole array at once.
// ---------------------------------------------------------------------------

#[cfg(target_endian = "little")]
fn push_i64_slice(out: &mut Vec<u8>, v: &[i64], slots: usize) {
    let n = slots.min(v.len());
    // SAFETY: i64 has no padding and every bit pattern is valid, so its
    // representation is exactly `n * 8` bytes.
    let bytes =
        unsafe { std::slice::from_raw_parts(v.as_ptr().cast::<u8>(), n * std::mem::size_of::<i64>()) };
    out.extend_from_slice(bytes);
    out.resize(out.len() + (slots - n) * 8, 0);
}

#[cfg(target_endian = "little")]
fn push_f64_slice(out: &mut Vec<u8>, v: &[f64], slots: usize) {
    let n = slots.min(v.len());
    // SAFETY: as above.
    let bytes =
        unsafe { std::slice::from_raw_parts(v.as_ptr().cast::<u8>(), n * std::mem::size_of::<f64>()) };
    out.extend_from_slice(bytes);
    out.resize(out.len() + (slots - n) * 8, 0);
}

#[cfg(target_endian = "little")]
fn push_u32_slice(out: &mut Vec<u8>, v: &[u32], slots: usize) {
    let n = slots.min(v.len());
    // SAFETY: as above.
    let bytes =
        unsafe { std::slice::from_raw_parts(v.as_ptr().cast::<u8>(), n * std::mem::size_of::<u32>()) };
    out.extend_from_slice(bytes);
    out.resize(out.len() + (slots - n) * 4, 0);
}

#[cfg(target_endian = "little")]
fn push_u64_slice(out: &mut Vec<u8>, v: &[u64]) {
    // SAFETY: as above.
    let bytes =
        unsafe { std::slice::from_raw_parts(v.as_ptr().cast::<u8>(), v.len() * std::mem::size_of::<u64>()) };
    out.extend_from_slice(bytes);
}

#[cfg(target_endian = "big")]
fn push_i64_slice(out: &mut Vec<u8>, v: &[i64], slots: usize) {
    for r in 0..slots {
        out.extend_from_slice(&v.get(r).copied().unwrap_or(0).to_le_bytes());
    }
}

#[cfg(target_endian = "big")]
fn push_f64_slice(out: &mut Vec<u8>, v: &[f64], slots: usize) {
    for r in 0..slots {
        out.extend_from_slice(&v.get(r).copied().unwrap_or(0.0).to_bits().to_le_bytes());
    }
}

#[cfg(target_endian = "big")]
fn push_u32_slice(out: &mut Vec<u8>, v: &[u32], slots: usize) {
    for r in 0..slots {
        out.extend_from_slice(&v.get(r).copied().unwrap_or(0).to_le_bytes());
    }
}

#[cfg(target_endian = "big")]
fn push_u64_slice(out: &mut Vec<u8>, v: &[u64]) {
    for w in v {
        out.extend_from_slice(&w.to_le_bytes());
    }
}

/// Accumulated `rebuild_pk` nanoseconds, reported when `FM_PROFILE=1`.
/// Not a hot path: one relaxed add per collection per open.
pub static PK_BENCH_NS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub(crate) fn rebuild_pk(coll: &mut Collection) {
    let t = std::time::Instant::now();
    // Hash straight out of the column. The old version built a `Json` per row
    // (and a `String` clone for dict ids) just to feed `id_hash`, which on a
    // 1M-row open is a million throwaway allocations.
    //
    // The table is pre-sized from a live-row count of zero (the done set), so
    // it never rehashes while filling: `PkIndex::insert` grows at 70% load and
    // each grow rehashes everything.
    // (hash, row) pairs, keeping the *original* row index: compaction
    // renumbers rows, but a decode must preserve the index the other columns
    // use.
    let mut hashes: Vec<(u64, u32)> = Vec::with_capacity(coll.live);
    if let Some(col) = coll.cols.get("_id") {
        match col {
            Col::Int { v, null } => {
                for row in 0..coll.rows {
                    if get_bit(&coll.deleted, row) || get_bit(null, row) {
                        continue;
                    }
                    if let Some(id) = v.get(row) {
                        hashes.push((crate::columns::id_hash_int(*id), row as u32));
                    }
                }
            }
            Col::Dict { ids, dict, null, .. } => {
                for row in 0..coll.rows {
                    if get_bit(&coll.deleted, row) || get_bit(null, row) {
                        continue;
                    }
                    if let Some(s) = ids.get(row).and_then(|id| dict.get(*id as usize)) {
                        hashes.push((crate::columns::id_hash_str(s), row as u32));
                    }
                }
            }
            _ => {}
        }
    }
    let mut pk = PkIndex::with_capacity(hashes.len());
    for (h, row) in hashes {
        pk.insert(h, row);
    }
    coll.pk = pk;
    PK_BENCH_NS.fetch_add(
        t.elapsed().as_nanos() as u64,
        std::sync::atomic::Ordering::Relaxed,
    );
}

impl Col {
    pub fn clone_col(&self) -> Col {
        match self {
            Col::Int { v, null } => Col::Int { v: v.clone(), null: null.clone() },
            Col::Float { v, null } => Col::Float { v: v.clone(), null: null.clone() },
            Col::Bool { bits, len, null } => {
                Col::Bool { bits: bits.clone(), len: *len, null: null.clone() }
            }
            Col::Dict { ids, dict, lookup, null } => Col::Dict {
                ids: ids.clone(),
                dict: dict.clone(),
                lookup: lookup.clone(),
                null: null.clone(),
            },
            Col::Arr { start, child, null } => Col::Arr {
                start: start.clone(),
                child: Box::new(child.clone_col()),
                null: null.clone(),
            },
            Col::ObjArr { start, fields, null } => Col::ObjArr {
                start: start.clone(),
                fields: fields.iter().map(|(name, col)| (name.clone(), col.clone_col())).collect(),
                null: null.clone(),
            },
        }
    }
}

impl Collection {
    pub fn clone_shallow(&self) -> Collection {
        let mut c = Collection::new(&self.name);
        c.rows = 0;
        c.live = 0;
        c.order = self.order.clone();
        c.type_conflicts = self.type_conflicts;
        for name in &self.order {
            if let Some(col) = self.cols.get(name.as_str()) {
                c.cols.insert(name.clone(), col.clone_col());
            }
        }
        c
    }
}

/// Give a document an `_id` if it lacks one (SPEC §4.2 ingest).
///
/// An NDJSON export of a real collection usually has `_id`; a CSV conversion
/// or a hand-written fixture usually does not. Deriving a stable, collision-free
/// integer id from the line position makes both ingestible, which is the only
/// reason ingest exists as a separate verb.
fn with_id(doc: &Json, next_id: &mut i64) -> Json {
    if doc.get("_id").is_some() {
        *next_id += 1;
        return doc.clone();
    }
    let mut kv = vec![("_id".to_string(), Json::Int(*next_id))];
    *next_id += 1;
    kv.extend(doc.fields().iter().cloned());
    Json::Obj(kv)
}

// ---------------------------------------------------------------------------
// Bulk column decode.
//
// Little-endian targets (x86_64, aarch64) can copy the payload straight into a
// `Vec<i64>`/`Vec<f64>`/`Vec<u32>`: the wire format is already the in-memory
// representation, so the per-element loop only cost bounds checks and gave the
// optimizer nothing to vectorize (measured: 177 MB/s, ~47 ns per 8-byte
// integer). Big-endian targets fall back to the portable path.
// ---------------------------------------------------------------------------

#[cfg(target_endian = "little")]
fn decode_i64(bytes: &[u8]) -> Vec<i64> {
    let n = bytes.len() / 8;
    let mut v: Vec<i64> = Vec::with_capacity(n);
    // SAFETY: `i64` is plain-old data, `bytes` is exactly `n * 8` bytes long
    // (checked by the caller's slice), and both are aligned by construction of
    // the destination Vec. No invalid bit patterns exist for i64.
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), v.as_mut_ptr().cast::<u8>(), n * 8);
        v.set_len(n);
    }
    v
}

#[cfg(target_endian = "little")]
fn decode_f64(bytes: &[u8]) -> Vec<f64> {
    let n = bytes.len() / 8;
    let mut v: Vec<f64> = Vec::with_capacity(n);
    // SAFETY: as above; every bit pattern is a valid f64 (including NaN).
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), v.as_mut_ptr().cast::<u8>(), n * 8);
        v.set_len(n);
    }
    v
}

#[cfg(target_endian = "little")]
fn decode_u32(bytes: &[u8]) -> Vec<u32> {
    let n = bytes.len() / 4;
    let mut v: Vec<u32> = Vec::with_capacity(n);
    // SAFETY: as above.
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), v.as_mut_ptr().cast::<u8>(), n * 4);
        v.set_len(n);
    }
    v
}

#[cfg(target_endian = "big")]
fn decode_i64(bytes: &[u8]) -> Vec<i64> {
    let mut v = Vec::with_capacity(bytes.len() / 8);
    let mut it = bytes.chunks_exact(8);
    for c in &mut it {
        let mut w = [0u8; 8];
        w.copy_from_slice(c);
        v.push(i64::from_le_bytes(w));
    }
    v
}

#[cfg(target_endian = "big")]
fn decode_f64(bytes: &[u8]) -> Vec<f64> {
    decode_i64(bytes).into_iter().map(|i| f64::from_bits(i as u64)).collect()
}

#[cfg(target_endian = "big")]
fn decode_u32(bytes: &[u8]) -> Vec<u32> {
    let mut v = Vec::with_capacity(bytes.len() / 4);
    let mut it = bytes.chunks_exact(4);
    for c in &mut it {
        let mut w = [0u8; 4];
        w.copy_from_slice(c);
        v.push(u32::from_le_bytes(w));
    }
    v
}

#[cfg(test)]
mod bulk_decode_tests {
    use super::*;

    #[test]
    fn bulk_decoders_round_trip() {
        let ints: Vec<i64> = vec![0, 1, -1, i64::MIN, i64::MAX, 42, -7];
        let mut bytes = Vec::new();
        for i in &ints {
            bytes.extend_from_slice(&i.to_le_bytes());
        }
        assert_eq!(decode_i64(&bytes), ints, "i64 raw copy must preserve order");

        let floats: Vec<f64> = vec![0.0, -0.0, 1.5, f64::INFINITY, -1.25e300];
        let mut bytes = Vec::new();
        for f in &floats {
            bytes.extend_from_slice(&f.to_bits().to_le_bytes());
        }
        let got = decode_f64(&bytes);
        assert_eq!(got.len(), floats.len());
        for (a, b) in got.iter().zip(&floats) {
            assert_eq!(a.to_bits(), b.to_bits(), "bit-exact");
        }

        let ids: Vec<u32> = vec![0, u32::MAX, 7, 1024];
        let mut bytes = Vec::new();
        for i in &ids {
            bytes.extend_from_slice(&i.to_le_bytes());
        }
        assert_eq!(decode_u32(&bytes), ids);
    }

    /// encode -> decode must be lossless, including padding for short columns.
    #[test]
    fn column_round_trips_through_encode_and_decode() {
        let ints = vec![0i64, 1, -1, i64::MAX, i64::MIN];
        let mut buf = Vec::new();
        write_col(
            &mut buf,
            &crate::columns::Col::Int { v: ints.clone(), null: vec![0b0000_0001] },
        );
        let (back, used) = read_col(&buf, SNAPSHOT_FORMAT).expect("decode int");
        assert_eq!(used, buf.len(), "decoder must consume the whole column");
        match back {
            crate::columns::Col::Int { v, null } => {
                assert_eq!(&v[..ints.len()], &ints[..]);
                assert_eq!(null, vec![0b0000_0001]);
            }
            _ => panic!("expected int column"),
        }

        let floats = vec![1.5f64, -2.25, 0.0];
        let mut buf = Vec::new();
        write_col(
            &mut buf,
            &crate::columns::Col::Float { v: floats.clone(), null: vec![0] },
        );
        let (back, used) = read_col(&buf, SNAPSHOT_FORMAT).expect("decode float");
        assert_eq!(used, buf.len());
        match back {
            crate::columns::Col::Float { v, .. } => {
                for (a, b) in v.iter().zip(&floats) {
                    assert_eq!(a.to_bits(), b.to_bits(), "bit-exact f64");
                }
            }
            _ => panic!("expected float column"),
        }

        let mut buf = Vec::new();
        write_col(
            &mut buf,
            &crate::columns::Col::Dict {
                ids: vec![0, 1, 0],
                dict: vec!["a".into(), "b".into()],
                lookup: [("a".to_string(), 0u32), ("b".to_string(), 1u32)]
                    .into_iter()
                    .collect(),
                null: vec![0],
            },
        );
        let (back, used) = read_col(&buf, SNAPSHOT_FORMAT).expect("decode dict");
        assert_eq!(used, buf.len());
        match back {
            crate::columns::Col::Dict { ids, dict, .. } => {
                assert_eq!(dict, vec!["a".to_string(), "b".to_string()]);
                assert_eq!(&ids[..3], &[0u32, 1, 0]);
            }
            _ => panic!("expected dict column"),
        }
    }

    #[test]
    fn object_array_commit_upgrades_snapshot_before_wal_append() {
        use std::time::{SystemTime, UNIX_EPOCH};
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).expect("clock").as_nanos();
        let dir = std::env::temp_dir().join(format!("fastmongo-objarr-{}-{}", std::process::id(), nonce));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("db.fdb");
        {
            let mut db = Db::open(&path, Mode::ReadWrite).expect("new db");
            let mut tx = db.begin();
            tx.insert("t", crate::json::parse(br#"{"_id":1,"n":7}"#).expect("parse")).expect("stage");
            tx.commit().expect("ordinary commit");
            db.compact().expect("snapshot");
        }
        // Simulate a legacy format-2 snapshot. Its payload only has scalar
        // columns and the format-2 index-name block, so it remains readable.
        {
            let mut file = OpenOptions::new().read(true).write(true).open(&path).expect("open fixture");
            let mut header = [0u8; wal::HEADER_LEN];
            file.read_exact(&mut header).expect("read header");
            let (end, _) = wal::decode_header(&header).expect("decode header");
            file.seek(SeekFrom::Start(0)).expect("seek");
            file.write_all(&wal::encode_header(end, 2)).expect("write legacy marker");
            file.sync_all().expect("sync");
        }
        {
            let mut db = Db::open(&path, Mode::ReadWrite).expect("open v2");
            assert_eq!(db.snapshot_format, 2);
            let mut tx = db.begin();
            tx.insert("t", crate::json::parse(br#"{"_id":2,"items":[{"x":1}]}"#).expect("parse"))
                .expect("stage object array");
            tx.commit().expect("commit upgrades then appends");
            assert_eq!(db.snapshot_format, 3);
        }
        {
            let mut file = File::open(&path).expect("open final");
            let mut header = [0u8; wal::HEADER_LEN];
            file.read_exact(&mut header).expect("read final header");
            assert_eq!(wal::decode_header(&header).expect("decode final").1, 3);
        }
        {
            let db = Db::open(&path, Mode::ReadOnly).expect("reopen v3 plus WAL");
            let row = db.coll("t").expect("collection").row_json(1);
            assert_eq!(row.get("items"), Some(&crate::json::parse(br#"[{"x":1}]"#).expect("parse")));
        }
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn object_array_column_round_trips_and_requires_format_three() {
        let mut coll = Collection::new("t");
        let doc = crate::json::parse(br#"{"_id":1,"items":[{"n":3,"nested":{"s":"a"}},{"s":"b"}]}"#).expect("parse");
        coll.insert_row(&doc).expect("insert");
        let original = coll.col("items").expect("object array").value_json(0).expect("value");
        let mut bytes = Vec::new();
        write_col(&mut bytes, coll.col("items").expect("object array"));
        let (decoded, used) = read_col(&bytes, 3).expect("format 3 decode");
        assert_eq!(used, bytes.len());
        assert_eq!(decoded.value_json(0), Some(original));
        assert!(read_col(&bytes, 2).is_err(), "old snapshot format rejects tag 5");

        let mut corrupt = bytes.clone();
        // Tag + parent null-word count + null words + offset count; corrupt
        // the first offset, which must be zero.
        let first_offset = 1 + 4 + 8 + 4;
        if let Some(byte) = corrupt.get_mut(first_offset) { *byte = 1; }
        assert!(read_col(&corrupt, 3).is_err(), "bad offsets are Corrupt");
    }

    /// A column shorter than its null mask must pad with zeros, not panic.
    #[test]
    fn short_column_pads_to_slot_count() {
        let mut buf = Vec::new();
        // 1 null word = 64 slots, but only 3 real values.
        write_col(
            &mut buf,
            &crate::columns::Col::Int { v: vec![7, 8, 9], null: vec![0] },
        );
        let (back, _) = read_col(&buf, SNAPSHOT_FORMAT).expect("decode padded");
        match back {
            crate::columns::Col::Int { v, .. } => {
                assert_eq!(v.len(), 64, "padded to one word");
                assert_eq!(&v[..3], &[7, 8, 9]);
                assert!(v[3..].iter().all(|x| *x == 0), "padding is zero");
            }
            _ => panic!("expected int column"),
        }
    }

    /// A short slice must decode to fewer elements, never read past the end.
    #[test]
    fn bulk_decoders_tolerate_partial_input() {
        assert_eq!(decode_i64(&[0u8; 12]).len(), 1);
        assert_eq!(decode_u32(&[0u8; 6]).len(), 1);
        assert_eq!(decode_i64(&[]).len(), 0);
    }
}
