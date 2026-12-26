//! Single-writer OS advisory lock via POSIX `flock(LOCK_EX | LOCK_NB)` on a
//! sidecar `<db>.lock` file. The lock is released automatically when the
//! handle drops, including when the process dies (unlike POSIX record locks).

use std::fs::{File, OpenOptions};
use std::os::unix::io::AsRawFd;
use std::path::Path;

// The spec mandates libc as the sole dependency; these constants come from it
// so the crate actually links it (and so the size ladder prices that honestly).
const LOCK_EX: i32 = libc::LOCK_EX;
const LOCK_NB: i32 = libc::LOCK_NB;
const LOCK_UN: i32 = libc::LOCK_UN;

pub struct FileLock {
    file: File,
}

impl FileLock {
    pub fn acquire(path: &Path) -> Result<FileLock, String> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .map_err(|e| format!("open lock {}: {}", path.display(), e))?;
        // SAFETY: `file` owns the descriptor and outlives the call.
        let rc = unsafe { libc::flock(file.as_raw_fd(), LOCK_EX | LOCK_NB) };
        if rc != 0 {
            return Err(format!(
                "DatabaseLocked: {} is already held by another writer",
                path.display()
            ));
        }
        Ok(FileLock { file })
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        // Closing the descriptor releases the flock; LOCK_UN states the intent.
        // SAFETY: the descriptor is still open at this point in Drop.
        unsafe {
            libc::flock(self.file.as_raw_fd(), LOCK_UN);
        }
    }
}
