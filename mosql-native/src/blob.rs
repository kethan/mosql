//! The blob store: files on a disk.
//!
//! The Worker keeps its blobs in R2 or in S3. A native server keeps them
//! in a directory, which is the same idea with fewer moving parts: a key
//! is a path under the root, and a blob is the bytes at the end of it.
//!
//! Keys are checked before they are used. A key that tries to climb out
//! of the root — with `..`, with an absolute path, or with a segment that
//! is empty — is refused, so a request cannot write outside the store.

use std::path::{Path, PathBuf};

use better_auth_core::error::{AuthError, AuthResult};

/// The blob store: a directory.
#[derive(Debug, Clone)]
pub struct Blobs {
    root: PathBuf,
}

impl Blobs {
    /// A store over a directory. The directory is made if it is not there.
    pub fn open(root: impl AsRef<Path>) -> AuthResult<Blobs> {
        let root = root.as_ref().to_path_buf();
        std::fs::create_dir_all(&root)?;
        Ok(Blobs { root })
    }

    /// Where the blobs are kept.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Put a blob.
    pub fn put(&self, key: &str, body: &[u8]) -> AuthResult<()> {
        let path = self.path_of(key)?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, body)?;
        Ok(())
    }

    /// Read a blob, if it is there.
    pub fn get(&self, key: &str) -> AuthResult<Option<Vec<u8>>> {
        let path = self.path_of(key)?;
        match std::fs::read(path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(AuthError::internal(error.to_string())),
        }
    }

    /// Remove a blob. Removing one that is not there is not an error.
    pub fn delete(&self, key: &str) -> AuthResult<()> {
        let path = self.path_of(key)?;
        match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(AuthError::internal(error.to_string())),
        }
    }

    /// The keys under a prefix, in order.
    pub fn list(&self, prefix: &str) -> AuthResult<Vec<String>> {
        let mut keys = Vec::new();
        self.walk(&self.root, &self.root, prefix, &mut keys)?;
        keys.sort();
        Ok(keys)
    }

    fn walk(
        &self,
        root: &Path,
        directory: &Path,
        prefix: &str,
        keys: &mut Vec<String>,
    ) -> AuthResult<()> {
        let entries = match std::fs::read_dir(directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(AuthError::internal(error.to_string())),
        };
        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            if path.is_dir() {
                self.walk(root, &path, prefix, keys)?;
                continue;
            }
            let Some(key) = key_of(root, &path) else {
                continue;
            };
            if key.starts_with(prefix) {
                keys.push(key);
            }
        }
        Ok(())
    }

    /// The path a key names, if the key is one this store will serve.
    fn path_of(&self, key: &str) -> AuthResult<PathBuf> {
        let key = key.trim();
        if key.is_empty() {
            return Err(AuthError::bad_request(
                "INVALID_REQUEST",
                "no blob was named",
            ));
        }
        for segment in key.split('/') {
            if segment.is_empty() || segment == "." || segment == ".." {
                return Err(AuthError::bad_request(
                    "INVALID_REQUEST",
                    "the blob's name is not usable",
                ));
            }
        }
        Ok(self.root.join(key))
    }
}

/// The key a file names, relative to the root.
fn key_of(root: &Path, path: &Path) -> Option<String> {
    let relative = path.strip_prefix(root).ok()?;
    let key = relative.to_string_lossy().replace('\\', "/");
    if key.is_empty() {
        None
    } else {
        Some(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A store of its own, for one test.
    ///
    /// The name is part of the directory, because the tests run at the
    /// same time: two tests sharing one directory would see each
    /// other's blobs.
    fn store(name: &str) -> Blobs {
        let directory =
            std::env::temp_dir().join(format!("mosql-native-blobs-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        Blobs::open(directory).expect("a store")
    }

    #[test]
    fn a_blob_is_written_and_read() {
        let blobs = store("written");
        blobs.put("a/b.txt", b"hello").expect("a put");
        assert_eq!(
            blobs.get("a/b.txt").expect("a get"),
            Some(b"hello".to_vec())
        );
        assert_eq!(blobs.get("a/none.txt").expect("a get"), None);
    }

    #[test]
    fn a_key_cannot_climb_out_of_the_store() {
        let blobs = store("escape");
        assert!(blobs.put("../escape", b"x").is_err());
        assert!(blobs.put("a/../../escape", b"x").is_err());
        assert!(blobs.put("", b"x").is_err());
    }

    #[test]
    fn the_keys_are_listed() {
        let blobs = store("listed");
        blobs.put("a/one", b"1").expect("a put");
        blobs.put("a/two", b"2").expect("a put");
        blobs.put("b/three", b"3").expect("a put");
        assert_eq!(
            blobs.list("a/").expect("a list"),
            vec!["a/one".to_string(), "a/two".to_string()]
        );
    }

    #[test]
    fn a_blob_is_removed() {
        let blobs = store("removed");
        blobs.put("gone", b"x").expect("a put");
        blobs.delete("gone").expect("a delete");
        assert_eq!(blobs.get("gone").expect("a get"), None);
        blobs.delete("gone").expect("a delete again");
    }
}
