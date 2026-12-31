//! The budget of one project: `BudgetStore` extends `metra_datos::BudgetRepository` with
//! `BudgetChange` mutations (`change.rs`), incremental reloads (`reload.rs`), catalog search,
//! polynomial formula (`formula`) and printable reports (`reportes`).
//!
//! All shared read-only model types (`BudgetItem`, `BudgetSnapshot`, `IndexedSnapshot`, `Amount`,
//! `BudgetRepository`, `costs`, `format`, `metrados`, `overhead`, `footer`) live in `metra_datos`
//! and are re-exported here so existing callers keep working.

use std::future::Future;

use metra_comun::{DbError, RecordId, rule::Rule};

pub use metra_datos::costs;
pub use metra_datos::expr;
pub use metra_datos::format;
pub use metra_datos::metrados;
pub use metra_datos::*;

pub mod catalogs;
pub mod change;
pub mod clipboard;
pub mod db_items;
pub mod formula;
#[cfg(feature = "ia")]
pub mod ia;
mod reload;
pub mod reportes;
pub mod review;
pub mod search;

pub use catalogs::CatalogStore;
pub use clipboard::{ClipboardBundle, PasteOptions};
pub use db_items::{DB_ITEMS_PAGE, DbCursor, DbItemHit, DbItemPreview, DbItemSource, DbItemsPage, DbPreviewAcu, DbPreviewHeader, DbPreviewSub, DbProject};

use change::{apply_change, check_id};
pub use change::{BudgetChange, Parts, Paste};
use reload::{Base, PartialRead, Reach};

/// Budget write operations, catalog lookups and polynomial formula storage on `BudgetRepository`.
pub trait BudgetStore {
    /// Partidas of any project with the same name and unit as `item` and an analysis to copy
    /// into it (`BudgetChange::CopyAcu`), largest first, at most three.
    fn copy_sources(&self, item: &RecordId) -> impl Future<Output = Result<Vec<CopySource>, DbError>> + Send;

    /// The other projects with gastos generales, by name, and how many lines each has.
    fn overhead_sources(&self) -> impl Future<Output = Result<Vec<OverheadSource>, DbError>> + Send;

    /// Catalog names (every project's) for what is `typed`.
    fn search_catalog(&self, kind: CatalogKind, typed: &str) -> impl Future<Output = Result<Catalog, DbError>> + Send;

    /// Projects in the database (bounded, ordered by name) for filtering the DB partida browser.
    fn list_db_projects(&self) -> impl Future<Output = Result<Vec<DbProject>, DbError>> + Send;

    /// One paginated page of database partidas matching `typed`, `unit`, and optional `project`.
    fn search_db_items(&self, typed: &str, unit: &str, project: Option<&RecordId>, cursor: DbCursor) -> impl Future<Output = Result<DbItemsPage, DbError>> + Send;

    /// Projects that hold a non-empty ACU for catalog partida `catalog` (lazy, bounded).
    fn db_item_sources(&self, catalog: &RecordId) -> impl Future<Output = Result<Vec<DbItemSource>, DbError>> + Send;

    /// Lazy ACU + subpartidas + specs preview of one source `project_item`.
    fn db_item_preview(&self, source: &RecordId) -> impl Future<Output = Result<DbItemPreview, DbError>> + Send;

    /// Saves one change and returns the whole budget as it is afterwards.
    fn apply(&self, change: BudgetChange) -> impl Future<Output = Result<BudgetSnapshot, DbError>> + Send;

    /// Pastes a portable cross-project [`ClipboardBundle`] at `(parent, start_code)` with granular [`PasteOptions`].
    fn paste_bundle(
        &self,
        bundle: &ClipboardBundle,
        parent: Option<RecordId>,
        start_code: &str,
        options: PasteOptions,
    ) -> impl Future<Output = Result<BudgetSnapshot, DbError>> + Send;

    /// Saves one change and patches only what it can alter onto `base`.
    fn apply_to(&self, base: &BudgetSnapshot, change: BudgetChange) -> impl Future<Output = Result<BudgetSnapshot, DbError>> + Send;

    /// Applies several changes in order and returns the whole budget afterwards.
    fn apply_all(&self, changes: Vec<BudgetChange>) -> impl Future<Output = Result<BudgetSnapshot, DbError>> + Send;

    /// `apply_all`, reading back only what the changes can alter, patched onto `base`.
    fn apply_all_to(&self, base: &BudgetSnapshot, changes: Vec<BudgetChange>) -> impl Future<Output = Result<BudgetSnapshot, DbError>> + Send;

    /// Applies several changes in order without reading the budget back.
    fn send_all(&self, changes: Vec<BudgetChange>) -> impl Future<Output = Result<(), DbError>> + Send;

    /// The formula's data: the project's area, base month and grouping, the indices of the
    /// database and their values in that month and area.
    fn formula(&self) -> impl Future<Output = Result<formula::FormulaData, DbError>> + Send;

    /// Only the project's formula `area` and `month` (skips reading the 4 INEI index tables).
    fn formula_settings(&self) -> impl Future<Output = Result<formula::FormulaSettings, DbError>> + Send;

    /// The database's list of indices (code and name), for the IU fields' suggestions.
    fn unified_indices(&self) -> impl Future<Output = Result<Vec<formula::UnifiedIndex>, DbError>> + Send;

    /// The values of every index in `month` and `area`: what a K is computed with.
    fn index_values(&self, month: &str, area: i64) -> impl Future<Output = Result<Vec<formula::IndexValue>, DbError>> + Send;

    /// The project's monomials, in order; empty goes back to the grouping Metra proposes.
    fn save_formula(&self, monomials: Vec<formula::MonomialRow>) -> impl Future<Output = Result<formula::FormulaData, DbError>> + Send;

    /// The geographic area (1 to 6) and base month (`2025-03`) whose indices are Io.
    fn save_formula_settings(&self, area: Option<i64>, month: Option<String>) -> impl Future<Output = Result<formula::FormulaData, DbError>> + Send;

    /// Indices read from a file, for every project of the database.
    fn import_indices(&self, import: formula::indices::IndexImport) -> impl Future<Output = Result<formula::FormulaData, DbError>> + Send;
}

impl BudgetStore for BudgetRepository {
    async fn copy_sources(&self, item: &RecordId) -> Result<Vec<CopySource>, DbError> {
        check_id(Some(item), "project_item")?;
        let conn = self.scoped().await?;
        let catalog: Option<RecordId> = conn
            .sql("SELECT catalog FROM project_item WHERE id = :item")
            .bind("item", item)
            .one::<Option<RecordId>>()
            .await?
            .flatten();
        let Some(catalog) = catalog else {
            return Ok(Vec::new());
        };
        conn.sql(
            "SELECT source, project, rows FROM (
               SELECT pi.id AS source, ifnull(p.reference_name, '') AS project,
                 (SELECT COUNT(*) FROM project_acu WHERE src = pi.id)
                 + (SELECT COUNT(*) FROM project_sub WHERE src = pi.id) AS rows
               FROM project_item pi
               LEFT JOIN projects p ON p.id = pi.project
               WHERE pi.catalog = :catalog AND pi.id <> :item
             )
             WHERE rows > 0
             ORDER BY rows DESC
             LIMIT 3",
        )
        .bind("catalog", &catalog)
        .bind("item", item)
        .all()
        .await
    }

    async fn overhead_sources(&self) -> Result<Vec<OverheadSource>, DbError> {
        let conn = self.scoped().await?;
        conn.sql(
            "SELECT o.project AS project, p.reference_name AS name, COUNT(*) AS lines
             FROM project_overhead o
             JOIN projects p ON p.id = o.project
             WHERE o.project <> :project
             GROUP BY o.project, p.reference_name
             ORDER BY p.reference_name",
        )
        .bind("project", self.project_id())
        .all()
        .await
    }

    async fn search_catalog(&self, kind: CatalogKind, typed: &str) -> Result<Catalog, DbError> {
        search::search_catalog(self, kind, typed).await
    }

    async fn list_db_projects(&self) -> Result<Vec<DbProject>, DbError> {
        db_items::list_db_projects(self).await
    }

    async fn search_db_items(&self, typed: &str, unit: &str, project: Option<&RecordId>, cursor: DbCursor) -> Result<DbItemsPage, DbError> {
        db_items::search_db_items(self, typed, unit, project, cursor).await
    }

    async fn db_item_sources(&self, catalog: &RecordId) -> Result<Vec<DbItemSource>, DbError> {
        db_items::db_item_sources(self, catalog).await
    }

    async fn db_item_preview(&self, source: &RecordId) -> Result<DbItemPreview, DbError> {
        db_items::db_item_preview(self, source).await
    }

    async fn apply(&self, change: BudgetChange) -> Result<BudgetSnapshot, DbError> {
        save(self, None, vec![change]).await
    }

    async fn paste_bundle(
        &self,
        bundle: &ClipboardBundle,
        parent: Option<RecordId>,
        start_code: &str,
        options: PasteOptions,
    ) -> Result<BudgetSnapshot, DbError> {
        clipboard::paste_bundle(self, bundle, parent, start_code, options).await
    }

    async fn apply_to(&self, base: &BudgetSnapshot, change: BudgetChange) -> Result<BudgetSnapshot, DbError> {
        save(self, Some(base), vec![change]).await
    }

    async fn apply_all(&self, changes: Vec<BudgetChange>) -> Result<BudgetSnapshot, DbError> {
        save(self, None, changes).await
    }

    async fn apply_all_to(&self, base: &BudgetSnapshot, changes: Vec<BudgetChange>) -> Result<BudgetSnapshot, DbError> {
        save(self, Some(base), changes).await
    }

    async fn send_all(&self, changes: Vec<BudgetChange>) -> Result<(), DbError> {
        if self.is_read_only() {
            return Err(Rule::ReadOnly.into());
        }
        let conn = self.scoped().await?;
        let total = changes.len();
        for (done, change) in changes.into_iter().enumerate() {
            if let Err(error) = apply_change(&conn, self.project_id(), change).await {
                return Err(match done {
                    0 => error,
                    _ => DbError::Partial { done, total, error: Box::new(error) },
                });
            }
        }
        Ok(())
    }

    async fn formula(&self) -> Result<formula::FormulaData, DbError> {
        formula::store::formula(self).await
    }

    async fn formula_settings(&self) -> Result<formula::FormulaSettings, DbError> {
        formula::store::formula_settings(self).await
    }

    async fn unified_indices(&self) -> Result<Vec<formula::UnifiedIndex>, DbError> {
        formula::store::unified_indices(self).await
    }

    async fn index_values(&self, month: &str, area: i64) -> Result<Vec<formula::IndexValue>, DbError> {
        formula::store::index_values(self, month, area).await
    }

    async fn save_formula(&self, monomials: Vec<formula::MonomialRow>) -> Result<formula::FormulaData, DbError> {
        formula::store::save_formula(self, monomials).await
    }

    async fn save_formula_settings(&self, area: Option<i64>, month: Option<String>) -> Result<formula::FormulaData, DbError> {
        formula::store::save_formula_settings(self, area, month).await
    }

    async fn import_indices(&self, import: formula::indices::IndexImport) -> Result<formula::FormulaData, DbError> {
        formula::store::import_indices(self, import).await
    }
}

enum Reload {
    Partial(PartialRead),
    Full(load::Loaded),
}

/// Saves `changes` in order and reads the budget once, after the last one: whole without a
/// `base`, else only as far as the changes reach.
async fn save(repo: &BudgetRepository, base: Option<&BudgetSnapshot>, changes: Vec<BudgetChange>) -> Result<BudgetSnapshot, DbError> {
    if repo.is_read_only() {
        return Err(Rule::ReadOnly.into());
    }
    let reach = match base {
        Some(base) => {
            let lookup = Base::new(base, changes.len());
            changes.iter().fold(Reach::default(), |mut reach, change| {
                reach.join(Reach::of(change, &lookup));
                reach
            })
        }
        None => Reach::everything(),
    };
    let total = changes.len();
    if total == 0 {
        return match base {
            Some(base) => Ok(base.clone()),
            None => repo.load().await,
        };
    }
    let partial = |done: usize, error: DbError| match done {
        0 => error,
        _ => DbError::Partial { done, total, error: Box::new(error) },
    };
    let reload = {
        let conn = repo.scoped().await?;
        for (done, change) in changes.into_iter().enumerate() {
            if let Err(error) = apply_change(&conn, repo.project_id(), change).await {
                return Err(partial(done, error));
            }
        }
        let read = match base {
            Some(_) if !reach.is_full() => reach.read(&conn, repo.project_id()).await.map(Reload::Partial),
            _ => load::read(&conn, repo.project_id()).await.map(Reload::Full),
        };
        read.map_err(|error| partial(total, error))?
    };
    // SharedScope lock is released before patching and costing.
    let patched = match reload {
        Reload::Partial(read) => reach.patch(base.expect("checked above"), read, repo),
        Reload::Full(loaded) => Ok(repo.snapshot(loaded)),
    };
    patched.map_err(|error| partial(total, error))
}
