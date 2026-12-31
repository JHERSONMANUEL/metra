//! Turso Cloud sync state, statistics, and zero-leak debounced background pusher.

use std::{
    sync::{
        Arc, Mutex as StdMutex, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};

use tokio::sync::{Mutex, Notify};

/// Debounce window before automatically pushing local edits to Turso Cloud.
pub(super) const AUTO_PUSH_DEBOUNCE: Duration = Duration::from_secs(2);
/// Checkpoint a synced replica WAL once it grows beyond 8 MiB.
pub(super) const AUTO_CHECKPOINT_WAL_BYTES: u64 = 8 * 1024 * 1024;
/// Chunk size for parallel bootstrap downloads of large Turso Cloud databases.
pub(super) const BOOTSTRAP_CHUNK_BYTES: usize = 2 * 1024 * 1024;
/// Parallel bootstrap requests in flight for faster initial pull.
pub(super) const BOOTSTRAP_PARALLEL_REQUESTS: usize = 4;

/// Where a Turso Cloud replica syncs to.
#[derive(Clone, Default)]
pub struct Remote {
    /// `https://<database>-<org>.turso.io` (a `libsql://` or `turso://` URL is accepted too).
    pub url: String,
    /// The Turso Cloud auth token; `None` for an anonymous replica (read-only).
    pub token: Option<String>,
}

impl std::fmt::Debug for Remote {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Remote")
            .field("url", &self.url)
            .field("token", &self.token.as_ref().map(|_| "[REDACTED]"))
            .finish()
    }
}

/// Live synchronization phase of a `SharedScope`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncPhase {
    /// Local-only space (no cloud remote).
    Local,
    /// Replica is up to date with Turso Cloud.
    Synced,
    /// Local edits are queued for the next background `push()`.
    Pending,
    /// Actively pushing or pulling against Turso Cloud.
    Syncing,
    /// Last sync attempt could not reach Turso Cloud; edits remain safe locally.
    Offline,
}

/// Snapshot of Turso sync engine statistics for one open replica.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncStats {
    pub cdc_operations: i64,
    pub main_wal_size: u64,
    pub revert_wal_size: u64,
    pub last_pull_unix_time: Option<i64>,
    pub last_push_unix_time: Option<i64>,
    pub revision: Option<String>,
    pub network_sent_bytes: usize,
    pub network_received_bytes: usize,
}

impl From<turso::sync::DatabaseSyncStats> for SyncStats {
    fn from(stats: turso::sync::DatabaseSyncStats) -> Self {
        Self {
            cdc_operations: stats.cdc_operations,
            main_wal_size: stats.main_wal_size,
            revert_wal_size: stats.revert_wal_size,
            last_pull_unix_time: stats.last_pull_unix_time,
            last_push_unix_time: stats.last_push_unix_time,
            revision: stats.revision,
            network_sent_bytes: stats.network_sent_bytes,
            network_received_bytes: stats.network_received_bytes,
        }
    }
}

/// Live sync summary readable without awaiting (for the UI title bar / status indicators).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncSnapshot {
    pub phase: SyncPhase,
    pub last_pull_unix: Option<i64>,
    pub last_push_unix: Option<i64>,
    pub last_error: Option<String>,
    pub wal_bytes: u64,
}

impl SyncSnapshot {
    pub(super) fn local() -> Self {
        Self { phase: SyncPhase::Local, last_pull_unix: None, last_push_unix: None, last_error: None, wal_bytes: 0 }
    }

    pub(super) fn remote_initial() -> Self {
        Self { phase: SyncPhase::Synced, last_pull_unix: None, last_push_unix: None, last_error: None, wal_bytes: 0 }
    }
}

/// Result of an explicit `sync_now()` cycle (`push` + `pull`).
#[derive(Clone, Debug, Default)]
pub struct SyncOutcome {
    pub pulled_changes: bool,
    pub pushed: bool,
    pub stats: Option<SyncStats>,
}

/// Cancellation and dirty-tracking handle owned by one open replica `Entry`.
/// Dropping it signals cancellation; calling [`Self::stop`] awaits clean task exit.
pub(super) struct AutoPushSignal {
    closed: Arc<AtomicBool>,
    generation: Arc<AtomicU64>,
    dirty: Arc<Notify>,
    cancel: Arc<Notify>,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

impl AutoPushSignal {
    pub(super) fn new() -> Self {
        Self {
            closed: Arc::new(AtomicBool::new(false)),
            generation: Arc::new(AtomicU64::new(0)),
            dirty: Arc::new(Notify::new()),
            cancel: Arc::new(Notify::new()),
            task: Mutex::new(None),
        }
    }

    /// Cancels the background pusher and waits for it to release its `Database` handle.
    pub(super) async fn stop(&self) {
        self.closed.store(true, Ordering::Release);
        self.cancel.notify_waiters();
        self.dirty.notify_waiters();
        let handle = self.task.lock().await.take();
        if let Some(handle) = handle {
            let _ = handle.await;
        }
    }

    /// Returns a zero-allocation write hook for `Conn::with_on_write`.
    pub(super) fn write_hook(&self, status: Arc<StdMutex<SyncSnapshot>>) -> Arc<dyn Fn() + Send + Sync> {
        let generation = self.generation.clone();
        let dirty = self.dirty.clone();
        Arc::new(move || {
            generation.fetch_add(1, Ordering::Release);
            {
                let mut guard = status.lock().unwrap_or_else(PoisonError::into_inner);
                if guard.phase != SyncPhase::Syncing {
                    guard.phase = SyncPhase::Pending;
                }
            }
            dirty.notify_one();
        })
    }

    /// Spawns the generation-tracked, instant-cancel background pusher on the active Tokio runtime.
    pub(super) fn spawn(&self, database: Arc<turso::sync::Database>, lock: Arc<Mutex<()>>, status: Arc<StdMutex<SyncSnapshot>>) {
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let closed = self.closed.clone();
        let generation = self.generation.clone();
        let dirty = self.dirty.clone();
        let cancel = self.cancel.clone();

        let join = handle.spawn(async move {
            let mut pushed_gen = 0u64;
            loop {
                // Wait until a new write arrives or the entry is closed.
                // Pin and enable `cancel.notified()` BEFORE checking `closed` so a concurrent
                // `stop()` can never lose its wakeup between the check and `select!`.
                let current_gen = generation.load(Ordering::Acquire);
                if current_gen == pushed_gen {
                    let cancelled = cancel.notified();
                    tokio::pin!(cancelled);
                    cancelled.as_mut().enable();
                    if closed.load(Ordering::Acquire) {
                        break;
                    }
                    tokio::select! {
                        biased;
                        () = cancelled => break,
                        () = dirty.notified() => {}
                    }
                    if closed.load(Ordering::Acquire) {
                        break;
                    }
                }

                // Debounce bursty edits: cancel exits in 0 ms; new edits coalesce cleanly.
                let cancelled = cancel.notified();
                tokio::pin!(cancelled);
                cancelled.as_mut().enable();
                if closed.load(Ordering::Acquire) {
                    break;
                }
                let sleep = tokio::time::sleep(AUTO_PUSH_DEBOUNCE);
                tokio::select! {
                    biased;
                    () = cancelled => break,
                    () = sleep => {}
                }
                if closed.load(Ordering::Acquire) {
                    break;
                }

                let target_gen = generation.load(Ordering::Acquire);
                if target_gen == pushed_gen {
                    continue;
                }

                {
                    let mut guard = status.lock().unwrap_or_else(PoisonError::into_inner);
                    guard.phase = SyncPhase::Syncing;
                }
                let _guard = lock.lock().await;
                if closed.load(Ordering::Acquire) {
                    break;
                }
                match database.push().await {
                    Ok(()) => {
                        pushed_gen = target_gen;
                        // Piggyback a cheap pull on the already-open TLS connection for bilateral sync.
                        let _ = database.pull().await;
                        let stats = database.stats().await.ok();
                        if stats.as_ref().is_some_and(|s| s.main_wal_size >= AUTO_CHECKPOINT_WAL_BYTES) {
                            let _ = database.checkpoint().await;
                        }
                        let mut guard = status.lock().unwrap_or_else(PoisonError::into_inner);
                        guard.phase = if generation.load(Ordering::Acquire) == pushed_gen { SyncPhase::Synced } else { SyncPhase::Pending };
                        guard.last_error = None;
                        if let Some(stats) = stats {
                            guard.last_pull_unix = stats.last_pull_unix_time;
                            guard.last_push_unix = stats.last_push_unix_time;
                            guard.wal_bytes = stats.main_wal_size;
                        }
                    }
                    Err(error) => {
                        // Mark this generation attempted so we don't spin in a tight loop while offline;
                        // the next write or manual `sync_now()` will retry.
                        pushed_gen = target_gen;
                        tracing::warn!("turso auto-push deferred (offline or transient): {error}");
                        let mut guard = status.lock().unwrap_or_else(PoisonError::into_inner);
                        guard.phase = SyncPhase::Offline;
                        guard.last_error = Some(error.to_string());
                    }
                }
            }
        });
        if let Ok(mut slot) = self.task.try_lock() {
            *slot = Some(join);
        }
    }
}

impl Drop for AutoPushSignal {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Release);
        self.cancel.notify_waiters();
        self.dirty.notify_waiters();
    }
}
