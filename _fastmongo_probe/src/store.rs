//! Single-file store: [32B header][columnar snapshot][WAL tail].
//! Compaction writes `app.fdb.tmp` (snapshot + fresh header), fsyncs it,
//! renames it over the live file, then fsyncs the parent directory.

use crate::columns::Collection;
use crate::json::Json;
use crate::lock::FileLock;
use crate::wal;
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

pub struct Db {
    pub colls: HashMap<String, Collection>,
    pub path: PathBuf,
    snapshot_end: u64,
    /// Held for as long as the Db lives: the flock must outlive every write.
    _lock: Option<FileLock>,
    /// Serialized snapshot, kept so compaction doesn't have to re-read it.
    snapshot_blob: Vec<u8>,
    file: File,
    pub wal_frames: usize,
    pub wal_valid_bytes: usize,
    /// Bytes of discarded tail (torn frames) at open time.
    pub torn_bytes: usize,
    pub torn_frames: usize,
}

impl Db {
    /// Open (or create) a database. Read-write mode takes the sidecar flock;
    /// a second opener gets `DatabaseLocked` before any bytes are touched.
    pub fn open(path: &Path, read_write: bool) -> Result<Db, String> {
        let lock = if read_write {
            Some(FileLock::acquire(&sidecar(path))?)
        } else {
            None
        };
        let mut f = OpenOptions::new()
            .read(true)
            .write(read_write)
            .create(read_write)
            .open(path)
            .map_err(|e| format!("open {}: {}", path.display(), e))?;
        let mut len = f.metadata().map_err(|e| e.to_string())?.len();
        if len == 0 {
            if !read_write {
                return Err("cannot create a database in read-only mode".into());
            }
            let h = wal::encode_header(32);
            f.write_all(&h).map_err(|e| e.to_string())?;
            f.sync_all().map_err(|e| e.to_string())?;
            sync_dir(path)?;
            // A brand-new file is exactly one header long. The metadata read
            // above predates that write, so refresh it.
            len = 32;
        }
        let mut hdr = [0u8; 32];
        f.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
        f.read_exact(&mut hdr).map_err(|e| format!("short header: {}", e))?;
        let snapshot_end = wal::decode_header(&hdr)?;
        if snapshot_end < 32 || snapshot_end > len {
            return Err(format!("snapshot end {} outside file (len {})", snapshot_end, len));
        }
        let mut blob = vec![0u8; (snapshot_end - 32) as usize];
        f.read_exact(&mut blob).map_err(|e| format!("short snapshot: {}", e))?;
        let mut colls = HashMap::new();
        if !blob.is_empty() {
            match wal::decode_snapshot(&blob) {
                Ok(snap) => {
                    for c in snap.collections {
                        colls.insert(c.name.clone(), c);
                    }
                }
                // A snapshot that cannot be decoded is fatal: frame-level
                // checksums cannot repair it, and silently starting empty
                // would be data loss dressed as success.
                Err(e) => return Err(format!("corrupt snapshot: {}", e)),
            }
        }
        let mut tail = Vec::new();
        f.seek(SeekFrom::Start(snapshot_end)).map_err(|e| e.to_string())?;
        f.read_to_end(&mut tail).map_err(|e| e.to_string())?;
        let rep = wal::replay(&tail, &mut colls);
        let valid_end = snapshot_end + rep.bytes_valid as u64;
        if read_write && valid_end < len {
            // Drop the torn tail immediately; otherwise the next append would
            // leave a valid frame buried behind garbage that replay can never
            // reach.
            f.set_len(valid_end).map_err(|e| format!("truncate torn tail: {}", e))?;
            f.sync_all().map_err(|e| e.to_string())?;
        }
        Ok(Db {
            colls,
            path: path.to_path_buf(),
            snapshot_end,
            _lock: lock,
            snapshot_blob: blob,
            file: f,
            wal_frames: rep.frames,
            wal_valid_bytes: rep.bytes_valid,
            torn_bytes: tail.len().saturating_sub(rep.bytes_valid),
            torn_frames: rep.torn_or_bad_tail,
        })
    }

    pub fn snapshot_end(&self) -> u64 {
        self.snapshot_end
    }

    pub fn coll(&self, name: &str) -> Option<&Collection> {
        self.colls.get(name)
    }

    pub fn coll_mut(&mut self, name: &str) -> &mut Collection {
        self.colls
            .entry(name.to_string())
            .or_insert_with(|| Collection::new(name))
    }

    /// Commit staged ops as one WAL frame: validate, append, fsync, then apply.
    pub fn commit(&mut self, txid: u64, ops: &[(u8, String, Json)]) -> Result<(), String> {
        let frame = wal::encode_frame(txid, ops);
        if !wal::frame_is_valid(&frame) {
            return Err("commit: frame failed its own checksum".into());
        }
        // Dry-run against shallow copies so a commit that cannot replay is
        // never written. Starting from the current schema means field-level
        // type mismatches are caught here rather than after the fsync.
        {
            let mut check: HashMap<String, Collection> = HashMap::new();
            for c in self.colls.values() {
                check.insert(c.name.clone(), c.clone_shallow());
            }
            let rep = wal::replay(&frame, &mut check);
            if rep.frames != 1 || rep.torn_or_bad_tail != 0 {
                return Err("commit: frame does not replay cleanly".into());
            }
        }
        self.file.seek(SeekFrom::End(0)).map_err(|e| e.to_string())?;
        self.file.write_all(&frame).map_err(|e| e.to_string())?;
        self.file.sync_data().map_err(|e| e.to_string())?;
        // Durable. Only now does it become visible.
        let rep = wal::replay(&frame, &mut self.colls);
        if rep.frames != 1 {
            return Err("commit: durable frame failed to apply".into());
        }
        self.wal_frames += 1;
        self.wal_valid_bytes += frame.len();
        Ok(())
    }

    /// Crash-safe compaction. Returns the new file size.
    pub fn compact(&mut self) -> Result<CompactionStats, String> {
        let dir = self
            .path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| PathBuf::from("."));
        let fname = self
            .path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or("db path has no file name")?
            .to_string();
        let tmp_path = dir.join(format!("{}.tmp", fname));

        // 1. Vacuum every collection into dense blocks (tombstones dropped).
        let mut live_colls: Vec<Collection> = self
            .colls
            .values()
            .filter(|c| c.rows > 0)
            .map(|c| c.vacuum())
            .collect();
        live_colls.sort_by(|a, b| a.name.cmp(&b.name));
        let before_rows: u64 = live_colls.iter().map(|c| c.live as u64).sum();
        let blob = wal::encode_snapshot(&live_colls);
        let header = wal::encode_header(32 + blob.len() as u64);

        // 2. Write the whole new file, then make it durable *before* it is
        //    reachable under the live name.
        let mut tmp = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&tmp_path)
            .map_err(|e| format!("create tmp: {}", e))?;
        tmp.write_all(&header).map_err(|e| e.to_string())?;
        tmp.write_all(&blob).map_err(|e| e.to_string())?;
        tmp.sync_all().map_err(|e| e.to_string())?;
        drop(tmp);

        // 3. Atomic replace, then fsync the directory entry itself.
        std::fs::rename(&tmp_path, &self.path).map_err(|e| format!("rename: {}", e))?;
        sync_dir(&self.path)?;

        // 4. Re-open the file we just produced and decode it: compaction is
        //    only trusted once its output has been read back.
        let f = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&self.path)
            .map_err(|e| e.to_string())?;
        let size = f.metadata().map_err(|e| e.to_string())?.len();
        let mut colls = HashMap::new();
        let mut after_rows = 0u64;
        let snap = wal::decode_snapshot(&blob)?;
        for c in snap.collections {
            after_rows += c.live as u64;
            colls.insert(c.name.clone(), c);
        }
        if before_rows != after_rows {
            return Err(format!(
                "compaction lost rows: {} -> {}",
                before_rows, after_rows
            ));
        }
        self.colls = colls;
        self.snapshot_end = 32 + blob.len() as u64;
        self.snapshot_blob = blob;
        self.file = f;
        self.wal_frames = 0;
        self.wal_valid_bytes = 0;
        self.torn_bytes = 0;
        self.torn_frames = 0;
        Ok(CompactionStats { bytes: size, live_rows: after_rows })
    }
}

pub struct CompactionStats {
    pub bytes: u64,
    pub live_rows: u64,
}

impl Collection {
    /// Shallow copy: fresh column vectors, same schema. Used to dry-run a frame.
    pub fn clone_shallow(&self) -> Collection {
        let mut c = Collection::new(&self.name);
        c.rows = 0;
        c.live = 0;
        c.order = self.order.clone();
        c.deleted = Vec::new();
        for k in &self.order {
            if let Some(col) = self.cols.get(k.as_str()) {
                c.cols.insert(k.clone(), col.clone_col());
            }
        }
        c
    }

    /// Drop tombstones, rebuild every column densely, forget dead dict entries.
    pub fn vacuum(&self) -> Collection {
        let mut out = Collection::new(&self.name);
        for row in 0..self.rows {
            if crate::columns::get_bit(&self.deleted, row) {
                continue;
            }
            let doc = self.row_json(row);
            let _ = out.insert(&doc);
        }
        out
    }
}

pub fn sidecar(path: &Path) -> PathBuf {
    let mut s = path.as_os_str().to_os_string();
    s.push(".lock");
    PathBuf::from(s)
}

/// fsync the directory that contains `path`, so a rename survives power loss.
pub fn sync_dir(path: &Path) -> Result<(), String> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let d = File::open(dir).map_err(|e| format!("open dir {}: {}", dir.display(), e))?;
    d.sync_all().map_err(|e| format!("fsync dir: {}", e))
}
