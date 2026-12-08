//! Single-writer OS advisory lock via POSIX `flock(LOCK_EX | LOCK_NB)` on a
//! sidecar `<db>.lock` file. The lock is released automatically when the
//! handle drops, including when the process dies (unlike POSIX record locks).

use std::fs::{File, OpenOptions};
use std::os::unix::io::AsRawFd;
use std::path::Path;

const LOCK_EX: i32 = 2;
const LOCK_NB: i32 = 4;
const LOCK_UN: i32 = 8;

extern "C" {
    fn flock(fd: i32, operation: i32) -> i32;
}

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
        let rc = unsafe { flock(file.as_raw_fd(), LOCK_EX | LOCK_NB) };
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
        unsafe {
            flock(self.file.as_raw_fd(), LOCK_UN);
        }
    }
}
