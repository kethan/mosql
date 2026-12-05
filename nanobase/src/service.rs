//! The service layer: events, hooks and custom methods.
//!
//! uflite's JavaScript has a service wrapper. `app.service('tasks', impl)`
//! hands back something you can hang events on — `tasks.on('created', fn)`,
//! with `updated`, `patched` and `removed` beside it — hooks around every
//! call, and any extra function on the implementation becomes a method of
//! its own.
//!
//! This is the same thing in Rust, over the platform's own operations. It
//! is the extension point: a program that embeds nanobase registers a
//! listener, a hook or a method, and every change that goes through the
//! service — from the command line, from the runtime API, or from the
//! program itself — passes it.
//!
//! The events fire *after* a successful change, never before and never
//! after a failure, so a listener can rely on the record it is handed
//! being the one that was stored.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use mosql::{Object, Value};
use uflite::db::block_on;
use uflite::error::{Error, Result};

use crate::acl::{Acl, Caller, Direction, Policy};
use crate::appauth::AppUser;
use crate::cache::{CachedConfig, ConfigCache};
use crate::clone::{CloneRequest, CloneSummary};
use crate::config::AppDoc;
use crate::db::AppDb;
use crate::platform::{AppRecord, PasswordHash, Platform, PlatformStore};
use crate::storage::{AppStorage, StorageResolver};

/// Refuse the collection an app's keys live in.
///
/// The keys are the platform's, not the app's: they live in the app's
/// database because that is where the app's own rows live, but they are
/// not one of the app's collections. The only way in is through the key
/// routes, which never show the hash — so a collection called this is
/// not there, as far as anybody else is concerned.
///
/// The application's own users are the same: they live in the
/// application's database, they are not one of its collections, and the
/// only way in is through the authentication routes, which never show
/// the hash either.
fn refuse_internal(collection: &str) -> Result<()> {
    if crate::keys::is_internal(collection)
        || crate::appauth::is_internal(collection)
        || crate::pubkey::is_internal(collection)
    {
        return Err(Error::not_found("no such collection"));
    }
    Ok(())
}

/// What happened.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Event {
    /// A record was made.
    Created,
    /// A record was replaced.
    Updated,
    /// A record was changed in part.
    Patched,
    /// A record was removed.
    Removed,
}

impl Event {
    /// The name the JavaScript side uses.
    pub fn name(&self) -> &'static str {
        match self {
            Event::Created => "created",
            Event::Updated => "updated",
            Event::Patched => "patched",
            Event::Removed => "removed",
        }
    }

    /// Every event, in the order they are listed in the docs.
    pub fn all() -> [Event; 4] {
        [
            Event::Created,
            Event::Updated,
            Event::Patched,
            Event::Removed,
        ]
    }
}

/// What a listener is told.
#[derive(Clone, Debug, Default)]
pub struct EventContext {
    /// The service the change happened in.
    pub service: String,
    /// The method that made the change: `create`, `update`, `patch`,
    /// `remove`.
    pub method: String,
    /// The record's id, when there is one.
    pub id: Option<String>,
    /// The app whose rows changed, when the change was to an app's rows.
    ///
    /// A row has no place in the platform's own list of apps, so without
    /// this a listener could not tell whose rows changed.
    pub app: Option<String>,
    /// The record as it stands after the change.
    pub record: Option<Value>,
    /// What went wrong, for the error hooks.
    pub error: Option<String>,
}

/// What a key migration did.
///
/// The platform used to keep every key in one list of its own. A key
/// now belongs to an app and lives in that app's database, so the keys
/// of an older platform are moved into their apps — and the ones that
/// cannot be moved are said out loud, rather than being lost.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct KeyMigration {
    /// The keys that were moved: the app, the key, and its name.
    pub moved: Vec<(String, String, String)>,
    /// The keys that named no app.
    ///
    /// They were made for the whole platform, which a key no longer
    /// is. They wait until somebody says which app they are for.
    pub unbound: Vec<String>,
    /// The keys whose app is no longer here.
    pub orphaned: Vec<String>,
}

/// A listener: run when an event fires.
///
/// An `Arc`, so the list can be cloned and the listeners can run without
/// the lock held — a listener is free to call back into the service.
pub type Listener = Arc<dyn Fn(&EventContext) + Send + Sync>;

/// When a hook runs.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Phase {
    /// Before the method does anything.
    Before,
    /// After the method has succeeded.
    After,
    /// After the method has failed.
    Error,
}

impl Phase {
    pub fn name(&self) -> &'static str {
        match self {
            Phase::Before => "before",
            Phase::After => "after",
            Phase::Error => "error",
        }
    }

    /// The key a hook is filed under when it is not for one method in
    /// particular.
    pub const ALL: &'static str = "all";
}

/// A hook: run around a method.
pub type Hook = Arc<dyn Fn(&EventContext) + Send + Sync>;

/// The hooks, by phase and by method.
#[derive(Default)]
pub struct Hooks {
    before: BTreeMap<String, Vec<Hook>>,
    after: BTreeMap<String, Vec<Hook>>,
    error: BTreeMap<String, Vec<Hook>>,
}

impl Hooks {
    /// A hook set with nothing in it.
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a hook for one method, or for every method with
    /// [`Phase::ALL`].
    pub fn add(&mut self, phase: Phase, method: &str, hook: Hook) -> &mut Self {
        let map = match phase {
            Phase::Before => &mut self.before,
            Phase::After => &mut self.after,
            Phase::Error => &mut self.error,
        };
        map.entry(method.to_string()).or_default().push(hook);
        self
    }

    fn run(&self, phase: Phase, method: &str, ctx: &EventContext) {
        let map = match phase {
            Phase::Before => &self.before,
            Phase::After => &self.after,
            Phase::Error => &self.error,
        };
        for key in [Phase::ALL, method] {
            if let Some(list) = map.get(key) {
                for hook in list {
                    hook(ctx);
                }
            }
        }
    }
}

/// A method the embedder added.
///
/// It is handed the service, so it can call the service's own methods,
/// and the arguments it was called with.
pub type CustomMethod = Arc<dyn Fn(&Service, &[String]) -> Result<Value> + Send + Sync>;

/// A service: the platform's operations, with events, hooks and extra
/// methods around them.
///
/// Cloning is cheap: the state is shared.
#[derive(Clone)]
pub struct Service {
    inner: Arc<Inner>,
}

struct Inner {
    name: String,
    store: Arc<dyn PlatformStore>,
    platform: Mutex<Platform>,
    listeners: Mutex<BTreeMap<Event, Vec<Listener>>>,
    hooks: Mutex<Hooks>,
    methods: Mutex<BTreeMap<String, CustomMethod>>,
    /// How an app's rows are reached.
    dbs: Mutex<Option<DbResolver>>,
    /// How an app's identities are reached.
    ///
    /// The same seam the rows go through, and a separate one: an
    /// application may keep its people in another database, and the
    /// resolver is only asked when it does.
    auth_dbs: Mutex<Option<DbResolver>>,
    /// How an app's files are reached.
    storage: Mutex<Option<StorageResolver>>,
    /// The configurations already read, one per application.
    ///
    /// A copy of what the platform said, and never the authority: a
    /// miss reads the platform again.
    config_cache: ConfigCache,
    /// Whether the keys of an older platform have been moved yet.
    migrated: AtomicBool,
}

/// How the service finds an app's rows.
///
/// The app's document says which engine the rows are in; this opens it.
/// The platform hands the service one of these, so the service never has
/// to know where an app's data lives.
pub type DbResolver = Arc<dyn Fn(&AppRecord) -> Result<Arc<dyn AppDb>> + Send + Sync>;

impl Service {
    /// A service over a store. The name is what the events and the hooks
    /// are filed under — `apps`, say.
    pub fn new(name: impl Into<String>, store: Arc<dyn PlatformStore>) -> Result<Self> {
        let mut platform = block_on(store.load())?;
        // An application that takes an email and a password and has no
        // signing secret of its own cannot sign anybody in: the secret
        // signs its tokens, and there is nowhere else to get one. Such
        // an application is given one here, so that a platform written
        // before the secret was promised still works.
        if repair_secrets(&mut platform) {
            block_on(store.save(&platform))?;
        }
        Ok(Service {
            inner: Arc::new(Inner {
                name: name.into(),
                store,
                platform: Mutex::new(platform),
                listeners: Mutex::new(BTreeMap::new()),
                hooks: Mutex::new(Hooks::new()),
                methods: Mutex::new(BTreeMap::new()),
                dbs: Mutex::new(None),
                auth_dbs: Mutex::new(None),
                storage: Mutex::new(None),
                config_cache: ConfigCache::new(),
                migrated: AtomicBool::new(false),
            }),
        })
    }

    /// The service's name.
    pub fn name(&self) -> &str {
        &self.inner.name
    }

    /// Say how an app's rows are reached.
    pub fn with_dbs(self, resolver: DbResolver) -> Self {
        *self.inner.dbs.lock().expect("not poisoned") = Some(resolver);
        self
    }

    /// Say how an app's identities are reached.
    ///
    /// The same seam the rows go through, and a separate one: an
    /// application may keep its people in another database, and the
    /// resolver is only asked when it does. Without one, an application
    /// that names no other database keeps its people in its own.
    pub fn with_auth_dbs(self, resolver: DbResolver) -> Self {
        *self.inner.auth_dbs.lock().expect("not poisoned") = Some(resolver);
        self
    }

    /// Say how an app's files are reached.
    ///
    /// The same seam the rows go through: the service does not know
    /// where an app's files live — the disk, or a bucket — and the host
    /// does. Without one, the storage routes answer that there is no
    /// storage, rather than pretending an app has no files.
    pub fn with_storage(self, resolver: StorageResolver) -> Self {
        *self.inner.storage.lock().expect("not poisoned") = Some(resolver);
        self
    }

    // ------------------------------------------------------------ events --

    /// Listen for an event. Listeners run in the order they were added.
    pub fn on(&self, event: Event, listener: Listener) {
        self.inner
            .listeners
            .lock()
            .expect("not poisoned")
            .entry(event)
            .or_default()
            .push(listener);
    }

    /// The events this service knows about.
    pub fn events(&self) -> Vec<&'static str> {
        Event::all().iter().map(|e| e.name()).collect()
    }

    fn fire(&self, event: Event, ctx: &EventContext) {
        let listeners = {
            let map = self.inner.listeners.lock().expect("not poisoned");
            match map.get(&event) {
                Some(list) => list.clone(),
                None => return,
            }
        };
        for listener in listeners {
            listener(ctx);
        }
    }

    // ------------------------------------------------------------- hooks --

    /// Add a hook. `method` is a method name, or [`Phase::ALL`] for every
    /// method.
    pub fn hook(&self, phase: Phase, method: &str, hook: Hook) {
        self.inner
            .hooks
            .lock()
            .expect("not poisoned")
            .add(phase, method, hook);
    }

    // ---------------------------------------------------- custom methods --

    /// Register a method of your own. It can then be called with
    /// [`Service::call`].
    pub fn method(&self, name: &str, method: CustomMethod) {
        self.inner
            .methods
            .lock()
            .expect("not poisoned")
            .insert(name.to_string(), method);
    }

    /// The names of the registered methods, the service's own included.
    pub fn method_names(&self) -> Vec<String> {
        let names: Vec<String> = self
            .inner
            .methods
            .lock()
            .expect("not poisoned")
            .keys()
            .cloned()
            .collect();
        names
    }

    /// Call a registered method by name.
    pub fn call(&self, name: &str, args: &[String]) -> Result<Value> {
        let method = self
            .inner
            .methods
            .lock()
            .expect("not poisoned")
            .get(name)
            .cloned()
            .ok_or_else(|| Error::not_found(format!("no method named {name}")))?;
        method(self, args)
    }

    // -------------------------------------------------------- operations --

    /// Re-read the platform from the store.
    ///
    /// The command line and a running server share the platform's file,
    /// so a key made with `nanobase key create` is not in the server's
    /// memory until the server looks again. This is how it looks again.
    /// The apps are re-read too, which is the same bargain.
    pub fn reload(&self) -> Result<()> {
        let platform = block_on(self.inner.store.load())?;
        *self.inner.platform.lock().expect("not poisoned") = platform;
        // The platform has been read again, so every cached
        // configuration is a copy of something that may no longer be
        // true.
        self.inner.config_cache.clear();
        // The platform that has just come in may have keys of an older
        // platform in it, so the migration is due again.
        self.inner.migrated.store(false, Ordering::SeqCst);
        Ok(())
    }

    /// The platform as it stands.
    pub fn platform(&self) -> Result<Platform> {
        Ok(self.inner.platform.lock().expect("not poisoned").clone())
    }

    // -------------------------------------------------------------- keys ---

    /// Does a key belong to this app?
    ///
    /// A key names the app it was made for. The id is what is written
    /// down; the name is what an older platform wrote, and a key is
    /// still that app's key when it names the app either way.
    fn key_belongs_to(record: &crate::platform::AppRecord, key_app: &str) -> bool {
        key_app == record.id || key_app == record.doc.app.name
    }

    /// The keys an app has.
    ///
    /// The keys live in the app's own database, so this reads them from
    /// there. The hash is never shown: a list is for seeing which keys
    /// exist, not what they are.
    ///
    /// A key belongs to one app. When two apps share a database — a
    /// clone that shares the source's rows — the collection holds both
    /// apps' keys, and each app is shown only its own.
    pub fn list_keys(&self, app: &str) -> Result<Vec<Value>> {
        let record = self.app_record(app)?;
        let db = self.db(app)?;
        let rows = db.rows(crate::keys::COLLECTION)?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            if let Some(key) = crate::keys::from_row(&row) {
                if !Self::key_belongs_to(&record, &key.app) {
                    continue;
                }
                out.push(crate::keys::to_public_row(&key));
            }
        }
        out.sort_by(|a, b| {
            let name = |v: &Value| {
                v.get("name")
                    .and_then(|n| n.as_str())
                    .unwrap_or_default()
                    .to_ascii_lowercase()
            };
            name(a).cmp(&name(b))
        });
        Ok(out)
    }

    /// Make an API key for an app. Returns the record and the key itself.
    ///
    /// The key is shown once. The app's database keeps a hash of it, so
    /// there is no second chance to read it.
    pub fn create_key(
        &self,
        app: &str,
        name: String,
        scopes: Vec<String>,
        expires_at: Option<i64>,
    ) -> Result<(Value, String)> {
        // The app must be there: a key belongs to an app, and the app's
        // database is where the key lives.
        let record = self.app_record(app)?;
        let now = crate::platform::now_secs();
        let (key, secret) =
            crate::apikey::ApiKey::create(&name, record.id.clone(), scopes, expires_at, now);
        let value = key.to_value();
        let db = self.db(app)?;
        db.insert(crate::keys::COLLECTION, crate::keys::to_row(&key))?;
        // The platform's directory says which app the key belongs to.
        // It is written after the key itself, so a failure here leaves
        // a key that cannot be found rather than a directory that
        // points at nothing — and the row is taken back out again.
        let mut platform = self.inner.platform.lock().expect("not poisoned");
        platform.register_key(&record.id, &key.preview, &key.id);
        if let Err(e) = block_on(self.inner.store.save(&platform)) {
            platform.unregister_key(&record.id, &key.id);
            let mut filter = Object::new();
            filter.set("id", Value::str(key.id.clone()));
            let _ = db.remove(crate::keys::COLLECTION, &Value::Object(filter));
            return Err(e);
        }
        Ok((value, secret))
    }

    /// Change an API key.
    pub fn patch_key(&self, app: &str, id: &str, changes: &Value) -> Result<Value> {
        let key = self.find_key(app, id)?;
        let mut key = key;
        // What the record was before the change, so the version is
        // moved only when something really changed.
        let before = (
            key.name.clone(),
            key.scopes.clone(),
            key.expires_at,
            key.revoked,
        );
        if let Some(name) = changes.get("name").and_then(|v| v.as_str()) {
            let name = name.trim();
            if name.is_empty() {
                return Err(Error::bad_request("the name of a key may not be empty"));
            }
            key.name = name.to_string();
        }
        if let Some(Value::Array(list)) = changes.get("scopes") {
            let scopes: Vec<String> = list
                .iter()
                .filter_map(|v| v.as_str().map(|s| s.trim().to_string()))
                .filter(|s| !s.is_empty())
                .collect();
            if let Some(unknown) = crate::apikey::first_unknown_scope(&scopes) {
                return Err(Error::bad_request(format!(
                    "there is no scope called {unknown}"
                )));
            }
            if scopes.is_empty() {
                return Err(Error::bad_request("a key needs at least one scope"));
            }
            key.scopes = scopes;
        }
        match changes.get("expiresAt") {
            Some(Value::Int(seconds)) => key.expires_at = Some(*seconds),
            Some(Value::Null) => key.expires_at = None,
            _ => {}
        }
        if let Some(Value::Bool(revoked)) = changes.get("revoked") {
            key.revoked = *revoked;
        }
        // The version goes up with the change it describes, in the same
        // write: the key is in the app's own database, and a reader
        // that compares the version cannot be told a change that did
        // not happen, nor miss one that did.
        if before
            != (
                key.name.clone(),
                key.scopes.clone(),
                key.expires_at,
                key.revoked,
            )
        {
            key.version += 1;
        }
        let db = self.db(app)?;
        let mut filter = Object::new();
        filter.set("id", Value::str(id));
        let updated = db.update(
            crate::keys::COLLECTION,
            &Value::Object(filter),
            &crate::keys::to_row(&key),
        )?;
        let Some(updated) = updated else {
            return Err(Error::not_found("no such API key"));
        };
        Ok(crate::keys::to_public_value(&updated))
    }

    /// Remove an API key.
    pub fn remove_key(&self, app: &str, id: &str) -> Result<Value> {
        let key = self.find_key(app, id)?;
        let db = self.db(app)?;
        let mut filter = Object::new();
        filter.set("id", Value::str(id));
        db.remove(crate::keys::COLLECTION, &Value::Object(filter))?;
        let mut platform = self.inner.platform.lock().expect("not poisoned");
        platform.unregister_key(&key.app, id);
        block_on(self.inner.store.save(&platform))?;
        Ok(crate::keys::to_public_row(&key))
    }

    // ------------------------------------------------- publishable keys ---

    /// The publishable keys an app has.
    ///
    /// They live in the app's own database, and their value is in the
    /// clear: a publishable key is not a secret, and a list that hid
    /// it would be a list nobody could use.
    ///
    /// A key belongs to one app. When two apps share a database — a
    /// clone that shares the source's rows — the collection holds both
    /// apps' keys, and each app is shown only its own.
    pub fn list_publishable_keys(&self, app: &str) -> Result<Vec<Value>> {
        let record = self.app_record(app)?;
        let db = self.db(app)?;
        let rows = db.rows(crate::pubkey::COLLECTION)?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            if let Some(key) = crate::pubkey::PublishableKey::from_value(&row) {
                if !Self::key_belongs_to(&record, &key.app) {
                    continue;
                }
                out.push(key.to_value());
            }
        }
        out.sort_by(|a, b| {
            let name = |v: &Value| {
                v.get("name")
                    .and_then(|n| n.as_str())
                    .unwrap_or_default()
                    .to_ascii_lowercase()
            };
            name(a).cmp(&name(b))
        });
        Ok(out)
    }

    /// Make a publishable key for an app.
    ///
    /// The value is in the clear and may be shown again: it is not a
    /// secret, and a key that cannot be read cannot be published. The
    /// key names the application, so the platform knows which
    /// application to ask when it is presented.
    pub fn create_publishable_key(
        &self,
        app: &str,
        name: String,
        expires_at: Option<i64>,
    ) -> Result<Value> {
        // The app must be there: a key belongs to an app, and the
        // app's database is where the key lives. The key names the app
        // by its id, because an id cannot be changed and a name can.
        let record = self.app_record(app)?;
        let now = crate::platform::now_secs();
        let key = crate::pubkey::PublishableKey::create(&name, &record.id, expires_at, now);
        let value = key.to_value();
        let db = self.db(app)?;
        db.insert(crate::pubkey::COLLECTION, key.to_stored_value())?;
        Ok(value)
    }

    /// One of an app's publishable keys.
    ///
    /// A key belongs to one app. A database shared with another app
    /// holds that app's keys too, and they are not this app's to read,
    /// change or remove.
    pub fn find_publishable_key(
        &self,
        app: &str,
        id: &str,
    ) -> Result<crate::pubkey::PublishableKey> {
        let record = self.app_record(app)?;
        let db = self.db(app)?;
        let mut filter = Object::new();
        filter.set("id", Value::str(id));
        let row = db
            .find_one(crate::pubkey::COLLECTION, &Value::Object(filter))?
            .ok_or_else(|| Error::not_found("no such publishable key"))?;
        let key = crate::pubkey::PublishableKey::from_value(&row)
            .ok_or_else(|| Error::internal("the publishable key cannot be read"))?;
        if !Self::key_belongs_to(&record, &key.app) {
            return Err(Error::not_found("no such publishable key"));
        }
        Ok(key)
    }

    /// Change a publishable key: its name, its expiry, or whether it is
    /// revoked.
    pub fn patch_publishable_key(&self, app: &str, id: &str, changes: &Value) -> Result<Value> {
        let mut key = self.find_publishable_key(app, id)?;
        // What the record was before the change, so the version is
        // moved only when something really changed.
        let before = (key.name.clone(), key.expires_at, key.revoked);
        if let Some(name) = changes.get("name").and_then(|v| v.as_str()) {
            let name = name.trim();
            if name.is_empty() {
                return Err(Error::bad_request("the name of a key may not be empty"));
            }
            key.name = name.to_string();
        }
        match changes.get("expiresAt") {
            Some(Value::Int(seconds)) => key.expires_at = Some(*seconds),
            Some(Value::Null) => key.expires_at = None,
            _ => {}
        }
        if let Some(Value::Bool(revoked)) = changes.get("revoked") {
            key.revoked = *revoked;
        }
        // The version goes up with the change it describes, in the same
        // write: the key is in the app's own database, and a reader
        // that compares the version cannot be told a change that did
        // not happen, nor miss one that did.
        if before != (key.name.clone(), key.expires_at, key.revoked) {
            key.version += 1;
        }
        let db = self.db(app)?;
        let mut filter = Object::new();
        filter.set("id", Value::str(id));
        let updated = db.update(
            crate::pubkey::COLLECTION,
            &Value::Object(filter),
            &key.to_stored_value(),
        )?;
        if updated.is_none() {
            return Err(Error::not_found("no such publishable key"));
        }
        // The answer is the key as the world sees it — the two moments
        // as dates, not as the seconds they are stored as.
        Ok(key.to_value())
    }

    /// Remove a publishable key.
    pub fn remove_publishable_key(&self, app: &str, id: &str) -> Result<Value> {
        let key = self.find_publishable_key(app, id)?;
        let db = self.db(app)?;
        let mut filter = Object::new();
        filter.set("id", Value::str(id));
        db.remove(crate::pubkey::COLLECTION, &Value::Object(filter))?;
        Ok(key.to_value())
    }

    /// The publishable key a value belongs to, read from the app's own
    /// database.
    ///
    /// The application is named by the value itself, so the platform
    /// knows which application to ask before it reads anything. The
    /// comparison is in constant time, and the answer says whether the
    /// value is this key.
    pub fn verify_publishable_key(
        &self,
        app: &str,
        secret: &str,
    ) -> Result<Option<crate::pubkey::PublishableKey>> {
        let db = match self.db(app) {
            Ok(db) => db,
            // An application that is not there is simply not this
            // key's application. Any other trouble — a database that
            // will not open — is said out loud, so a broken database
            // is not mistaken for a wrong key.
            Err(e) if e.is_not_found() => return Ok(None),
            Err(e) => return Err(e),
        };
        let mut filter = Object::new();
        filter.set("key", Value::str(secret));
        let row = db.find_one(crate::pubkey::COLLECTION, &Value::Object(filter))?;
        let Some(row) = row else {
            return Ok(None);
        };
        let key = crate::pubkey::PublishableKey::from_value(&row)
            .ok_or_else(|| Error::internal("the publishable key cannot be read"))?;
        // A key belongs to one app. A database shared with another app
        // holds that app's keys too, and they are not this app's.
        if key.app != app {
            return Ok(None);
        }
        if key.verify(secret) {
            return Ok(Some(key));
        }
        Ok(None)
    }

    /// Remember that a publishable key was used.
    ///
    /// The write is at most one a minute: a key used a thousand times a
    /// second must not write a thousand times a second, and "when was
    /// this last used" does not need to be exact to the second.
    ///
    /// The version does **not** go up. The time a key was last used is
    /// not a permission — it is a fact about the past, it is
    /// approximate, and a reader that cached it would be caching a
    /// number that is wrong by up to a minute anyway.
    pub fn touch_publishable_key(&self, app: &str, id: &str, now: i64) -> Result<()> {
        let Ok(mut key) = self.find_publishable_key(app, id) else {
            return Ok(());
        };
        if let Some(last) = key.last_used_at {
            if now - last < 60 {
                return Ok(());
            }
        }
        key.last_used_at = Some(now);
        let db = self.db(app)?;
        let mut filter = Object::new();
        filter.set("id", Value::str(id));
        db.update(
            crate::pubkey::COLLECTION,
            &Value::Object(filter),
            &key.to_stored_value(),
        )?;
        Ok(())
    }

    /// Move the keys an older platform kept into their apps, once.
    ///
    /// This is what the platform does when it starts, and what a
    /// command does before it reads the keys. A platform with no old
    /// keys has nothing to do, and the flag says so.
    ///
    /// Without a way to open an app's database there is nowhere to move
    /// a key to, so the keys wait rather than being lost.
    pub fn ensure_migrated(&self) -> Result<KeyMigration> {
        if self.inner.migrated.load(Ordering::SeqCst) {
            return Ok(KeyMigration::default());
        }
        if self.inner.dbs.lock().expect("not poisoned").is_none() {
            return Ok(KeyMigration::default());
        }
        let report = self.migrate_keys()?;
        self.inner.migrated.store(true, Ordering::SeqCst);
        Ok(report)
    }

    /// Move the keys an older platform kept into the apps they belong to.
    ///
    /// The platform used to keep every key in one list of its own. A key
    /// now belongs to an app and lives in that app's database, so a
    /// platform file from before that change is read into the
    /// platform's legacy list and moved here:
    ///
    /// * a key that named an app is moved into that app's rows, and
    ///   the app's directory points at it. The hash comes with it, so
    ///   the secret that was shown once still works.
    /// * a key that named no app had authority over the whole
    ///   platform, which a key no longer has. It waits, and says so,
    ///   rather than being dropped or quietly given an app it was
    ///   never made for.
    pub fn migrate_keys(&self) -> Result<KeyMigration> {
        let mut report = KeyMigration::default();
        // The keys are read, not taken: the lock is let go while they
        // are moved, because opening an app's database asks the
        // platform for the app.
        //
        // Reading rather than taking is deliberate. If an app's
        // database cannot be opened, the move stops with an error —
        // and if the keys had been taken out of the platform, they
        // would be gone from it, and the next write of the platform
        // would write them gone. The keys stay where they are until
        // the whole move has worked.
        let waiting = {
            let platform = self.inner.platform.lock().expect("not poisoned");
            platform.legacy_keys.clone()
        };
        if waiting.is_empty() {
            return Ok(report);
        }
        let mut left = Vec::new();
        let mut moved = Vec::new();
        for legacy in waiting {
            let Some(app) = legacy.app.clone() else {
                // A key for the whole platform. It waits for an owner
                // to say which app it is for.
                report.unbound.push(legacy.id.clone());
                left.push(legacy);
                continue;
            };
            let record = {
                let platform = self.inner.platform.lock().expect("not poisoned");
                platform.find_app(&app).cloned()
            };
            let Some(record) = record else {
                // The app it was made for is not here any more, so the
                // key can never be used again. It waits with the
                // others rather than being thrown away.
                report.orphaned.push(legacy.id.clone());
                left.push(legacy);
                continue;
            };
            let bound = legacy.bind(&record.id);
            let db = self.db(&record.id)?;
            let mut filter = Object::new();
            filter.set("id", Value::str(bound.id.clone()));
            if db
                .find_one(crate::keys::COLLECTION, &Value::Object(filter))?
                .is_none()
            {
                db.insert(crate::keys::COLLECTION, crate::keys::to_row(&bound))?;
            }
            moved.push((record.id.clone(), bound.preview.clone(), bound.id.clone()));
            report.moved.push((record.id, bound.id, bound.name));
        }
        let mut platform = self.inner.platform.lock().expect("not poisoned");
        for (app, preview, id) in moved {
            platform.register_key(&app, &preview, &id);
        }
        platform.legacy_keys = left;
        block_on(self.inner.store.save(&platform))?;
        Ok(report)
    }

    /// Bind a key an older platform kept to an app.
    ///
    /// The key is moved into the app's own database, and the app's
    /// directory points at it. This is how a key that was made for the
    /// whole platform becomes a key of one app.
    pub fn bind_legacy_key(&self, app: &str, id: &str) -> Result<Value> {
        let record = self.app_record(app)?;
        // The key is taken out of the platform first, and the lock is
        // let go: the app's database is opened on the way in.
        let legacy = {
            let mut platform = self.inner.platform.lock().expect("not poisoned");
            let Some(index) = platform.legacy_keys.iter().position(|k| k.id == id) else {
                return Err(Error::not_found("no such API key"));
            };
            platform.legacy_keys.remove(index)
        };
        let bound = legacy.bind(&record.id);
        let db = self.db(&record.id)?;
        db.insert(crate::keys::COLLECTION, crate::keys::to_row(&bound))?;
        let mut platform = self.inner.platform.lock().expect("not poisoned");
        platform.register_key(&record.id, &bound.preview, &bound.id);
        block_on(self.inner.store.save(&platform))?;
        Ok(crate::keys::to_public_row(&bound))
    }

    /// The keys an older platform kept, and that have not been moved.
    pub fn legacy_keys(&self) -> Result<Vec<crate::apikey::LegacyKey>> {
        let platform = self.platform()?;
        Ok(platform.legacy_keys.clone())
    }

    /// One of an app's keys, by id.
    pub fn find_key(&self, app: &str, id: &str) -> Result<crate::apikey::ApiKey> {
        let record = self.app_record(app)?;
        let db = self.db(app)?;
        let mut filter = Object::new();
        filter.set("id", Value::str(id));
        let row = db
            .find_one(crate::keys::COLLECTION, &Value::Object(filter))?
            .ok_or_else(|| Error::not_found("no such API key"))?;
        let key = crate::keys::from_row(&row)
            .ok_or_else(|| Error::internal("the API key cannot be read"))?;
        // A key belongs to one app. A database shared with another app
        // holds that app's keys too, and they are not this app's to
        // read, change or remove.
        if !Self::key_belongs_to(&record, &key.app) {
            return Err(Error::not_found("no such API key"));
        }
        Ok(key)
    }

    /// Remember that a key was used.
    ///
    /// The write is at most one a minute: a key used a thousand times a
    /// second must not write a thousand times a second, and "when was
    /// this last used" does not need to be exact to the second.
    ///
    /// The version does **not** go up. The time a key was last used is
    /// not a permission — it is a fact about the past, it is
    /// approximate, and a reader that cached it would be caching a
    /// number that is wrong by up to a minute anyway.
    pub fn touch_key(&self, app: &str, id: &str, now: i64) -> Result<()> {
        let Ok(mut key) = self.find_key(app, id) else {
            return Ok(());
        };
        if let Some(last) = key.last_used_at {
            if now - last < 60 {
                return Ok(());
            }
        }
        key.last_used_at = Some(now);
        let db = self.db(app)?;
        let mut filter = Object::new();
        filter.set("id", Value::str(id));
        db.update(
            crate::keys::COLLECTION,
            &Value::Object(filter),
            &crate::keys::to_row(&key),
        )?;
        Ok(())
    }

    /// The key a secret belongs to, read from the app's own database.
    ///
    /// The app is found from the platform's directory — the preview says
    /// which app — and the key is read from that app's rows. The hash
    /// is compared in constant time, and the answer says whether the
    /// secret is this key.
    pub fn verify_key(
        &self,
        app: &str,
        id: &str,
        secret: &str,
    ) -> Result<Option<crate::apikey::ApiKey>> {
        let key = match self.find_key(app, id) {
            Ok(key) => key,
            // A key that is not there is simply not this secret. Any
            // other trouble — a database that will not open, a row that
            // cannot be read — is said out loud, so a broken database
            // is not mistaken for a wrong key.
            Err(e) if e.is_not_found() => return Ok(None),
            Err(e) => return Err(e),
        };
        if key.verify(secret) {
            return Ok(Some(key));
        }
        Ok(None)
    }

    /// The platform's apps, as values.
    pub fn list(&self) -> Result<Vec<Value>> {
        let platform = self.platform()?;
        Ok(platform.apps.iter().map(record_value).collect())
    }

    /// One app, by id or by name.
    pub fn find(&self, key: &str) -> Result<Option<Value>> {
        let platform = self.platform()?;
        Ok(platform.find_app(key).map(record_value))
    }

    /// The configuration an application is in, as the world sees it.
    ///
    /// The secrets are out of it: this is the redacted configuration,
    /// the one the world may be shown.
    ///
    /// The platform is the authority. The cache holds what the
    /// platform last said, keyed by the application and the revision
    /// it was read at, so an entry from an earlier revision is never
    /// served; a miss reads the platform again.
    pub fn config_for(&self, app: &str) -> Result<CachedConfig> {
        // The platform is read once: the application's id, the
        // revision it is at, and — on a miss — the configuration
        // itself. The cache is consulted in between, and it is only
        // ever consulted with the revision the platform says.
        let platform = self.inner.platform.lock().expect("not poisoned");
        let record = platform
            .find_app(app)
            .ok_or_else(|| Error::not_found(format!("no app named {app}")))?;
        let id = record.id.clone();
        let revision = platform
            .current_revision(&id)
            .map(|r| r.id.clone())
            .unwrap_or_default();
        if let Some(entry) = self.inner.config_cache.get(&id, &revision) {
            return Ok(entry);
        }
        // A miss: the platform is the authority, so the configuration
        // is read from it and what it says is what is cached.
        let config = record.doc.config.redacted_value();
        let checksum = crate::config::checksum_of(&config);
        let entry = CachedConfig {
            revision,
            checksum,
            config,
        };
        self.inner.config_cache.put(&id, entry.clone());
        Ok(entry)
    }

    /// The webhook configuration of an application, with its secrets.
    ///
    /// The delivery needs the secret, and the secret is never in the
    /// configuration the world may see — so this is the one place the
    /// real one is read from.
    pub fn webhooks_for(&self, app: &str) -> Result<crate::webhooks::AppWebhooks> {
        let platform = self.inner.platform.lock().expect("not poisoned");
        let record = platform
            .find_app(app)
            .ok_or_else(|| Error::not_found(format!("no app named {app}")))?;
        Ok(crate::webhooks::AppWebhooks {
            name: record.doc.app.name.clone(),
            config: record.doc.config.webhooks.clone(),
        })
    }

    /// How many configurations the cache holds.
    ///
    /// The cache is a copy and never the authority; this is here so a
    /// test can see that a miss really did read the platform again.
    pub fn cached_config_count(&self) -> usize {
        self.inner.config_cache.len()
    }

    /// Forget every cached configuration.
    ///
    /// The platform has been read again, so every entry is a copy of
    /// something that may no longer be true.
    pub fn clear_config_cache(&self) {
        self.inner.config_cache.clear();
    }

    /// An app's own database configuration, with its secrets.
    ///
    /// The document the world sees has the password taken out of it, but
    /// the platform still holds it: this is the platform's own copy,
    /// and it is what a connection is opened with.
    pub fn database_config(&self, app: &str) -> Result<crate::config::DatabaseConfig> {
        let record = self.app_record(app)?;
        Ok(record.doc.config.database.clone())
    }

    /// One app, with its secrets.
    ///
    /// The owner may see what the platform holds; a program may not.
    pub fn find_with_secrets(&self, key: &str) -> Result<Option<Value>> {
        let platform = self.platform()?;
        Ok(platform.find_app(key).map(record_value_with_secrets))
    }

    /// Create an app. Fires [`Event::Created`].
    ///
    /// A document that carries rows is a recipe, and the recipe is
    /// followed: the app is made, its tables are there, and its rows are
    /// written. The rows are written before the platform is saved, so
    /// that a row the database refuses does not leave an app behind with
    /// half its rows.
    pub fn create(&self, doc: AppDoc) -> Result<Value> {
        let ctx = self.context("create", None);
        self.run_before(&ctx);
        let now = crate::platform::now_secs();
        let rows = doc.data.clone();
        let name = doc.app.name.clone();
        // The app is made first, so that its database is known, and the
        // lock is let go before the rows are written: writing a row
        // looks the app up, and the lookup would wait for a lock that
        // is already held.
        let (id, value) = {
            let mut platform = self.inner.platform.lock().expect("not poisoned");
            let created = platform.create_app(doc, now)?;
            (created.id.clone(), record_value(created))
        };
        if let Err(e) = self.write_seeded_rows(&id, &name, &rows) {
            // The app goes away again: a platform that says an app
            // exists while its rows are missing is worse than no app.
            let mut platform = self.inner.platform.lock().expect("not poisoned");
            platform.forget_app(&id);
            let _ = block_on(self.inner.store.save(&platform));
            return Err(e);
        }
        {
            let platform = self.inner.platform.lock().expect("not poisoned");
            block_on(self.inner.store.save(&platform))?;
        }
        let ctx = EventContext {
            id: value.get("id").and_then(|v| v.as_str()).map(str::to_string),
            record: Some(value.clone()),
            ..ctx
        };
        self.run_after(&ctx);
        self.fire(Event::Created, &ctx);
        Ok(value)
    }

    /// Refuse a row that would make two rows the same.
    ///
    /// A column the app declares `unique` is a promise that no two rows
    /// hold the same value in it. The platform keeps the promise: the
    /// row is looked up before it goes in, and a row that would make
    /// two the same is refused with `409`.
    ///
    /// `exclude` is the row being changed, when this is an update: a
    /// row that keeps its own value is not a duplicate of itself.
    fn check_unique(
        &self,
        app: &str,
        collection: &str,
        row: &Value,
        exclude: Option<&Value>,
    ) -> Result<()> {
        let record = self.app_record(app)?;
        let Some(def) = record.doc.schema.get(collection) else {
            return Ok(());
        };
        let unique: Vec<&String> = def
            .columns
            .iter()
            .filter(|(_, column)| column.unique)
            .map(|(name, _)| name)
            .collect();
        if unique.is_empty() {
            return Ok(());
        }
        let Some(object) = row.as_object() else {
            return Ok(());
        };
        let db = self.db(app)?;
        for name in unique {
            let Some(value) = object.get(name) else {
                continue;
            };
            if value.is_null() {
                // A column with no value is not the same value twice:
                // there is nothing to be unique about.
                continue;
            }
            let mut filter = Object::new();
            filter.set(name.clone(), value.clone());
            let mut matching = db.find(collection, &Value::Object(filter), None, None)?;
            if let Some(exclude) = exclude {
                let id = exclude.get("id").cloned();
                matching.retain(|row| row.get("id").cloned() != id);
            }
            if !matching.is_empty() {
                return Err(Error::conflict(format!(
                    "another row of {collection} already has that {name}"
                )));
            }
        }
        Ok(())
    }

    /// Leave out the fields the caller may not read.
    ///
    /// A field a rule closes is not in the answer: the caller does not
    /// learn that the field is there, and does not learn what is in it.
    fn hide_fields(
        &self,
        acl: Option<&Acl>,
        caller: &Caller,
        collection: &str,
        method: &str,
        row: Value,
    ) -> Value {
        let Some(object) = row.as_object() else {
            return row;
        };
        let mut out = Object::new();
        for (name, value) in object.iter() {
            if Policy::may_use_field(acl, caller, collection, method, &row, name, Direction::Read) {
                out.set(name.clone(), value.clone());
            }
        }
        Value::Object(out)
    }

    /// Refuse a write to a field the caller may not write.
    ///
    /// The refusal names the field, so that the caller knows which one
    /// of the fields it sent is the one it may not set.
    fn check_fields_writable(
        &self,
        acl: Option<&Acl>,
        caller: &Caller,
        collection: &str,
        method: &str,
        row: &Value,
    ) -> Result<()> {
        let Some(object) = row.as_object() else {
            return Ok(());
        };
        for name in object.keys() {
            if !Policy::may_use_field(acl, caller, collection, method, row, name, Direction::Write)
            {
                return Err(Error::bad_request(format!(
                    "the app's rules do not allow the field {name:?} to be written"
                )));
            }
        }
        Ok(())
    }

    /// Refuse a replacement that writes a field the caller may not
    /// write.
    ///
    /// A replacement writes every field it names and takes away every
    /// field it leaves out, so both are writes: a caller that may not
    /// write a field may not drop it either.
    ///
    /// The rules are asked about the row as it is, because that is the
    /// row they are about: a rule whose check accepts the row is the
    /// rule that says which of its fields may be written.
    ///
    /// The refusal names the field, so that the caller knows which one
    /// of the fields it sent is the one it may not set.
    fn check_replacement_writable(
        &self,
        acl: Option<&Acl>,
        caller: &Caller,
        collection: &str,
        before: &Value,
        document: &Value,
    ) -> Result<()> {
        let Some(fields) = before.as_object() else {
            return Ok(());
        };
        let Some(written_fields) = document.as_object() else {
            return Ok(());
        };
        for name in written_fields.keys() {
            if !Policy::may_use_field(
                acl,
                caller,
                collection,
                "update",
                before,
                name,
                Direction::Write,
            ) {
                return Err(Error::bad_request(format!(
                    "the app's rules do not allow the field {name:?} to be written"
                )));
            }
        }
        for name in fields.keys() {
            if written_fields.get(name).is_some() {
                continue;
            }
            // The platform's own fields are carried over, not dropped.
            if crate::config::RESERVED_FIELDS.contains(&name) {
                continue;
            }
            if !Policy::may_use_field(
                acl,
                caller,
                collection,
                "update",
                before,
                name,
                Direction::Write,
            ) {
                return Err(Error::bad_request(format!(
                    "the app's rules do not allow the field {name:?} to be written"
                )));
            }
        }
        Ok(())
    }

    /// Check a row against the columns the app declares.
    ///
    /// The row being written: the whole row for an insert, the fields
    /// being changed for an update. A collection the app does not
    /// declare is not checked — the platform does not know what its rows
    /// may hold, and refusing everything would be worse than holding
    /// everything.
    ///
    /// The platform's own fields are not the caller's to set: `id`,
    /// `createdAt` and `updatedAt` are refused here as well as at the
    /// API, so that a caller who goes around the API does not get to
    /// write them.
    fn check_row_against_the_schema(&self, app: &str, collection: &str, row: &Value) -> Result<()> {
        let record = self.app_record(app)?;
        let Some(def) = record.doc.schema.get(collection) else {
            return Ok(());
        };
        let issues = crate::config::check_row(def, collection, row, collection);
        if issues.is_empty() {
            return Ok(());
        }
        let mut message = String::new();
        for issue in &issues {
            if !message.is_empty() {
                message.push_str("; ");
            }
            message.push_str(&issue.to_string());
        }
        Err(Error::bad_request(format!(
            "the row does not fit the columns of {collection:?}: {message}"
        )))
    }

    /// Check the row a replacement makes against the columns the app
    /// declares.
    ///
    /// The whole row is checked, and not only the fields the caller
    /// wrote: a replacement is the row as it will be, so a column that
    /// is missing from it is missing from the row — and a `notNull`
    /// column without a default is a column the row must have.
    ///
    /// The platform's own fields are the platform's to write, so they
    /// are not fields the collection has to declare.
    fn check_replacement_against_the_schema(
        &self,
        app: &str,
        collection: &str,
        row: &Value,
    ) -> Result<()> {
        let record = self.app_record(app)?;
        let Some(def) = record.doc.schema.get(collection) else {
            return Ok(());
        };
        let issues = crate::config::check_stored_row(def, collection, row, collection);
        if issues.is_empty() {
            return Ok(());
        }
        let mut message = String::new();
        for issue in &issues {
            if !message.is_empty() {
                message.push_str("; ");
            }
            message.push_str(&issue.to_string());
        }
        Err(Error::bad_request(format!(
            "the row does not fit the columns of {collection:?}: {message}"
        )))
    }

    /// Write the rows a document carries into the app's database.
    ///
    /// The rows are written as the platform's own owner: they are part
    /// of the app, and the app's rules apply to the people who use it,
    /// not to the recipe that made it.
    ///
    /// A platform with no database at all — one that only keeps
    /// documents — has nowhere to put the rows, and says so.
    fn write_seeded_rows(&self, app: &str, name: &str, rows: &crate::config::Data) -> Result<()> {
        if rows.is_empty() {
            return Ok(());
        }
        if self.inner.dbs.lock().expect("not poisoned").is_none() {
            return Err(Error::internal(format!(
                "the app {name} carries rows, but this platform has no database to put them in"
            )));
        }
        for (collection, records) in rows {
            for row in records {
                self.insert_row(app, collection, row)?;
            }
        }
        Ok(())
    }

    /// Clone an app.
    ///
    /// The configuration and the schema come along; the rows come only
    /// when the request asks for them. Where the rows go — the clone's
    /// own database, the source's, or none yet — is worked out by
    /// [`crate::clone`] before anything is written.
    ///
    /// The clone is announced when it is whole. The rows are copied
    /// first, and the app is put in the platform afterwards, so a clone
    /// that cannot be finished leaves nothing behind: the person who
    /// asked for it gets an error and no app, rather than an app that
    /// is quietly incomplete — and a crash in the middle leaves an app
    /// that was never announced rather than one whose rows are
    /// missing.
    ///
    /// Fires [`Event::Created`] for the clone.
    pub fn clone_app(&self, key: &str, request: &CloneRequest) -> Result<CloneSummary> {
        let ctx = self.context("clone", Some(key));
        self.run_before(&ctx);
        let now = crate::platform::now_secs();
        // The plan, and the id the clone will have. Nothing is written
        // yet: the platform does not hold the clone until the clone is
        // whole.
        let (record, plan) = {
            let platform = self.inner.platform.lock().expect("not poisoned");
            platform.plan_clone(key, request, now)?
        };
        // The rows, when they are asked for. The catalog is not held
        // here: opening a database asks it for an app.
        let mut copied = 0usize;
        let mut undo: Option<(Arc<dyn AppDb>, crate::clone::Copied)> = None;
        if plan.copy_rows {
            let source = self.db(&plan.source_id)?;
            let destination = self.db_for(&record)?;
            match crate::clone::copy_rows(source.as_ref(), destination.as_ref()) {
                Ok(written) => {
                    copied = written.count;
                    undo = Some((destination.clone(), written));
                }
                Err(e) => {
                    // The copy did not work, and the rows it wrote
                    // were taken back out. The clone was never
                    // announced, so there is nothing else to undo: the
                    // person who asked for the clone gets an error and
                    // no app.
                    return Err(e);
                }
            }
        }
        // The clone is whole: now the platform holds it.
        let record = {
            let mut platform = self.inner.platform.lock().expect("not poisoned");
            match platform.announce_app(record) {
                Ok(record) => {
                    let record = record.clone();
                    if let Err(e) = block_on(self.inner.store.save(&platform)) {
                        // The platform could not be written, so the
                        // clone is not really there: it is taken back
                        // out, and the rows that were copied go with
                        // it.
                        platform.forget_app(&record.id);
                        if let Some((destination, written)) = undo {
                            written.undo(destination.as_ref());
                        }
                        return Err(e);
                    }
                    record
                }
                Err(e) => {
                    // The platform would not take it — the name was
                    // taken while the rows were being copied. The rows
                    // go back out, so the destination is as it was.
                    if let Some((destination, written)) = undo {
                        written.undo(destination.as_ref());
                    }
                    return Err(e);
                }
            }
        };
        let summary = CloneSummary {
            id: record.id.clone(),
            name: record.doc.app.name.clone(),
            rows_copied: copied,
            shares_database: plan.shares_database,
            has_database: record.doc.config.database.is_configured(),
            inherits_credentials: plan.inherits_credentials,
        };
        let ctx = EventContext {
            id: Some(summary.id.clone()),
            record: Some(record_value(&record)),
            ..ctx
        };
        self.run_after(&ctx);
        self.fire(Event::Created, &ctx);
        Ok(summary)
    }

    /// Replace an app's document. Fires [`Event::Updated`].
    pub fn update(&self, key: &str, doc: AppDoc) -> Result<Value> {
        let ctx = self.context("update", Some(key));
        self.run_before(&ctx);
        let record = {
            let mut platform = self.inner.platform.lock().expect("not poisoned");
            let updated = platform.replace_app(key, doc)?;
            // The id is taken before the write: the record borrows the
            // platform, and the platform is written after it.
            let id = updated.id.clone();
            let value = record_value(updated);
            block_on(self.inner.store.save(&platform))?;
            // The document changed, so the configuration that was
            // cached for it is a copy of something that is no longer
            // true.
            self.inner.config_cache.invalidate(&id);
            value
        };
        let ctx = EventContext {
            id: record
                .get("id")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            record: Some(record.clone()),
            ..ctx
        };
        self.run_after(&ctx);
        self.fire(Event::Updated, &ctx);
        Ok(record)
    }

    /// Apply a configuration to an application, and record the revision.
    ///
    /// The change and the revision are written together: if the store
    /// cannot take them, the application goes back to what it was, and
    /// the answer says the apply failed. A half-applied configuration is
    /// not a state this platform is in.
    ///
    /// The revision holds the configuration as the world sees it. The
    /// secrets stay in the application's own document, and a rollback
    /// keeps the ones the caller does not change.
    pub fn apply_config(
        &self,
        key: &str,
        doc: AppDoc,
        draft: crate::platform::RevisionDraft,
    ) -> Result<(Value, crate::platform::ConfigRevision)> {
        self.apply_config_with_plan(key, doc, draft, None)
    }

    /// The apply of a whole document: the configuration, the schema and
    /// the data, changed together.
    ///
    /// The same apply the configuration uses — the document is replaced
    /// and the revision that records the change is written with it — and
    /// the same guard: a store that refuses the write takes the
    /// application back to what it was.
    pub fn apply_document(
        &self,
        key: &str,
        doc: AppDoc,
        draft: crate::platform::RevisionDraft,
    ) -> Result<(Value, crate::platform::ConfigRevision)> {
        self.apply_config_with_plan(key, doc, draft, None)
    }

    /// The apply, and the plan it came from.
    ///
    /// A plan that is applied is applied with the rest: the
    /// application, the revision that records the change and the plan
    /// that asked for it are written down together, so the plan and
    /// the history never disagree about what happened. A store that
    /// refuses the write takes all three back.
    pub fn apply_config_with_plan(
        &self,
        key: &str,
        doc: AppDoc,
        draft: crate::platform::RevisionDraft,
        plan: Option<&str>,
    ) -> Result<(Value, crate::platform::ConfigRevision)> {
        let ctx = self.context("apply_config", Some(key));
        self.run_before(&ctx);
        let now = crate::platform::now_secs();
        let (record, revision) = {
            let mut platform = self.inner.platform.lock().expect("not poisoned");
            let app_id = platform
                .find_app(key)
                .ok_or_else(|| Error::not_found(format!("no app for {key:?}")))?
                .id
                .clone();
            // What was there, so a failed write can put it back.
            let before = platform.find_app(key).cloned();
            // An application that has auth and no secret of its own gets
            // one here, as it did when it was made: the secret signs the
            // application's own sessions, and two applications must not
            // share a key.
            let mut doc = doc;
            doc.ensure_secret();
            platform.replace_app(key, doc)?;
            let revision = platform.record_revision(&app_id, draft, now);
            if let Some(plan_id) = plan {
                platform.mark_plan_applied(&app_id, plan_id, &revision.id);
            }
            let value = record_value(
                platform
                    .find_app(key)
                    .ok_or_else(|| Error::internal("the app is not there"))?,
            );
            if let Err(e) = block_on(self.inner.store.save(&platform)) {
                // The store did not take it: the platform goes back to
                // what it was, revision and all.
                if let Some(before) = before {
                    let _ = platform.restore_app(key, before);
                }
                platform.revisions.retain(|r| r.id != revision.id);
                // The plan was not applied either: it is pending again.
                if let Some(plan_id) = plan {
                    platform.reset_plan(&app_id, plan_id);
                }
                // The write failed, so the configuration in force is
                // the one that was there before: the cache is put back
                // the way it was.
                self.inner.config_cache.invalidate(&app_id);
                return Err(e);
            }
            // The apply is in force. The cached configuration is
            // replaced by the one that was applied, under the
            // revision that applied it — so the next read is a hit
            // and a read of an earlier revision is not.
            let applied = platform
                .find_app(&app_id)
                .map(|record| record.doc.config.redacted_value())
                .unwrap_or(Value::Null);
            let checksum = crate::config::checksum_of(&applied);
            self.inner.config_cache.put(
                &app_id,
                CachedConfig {
                    revision: revision.id.clone(),
                    checksum,
                    config: applied,
                },
            );
            (value, revision)
        };
        let ctx = EventContext {
            id: record
                .get("id")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            record: Some(record.clone()),
            ..ctx
        };
        self.run_after(&ctx);
        self.fire(Event::Updated, &ctx);
        Ok((record, revision))
    }

    /// The revisions of an application, newest first.
    ///
    /// The history of its configurations. A revision is the app's own:
    /// one application's history is never another's.
    pub fn revisions_of(&self, app: &str) -> Vec<crate::platform::ConfigRevision> {
        let platform = self.inner.platform.lock().expect("not poisoned");
        platform.revisions_of(app).into_iter().cloned().collect()
    }

    /// One revision of an application.
    pub fn find_revision(&self, app: &str, id: &str) -> Option<crate::platform::ConfigRevision> {
        let platform = self.inner.platform.lock().expect("not poisoned");
        platform.find_revision(app, id).cloned()
    }

    /// Write a change plan down.
    ///
    /// The plan is a proposal: the platform keeps it, and the
    /// application is not touched by it. A store that cannot take the
    /// plan leaves the platform as it was, and no plan is recorded.
    pub fn record_plan(
        &self,
        app: &str,
        draft: crate::platform::ConfigPlanDraft,
    ) -> Result<crate::platform::ConfigPlan> {
        let mut platform = self.inner.platform.lock().expect("not poisoned");
        let app_id = platform
            .find_app(app)
            .ok_or_else(|| Error::not_found(format!("no app for {app:?}")))?
            .id
            .clone();
        let plan = platform.record_plan(&app_id, draft, crate::platform::now_secs());
        if let Err(e) = block_on(self.inner.store.save(&platform)) {
            // The store did not take it: the plan goes away with the
            // write, so a plan that was not kept is not a plan.
            platform.plans.retain(|p| p.id != plan.id);
            return Err(e);
        }
        Ok(plan)
    }

    /// The change plans of an application, newest first.
    ///
    /// The plans are the application's own: one application's plans
    /// are never another's.
    pub fn plans_of(&self, app: &str) -> Vec<crate::platform::ConfigPlan> {
        let platform = self.inner.platform.lock().expect("not poisoned");
        platform.plans_of(app).into_iter().cloned().collect()
    }

    /// One change plan of an application.
    pub fn find_plan(&self, app: &str, id: &str) -> Option<crate::platform::ConfigPlan> {
        let platform = self.inner.platform.lock().expect("not poisoned");
        platform.find_plan(app, id).cloned()
    }

    /// Change part of an app's document. Fires [`Event::Patched`].
    ///
    /// The changes are given as a JSON object and are merged into the
    /// document the app has now; a field that is not there yet is added.
    pub fn patch(&self, key: &str, changes: &Value) -> Result<Value> {
        let ctx = self.context("patch", Some(key));
        self.run_before(&ctx);
        let record = {
            let mut platform = self.inner.platform.lock().expect("not poisoned");
            let current = platform
                .find_app(key)
                .ok_or_else(|| Error::not_found(format!("no app named {key}")))?;
            let mut doc_value = current.doc.to_value();
            merge(&mut doc_value, changes);
            let doc = AppDoc::from_value(&doc_value).map_err(|e| {
                Error::unprocessable(format!("the patched document is not valid: {e}"))
            })?;
            let updated = platform.replace_app(key, doc)?;
            // The id is taken before the write: the record borrows the
            // platform, and the platform is written after it.
            let id = updated.id.clone();
            let value = record_value(updated);
            block_on(self.inner.store.save(&platform))?;
            // The document changed, so the configuration that was
            // cached for it is a copy of something that is no longer
            // true.
            self.inner.config_cache.invalidate(&id);
            value
        };
        let ctx = EventContext {
            id: record
                .get("id")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            record: Some(record.clone()),
            ..ctx
        };
        self.run_after(&ctx);
        self.fire(Event::Patched, &ctx);
        Ok(record)
    }

    /// Remove an app. Fires [`Event::Removed`].
    ///
    /// `confirm` has to be the app's id: a removal is not something to do
    /// by accident.
    pub fn remove(&self, key: &str, confirm: &str) -> Result<Value> {
        let ctx = self.context("remove", Some(key));
        self.run_before(&ctx);
        let record = {
            let mut platform = self.inner.platform.lock().expect("not poisoned");
            let removed = platform.remove_app(key, confirm)?;
            // The app's keys live in the app's own database and go with
            // it; the directory must stop pointing at them.
            platform.forget_app_keys(&removed.id);
            let value = record_value(&removed);
            block_on(self.inner.store.save(&platform))?;
            // The application is gone, and so is its configuration.
            self.inner.config_cache.invalidate(&removed.id);
            value
        };
        let ctx = EventContext {
            id: record
                .get("id")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            record: Some(record.clone()),
            ..ctx
        };
        self.run_after(&ctx);
        self.fire(Event::Removed, &ctx);
        Ok(record)
    }

    // ------------------------------------------------------------- rows --

    /// The database an app's rows live in.
    pub fn db(&self, app: &str) -> Result<Arc<dyn AppDb>> {
        let record = self.app_record(app)?;
        self.db_for(&record)
    }

    /// The database an app's rows live in, for an app the platform does
    /// not hold yet.
    ///
    /// A clone's rows are copied into the clone's own database before
    /// the clone is announced, so the database is opened for the record
    /// the clone will have rather than for one it already has.
    fn db_for(&self, record: &crate::platform::AppRecord) -> Result<Arc<dyn AppDb>> {
        let resolver = self
            .inner
            .dbs
            .lock()
            .expect("not poisoned")
            .clone()
            .ok_or_else(|| Error::internal("no database resolver is configured"))?;
        resolver(record)
    }

    /// Where an app's files live.
    ///
    /// The service an app's configuration asks for: the disk, or a
    /// bucket with every request to it signed.
    pub fn storage(&self, app: &str) -> Result<Arc<dyn AppStorage>> {
        let record = self.app_record(app)?;
        let resolver = self
            .inner
            .storage
            .lock()
            .expect("not poisoned")
            .clone()
            .ok_or_else(|| Error::internal("no storage resolver is configured"))?;
        resolver(&record)
    }

    /// An app's record, by id or by name.
    fn app_record(&self, app: &str) -> Result<AppRecord> {
        let platform = self.platform()?;
        platform
            .find_app(app)
            .cloned()
            .ok_or_else(|| Error::not_found(format!("no app named {app}")))
    }

    /// The database an application's identities live in.
    ///
    /// The application's own database, unless its configuration names
    /// another one for its people — a database the application's own
    /// tables should not hold.
    pub fn auth_db(&self, app: &str) -> Result<Arc<dyn AppDb>> {
        let record = self.app_record(app)?;
        if record.doc.config.auth.database.is_none() {
            return self.db(app);
        }
        let resolver = self
            .inner
            .auth_dbs
            .lock()
            .expect("not poisoned")
            .clone()
            .ok_or_else(|| Error::internal("no identity database resolver is configured"))?;
        resolver(&record)
    }

    /// The authentication configuration of an application.
    ///
    /// What the application says about its own people: whether a person
    /// may sign up with an email and a password, which outside
    /// providers it trusts, and where its identities live.
    pub fn auth_config(&self, app: &str) -> Result<crate::config::AuthConfig> {
        Ok(self.app_record(app)?.doc.config.auth.clone())
    }

    /// The secret an application's own tokens are signed with.
    ///
    /// The application's own secret, out of its document. An
    /// application with no secret has no tokens of its own: there is
    /// nothing to sign them with, and a key shared with every other
    /// application is not a key at all.
    pub fn auth_secret(&self, app: &str) -> Result<String> {
        let record = self.app_record(app)?;
        record
            .doc
            .config
            .auth
            .secret
            .clone()
            .ok_or_else(|| Error::internal("the application has no signing secret of its own"))
    }

    /// The user of an application with this email.
    ///
    /// The email is normalized first: two people who type the same
    /// address with different capitals are one person.
    pub fn find_app_user(&self, app: &str, email: &str) -> Result<Option<AppUser>> {
        let db = self.auth_db(app)?;
        let mut filter = Object::new();
        filter.set("email", Value::str(crate::appauth::normalize(email)));
        let row = db.find_one(crate::appauth::COLLECTION, &Value::Object(filter))?;
        Ok(row.as_ref().and_then(AppUser::from_row))
    }

    /// The user of an application with this id.
    pub fn find_app_user_by_id(&self, app: &str, id: &str) -> Result<Option<AppUser>> {
        let db = self.auth_db(app)?;
        let mut filter = Object::new();
        filter.set("id", Value::str(id));
        let row = db.find_one(crate::appauth::COLLECTION, &Value::Object(filter))?;
        Ok(row.as_ref().and_then(AppUser::from_row))
    }

    /// A new user of an application.
    ///
    /// The password is hashed here and never anywhere else: what is
    /// stored is the hash, and the hash is the answer to "guess the
    /// password", so it does not leave the application's database.
    pub fn create_app_user(&self, app: &str, email: &str, password: &str) -> Result<AppUser> {
        let db = self.auth_db(app)?;
        let now = crate::platform::now_secs();
        let user = AppUser {
            id: format!("usr_{}", crate::crypto::random_id()),
            email: crate::appauth::normalize(email),
            password: PasswordHash::hash(password),
            role: "user".to_string(),
            verified: false,
            created_at: crate::platform::iso8601(now),
            updated_at: crate::platform::iso8601(now),
        };
        let row = db.insert(crate::appauth::COLLECTION, user.to_row())?;
        // The database may have given the row an id of its own.
        Ok(AppUser::from_row(&row).unwrap_or(user))
    }

    /// The people an application has.
    ///
    /// They are in the application's own database, in the collection
    /// that is the platform's own business, and they are listed the
    /// way the world sees them: no password, and no hash.
    pub fn list_app_users(&self, app: &str) -> Result<Vec<Value>> {
        let db = self.auth_db(app)?;
        let rows = db.rows(crate::appauth::COLLECTION)?;
        let mut users: Vec<AppUser> = rows.iter().filter_map(AppUser::from_row).collect();
        // Newest first, and the id breaks a tie: the order is the
        // same every time it is asked for.
        users.sort_by(|a, b| {
            b.created_at
                .cmp(&a.created_at)
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(users.iter().map(|user| user.to_public_value()).collect())
    }

    /// Change one of an application's people: their email, their
    /// password, their role, or whether their address is verified.
    ///
    /// The password is hashed here and nowhere else, and the hash never
    /// leaves the application's database.
    pub fn update_app_user(&self, app: &str, id: &str, changes: &Value) -> Result<Value> {
        let db = self.auth_db(app)?;
        let Some(user) = self.find_app_user_by_id(app, id)? else {
            return Err(Error::not_found("no such user"));
        };
        let mut updated = user;
        if let Some(email) = changes.get("email").and_then(Value::as_str) {
            let email = crate::platform::check_email(email)?;
            if let Some(other) = self.find_app_user(app, &email)? {
                if other.id != id {
                    return Err(Error::conflict("that address already has an account"));
                }
            }
            updated.email = email;
        }
        if let Some(password) = changes.get("password").and_then(Value::as_str) {
            crate::platform::check_password(password)?;
            updated.password = PasswordHash::hash(password);
        }
        if let Some(role) = changes.get("role").and_then(Value::as_str) {
            let role = role.trim();
            if role.is_empty() {
                return Err(Error::unprocessable("the role may not be empty"));
            }
            updated.role = role.to_string();
        }
        if let Some(verified) = changes.get("verified").and_then(Value::as_bool) {
            updated.verified = verified;
        }
        updated.updated_at = crate::platform::iso8601(crate::platform::now_secs());
        let mut filter = Object::new();
        filter.set("id", Value::str(id));
        let row = db
            .replace(
                crate::appauth::COLLECTION,
                &Value::Object(filter),
                &updated.to_row(),
            )?
            .ok_or_else(|| Error::not_found("no such user"))?;
        Ok(AppUser::from_row(&row).unwrap_or(updated).to_public_value())
    }

    /// Remove one of an application's people.
    ///
    /// The row goes and the token they were holding stops working: the
    /// token says who the user is and the row says whether they still
    /// are.
    pub fn remove_app_user(&self, app: &str, id: &str) -> Result<Value> {
        let db = self.auth_db(app)?;
        let Some(user) = self.find_app_user_by_id(app, id)? else {
            return Err(Error::not_found("no such user"));
        };
        let mut filter = Object::new();
        filter.set("id", Value::str(id));
        db.remove(crate::appauth::COLLECTION, &Value::Object(filter))?;
        Ok(user.to_public_value())
    }

    // ------------------------------------------------------ platform people ---

    /// The people who may manage the platform.
    ///
    /// The platform is not one person's account: it is theirs. Each of
    /// them signs in with their own email and password, and each of
    /// them may change their own.
    pub fn list_users(&self) -> Result<Vec<Value>> {
        let platform = self.inner.platform.lock().expect("not poisoned");
        Ok(platform.users.iter().map(|user| user.to_value()).collect())
    }

    /// Add a person who may manage the platform.
    pub fn add_user(&self, email: &str, password: &str) -> Result<Value> {
        let mut platform = self.inner.platform.lock().expect("not poisoned");
        let user = crate::platform::add_user_with(
            &mut platform,
            email,
            password,
            crate::platform::now_secs(),
            crate::platform::ARGON2_COST,
        )?;
        block_on(self.inner.store.save(&platform))?;
        Ok(user.to_value())
    }

    /// Change a person: their email, their password, or both.
    ///
    /// The password is hashed here and nowhere else, and the hash never
    /// leaves the platform.
    pub fn patch_user(&self, id: &str, changes: &Value) -> Result<Value> {
        let mut platform = self.inner.platform.lock().expect("not poisoned");
        if changes.get("email").and_then(Value::as_str).is_some() {
            let email = changes
                .get("email")
                .and_then(Value::as_str)
                .expect("the email is there");
            crate::platform::set_user_email(&mut platform, id, email)?;
        }
        if let Some(password) = changes.get("password").and_then(Value::as_str) {
            crate::platform::set_user_password(&mut platform, id, password)?;
        }
        block_on(self.inner.store.save(&platform))?;
        let user = platform
            .user_by_id(id)
            .ok_or_else(|| Error::not_found("no such person"))?;
        Ok(user.to_value())
    }

    /// Remove a person.
    ///
    /// The last person may not be removed: a platform with nobody in
    /// it cannot be signed into, and cannot be made to answer either.
    pub fn remove_user(&self, id: &str) -> Result<Value> {
        let mut platform = self.inner.platform.lock().expect("not poisoned");
        let Some(user) = platform.user_by_id(id).cloned() else {
            return Err(Error::not_found("no such person"));
        };
        if platform.users.len() <= 1 {
            return Err(Error::conflict(
                "this is the last account: the platform would have nobody to sign in",
            ));
        }
        platform.users.retain(|other| other.id != id);
        block_on(self.inner.store.save(&platform))?;
        Ok(user.to_value())
    }

    /// The collections an app has.
    pub fn collections(&self, app: &str) -> Result<Vec<String>> {
        let mut names = self.db(app)?.collections()?;
        // The keys live in a collection of their own, and it is not
        // one of the app's: it is the platform's, and the only way in
        // is through the key routes. The application's own users live in
        // one of their own for the same reason.
        names.retain(|name| {
            !crate::keys::is_internal(name)
                && !crate::appauth::is_internal(name)
                && !crate::pubkey::is_internal(name)
        });
        Ok(names)
    }

    /// The rules that apply to an app, and the evaluator for this caller.
    ///
    /// `None` when the app has no rules, or has them switched off.
    fn policy_for(&self, app: &str, caller: &Caller) -> Result<Option<Acl>> {
        let record = self.app_record(app)?;
        let policy = Policy::new(&record.doc.config.acl);
        policy
            .evaluator(caller)
            .map_err(|e| Error::internal(format!("the app's rules are not usable: {e}")))
    }

    /// The rows that match a filter, as this caller may see them.
    ///
    /// The rules filter a list row by row, so the page is taken after
    /// the filter: the page a caller sees is a page of rows they may
    /// see, not a page that happens to contain some they may not.
    pub fn find_rows_as(
        &self,
        caller: &Caller,
        app: &str,
        collection: &str,
        query: &Value,
        limit: Option<u64>,
        offset: Option<u64>,
    ) -> Result<Vec<Value>> {
        // The platform's own collections are not the app's, whatever the
        // app's rules say: a rule that named them would be a rule that
        // read the keys' hashes and the people's.
        refuse_internal(collection)?;
        let acl = self.policy_for(app, caller)?;
        let Some(acl) = acl else {
            return self.find_rows(app, collection, query, limit, offset);
        };
        let rows = self.db(app)?.find(collection, query, None, None)?;
        let allowed = Policy::filter(Some(&acl), caller, collection, "list", rows);
        let offset = offset.unwrap_or(0) as usize;
        let mut page: Vec<Value> = allowed
            .into_iter()
            .map(|row| self.hide_fields(Some(&acl), caller, collection, "list", row))
            .skip(offset)
            .collect();
        if let Some(limit) = limit {
            page.truncate(limit as usize);
        }
        Ok(page)
    }

    /// One row, by its id, as this caller may see it.
    ///
    /// The rules are asked about a *view*, not about a list: a caller who
    /// may list a collection may not necessarily read one of its rows. A row
    /// the rules refuse looks like a row that is not there.
    pub fn find_row_as(
        &self,
        caller: &Caller,
        app: &str,
        collection: &str,
        id: &str,
    ) -> Result<Option<Value>> {
        refuse_internal(collection)?;
        let acl = self.policy_for(app, caller)?;
        let Some(acl) = acl else {
            return self.find_row(app, collection, id);
        };
        let matching = self.db(app)?.find(collection, &id_filter(id), None, None)?;
        let allowed = Policy::filter(Some(&acl), caller, collection, "view", matching);
        Ok(allowed
            .into_iter()
            .next()
            .map(|row| self.hide_fields(Some(&acl), caller, collection, "view", row)))
    }

    /// One row, by its id.
    pub fn find_row(&self, app: &str, collection: &str, id: &str) -> Result<Option<Value>> {
        refuse_internal(collection)?;
        self.db(app)?.find_one(collection, &id_filter(id))
    }

    /// How many rows match a filter, as this caller may see them.
    pub fn count_rows_as(
        &self,
        caller: &Caller,
        app: &str,
        collection: &str,
        query: &Value,
    ) -> Result<u64> {
        refuse_internal(collection)?;
        let acl = self.policy_for(app, caller)?;
        let Some(acl) = acl else {
            return self.count_rows(app, collection, query);
        };
        let rows = self.db(app)?.find(collection, query, None, None)?;
        Ok(Policy::filter(Some(&acl), caller, collection, "list", rows).len() as u64)
    }

    /// Put a row in, as this caller may. Fires [`Event::Created`].
    ///
    /// The rule is about the row being created, so a rule that says
    /// "the owner may create a row they own" refuses a row that claims
    /// somebody else.
    pub fn insert_row_as(
        &self,
        caller: &Caller,
        app: &str,
        collection: &str,
        row: &Value,
    ) -> Result<Value> {
        refuse_internal(collection)?;
        if let Some(acl) = self.policy_for(app, caller)? {
            if !Policy::allows_write(Some(&acl), caller, collection, "create", row, row) {
                return Err(Error::forbidden(
                    "the app's rules do not allow this row to be created",
                ));
            }
            self.check_fields_writable(Some(&acl), caller, collection, "create", row)?;
        }
        self.insert_row(app, collection, row)
    }

    /// Change a row, as this caller may. Fires [`Event::Updated`].
    ///
    /// The rule is about the row as it is, so a rule that says "you may
    /// change a row that is not done" is about the row's state now.
    pub fn update_row_as(
        &self,
        caller: &Caller,
        app: &str,
        collection: &str,
        query: &Value,
        changes: &Value,
    ) -> Result<Value> {
        self.change_row_as(caller, app, collection, query, changes, RowChange::Update)
    }

    /// Change part of a row, as this caller may. Fires [`Event::Patched`].
    ///
    /// The fields that are given are changed and the fields that are
    /// not named are left alone, so the rule is the same one a whole
    /// change is judged by: it is about the row's state now, and about
    /// the row's state after the change.
    ///
    /// The write is the one an update makes. The news is not: a patch
    /// is told apart from an update, so a receiver may be told about
    /// one and not the other.
    pub fn patch_row_as(
        &self,
        caller: &Caller,
        app: &str,
        collection: &str,
        query: &Value,
        changes: &Value,
    ) -> Result<Value> {
        self.change_row_as(caller, app, collection, query, changes, RowChange::Patch)
    }

    /// Change a row, as this caller may.
    ///
    /// `kind` says whether the change is the whole of the row or a
    /// part of it. The write is the same either way — the fields that
    /// are given are changed — and the event is not: the outside world
    /// is told which of the two happened.
    fn change_row_as(
        &self,
        caller: &Caller,
        app: &str,
        collection: &str,
        query: &Value,
        changes: &Value,
        kind: RowChange,
    ) -> Result<Value> {
        refuse_internal(collection)?;
        let acl = self.policy_for(app, caller)?;
        let Some(acl) = acl else {
            return self.change_row(app, collection, query, changes, kind);
        };
        let matching = self.db(app)?.find(collection, query, None, None)?;
        let allowed = Policy::filter(Some(&acl), caller, collection, "update", matching);
        let Some(row) = allowed.first() else {
            // A row the rules refuse looks like a row that is not
            // there: the answer must not say which it was.
            let e = Error::not_found("no row matches the filter");
            self.report_row_error(kind.method(), app, collection, &e);
            return Err(e);
        };
        let id = row
            .get("id")
            .cloned()
            .ok_or_else(|| Error::internal("a row needs an id"))?;
        // The row as it will be: the stored row with the changes merged
        // into it. A rule's `result` is judged against this.
        let mut after = row.clone();
        merge(&mut after, changes);
        if !Policy::allows_write(Some(&acl), caller, collection, "update", row, &after) {
            return Err(Error::forbidden(
                "the app's rules do not allow this row to become that",
            ));
        }
        self.check_fields_writable(Some(&acl), caller, collection, "update", changes)?;
        let mut filter = Object::new();
        filter.set("id", id);
        self.change_row(app, collection, &Value::Object(filter), changes, kind)
    }

    /// Replace a row, as this caller may. Fires [`Event::Updated`].
    ///
    /// The document is the row as it will be: the fields it does not
    /// name are gone. A rule's `check` is judged against the row as it
    /// is and its `result` against the row as it will be, so a rule
    /// that says "you may change a row that is not done" is about the
    /// row's state now and about the row's state after the change.
    ///
    /// The row keeps its identity: a replacement is the same row and
    /// not a new one, so the fields the platform owns — the row's id,
    /// and the times it was made and changed — are carried over rather
    /// than taken away.
    pub fn replace_row_as(
        &self,
        caller: &Caller,
        app: &str,
        collection: &str,
        id: &str,
        document: &Value,
    ) -> Result<Value> {
        refuse_internal(collection)?;
        let query = id_filter(id);
        let acl = self.policy_for(app, caller)?;
        let Some(acl) = acl else {
            return self.replace_row(app, collection, &query, document);
        };
        let matching = self.db(app)?.find(collection, &query, None, None)?;
        let allowed = Policy::filter(Some(&acl), caller, collection, "update", matching);
        let Some(row) = allowed.first() else {
            // A row the rules refuse looks like a row that is not
            // there: the answer must not say which it was.
            let e = Error::not_found("no row matches the filter");
            self.report_row_error("db.update", app, collection, &e);
            return Err(e);
        };
        // The row as it will be. A rule's `result` is judged against
        // this.
        let after = replaced_row(row, document);
        if !Policy::allows_write(Some(&acl), caller, collection, "update", row, &after) {
            return Err(Error::forbidden(
                "the app's rules do not allow this row to become that",
            ));
        }
        self.check_replacement_writable(Some(&acl), caller, collection, row, document)?;
        self.write_replacement(app, collection, &query, &after)
    }

    /// Take rows out, as this caller may. Fires [`Event::Removed`].
    pub fn remove_rows_as(
        &self,
        caller: &Caller,
        app: &str,
        collection: &str,
        query: &Value,
    ) -> Result<u64> {
        refuse_internal(collection)?;
        let acl = self.policy_for(app, caller)?;
        let Some(acl) = acl else {
            return self.remove_rows(app, collection, query);
        };
        let matching = self.db(app)?.find(collection, query, None, None)?;
        let allowed = Policy::filter(Some(&acl), caller, collection, "delete", matching);
        let mut removed = 0u64;
        for row in allowed {
            let Some(id) = row.get("id").cloned() else {
                continue;
            };
            let mut filter = Object::new();
            filter.set("id", id);
            removed += self.remove_rows(app, collection, &Value::Object(filter))?;
        }
        Ok(removed)
    }

    /// Every row of a collection.
    pub fn rows(&self, app: &str, collection: &str) -> Result<Vec<Value>> {
        refuse_internal(collection)?;
        self.db(app)?.rows(collection)
    }

    /// The rows that match a filter.
    ///
    /// The filter is a document, the same one the engine understands.
    pub fn find_rows(
        &self,
        app: &str,
        collection: &str,
        query: &Value,
        limit: Option<u64>,
        offset: Option<u64>,
    ) -> Result<Vec<Value>> {
        refuse_internal(collection)?;
        self.db(app)?.find(collection, query, limit, offset)
    }

    /// How many rows match a filter.
    pub fn count_rows(&self, app: &str, collection: &str, query: &Value) -> Result<u64> {
        refuse_internal(collection)?;
        self.db(app)?.count(collection, query)
    }

    /// Put a row in. Fires [`Event::Created`].
    ///
    /// The row is checked against the columns the app declares before it
    /// goes in: a field that is not a column, a value that does not fit
    /// its column, and a `notNull` column that is missing are all
    /// refused. A collection the app does not declare is left alone —
    /// the platform does not know what its rows may hold.
    pub fn insert_row(&self, app: &str, collection: &str, row: &Value) -> Result<Value> {
        refuse_internal(collection)?;
        self.check_row_against_the_schema(app, collection, row)?;
        self.check_unique(app, collection, row, None)?;
        let ctx = self.row_context("db.insert", app, collection);
        self.run_before(&ctx);
        let db = self.db(app)?;
        let inserted = match db.insert(collection, row.clone()) {
            Ok(inserted) => inserted,
            Err(e) => {
                self.report_row_error("db.insert", app, collection, &e);
                return Err(e);
            }
        };
        let record = inserted;
        let ctx = EventContext {
            id: record
                .get("id")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            record: Some(record.clone()),
            ..ctx
        };
        self.run_after(&ctx);
        self.fire(Event::Created, &ctx);
        Ok(record)
    }

    /// Change the row that matches a filter. Fires [`Event::Updated`].
    ///
    /// The changes are merged into the matching row.
    pub fn update_row(
        &self,
        app: &str,
        collection: &str,
        query: &Value,
        changes: &Value,
    ) -> Result<Value> {
        self.change_row(app, collection, query, changes, RowChange::Update)
    }

    /// Change part of the row that matches a filter. Fires
    /// [`Event::Patched`].
    ///
    /// The changes are merged into the matching row: the fields that
    /// are not named are left alone, and the row keeps the fields it
    /// had.
    pub fn patch_row(
        &self,
        app: &str,
        collection: &str,
        query: &Value,
        changes: &Value,
    ) -> Result<Value> {
        self.change_row(app, collection, query, changes, RowChange::Patch)
    }

    /// The write itself: the checks, the change, the hooks and the
    /// event.
    ///
    /// The event is the one the kind of change asks for: a whole
    /// change is an update, and a change to part of a row is a patch.
    fn change_row(
        &self,
        app: &str,
        collection: &str,
        query: &Value,
        changes: &Value,
        kind: RowChange,
    ) -> Result<Value> {
        refuse_internal(collection)?;
        self.check_row_against_the_schema(app, collection, changes)?;
        self.check_unique(app, collection, changes, Some(query))?;
        let ctx = self.row_context(kind.method(), app, collection);
        self.run_before(&ctx);
        let db = self.db(app)?;
        let updated = match kind.write(db.as_ref(), collection, query, changes) {
            Ok(updated) => updated,
            Err(e) => {
                self.report_row_error(kind.method(), app, collection, &e);
                return Err(e);
            }
        };
        let Some(record) = updated else {
            let e = Error::not_found("no row matches the filter");
            self.report_row_error(kind.method(), app, collection, &e);
            return Err(e);
        };
        let ctx = EventContext {
            id: record
                .get("id")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            record: Some(record.clone()),
            ..ctx
        };
        self.run_after(&ctx);
        self.fire(kind.event(), &ctx);
        Ok(record)
    }

    /// Replace the row that matches a filter. Fires [`Event::Updated`].
    ///
    /// The document is the row as it will be: the fields it does not
    /// name are gone, and the fields it names are the row's fields and
    /// not a change to them. The row keeps its id.
    ///
    /// The whole row is checked against the columns the app declares,
    /// and not only the fields that changed: a replacement is the row
    /// as it will be, so a column that is missing from it is missing
    /// from the row.
    pub fn replace_row(
        &self,
        app: &str,
        collection: &str,
        query: &Value,
        document: &Value,
    ) -> Result<Value> {
        refuse_internal(collection)?;
        let current = self.db(app)?.find_one(collection, query)?;
        let Some(current) = current else {
            let e = Error::not_found("no row matches the filter");
            self.report_row_error("db.update", app, collection, &e);
            return Err(e);
        };
        let after = replaced_row(&current, document);
        self.write_replacement(app, collection, query, &after)
    }

    /// The write itself: the checks, the change, the hooks and the
    /// event.
    ///
    /// `after` is the row as it will be — the whole of it, so that the
    /// checks see the row and not the changes to it.
    fn write_replacement(
        &self,
        app: &str,
        collection: &str,
        query: &Value,
        after: &Value,
    ) -> Result<Value> {
        self.check_replacement_against_the_schema(app, collection, after)?;
        self.check_unique(app, collection, after, Some(query))?;
        let ctx = self.row_context("db.update", app, collection);
        self.run_before(&ctx);
        let db = self.db(app)?;
        let updated = match db.replace(collection, query, after) {
            Ok(updated) => updated,
            Err(e) => {
                self.report_row_error("db.update", app, collection, &e);
                return Err(e);
            }
        };
        let Some(record) = updated else {
            let e = Error::not_found("no row matches the filter");
            self.report_row_error("db.update", app, collection, &e);
            return Err(e);
        };
        let ctx = EventContext {
            id: record
                .get("id")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            record: Some(record.clone()),
            ..ctx
        };
        self.run_after(&ctx);
        self.fire(Event::Updated, &ctx);
        Ok(record)
    }

    /// Take out the rows that match a filter. Fires [`Event::Removed`].
    pub fn remove_rows(&self, app: &str, collection: &str, query: &Value) -> Result<u64> {
        refuse_internal(collection)?;
        let ctx = self.row_context("db.remove", app, collection);
        self.run_before(&ctx);
        let db = self.db(app)?;
        let removed = match db.remove(collection, query) {
            Ok(removed) => removed,
            Err(e) => {
                self.report_row_error("db.remove", app, collection, &e);
                return Err(e);
            }
        };
        let ctx = EventContext {
            id: None,
            record: None,
            ..ctx
        };
        self.run_after(&ctx);
        self.fire(Event::Removed, &ctx);
        Ok(removed)
    }

    /// The context of a change to an app's rows.
    ///
    /// The app is named, and the collection is in the method name's path.
    fn row_context(&self, method: &str, app: &str, collection: &str) -> EventContext {
        EventContext {
            service: self.inner.name.clone(),
            method: format!("{method}:{collection}"),
            id: Some(app.to_string()),
            app: Some(app.to_string()),
            record: None,
            error: None,
        }
    }

    // ------------------------------------------------------------ inside --

    fn context(&self, method: &str, key: Option<&str>) -> EventContext {
        EventContext {
            service: self.inner.name.clone(),
            method: method.to_string(),
            id: key.map(str::to_string),
            app: None,
            record: None,
            error: None,
        }
    }

    fn run_before(&self, ctx: &EventContext) {
        let hooks = self.inner.hooks.lock().expect("not poisoned");
        hooks.run(Phase::Before, &ctx.method, ctx);
    }

    fn run_after(&self, ctx: &EventContext) {
        let hooks = self.inner.hooks.lock().expect("not poisoned");
        hooks.run(Phase::After, &ctx.method, ctx);
    }

    /// Tell the error hooks that a change to an app's rows went wrong.
    fn report_row_error(&self, method: &str, app: &str, collection: &str, error: &Error) {
        let ctx = EventContext {
            service: self.inner.name.clone(),
            method: format!("{method}:{collection}"),
            id: Some(app.to_string()),
            app: Some(app.to_string()),
            record: None,
            error: Some(error.to_string()),
        };
        let hooks = self.inner.hooks.lock().expect("not poisoned");
        hooks.run(Phase::Error, &ctx.method, &ctx);
    }

    /// Tell the error hooks that something went wrong.
    pub fn report_error(&self, method: &str, key: Option<&str>, error: &Error) {
        let ctx = EventContext {
            service: self.inner.name.clone(),
            method: method.to_string(),
            id: key.map(str::to_string),
            app: None,
            record: None,
            error: Some(error.to_string()),
        };
        let hooks = self.inner.hooks.lock().expect("not poisoned");
        hooks.run(Phase::Error, method, &ctx);
    }
}

/// A filter for one row, by its id.
fn id_filter(id: &str) -> Value {
    let mut filter = Object::new();
    filter.set("id", Value::str(id));
    Value::Object(filter)
}

/// An app, as the world sees it.
///
/// The document is handed out without its secrets: the database
/// password, the token, the storage keys. The list of the fields that
/// hold one is beside it, so an editor can say "there is a token here"
/// without being told the token.
/// Give every application that has auth and no signing secret of its own
/// one.
///
/// The answer is whether anything changed, so the caller knows whether
/// the platform has to be written down again.
fn repair_secrets(platform: &mut crate::platform::Platform) -> bool {
    let mut changed = false;
    for app in platform.apps.iter_mut() {
        if app.doc.ensure_secret() {
            changed = true;
        }
    }
    changed
}

fn record_value(record: &AppRecord) -> Value {
    let mut o = Object::new();
    o.set("id", Value::str(record.id.clone()));
    o.set("createdAt", Value::str(record.created_at.clone()));
    o.set("doc", record.doc.redacted_value());
    o.set(
        "secrets",
        Value::Array(
            record
                .doc
                .secret_paths()
                .into_iter()
                .map(Value::str)
                .collect(),
        ),
    );
    Value::Object(o)
}

/// An app, with its secrets.
///
/// For the owner, who is the platform's own root credential and may see
/// what the platform holds. A program with a key may not.
fn record_value_with_secrets(record: &AppRecord) -> Value {
    let mut o = Object::new();
    o.set("id", Value::str(record.id.clone()));
    o.set("createdAt", Value::str(record.created_at.clone()));
    o.set("doc", record.doc.to_value());
    o.set(
        "secrets",
        Value::Array(
            record
                .doc
                .secret_paths()
                .into_iter()
                .map(Value::str)
                .collect(),
        ),
    );
    Value::Object(o)
}

/// The row as a replacement makes it.
///
/// The document is the row's own fields: the fields it does not name
/// are gone. The fields the platform owns — the row's id, and the times
/// it was made and changed — are carried over from the row being
/// replaced: a caller may not set them, and a caller that leaves them
/// out is not taking them away.
fn replaced_row(before: &Value, document: &Value) -> Value {
    let mut out = Object::new();
    if let Some(object) = document.as_object() {
        for (name, value) in object.iter() {
            out.set(name.clone(), value.clone());
        }
    }
    for name in crate::config::RESERVED_FIELDS {
        if let Some(value) = before.get(name) {
            out.set(name, value.clone());
        }
    }
    Value::Object(out)
}

/// The two kinds of change to a row.
///
/// A change to the whole of a row is an update, and a change to part
/// of one is a patch. The write is the same — the fields that are
/// given are changed, and the fields that are not named are left
/// alone — but the news is not: the outside world is told which of
/// the two happened, and a receiver may care.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowChange {
    /// The whole of the row, changed.
    Update,
    /// Part of the row, changed.
    Patch,
}

impl RowChange {
    /// The method the change is made by.
    ///
    /// The name is what a listener is told, and what the webhook
    /// events are named from.
    fn method(self) -> &'static str {
        match self {
            RowChange::Update => "db.update",
            RowChange::Patch => "db.patch",
        }
    }

    /// The event the change fires.
    fn event(self) -> Event {
        match self {
            RowChange::Update => Event::Updated,
            RowChange::Patch => Event::Patched,
        }
    }

    /// The write itself.
    fn write(
        self,
        db: &dyn AppDb,
        collection: &str,
        query: &Value,
        changes: &Value,
    ) -> Result<Option<crate::db::Row>> {
        match self {
            RowChange::Update => db.update(collection, query, changes),
            RowChange::Patch => db.patch(collection, query, changes),
        }
    }
}

/// Merge `changes` into `target`, one level deep for objects.
pub(crate) fn merge(target: &mut Value, changes: &Value) {
    let (Value::Object(target), Value::Object(changes)) = (&mut *target, changes) else {
        *target = changes.clone();
        return;
    };
    for (key, value) in changes.iter() {
        match (target.get(key), value) {
            (Some(Value::Object(existing)), Value::Object(new)) => {
                let mut merged = Value::Object(existing.clone());
                merge(&mut merged, &Value::Object(new.clone()));
                target.set(key, merged);
            }
            _ => target.set(key, value.clone()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn service() -> Service {
        Service::new("apps", Arc::new(crate::platform::MemoryStore::new())).unwrap()
    }

    #[test]
    fn a_created_event_fires_after_the_change() {
        let svc = service();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&seen);
        svc.on(
            Event::Created,
            Arc::new(move |ctx| {
                sink.lock().unwrap().push((
                    ctx.method.clone(),
                    ctx.record
                        .as_ref()
                        .and_then(|r| r.get("id"))
                        .and_then(|v| v.as_str())
                        .map(str::to_string),
                ));
            }),
        );

        let doc = AppDoc::empty("todos");
        let record = svc.create(doc).unwrap();
        let id = record
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap()
            .to_string();

        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].0, "create");
        assert_eq!(seen[0].1.as_deref(), Some(id.as_str()));
    }

    #[test]
    fn no_event_fires_when_the_change_fails() {
        let svc = service();
        let count = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&count);
        svc.on(
            Event::Created,
            Arc::new(move |_| {
                counter.fetch_add(1, Ordering::SeqCst);
            }),
        );
        // Two apps with the same name: the second is refused.
        svc.create(AppDoc::empty("todos")).unwrap();
        assert!(svc.create(AppDoc::empty("todos")).is_err());
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn updated_patched_and_removed_each_have_their_own_event() {
        let svc = service();
        let seen = Arc::new(Mutex::new(Vec::new()));
        for event in Event::all() {
            let sink = Arc::clone(&seen);
            svc.on(
                event,
                Arc::new(move |_| {
                    sink.lock().unwrap().push(event.name());
                }),
            );
        }

        let record = svc.create(AppDoc::empty("todos")).unwrap();
        let id = record
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap()
            .to_string();

        let mut doc = AppDoc::empty("todos");
        doc.app.name = "todos-renamed".to_string();
        svc.update(&id, doc).unwrap();

        let mut changes = Object::new();
        changes.set("app", Value::str("ignored"));
        // A patch that changes nothing structural still fires.
        let mut nested = Object::new();
        nested.set("name", Value::str("todos"));
        changes.set("app", Value::Object(nested));
        svc.patch(&id, &Value::Object(changes)).unwrap();

        svc.remove(&id, &id).unwrap();

        assert_eq!(
            *seen.lock().unwrap(),
            vec!["created", "updated", "patched", "removed"]
        );
    }

    #[test]
    fn hooks_run_around_the_call() {
        let svc = service();
        let order = Arc::new(Mutex::new(Vec::new()));

        let before = Arc::clone(&order);
        svc.hook(
            Phase::Before,
            "create",
            Arc::new(move |_| {
                before.lock().unwrap().push("before");
            }),
        );
        let after = Arc::clone(&order);
        svc.hook(
            Phase::After,
            "create",
            Arc::new(move |_| {
                after.lock().unwrap().push("after");
            }),
        );

        svc.create(AppDoc::empty("todos")).unwrap();
        assert_eq!(*order.lock().unwrap(), vec!["before", "after"]);
    }

    #[test]
    fn a_hook_for_every_method_fires_for_every_method() {
        let svc = service();
        let count = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&count);
        svc.hook(
            Phase::Before,
            Phase::ALL,
            Arc::new(move |_| {
                counter.fetch_add(1, Ordering::SeqCst);
            }),
        );

        svc.create(AppDoc::empty("todos")).unwrap();
        let record = svc.list().unwrap();
        let id = record[0]
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap()
            .to_string();
        svc.remove(&id, &id).unwrap();
        assert_eq!(count.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_custom_method_can_be_called() {
        let svc = service();
        svc.method(
            "count",
            Arc::new(|svc, _args| {
                let apps = svc.list()?;
                Ok(Value::Int(apps.len() as i64))
            }),
        );
        assert_eq!(svc.method_names(), vec!["count".to_string()]);
        svc.create(AppDoc::empty("todos")).unwrap();
        assert_eq!(svc.call("count", &[]).unwrap(), Value::Int(1));
        assert!(svc.call("nope", &[]).is_err());
    }

    #[test]
    fn a_change_is_stored() {
        let store = Arc::new(crate::platform::MemoryStore::new());
        let svc = Service::new("apps", Arc::clone(&store) as Arc<dyn PlatformStore>).unwrap();
        svc.create(AppDoc::empty("todos")).unwrap();
        // A second service over the same store sees it.
        let again = Service::new("apps", store as Arc<dyn PlatformStore>).unwrap();
        assert_eq!(again.list().unwrap().len(), 1);
    }
}
