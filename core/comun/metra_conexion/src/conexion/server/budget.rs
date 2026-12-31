//! Opening budgets pinned to a database of the session.

use std::sync::Arc;

use super::Session;
use crate::conexion::{ConnectionError, Refusal};
use crate::proyecto::{Project, get_project, update_project_named};
use metra_comun::{DbError, scoped_db::DbScope};
use metra_datos::BudgetRepository;

impl Session {
    /// Opens a budget repository in the session's active `(namespace, database)` using the
    /// shared scope guard so switching namespaces/databases elsewhere never breaks this repo.
    pub async fn budget(&self, project: &str) -> Result<BudgetRepository, DbError> {
        let scope = self.current_scope().ok_or(DbError::NoConfig)?;
        self.budget_in_tab(scope, project).await
    }

    /// Opens a budget repository pinned to an explicit `(namespace, database)` scope on the
    /// shared connection (for multi-project tabs).
    pub async fn budget_in_tab(&self, scope: DbScope, project: &str) -> Result<BudgetRepository, DbError> {
        if !self.may_see(project) {
            return Err(metra_comun::Rule::ProjectNotFound.into());
        }
        Ok(BudgetRepository::open_shared(Arc::clone(&self.shared), scope, project).await?.read_only(!self.may_edit(project)))
    }

    /// Opens and loads a budget in a single read pinned to `scope`.
    pub async fn open_and_load_budget_in_tab(&self, scope: DbScope, project: &str) -> Result<(BudgetRepository, metra_datos::BudgetSnapshot), DbError> {
        if !self.may_see(project) {
            return Err(metra_comun::Rule::ProjectNotFound.into());
        }
        let (repo, snapshot) = BudgetRepository::open_and_load_shared_lite(Arc::clone(&self.shared), scope, project).await?;
        Ok((repo.read_only(!self.may_edit(project)), snapshot))
    }

    /// Reads a project's metadata from an explicit `scope` without disturbing the Start tab's
    /// active namespace/database selection.
    pub async fn read_project_in_scope(&self, scope: &DbScope, name: &str) -> Result<Project, ConnectionError> {
        if !self.may_see(name) {
            return Err(Refusal::ProjectGone.into());
        }
        let conn = self.shared.acquire(scope).await?;
        get_project(&conn, name).await?.ok_or_else(|| Refusal::ProjectGone.into())
    }

    /// Updates a project's metadata in an explicit `scope` (for edits made inside an open tab).
    pub async fn save_project_in_scope(&mut self, scope: &DbScope, original: &str, project: Project) -> Result<(), ConnectionError> {
        self.require_writer()?;
        if let Some(edits) = &self.member_edits
            && !edits.iter().any(|name| name == original)
        {
            return Err(Refusal::ReadOnlyProject.into());
        }
        let new_name = project.name.clone();
        let conn = self.shared.acquire(scope).await?;
        if !update_project_named(&conn, original, project).await? {
            return Err(Refusal::ProjectGone.into());
        }
        drop(conn);
        if original != new_name {
            for list in [self.member_sees.as_mut(), self.member_edits.as_mut()].into_iter().flatten() {
                if let Some(slot) = list.iter_mut().find(|name| **name == original) {
                    *slot = new_name.clone();
                }
            }
        }
        Ok(())
    }
}
