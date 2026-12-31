//! The databases of a space, each one its own file: `<root>/<namespace>/<database>.db`.
//!
//! A namespace is a folder and a database a file in it. `SharedScope` opens each file once, keeps
//! its connection, and hands it out through a per-database lock (`acquire`): a caller holds the
//! `ScopedConn` for as long as it runs its statements, so the multi-statement operations of one
//! project tab never interleave with another's on the same database.
//!
//! Sync types, stats, and the zero-leak debounced auto-pusher live in [`sync`].

mod sync;

use std::{
    collections::HashMap,
    marker::PhantomData,
    ops::Deref,
    path::{Path, PathBuf},
    sync::{Arc, Mutex as StdMutex, PoisonError},
};

use compact_str::CompactString;
use tokio::sync::{Mutex, OwnedMutexGuard};

use crate::{DbError, db::Conn};
pub use sync::{Remote, SyncOutcome, SyncPhase, SyncSnapshot, SyncStats};
use sync::{AUTO_CHECKPOINT_WAL_BYTES, AutoPushSignal, BOOTSTRAP_CHUNK_BYTES, BOOTSTRAP_PARALLEL_REQUESTS};

/// Compact inline `(namespace, database)` pair (up to 24 bytes each inline, zero heap allocs
/// for typical names).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct DbScope {
    namespace: CompactString,
    database: CompactString,
}

impl DbScope {
    #[inline]
    pub fn new(namespace: impl AsRef<str>, database: impl AsRef<str>) -> Self {
        Self { namespace: CompactString::new(namespace.as_ref()), database: CompactString::new(database.as_ref()) }
    }

    #[inline]
    pub fn namespace(&self) -> &str {
        self.namespace.as_str()
    }

    #[inline]
    pub fn database(&self) -> &str {
        self.database.as_str()
    }
}

/// A connection held exclusively: dereferences to the [`Conn`] of its database.
pub struct ScopedConn<'a> {
    conn: Conn,
    _guard: OwnedMutexGuard<()>,
    _scope: PhantomData<&'a ()>,
}

impl Deref for ScopedConn<'_> {
    type Target = Conn;

    #[inline]
    fn deref(&self) -> &Conn {
        &self.conn
    }
}

enum Opened {
    Local(turso::Database),
    Remote(Arc<turso::sync::Database>),
}

impl Opened {
    async fn connect(&self) -> Result<turso::Connection, DbError> {
        Ok(match self {
            Self::Local(database) => database.connect()?,
            Self::Remote(database) => database.connect().await?,
        })
    }

    async fn push(&self) -> Result<(), DbError> {
        if let Self::Remote(database) = self {
            database.push().await?;
        }
        Ok(())
    }

    async fn pull(&self) -> Result<bool, DbError> {
        match self {
            Self::Local(_) => Ok(false),
            Self::Remote(database) => Ok(database.pull().await?),
        }
    }

    async fn checkpoint(&self) -> Result<(), DbError> {
        if let Self::Remote(database) = self {
            database.checkpoint().await?;
        }
        Ok(())
    }

    async fn stats(&self) -> Result<Option<SyncStats>, DbError> {
        match self {
            Self::Local(_) => Ok(None),
            Self::Remote(database) => Ok(Some(database.stats().await?.into())),
        }
    }
}

struct Entry {
    conn: Conn,
    lock: Arc<Mutex<()>>,
    opened: Opened,
    /// Dropping `Entry` cancels its background auto-pusher immediately (0 ms, zero task leaks).
    _signal: Option<AutoPushSignal>,
}

impl Entry {
    fn database(&self) -> &Opened {
        &self.opened
    }
}

/// The databases of one space on this computer, opened on demand and kept.
pub struct SharedScope {
    root: PathBuf,
    remote: Option<Remote>,
    cloud_mode: bool,
    remotes: StdMutex<HashMap<DbScope, Remote>>,
    open: StdMutex<HashMap<DbScope, Arc<Entry>>>,
    /// Serializes cold database opens so two concurrent callers never double-bootstrap the same file.
    open_gate: Mutex<()>,
    status: Arc<StdMutex<SyncSnapshot>>,
}

const EXTENSION: &str = "db";

impl SharedScope {
    /// A space of local files under `root`.
    #[inline]
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            remote: None,
            cloud_mode: false,
            remotes: StdMutex::new(HashMap::new()),
            open: StdMutex::new(HashMap::new()),
            open_gate: Mutex::new(()),
            status: Arc::new(StdMutex::new(SyncSnapshot::local())),
        }
    }

    /// A space whose database is an embedded replica of one Turso Cloud database.
    #[inline]
    pub fn new_remote(root: impl Into<PathBuf>, remote: Remote) -> Self {
        Self {
            root: root.into(),
            remote: Some(remote),
            cloud_mode: false,
            remotes: StdMutex::new(HashMap::new()),
            open: StdMutex::new(HashMap::new()),
            open_gate: Mutex::new(()),
            status: Arc::new(StdMutex::new(SyncSnapshot::remote_initial())),
        }
    }

    /// A multi-database Turso Cloud space (Organization → Groups as namespaces, Databases as `.db`
    /// replicas). Each scope registers its own URL and scoped token via [`Self::register_remote`].
    #[inline]
    pub fn new_cloud(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            remote: None,
            cloud_mode: true,
            remotes: StdMutex::new(HashMap::new()),
            open: StdMutex::new(HashMap::new()),
            open_gate: Mutex::new(()),
            status: Arc::new(StdMutex::new(SyncSnapshot::remote_initial())),
        }
    }

    /// Registers (or updates) the Turso Cloud remote endpoint for `scope`.
    pub fn register_remote(&self, scope: DbScope, remote: Remote) {
        self.remotes.lock().unwrap_or_else(PoisonError::into_inner).insert(scope, remote);
    }

    /// The folder that holds the namespaces (or the replicas).
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The default Turso Cloud database this space syncs with, when in single-database remote mode.
    pub fn remote(&self) -> Option<&Remote> {
        self.remote.as_ref()
    }

    /// The Turso Cloud remote configured for `scope` (per-scope registration or default single DB).
    pub fn remote_for(&self, scope: &DbScope) -> Option<Remote> {
        if let Some(remote) = self.remotes.lock().unwrap_or_else(PoisonError::into_inner).get(scope) {
            return Some(remote.clone());
        }
        self.remote.clone()
    }

    pub fn is_remote(&self) -> bool {
        self.remote.is_some() || self.cloud_mode
    }

    /// Current sync status snapshot (non-blocking, safe to call on the UI thread).
    pub fn sync_status(&self) -> SyncSnapshot {
        self.status.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Marks the space offline with `reason` (e.g. initial pull failed while a cached replica exists).
    pub fn mark_offline(&self, reason: impl Into<String>) {
        let mut guard = self.status.lock().unwrap_or_else(PoisonError::into_inner);
        guard.phase = SyncPhase::Offline;
        guard.last_error = Some(reason.into());
    }

    fn update_status(&self, f: impl FnOnce(&mut SyncSnapshot)) {
        let mut guard = self.status.lock().unwrap_or_else(PoisonError::into_inner);
        f(&mut guard);
    }

    /// Path to the `.db` file for `scope`.
    pub fn database_path(&self, scope: &DbScope) -> PathBuf {
        self.file(scope)
    }

    /// Path to the `namespace` folder inside this space.
    pub fn namespace_path(&self, namespace: &str) -> PathBuf {
        self.root.join(namespace)
    }

    /// Size in bytes of the `.db` file for `scope`, if it exists on disk.
    pub fn database_size(&self, scope: &DbScope) -> Option<u64> {
        std::fs::metadata(self.file(scope)).ok().map(|m| m.len())
    }

    fn file(&self, scope: &DbScope) -> PathBuf {
        self.root.join(scope.namespace()).join(format!("{}.{EXTENSION}", scope.database()))
    }

    async fn open_database(&self, scope: &DbScope, path: &Path) -> Result<Opened, DbError> {
        let path = path.to_string_lossy().into_owned();
        match self.remote_for(scope) {
            None => Ok(Opened::Local(turso::Builder::new_local(&path).build().await?)),
            Some(remote) => {
                let mut builder = turso::sync::Builder::new_remote(&path)
                    .with_remote_url(remote.url)
                    .with_client_name(concat!("metra/", env!("CARGO_PKG_VERSION")))
                    .with_pull_bytes_threshold(BOOTSTRAP_CHUNK_BYTES)
                    .with_pull_parallel_requests(BOOTSTRAP_PARALLEL_REQUESTS);
                if let Some(token) = remote.token {
                    builder = builder.with_auth_token(token);
                }
                Ok(Opened::Remote(Arc::new(builder.build().await?)))
            }
        }
    }

    async fn entry(&self, scope: &DbScope) -> Result<Arc<Entry>, DbError> {
        // Fast path: already open, zero async locks.
        if let Some(entry) = self.open.lock().unwrap_or_else(PoisonError::into_inner).get(scope) {
            return Ok(entry.clone());
        }
        // Cold path: serialize database opens so concurrent callers never double-bootstrap one file.
        let _opening = self.open_gate.lock().await;
        if let Some(entry) = self.open.lock().unwrap_or_else(PoisonError::into_inner).get(scope) {
            return Ok(entry.clone());
        }
        let path = self.file(scope);
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder).map_err(|error| DbError::Db(error.to_string()))?;
        }
        let opened = self.open_database(scope, &path).await?;
        let inner = opened.connect().await?;
        if matches!(opened, Opened::Local(_)) {
            Conn::enable_wal(&inner).await;
        }
        Conn::tune(&inner).await?;
        let lock = Arc::new(Mutex::new(()));

        let (conn, signal) = match &opened {
            Opened::Local(_) => (Conn::new(inner), None),
            Opened::Remote(remote_db) => {
                let signal = AutoPushSignal::new();
                let conn = Conn::with_on_write(inner, signal.write_hook(self.status.clone()));
                signal.spawn(remote_db.clone(), lock.clone(), self.status.clone());
                (conn, Some(signal))
            }
        };

        let entry = Arc::new(Entry { conn, lock, opened, _signal: signal });
        Ok(self.open.lock().unwrap_or_else(PoisonError::into_inner).entry(scope.clone()).or_insert(entry).clone())
    }

    /// Exclusive access to the database of `target` (opened the first time).
    pub async fn acquire(&self, target: &DbScope) -> Result<ScopedConn<'_>, DbError> {
        let entry = self.entry(target).await?;
        let guard = entry.lock.clone().lock_owned().await;
        Ok(ScopedConn { conn: entry.conn.clone(), _guard: guard, _scope: PhantomData })
    }

    /// Sends the changes of `target` to Turso Cloud. Nothing for a local space.
    pub async fn push(&self, target: &DbScope) -> Result<(), DbError> {
        if !self.is_remote() {
            return Ok(());
        }
        let entry = self.entry(target).await?;
        self.update_status(|s| s.phase = SyncPhase::Syncing);
        let _guard = entry.lock.clone().lock_owned().await;
        match entry.database().push().await {
            Ok(()) => {
                let stats = entry.database().stats().await.ok().flatten();
                self.apply_stats_ok(stats.as_ref());
                Ok(())
            }
            Err(error) => {
                self.mark_offline(error.to_string());
                Err(error)
            }
        }
    }

    /// Brings the changes of Turso Cloud into `target`; `true` when there were any. Nothing for
    /// a local space.
    pub async fn pull(&self, target: &DbScope) -> Result<bool, DbError> {
        if !self.is_remote() {
            return Ok(false);
        }
        let entry = self.entry(target).await?;
        self.update_status(|s| s.phase = SyncPhase::Syncing);
        let _guard = entry.lock.clone().lock_owned().await;
        match entry.database().pull().await {
            Ok(changed) => {
                let stats = entry.database().stats().await.ok().flatten();
                self.apply_stats_ok(stats.as_ref());
                Ok(changed)
            }
            Err(error) => {
                self.mark_offline(error.to_string());
                Err(error)
            }
        }
    }

    /// Full bidirectional sync (`push` pending local writes, then `pull` remote updates, then
    /// `checkpoint` if WAL grew large).
    pub async fn sync_now(&self, target: &DbScope) -> Result<SyncOutcome, DbError> {
        if !self.is_remote() {
            return Ok(SyncOutcome::default());
        }
        let entry = self.entry(target).await?;
        self.update_status(|s| s.phase = SyncPhase::Syncing);
        let _guard = entry.lock.clone().lock_owned().await;
        if let Err(error) = entry.database().push().await {
            self.mark_offline(error.to_string());
            return Err(error);
        }
        let pulled_changes = match entry.database().pull().await {
            Ok(changed) => changed,
            Err(error) => {
                self.mark_offline(error.to_string());
                return Err(error);
            }
        };
        let stats = entry.database().stats().await.ok().flatten();
        if stats.as_ref().is_some_and(|s| s.main_wal_size >= AUTO_CHECKPOINT_WAL_BYTES) {
            let _ = entry.database().checkpoint().await;
        }
        let stats = entry.database().stats().await.ok().flatten().or(stats);
        self.apply_stats_ok(stats.as_ref());
        Ok(SyncOutcome { pulled_changes, pushed: true, stats })
    }

    /// Retrieves Turso sync engine stats for `target` (`None` for local spaces).
    pub async fn stats(&self, target: &DbScope) -> Result<Option<SyncStats>, DbError> {
        if !self.is_remote() {
            return Ok(None);
        }
        let entry = self.entry(target).await?;
        let _guard = entry.lock.clone().lock_owned().await;
        entry.database().stats().await
    }

    /// Forces a WAL checkpoint on `target` to reclaim WAL disk space.
    pub async fn checkpoint(&self, target: &DbScope) -> Result<(), DbError> {
        if !self.is_remote() {
            return Ok(());
        }
        let entry = self.entry(target).await?;
        let _guard = entry.lock.clone().lock_owned().await;
        entry.database().checkpoint().await
    }

    /// Pushes every open replica (the window is closing, or manual flush), continuing past any
    /// individual error so later replicas still flush before returning the first error.
    pub async fn push_all(&self) -> Result<(), DbError> {
        if !self.is_remote() {
            return Ok(());
        }
        let mut first_error: Option<DbError> = None;
        for entry in self.entries() {
            let _guard = entry.lock.clone().lock_owned().await;
            if let Err(error) = entry.database().push().await {
                self.mark_offline(error.to_string());
                if first_error.is_none() {
                    first_error = Some(error);
                }
            }
        }
        if let Some(error) = first_error {
            return Err(error);
        }
        self.update_status(|s| {
            s.phase = SyncPhase::Synced;
            s.last_error = None;
        });
        Ok(())
    }

    /// Pulls every open replica; returns `true` if any replica received remote updates.
    pub async fn pull_all(&self) -> Result<bool, DbError> {
        if !self.is_remote() {
            return Ok(false);
        }
        let mut any = false;
        for entry in self.entries() {
            let _guard = entry.lock.clone().lock_owned().await;
            if entry.database().pull().await? {
                any = true;
            }
        }
        Ok(any)
    }

    /// Releases cached page memory across all open connections without closing them.
    pub async fn shrink_all_memory(&self) {
        for entry in self.entries() {
            let _guard = entry.lock.clone().lock_owned().await;
            entry.conn.shrink_memory().await;
        }
        crate::RecordId::shrink_cache();
    }

    async fn shutdown_entry(entry: Arc<Entry>, push_remote: bool, checkpoint_local: bool, shrink: bool) {
        if let Some(signal) = &entry._signal {
            signal.stop().await;
        }
        let lock = entry.lock.clone().lock_owned().await;
        if push_remote {
            let _ = entry.database().push().await;
        }
        if checkpoint_local && matches!(entry.opened, Opened::Local(_)) {
            let _ = entry.conn.checkpoint_truncate().await;
        }
        if shrink {
            entry.conn.shrink_memory().await;
        }
        drop(lock);
        drop(entry);
    }

    /// Closes one open database handle (flushing remote changes or local WAL first) to free RAM.
    pub async fn close_scope(&self, scope: &DbScope) {
        let _opening = self.open_gate.lock().await;
        let removed = self.open.lock().unwrap_or_else(PoisonError::into_inner).remove(scope);
        if let Some(entry) = removed {
            Self::shutdown_entry(entry, true, true, true).await;
        }
    }

    /// Closes every open database except those listed in `keep` to prevent unbounded RAM growth
    /// when browsing many databases.
    pub async fn evict_except(&self, keep: &[DbScope]) {
        let _opening = self.open_gate.lock().await;
        let evicted: Vec<Arc<Entry>> = {
            let mut open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
            open.extract_if(|k, _| !keep.contains(k)).map(|(_, entry)| entry).collect()
        };
        for entry in evicted {
            Self::shutdown_entry(entry, true, true, true).await;
        }
        crate::RecordId::shrink_cache();
    }

    fn apply_stats_ok(&self, stats: Option<&SyncStats>) {
        self.update_status(|s| {
            s.phase = SyncPhase::Synced;
            s.last_error = None;
            if let Some(stats) = stats {
                s.last_pull_unix = stats.last_pull_unix_time;
                s.last_push_unix = stats.last_push_unix_time;
                s.wal_bytes = stats.main_wal_size;
            }
        });
    }

    fn entries(&self) -> Vec<Arc<Entry>> {
        self.open.lock().unwrap_or_else(PoisonError::into_inner).values().cloned().collect()
    }

    /// The namespaces of the space (folders), sorted.
    pub fn list_namespaces(&self) -> Result<Vec<String>, DbError> {
        let mut names = Vec::new();
        for entry in std::fs::read_dir(&self.root).map_err(|error| DbError::Db(error.to_string()))?.flatten() {
            if entry.path().is_dir()
                && let Some(name) = entry.file_name().to_str()
            {
                names.push(name.to_owned());
            }
        }
        names.sort();
        Ok(names)
    }

    /// The databases of `namespace` (`.db` files), sorted.
    pub fn list_databases(&self, namespace: &str) -> Result<Vec<String>, DbError> {
        let mut names = Vec::new();
        for entry in std::fs::read_dir(self.root.join(namespace)).map_err(|error| DbError::Db(error.to_string()))?.flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|extension| extension == EXTENSION)
                && let Some(name) = path.file_stem().and_then(|name| name.to_str())
            {
                names.push(name.to_owned());
            }
        }
        names.sort();
        Ok(names)
    }

    pub fn create_namespace(&self, namespace: &str) -> Result<(), DbError> {
        std::fs::create_dir_all(self.root.join(namespace)).map_err(|error| DbError::Db(error.to_string()))
    }

    /// Whether the database file exists (without opening it).
    pub fn database_exists(&self, scope: &DbScope) -> bool {
        self.file(scope).is_file()
    }

    /// Closes and deletes one database (and its local WAL/sync sidecar files) safely under `open_gate`.
    pub async fn remove_database(&self, scope: &DbScope) -> Result<(), DbError> {
        let _opening = self.open_gate.lock().await;
        let removed = self.open.lock().unwrap_or_else(PoisonError::into_inner).remove(scope);
        self.remotes.lock().unwrap_or_else(PoisonError::into_inner).remove(scope);
        if let Some(entry) = removed {
            Self::shutdown_entry(entry, false, false, false).await;
        }
        let file = self.file(scope);
        for suffix in ["", "-wal", "-shm", "-log", "-info", "-journal"] {
            let mut path = file.clone().into_os_string();
            path.push(suffix);
            let candidate = PathBuf::from(path);
            if let Err(error) = std::fs::remove_file(&candidate)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                return Err(DbError::Db(error.to_string()));
            }
        }
        Ok(())
    }

    /// Exports a self-contained `.db` copy of `scope` to `dest` after checkpointing WAL.
    pub async fn export_database_copy(&self, scope: &DbScope, dest: &Path) -> Result<(), DbError> {
        let entry = self.entry(scope).await?;
        let _guard = entry.lock.clone().lock_owned().await;
        if self.is_remote() {
            entry.database().checkpoint().await?;
            let _ = entry.conn.checkpoint_truncate().await;
        } else {
            entry.conn.checkpoint_truncate().await?;
        }
        let source = self.file(scope);
        if let Some(parent) = dest.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|error| DbError::Db(error.to_string()))?;
        }
        let tmp = {
            let mut os = dest.as_os_str().to_os_string();
            os.push(".tmp");
            PathBuf::from(os)
        };
        if let Err(error) = std::fs::copy(&source, &tmp) {
            let _ = std::fs::remove_file(&tmp);
            return Err(DbError::Db(error.to_string()));
        }
        if std::fs::rename(&tmp, dest).is_err() {
            if let Err(error) = std::fs::copy(&tmp, dest) {
                let _ = std::fs::remove_file(&tmp);
                return Err(DbError::Db(error.to_string()));
            }
            let _ = std::fs::remove_file(&tmp);
        }
        Ok(())
    }

    /// Exports `scope` as a `.db` file at `dest` and, when `move_file` is true on a local space,
    /// removes the source database from this space afterwards.
    pub async fn export_database_file(&self, scope: &DbScope, dest: &Path, move_file: bool) -> Result<(), DbError> {
        self.export_database_copy(scope, dest).await?;
        if move_file && !self.is_remote() {
            self.remove_database(scope).await?;
        }
        Ok(())
    }

    /// Imports an external SQLite/Turso `.db` file into a local space at `scope` by either moving
    /// it physically (`move_file = true`) or copying it (`move_file = false`).
    pub async fn import_local_database_file(&self, scope: &DbScope, source: &Path, move_file: bool) -> Result<(), DbError> {
        if self.is_remote() {
            return Err(DbError::Db("local space required".into()));
        }
        self.create_namespace(scope.namespace())?;
        let dest = self.file(scope);
        if dest.exists() {
            return Err(DbError::Db("database already exists".into()));
        }
        if let (Ok(src_canon), Ok(dst_dir)) = (std::fs::canonicalize(source), std::fs::canonicalize(dest.parent().unwrap_or_else(|| Path::new("."))))
            && let Some(file_name) = dest.file_name()
            && src_canon == dst_dir.join(file_name)
        {
            return Err(DbError::Db("source and destination are the same file".into()));
        }

        let sidecar = |path: &Path, suffix: &str| {
            let mut os = path.as_os_str().to_os_string();
            os.push(suffix);
            PathBuf::from(os)
        };
        let src_journal = sidecar(source, "-journal");
        if src_journal.is_file() && std::fs::metadata(&src_journal).is_ok_and(|m| m.len() > 0) {
            return Err(DbError::Db("source database has an unrecovered rollback journal (-journal); open and close it cleanly first".into()));
        }

        if move_file {
            let src_wal = sidecar(source, "-wal");
            if src_wal.is_file() && std::fs::metadata(&src_wal).is_ok_and(|m| m.len() > 0) {
                let (db, conn) = Conn::open_file(&source.to_string_lossy()).await?;
                conn.checkpoint_truncate().await?;
                drop(conn);
                drop(db);
            }
            if std::fs::rename(source, &dest).is_err() {
                if let Err(error) = std::fs::copy(source, &dest) {
                    let _ = std::fs::remove_file(&dest);
                    return Err(DbError::Db(error.to_string()));
                }
                std::fs::remove_file(source).map_err(|error| DbError::Db(error.to_string()))?;
            }
            let _ = std::fs::remove_file(src_wal);
            let _ = std::fs::remove_file(sidecar(source, "-shm"));
        } else {
            if let Err(error) = std::fs::copy(source, &dest) {
                let _ = std::fs::remove_file(&dest);
                return Err(DbError::Db(error.to_string()));
            }
            let src_wal = sidecar(source, "-wal");
            let dst_wal = sidecar(&dest, "-wal");
            let dst_shm = sidecar(&dest, "-shm");
            if src_wal.is_file() {
                std::fs::copy(&src_wal, &dst_wal).map_err(|error| DbError::Db(error.to_string()))?;
                let src_shm = sidecar(source, "-shm");
                if src_shm.is_file() {
                    let _ = std::fs::copy(&src_shm, &dst_shm);
                }
                let (db, conn) = Conn::open_file(&dest.to_string_lossy()).await?;
                conn.checkpoint_truncate().await?;
                drop(conn);
                drop(db);
                if dst_wal.is_file() && std::fs::metadata(&dst_wal).is_ok_and(|m| m.len() == 0) {
                    let _ = std::fs::remove_file(&dst_wal);
                }
                if dst_shm.is_file() && std::fs::metadata(&dst_shm).is_ok_and(|m| m.len() == 0) {
                    let _ = std::fs::remove_file(&dst_shm);
                }
            }
        }
        Ok(())
    }

    /// Renames a local namespace folder (`old` -> `new`) after checkpointing and closing open handles.
    pub async fn rename_namespace(&self, old: &str, new: &str) -> Result<(), DbError> {
        if self.is_remote() {
            return Err(DbError::Db("local space required".into()));
        }
        if old == new {
            return Ok(());
        }
        let _opening = self.open_gate.lock().await;
        let old_dir = self.root.join(old);
        let new_dir = self.root.join(new);
        if !old_dir.is_dir() {
            return Err(DbError::Db("namespace not found".into()));
        }
        if new_dir.exists() {
            return Err(DbError::Db("namespace already exists".into()));
        }
        let mut entries: Vec<Arc<Entry>> = Vec::new();
        {
            let mut guard = self.open.lock().unwrap_or_else(PoisonError::into_inner);
            guard.retain(|scope, entry| {
                if scope.namespace() == old {
                    entries.push(entry.clone());
                    false
                } else {
                    true
                }
            });
        }
        self.remotes.lock().unwrap_or_else(PoisonError::into_inner).retain(|scope, _| scope.namespace() != old);
        for entry in entries {
            Self::shutdown_entry(entry, false, true, false).await;
        }
        std::fs::rename(old_dir, new_dir).map_err(|error| DbError::Db(error.to_string()))
    }

    /// Renames a local `.db` file (`old` -> `new`) inside `namespace`, moving sidecar files cleanly.
    pub async fn rename_database(&self, namespace: &str, old: &str, new: &str) -> Result<(), DbError> {
        if self.is_remote() {
            return Err(DbError::Db("local space required".into()));
        }
        if old == new {
            return Ok(());
        }
        let _opening = self.open_gate.lock().await;
        let old_scope = DbScope::new(namespace, old);
        let old_file = self.file(&old_scope);
        let new_file = self.file(&DbScope::new(namespace, new));
        if !old_file.is_file() {
            return Err(DbError::Db("database not found".into()));
        }
        if new_file.exists() {
            return Err(DbError::Db("database already exists".into()));
        }
        let entry = self.open.lock().unwrap_or_else(PoisonError::into_inner).remove(&old_scope);
        if let Some(entry) = entry {
            Self::shutdown_entry(entry, false, true, false).await;
        }
        self.remotes.lock().unwrap_or_else(PoisonError::into_inner).remove(&old_scope);
        std::fs::rename(&old_file, &new_file).map_err(|error| DbError::Db(error.to_string()))?;
        let sidecar = |path: &Path, suffix: &str| {
            let mut os = path.as_os_str().to_os_string();
            os.push(suffix);
            PathBuf::from(os)
        };
        for suffix in ["-wal", "-shm", "-log", "-info"] {
            let src = sidecar(&old_file, suffix);
            if src.exists() {
                if std::fs::metadata(&src).is_ok_and(|m| m.len() == 0) {
                    let _ = std::fs::remove_file(&src);
                } else {
                    let _ = std::fs::rename(&src, sidecar(&new_file, suffix));
                }
            }
        }
        Ok(())
    }

    /// Creates a physical `.db` copy of `scope` under `new_name` in the same namespace.
    pub async fn duplicate_database(&self, scope: &DbScope, new_name: &str) -> Result<(), DbError> {
        if self.is_remote() {
            return Err(DbError::Db("local space required".into()));
        }
        let target = DbScope::new(scope.namespace(), new_name);
        if self.file(&target).exists() {
            return Err(DbError::Db("database already exists".into()));
        }
        self.export_database_copy(scope, &self.file(&target)).await
    }

    /// Closes and deletes a namespace with all its databases safely under `open_gate`.
    pub async fn remove_namespace(&self, namespace: &str) -> Result<(), DbError> {
        let _opening = self.open_gate.lock().await;
        let mut entries: Vec<Arc<Entry>> = Vec::new();
        {
            let mut guard = self.open.lock().unwrap_or_else(PoisonError::into_inner);
            guard.retain(|scope, entry| {
                if scope.namespace() == namespace {
                    entries.push(entry.clone());
                    false
                } else {
                    true
                }
            });
        }
        self.remotes.lock().unwrap_or_else(PoisonError::into_inner).retain(|scope, _| scope.namespace() != namespace);
        for entry in entries {
            Self::shutdown_entry(entry, false, false, false).await;
        }
        let dir = self.root.join(namespace);
        if dir.exists() {
            std::fs::remove_dir_all(dir).map_err(|error| DbError::Db(error.to_string()))?;
        }
        Ok(())
    }

    /// Closes every open database (the window is closing).
    pub fn close(&self) {
        self.open.lock().unwrap_or_else(PoisonError::into_inner).clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn db_scope_inline_equality() {
        let a = DbScope::new("metra", "obra_2026");
        let b = DbScope::new("metra", "obra_2026");
        let c = DbScope::new("metra", "obra_2027");
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_eq!(a.namespace(), "metra");
        assert_eq!(a.database(), "obra_2026");
    }

    #[tokio::test]
    async fn each_database_is_its_own_file_and_is_listed() {
        let root = crate::test_path("scope");
        std::fs::create_dir(&root).unwrap();
        let space = SharedScope::new(&root);
        let (a, b) = (DbScope::new("metra", "uno"), DbScope::new("metra", "dos"));
        {
            let conn = space.acquire(&a).await.unwrap();
            conn.batch("CREATE TABLE t(x INTEGER); INSERT INTO t VALUES (1);").await.unwrap();
        }
        {
            let conn = space.acquire(&b).await.unwrap();
            assert!(!conn.has_table("t").await.unwrap(), "another database does not see it");
        }
        assert_eq!(space.list_namespaces().unwrap(), ["metra"]);
        assert_eq!(space.list_databases("metra").unwrap(), ["dos", "uno"]);
        assert_eq!(space.sync_status().phase, SyncPhase::Local);
        space.evict_except(std::slice::from_ref(&a)).await;
        space.remove_database(&b).await.unwrap();
        assert_eq!(space.list_databases("metra").unwrap(), ["uno"]);
        let conn = space.acquire(&a).await.unwrap();
        assert_eq!(conn.sql("SELECT x FROM t").one::<i64>().await.unwrap(), Some(1));
        drop(conn);
        space.push(&a).await.unwrap();
        assert!(!space.sync_now(&a).await.unwrap().pulled_changes);
    }

    #[test]
    fn cloud_scope_resolves_per_database_remotes() {
        let space = SharedScope::new_cloud(std::env::temp_dir().join("metra_cloud_test"));
        assert!(space.is_remote());
        assert_eq!(space.sync_status().phase, SyncPhase::Synced);
        let scope = DbScope::new("default", "obra-2026");
        assert!(space.remote_for(&scope).is_none());
        space.register_remote(scope.clone(), Remote { url: "libsql://obra-2026-jherson.turso.io".into(), token: Some("tok".into()) });
        let found = space.remote_for(&scope).unwrap();
        assert_eq!(found.url, "libsql://obra-2026-jherson.turso.io");
        assert_eq!(found.token.as_deref(), Some("tok"));
    }

    #[test]
    fn remote_debug_redacts_token() {
        let remote = Remote { url: "https://obra-jherson.turso.io".into(), token: Some("secret-jwt-value".into()) };
        let formatted = format!("{remote:?}");
        assert!(!formatted.contains("secret-jwt-value"));
        assert!(formatted.contains("[REDACTED]"));
    }

    #[tokio::test]
    async fn import_local_database_file_moves_or_copies_and_export_creates_self_contained_copy() {
        let root = crate::test_path("scope_import_export");
        let space_dir = root.join("espacio.turso");
        let staging = root.join("staging");
        std::fs::create_dir_all(&space_dir).unwrap();
        std::fs::create_dir_all(&staging).unwrap();

        // Create two external databases with data.
        let src_copy = staging.join("para_copiar.db");
        {
            let (db, conn) = Conn::open_file(src_copy.to_str().unwrap()).await.unwrap();
            conn.batch("CREATE TABLE t(x INTEGER); INSERT INTO t VALUES (42);").await.unwrap();
            conn.checkpoint_truncate().await.unwrap();
            drop(conn);
            drop(db);
        }
        let src_move = staging.join("para_mover.db");
        {
            let (db, conn) = Conn::open_file(src_move.to_str().unwrap()).await.unwrap();
            conn.batch("CREATE TABLE t(x INTEGER); INSERT INTO t VALUES (99);").await.unwrap();
            conn.checkpoint_truncate().await.unwrap();
            drop(conn);
            drop(db);
        }

        let space = SharedScope::new(&space_dir);
        let scope_copy = DbScope::new("grupo", "copiada");
        space.import_local_database_file(&scope_copy, &src_copy, false).await.unwrap();
        assert!(src_copy.is_file(), "copy mode keeps source file");
        assert!(space.database_size(&scope_copy).is_some_and(|s| s > 0));
        {
            let conn = space.acquire(&scope_copy).await.unwrap();
            assert_eq!(conn.sql("SELECT x FROM t").one::<i64>().await.unwrap(), Some(42));
        }

        let scope_move = DbScope::new("grupo", "movida");
        space.import_local_database_file(&scope_move, &src_move, true).await.unwrap();
        assert!(!src_move.exists(), "move mode moves physical source file");
        {
            let conn = space.acquire(&scope_move).await.unwrap();
            assert_eq!(conn.sql("SELECT x FROM t").one::<i64>().await.unwrap(), Some(99));
        }

        let exported = staging.join("exportada.db");
        space.export_database_copy(&scope_move, &exported).await.unwrap();
        assert!(exported.is_file());
        let (db, conn) = Conn::open_file_read_only(exported.to_str().unwrap()).await.unwrap();
        assert_eq!(conn.sql("SELECT x FROM t").one::<i64>().await.unwrap(), Some(99));
        drop(conn);
        drop(db);
    }
}
