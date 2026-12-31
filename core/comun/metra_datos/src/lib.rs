//! Shared budget data model, costing, `IndexedSnapshot`, read-only `BudgetRepository` and
//! shared report header/document helpers used by both `metra_presupuesto` and `metra_cronograma`.

use std::ops::Deref;
use std::sync::Arc;

use metra_comun::{
    DbError, RecordId,
    db::Conn,
    rule::Rule,
    scoped_db::{DbScope, ScopedConn, SharedScope},
};

mod amount;
mod budget_total;
pub mod costs;
pub mod expr;
pub mod footer;
pub mod format;
mod indexed;
pub mod load;
pub mod metrados;
pub mod model;
pub mod overhead;
pub mod report;
pub mod search;
mod verificado;

pub use amount::Amount;
pub use footer::*;
pub use indexed::IndexedSnapshot;
pub use metrados::measurement::{Measurement, formula_value, rows_total};
pub use metrados::steel::*;
pub use model::*;
pub use overhead::*;

/// Concrete connection handle (no `dyn`): either a dedicated connection or a shared space with an
/// explicit `(namespace, database)` scope.
#[derive(Clone)]
enum ConnHandle {
    Raw(Conn),
    Shared { shared: Arc<SharedScope>, scope: DbScope },
}

/// Borrowed connection returned by `BudgetRepository::scoped()`.
/// Holds the database's lock when backed by `SharedScope`.
pub enum RepoConn<'a> {
    Raw(&'a Conn),
    Scoped(ScopedConn<'a>),
}

impl Deref for RepoConn<'_> {
    type Target = Conn;

    #[inline]
    fn deref(&self) -> &Self::Target {
        match self {
            Self::Raw(conn) => conn,
            Self::Scoped(conn) => conn,
        }
    }
}

/// Cap retained arena memory at 64 KiB when idle so huge one-off recalculations don't pin MBs.
const MAX_RETAINED_SCRATCH: usize = 64 * 1024;

#[derive(Clone)]
pub struct BudgetRepository {
    handle: ConnHandle,
    project: RecordId,
    /// The session's user may only read (a Viewer): changes are refused here, with a clear
    /// message.
    read_only: bool,
    scratch: Arc<parking_lot::Mutex<bumpalo::Bump>>,
}

fn new_scratch() -> Arc<parking_lot::Mutex<bumpalo::Bump>> {
    Arc::new(parking_lot::Mutex::new(bumpalo::Bump::with_capacity(1024)))
}

/// The id of the one project called `name` (`idx_projects_name` is unique), or `Rule::ProjectNotFound`.
async fn find_project(conn: &Conn, name: &str) -> Result<RecordId, DbError> {
    conn.sql("SELECT id FROM projects WHERE reference_name = :name LIMIT 1")
        .bind("name", name)
        .one::<RecordId>()
        .await?
        .ok_or_else(|| Rule::ProjectNotFound.into())
}

impl BudgetRepository {
    /// Marks the repository as read-only: a Viewer, or a user the tables do not let write.
    pub fn read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }

    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    /// The shared space, when this repository runs on one.
    pub fn shared_scope(&self) -> Option<&Arc<SharedScope>> {
        match &self.handle {
            ConnHandle::Raw(_) => None,
            ConnHandle::Shared { shared, .. } => Some(shared),
        }
    }

    /// The `(namespace, database)` this repository is pinned to, if opened on a `SharedScope`.
    pub fn scope(&self) -> Option<&DbScope> {
        match &self.handle {
            ConnHandle::Raw(_) => None,
            ConnHandle::Shared { scope, .. } => Some(scope),
        }
    }

    /// Acquires the connection of this repository's database, held exclusively until dropped.
    pub async fn scoped(&self) -> Result<RepoConn<'_>, DbError> {
        match &self.handle {
            ConnHandle::Raw(conn) => Ok(RepoConn::Raw(conn)),
            ConnHandle::Shared { shared, scope } => Ok(RepoConn::Scoped(shared.acquire(scope).await?)),
        }
    }

    /// The project it reads and writes: what the schedule (`cronograma`) stores beside it.
    pub fn project_id(&self) -> &RecordId {
        &self.project
    }

    /// Runs `f` with the repository's reusable arena, resetting (and shrinking if oversized) afterwards.
    pub fn with_scratch<R>(&self, f: impl FnOnce(&bumpalo::Bump) -> R) -> R {
        let mut guard = self.scratch.lock();
        guard.reset();
        let out = f(&guard);
        if guard.allocated_bytes() > MAX_RETAINED_SCRATCH {
            *guard = bumpalo::Bump::with_capacity(1024);
        } else {
            guard.reset();
        }
        out
    }

    pub async fn open(connection: Conn, name: &str) -> Result<Self, DbError> {
        let project = find_project(&connection, name).await?;
        Ok(Self { handle: ConnHandle::Raw(connection), project, read_only: false, scratch: new_scratch() })
    }

    /// Opens a standalone local Metra `.db` file as a read-only external catalog (zero Turso Cloud
    /// sync, zero writes). Validates that it contains Metra's `item` table.
    pub async fn open_external_catalog(path: &std::path::Path) -> Result<Self, DbError> {
        if !path.is_file() {
            return Err(DbError::Db(format!("No se encontró el catálogo externo: {}", path.display())));
        }
        let (_db, conn) = Conn::open_file_read_only(&path.to_string_lossy()).await?;
        let has_item = conn
            .sql("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'item' LIMIT 1")
            .exists()
            .await?;
        if !has_item {
            return Err(DbError::Db("El archivo seleccionado no es una base de datos de catálogo Metra válida.".into()));
        }
        Ok(Self {
            handle: ConnHandle::Raw(conn),
            project: RecordId::new("projects", "catalog"),
            read_only: true,
            scratch: new_scratch(),
        })
    }

    /// Opens a repository pinned to `scope` on a shared space.
    pub async fn open_shared(shared: Arc<SharedScope>, scope: DbScope, name: &str) -> Result<Self, DbError> {
        let project = {
            let conn = shared.acquire(&scope).await?;
            find_project(&conn, name).await?
        };
        Ok(Self { handle: ConnHandle::Shared { shared, scope }, project, read_only: false, scratch: new_scratch() })
    }

    /// Opens a repository pinned to `scope` and loads its full snapshot under one lock of the
    /// database. Releases the lock before costing.
    pub async fn open_and_load_shared(shared: Arc<SharedScope>, scope: DbScope, name: &str) -> Result<(Self, BudgetSnapshot), DbError> {
        let (project, loaded) = {
            let conn = shared.acquire(&scope).await?;
            let project = find_project(&conn, name).await?;
            let loaded = load::read(&conn, &project).await?;
            (project, loaded)
        };
        let repo = Self { handle: ConnHandle::Shared { shared, scope }, project, read_only: false, scratch: new_scratch() };
        let snapshot = repo.snapshot(loaded);
        Ok((repo, snapshot))
    }

    /// Same as [`Self::open_and_load_shared`], omitting `project_item.specs` for low-RAM UI tabs.
    pub async fn open_and_load_shared_lite(shared: Arc<SharedScope>, scope: DbScope, name: &str) -> Result<(Self, BudgetSnapshot), DbError> {
        let (project, loaded) = {
            let conn = shared.acquire(&scope).await?;
            let project = find_project(&conn, name).await?;
            let loaded = load::read_lite(&conn, &project).await?;
            (project, loaded)
        };
        let repo = Self { handle: ConnHandle::Shared { shared, scope }, project, read_only: false, scratch: new_scratch() };
        let snapshot = repo.snapshot(loaded);
        Ok((repo, snapshot))
    }

    pub async fn load(&self) -> Result<BudgetSnapshot, DbError> {
        let loaded = {
            let conn = self.scoped().await?;
            load::read(&conn, &self.project).await?
        };
        Ok(self.snapshot(loaded))
    }

    /// Loads the budget snapshot omitting `project_item.specs` (loaded lazily on demand in the UI).
    pub async fn load_lite(&self) -> Result<BudgetSnapshot, DbError> {
        let loaded = {
            let conn = self.scoped().await?;
            load::read_lite(&conn, &self.project).await?
        };
        Ok(self.snapshot(loaded))
    }

    /// Loads `specs` for a single partida on demand (primary-key lookup).
    pub async fn load_item_specs(&self, item: &RecordId) -> Result<String, DbError> {
        let conn = self.scoped().await?;
        load::read_item_specs(&conn, item).await
    }

    /// The snapshot of what was read, costed.
    pub fn snapshot(&self, loaded: load::Loaded) -> BudgetSnapshot {
        let (items, subitems) = BudgetSnapshot::split_items(loaded.items);
        let mut snapshot = BudgetSnapshot {
            project: self.project.clone(),
            sheet: std::sync::Arc::new(Sheet { items, subitems, inputs: loaded.inputs, input_types: loaded.input_types, acus: loaded.acus, subs: loaded.subs }),
            overhead: std::sync::Arc::new(Overhead { term_days: loaded.term_days, rows: loaded.overheads }),
            footer: std::sync::Arc::new(loaded.footer),
            footer_templates: std::sync::Arc::new(loaded.footer_templates),
            overhead_templates: std::sync::Arc::new(loaded.overhead_templates),
            steel_bars: std::sync::Arc::new(loaded.steel_bars),
        };
        self.with_scratch(|bump| costs::calculate_with_scratch(&mut snapshot, bump));
        snapshot
    }

    /// `body` in a transaction on this repository's database, after checking the project still
    /// exists (`rule:gone:project`). Committed when it returns `Ok`, rolled back otherwise.
    pub async fn tx<T>(&self, body: impl AsyncFnOnce(&Conn) -> Result<T, DbError>) -> Result<T, DbError> {
        let conn = self.scoped().await?;
        let project = self.project.clone();
        conn.tx(async |conn| {
            if !conn.sql("SELECT 1 FROM projects WHERE id = :project").bind("project", &project).exists().await? {
                return Err(Rule::Gone(metra_comun::rule::Thing::Project).into());
            }
            body(conn).await
        })
        .await
    }
}
