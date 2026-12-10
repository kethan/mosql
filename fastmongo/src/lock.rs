//! Single-writer OS advisory lock (SPEC §6.1).
//!
//! `flock(LOCK_EX | LOCK_NB)` on a sidecar `<db>.lock` file. Released by
//! `Drop` and by process death — the reason to use flock rather than fcntl
//! record locks. A second opener in any process gets `DatabaseLocked`.

use crate::DbError;
use std::fs::{File, OpenOptions};
use std::os::unix::io::AsRawFd;
use std::path::Path;

pub struct FileLock {
    file: File,
}

impl FileLock {
    pub fn acquire(path: &Path) -> Result<FileLock, DbError> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .map_err(DbError::Io)?;
        // SAFETY: `file` owns the descriptor and outlives the call.
        let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if rc != 0 {
            return Err(DbError::DatabaseLocked { path: path.to_path_buf() });
        }
        Ok(FileLock { file })
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        // Closing the descriptor would release the lock anyway; LOCK_UN states
        // the intent. SAFETY: the descriptor is open until `file` drops.
        unsafe {
            libc::flock(self.file.as_raw_fd(), libc::LOCK_UN);
        }
    }
}

/// `<db>.lock` beside the database file.
pub fn sidecar(db: &Path) -> std::path::PathBuf {
    let mut s = db.as_os_str().to_os_string();
    s.push(".lock");
    std::path::PathBuf::from(s)
}

/// fsync a directory so a completed `rename` survives power loss (SPEC §6.3).
pub fn sync_dir(dir: &Path) -> Result<(), DbError> {
    let d = File::open(dir).map_err(DbError::Io)?;
    d.sync_all().map_err(DbError::Io)
}
