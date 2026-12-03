//! The configuration cache.
//!
//! The platform store is the source of truth. A cache is a copy of
//! what the store last said, and it is never one: a miss reads the
//! store again, and nothing the cache holds outlives the revision it
//! was read at.
//!
//! The key carries the application and the revision the configuration
//! was read at, so an entry from an earlier revision is not served
//! after an apply replaces it. The checksum is kept beside it so that
//! a caller can tell one configuration from another without reading
//! either.
//!
//! The cache holds no secret. It holds the configuration as the world
//! sees it — the redacted one — so a cache that is dumped, logged or
//! shared carries nothing that has to be kept.

use std::collections::BTreeMap;
use std::sync::Mutex;

use mosql::Value;

/// One application's cached configuration.
#[derive(Debug, Clone, PartialEq)]
pub struct CachedConfig {
    /// The revision the configuration was read at.
    ///
    /// Empty when the application has no revision yet: it was never
    /// applied, only made.
    pub revision: String,
    /// A checksum of the configuration.
    pub checksum: String,
    /// The configuration, as the world sees it: no secret in it.
    pub config: Value,
}

/// The configurations in force, one entry per application and revision.
///
/// A per-instance memory cache: two instances have two caches, and
/// neither is the other's authority.
#[derive(Debug, Default)]
pub struct ConfigCache {
    entries: Mutex<BTreeMap<(String, String), CachedConfig>>,
}

impl ConfigCache {
    /// An empty cache.
    pub fn new() -> Self {
        ConfigCache {
            entries: Mutex::new(BTreeMap::new()),
        }
    }

    /// The configuration of an application at a revision, if the cache
    /// holds it.
    ///
    /// An entry from another revision is not an answer: it describes a
    /// configuration that is no longer in force.
    pub fn get(&self, app: &str, revision: &str) -> Option<CachedConfig> {
        let key = (app.to_string(), revision.to_string());
        let entries = self.entries.lock().expect("not poisoned");
        entries.get(&key).cloned()
    }

    /// Keep a configuration, replacing whatever was kept for the
    /// application before.
    ///
    /// The older revisions go with it: they describe configurations
    /// that are no longer in force, and keeping them would let a
    /// caller read one by name.
    pub fn put(&self, app: &str, entry: CachedConfig) {
        let mut entries = self.entries.lock().expect("not poisoned");
        entries.retain(|(a, _), _| a != app);
        let key = (app.to_string(), entry.revision.clone());
        entries.insert(key, entry);
    }

    /// Forget an application's configuration.
    ///
    /// The next read goes to the store again.
    pub fn invalidate(&self, app: &str) {
        let mut entries = self.entries.lock().expect("not poisoned");
        entries.retain(|(a, _), _| a != app);
    }

    /// Forget everything.
    ///
    /// The store has been read again, so every entry is a copy of
    /// something that may no longer be true.
    pub fn clear(&self) {
        let mut entries = self.entries.lock().expect("not poisoned");
        entries.clear();
    }

    /// How many configurations are held.
    pub fn len(&self) -> usize {
        self.entries.lock().expect("not poisoned").len()
    }

    /// Whether the cache holds nothing.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}
