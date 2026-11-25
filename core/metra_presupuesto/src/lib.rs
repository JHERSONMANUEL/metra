//! The budget of one project: `BudgetRepository` opens it, reads it (`load`, `reload.rs`) and
//! saves `BudgetChange`s (`change.rs`), each one transaction with the reload in the same request.
//!
//! Components, each its own module:
//! - `model`: snapshot types and pure rules; `indexed`: `IndexedSnapshot` and its lookups;
//!   `costs`: the cost pass; `format`: rounding.
//! - `change`: what can change, its validation and query; `queries/*.surql`: the SurrealQL.
//! - `reload`: the read queries and how far each change reaches.
//! - `search`: autocomplete over the shared catalog; `review`: checks before delivery.
//! - `overhead` (gastos generales), `footer` (pie de presupuesto).
//! - `metrados`: measurement rows and `steel` (metrado de acero: kilos from bars, hooks and
//!   splices, and the bars catalog).
//! - `reportes`: printable reports, CSV/Excel import and export.
//! - `verificado`: the stored fingerprint of the last clean verification.
//! - `formula`: fórmula polinómica (computed; its data read on demand, never with the budget;
//!   unified indices from a file).

use surrealdb::{Surreal, engine::any::Any};

use metra_comun::RecordId;

use metra_comun::{DbError, error::checked, rule::Rule};

mod amount;
mod expr;
pub mod format;
pub mod search;

pub mod change;
mod costs;
mod indexed;
mod model;
mod reload;
pub mod review;
mod verificado;

mod footer;
pub mod formula;
pub mod metrados;
mod overhead;
pub mod reportes;

pub use amount::Amount;
use change::check_id;
pub use change::{BudgetChange, Parts, Paste};
pub use footer::*;
pub use indexed::IndexedSnapshot;
pub use metrados::measurement::{Measurement, formula_value, rows_total};
pub use metrados::steel::*;
pub use model::*;
pub use overhead::*;
use reload::{
    Base, LOAD, LOAD_ACUS, LOAD_BARS, LOAD_FOOTER, LOAD_INPUTS, LOAD_ITEMS, LOAD_OVERHEAD_TEMPLATES, LOAD_OVERHEADS, LOAD_STATEMENTS, LOAD_SUBS, LOAD_TEMPLATES, LOAD_TERM, LOAD_TYPES, Reach,
};

#[derive(Clone)]
pub struct BudgetRepository {
    connection: Surreal<Any>,
    project: RecordId,
    /// The session's user may only read (a Viewer): changes are refused here, with a clear
    /// message, because SurrealDB skips a viewer's writes without an error.
    read_only: bool,
}

/// A query built and not sent yet.
type Pending<'r> = surrealdb::method::Query<'r, Any>;

impl BudgetRepository {
    /// Marks the repository as read-only: a Viewer, or a user the tables do not let write.
    pub fn read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }

    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    /// The session it reads and writes through: the app signs it in again when it expires.
    pub fn connection(&self) -> &Surreal<Any> {
        &self.connection
    }

    /// The project it reads and writes: what the schedule (`cronograma`) stores beside it.
    pub fn project_id(&self) -> &RecordId {
        &self.project
    }

    pub async fn open(connection: Surreal<Any>, name: &str) -> Result<Self, DbError> {
        let projects: Vec<RecordId> = connection.query("SELECT VALUE id FROM projects WHERE name = $name LIMIT 2;").bind(("name", name.to_owned())).await?.check()?.take(0)?;
        let [project] = <[RecordId; 1]>::try_from(projects).map_err(|_| Rule::ProjectNotFound)?;
        Ok(Self { connection, project, read_only: false })
    }

    pub async fn load(&self) -> Result<BudgetSnapshot, DbError> {
        let response = self.connection.query(LOAD.as_str()).bind(("project", self.project.clone())).await?;
        self.snapshot(checked(response)?)
    }

    /// Partidas of any project with the same name and unit as `item` and an analysis to copy
    /// into it (`BudgetChange::CopyAcu`), largest first, at most three. Asked only for the
    /// empty ACU on screen: an indexed read of that partida's uses.
    pub async fn copy_sources(&self, item: &RecordId) -> Result<Vec<CopySource>, DbError> {
        check_id(Some(item), "project_item")?;
        let mut response = self.connection.query(include_str!("queries/copy_sources.surql")).bind(("item", item.clone())).await?.check()?;
        Ok(response.take(1)?)
    }

    /// The other projects with gastos generales, by name, and how many lines each has: what
    /// `BudgetChange::CopyOverheads` can copy from. Read when the gastos generales are shown.
    pub async fn overhead_sources(&self) -> Result<Vec<OverheadSource>, DbError> {
        let mut response = self.connection.query(include_str!("queries/overhead_sources.surql")).bind(("project", self.project.clone())).await?.check()?;
        Ok(response.take(1)?)
    }

    /// Reads the snapshot from the last `LOAD_STATEMENTS` answers of a response and costs it.
    fn snapshot(&self, mut response: surrealdb::IndexedResults) -> Result<BudgetSnapshot, DbError> {
        let start = response.num_statements() - LOAD_STATEMENTS;
        let (items, subitems) = BudgetSnapshot::split_items(response.take(start + LOAD_ITEMS)?);
        let mut snapshot = BudgetSnapshot {
            project: self.project.clone(),
            sheet: std::sync::Arc::new(Sheet {
                items,
                subitems,
                inputs: response.take(start + LOAD_INPUTS)?,
                input_types: response.take(start + LOAD_TYPES)?,
                acus: response.take(start + LOAD_ACUS)?,
                subs: response.take(start + LOAD_SUBS)?,
            }),
            overhead: std::sync::Arc::new(Overhead { term_days: response.take(start + LOAD_TERM)?, rows: response.take(start + LOAD_OVERHEADS)? }),
            footer: std::sync::Arc::new(response.take(start + LOAD_FOOTER)?),
            footer_templates: std::sync::Arc::new(response.take(start + LOAD_TEMPLATES)?),
            overhead_templates: std::sync::Arc::new(response.take(start + LOAD_OVERHEAD_TEMPLATES)?),
            steel_bars: std::sync::Arc::new(response.take(start + LOAD_BARS)?),
        };
        costs::calculate(&mut snapshot);
        Ok(snapshot)
    }

    /// Saves one change and returns the whole budget as it is afterwards, read in the same
    /// round trip.
    pub async fn apply(&self, change: BudgetChange) -> Result<BudgetSnapshot, DbError> {
        self.save(None, vec![change]).await
    }

    /// Saves one change and returns the budget afterwards, reading back only what the change
    /// can alter (in the same round trip) and patching it onto `base`, the budget as last
    /// read. A price change reads the inputs, a yield one partida; costs are computed again
    /// over the whole budget.
    pub async fn apply_to(&self, base: &BudgetSnapshot, change: BudgetChange) -> Result<BudgetSnapshot, DbError> {
        self.save(Some(base), vec![change]).await
    }

    /// Applies several changes in order (an assistant's proposal) and returns the whole budget
    /// afterwards. Each change is its own transaction: on a failure, the ones before it stay
    /// and the error says how many were applied. The budget is read once, with the last change.
    pub async fn apply_all(&self, changes: Vec<BudgetChange>) -> Result<BudgetSnapshot, DbError> {
        self.save(None, changes).await
    }

    /// `apply_all`, reading back only what the changes can alter, patched onto `base`.
    pub async fn apply_all_to(&self, base: &BudgetSnapshot, changes: Vec<BudgetChange>) -> Result<BudgetSnapshot, DbError> {
        self.save(Some(base), changes).await
    }

    /// Applies several changes in order without reading the budget back. Used by bulk importers
    /// that do not need an intermediate `BudgetSnapshot` between batches.
    pub async fn send_all(&self, changes: Vec<BudgetChange>) -> Result<(), DbError> {
        if self.read_only {
            return Err(Rule::ReadOnly.into());
        }
        let total = changes.len();
        for (done, change) in changes.into_iter().enumerate() {
            if let Err(error) = self.send(change).await {
                return Err(match done {
                    0 => error,
                    _ => DbError::Partial { done, total, error: Box::new(error) },
                });
            }
        }
        Ok(())
    }

    /// Saves `changes` in order and reads the budget once, with the last one: whole without a
    /// `base`, else only as far as the changes reach.
    async fn save(&self, base: Option<&BudgetSnapshot>, mut changes: Vec<BudgetChange>) -> Result<BudgetSnapshot, DbError> {
        if self.read_only {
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
        let Some(last) = changes.pop() else {
            return self.load().await;
        };
        let partial = |done: usize, error: DbError| match done {
            0 => error,
            _ => DbError::Partial { done, total, error: Box::new(error) },
        };
        for (done, change) in changes.into_iter().enumerate() {
            if let Err(error) = self.send(change).await {
                return Err(partial(done, error));
            }
        }
        let read = async {
            let query = self.prepare(last).await?;
            match base {
                Some(base) if !reach.is_full() => {
                    let response = checked(reach.read(query).await?)?;
                    reach.patch(base, response)
                }
                _ => self.snapshot(checked(query.query(LOAD.as_str()).await?)?),
            }
        };
        read.await.map_err(|error| partial(total - 1, error))
    }

    /// Saves one change without reading the budget back.
    async fn send(&self, change: BudgetChange) -> Result<(), DbError> {
        checked(self.prepare(change).await?.await?)?;
        Ok(())
    }

    /// `body` inside a transaction that first checks the project still exists.
    fn transaction(&self, body: &'static str) -> Pending<'_> {
        self.connection.query("BEGIN TRANSACTION; IF !record::exists($project) { THROW 'rule:gone:project'; };").query(body).query("COMMIT TRANSACTION;").bind(("project", self.project.clone()))
    }
}
