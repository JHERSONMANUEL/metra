use std::sync::Arc;

use super::Session;
use crate::conexion::{ConnectionError, Refusal};
use crate::proyecto::{Project, create_project, delete_project, delete_projects_batch, duplicate_project, get_project, list_projects_page_for, update_project_named};

impl Session {
    /// The names of the projects this session sees, in order: what an export may offer.
    pub async fn project_list(&self) -> Result<Vec<String>, ConnectionError> {
        self.require_project_database()?;
        let conn = self.scoped().await?;
        let names = match &self.member_sees {
            Some(sees) => conn
                .sql("SELECT reference_name FROM projects WHERE reference_name IN (SELECT value FROM json_each(:sees)) ORDER BY reference_name")
                .bind_json("sees", sees)
                .all()
                .await?,
            None => conn.sql("SELECT reference_name FROM projects ORDER BY reference_name").all().await?,
        };
        Ok(names)
    }

    pub(super) fn set_project_page(&mut self, (projects, more, total): (Vec<Project>, bool, usize)) {
        self.projects = Arc::new(projects);
        self.total_projects = total;
        self.has_more_projects = more;
    }

    pub(super) async fn load_project_page(&mut self) -> Result<(), ConnectionError> {
        let page = {
            let conn = self.scoped().await?;
            list_projects_page_for(&conn, self.project_cursor.as_deref(), &self.project_search, self.member_sees.as_deref()).await?
        };
        self.set_project_page(page);
        Ok(())
    }

    pub async fn search_projects(&mut self, query: String) -> Result<(), ConnectionError> {
        self.project_search = query;
        self.project_cursor = None;
        self.project_history.clear();
        self.load_project_page().await
    }

    pub async fn next_projects(&mut self) -> Result<(), ConnectionError> {
        if !self.has_more_projects {
            return Ok(());
        }
        let Some(last) = self.projects.last() else {
            return Ok(());
        };
        let previous = self.project_cursor.replace(last.name.clone());
        if let Err(error) = self.load_project_page().await {
            self.project_cursor = previous;
            return Err(error);
        }
        self.project_history.push(previous);
        Ok(())
    }

    pub async fn previous_projects(&mut self) -> Result<(), ConnectionError> {
        let Some(previous) = self.project_history.pop() else {
            return Ok(());
        };
        let current = std::mem::replace(&mut self.project_cursor, previous.clone());
        if let Err(error) = self.load_project_page().await {
            self.project_cursor = current;
            self.project_history.push(previous);
            return Err(error);
        }
        Ok(())
    }

    pub async fn save_project(&mut self, original: Option<String>, project: Project) -> Result<(), ConnectionError> {
        self.require_project_database()?;
        self.require_writer()?;
        // A project user works inside the projects given to it.
        match (&original, &self.member_edits) {
            (None, Some(_)) => return Err(Refusal::MemberCannotCreate.into()),
            (Some(name), Some(_)) if !self.may_edit(name) => return Err(Refusal::ReadOnlyProject.into()),
            _ => {}
        }
        let conn = self.scoped().await?;
        if let Some(original) = original {
            let new_name = project.name.clone();
            if !update_project_named(&conn, &original, project).await? {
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
        } else {
            create_project(&conn, project).await?;
        }
        Ok(())
    }

    pub async fn read_project(&self, name: &str) -> Result<Project, ConnectionError> {
        self.require_project_database()?;
        if !self.may_see(name) {
            return Err(Refusal::ProjectGone.into());
        }
        let conn = self.scoped().await?;
        get_project(&conn, name).await?.ok_or_else(|| Refusal::ProjectGone.into())
    }

    pub async fn rename_project(&mut self, original: &str, new_name: String) -> Result<(), ConnectionError> {
        let mut project = self.read_project(original).await?;
        project.name = new_name;
        self.save_project(Some(original.to_owned()), project).await
    }

    pub async fn remove_project(&mut self, name: &str) -> Result<(), ConnectionError> {
        self.require_project_database()?;
        self.require_writer()?;
        if self.member_edits.is_some() {
            return Err(Refusal::MemberCannotDelete.into());
        }
        let conn = self.scoped().await?;
        if !delete_project(&conn, name).await? {
            return Err(Refusal::ProjectGone.into());
        }
        Ok(())
    }

    /// Deletes every project listed in `names` in a single atomic transaction, returning how many existed and were removed.
    pub async fn remove_projects(&mut self, names: &[String]) -> Result<usize, ConnectionError> {
        self.require_project_database()?;
        self.require_writer()?;
        if self.member_edits.is_some() {
            return Err(Refusal::MemberCannotDelete.into());
        }
        let conn = self.scoped().await?;
        let deleted = delete_projects_batch(&conn, names).await?;
        Ok(deleted.len())
    }

    /// Deletes all projects matching `search` (or all projects when `search` is blank) except those in `keep`.
    pub async fn remove_projects_except(&mut self, keep: &[String], search: &str) -> Result<Vec<String>, ConnectionError> {
        self.require_project_database()?;
        self.require_writer()?;
        if self.member_edits.is_some() {
            return Err(Refusal::MemberCannotDelete.into());
        }
        let all = self.project_list_matching(search).await?;
        let to_delete: Vec<String> = all.into_iter().filter(|name| !keep.iter().any(|k| k == name)).collect();
        let conn = self.scoped().await?;
        Ok(delete_projects_batch(&conn, &to_delete).await?)
    }

    async fn project_list_matching(&self, search: &str) -> Result<Vec<String>, ConnectionError> {
        let search = metra_comun::texto::fold(search);
        let conn = self.scoped().await?;
        let names = match (&self.member_sees, search.is_empty()) {
            (Some(sees), true) => conn
                .sql("SELECT reference_name FROM projects WHERE reference_name IN (SELECT value FROM json_each(:sees)) ORDER BY reference_name")
                .bind_json("sees", sees)
                .all()
                .await?,
            (Some(sees), false) => conn
                .sql(
                    "SELECT reference_name FROM projects WHERE reference_name IN (SELECT value FROM json_each(:sees)) \
                     AND instr(folded, :search) > 0 \
                     ORDER BY reference_name",
                )
                .bind_json("sees", sees)
                .bind("search", &search)
                .all()
                .await?,
            (None, true) => conn.sql("SELECT reference_name FROM projects ORDER BY reference_name").all().await?,
            (None, false) => conn
                .sql(
                    "SELECT reference_name FROM projects \
                     WHERE instr(folded, :search) > 0 \
                     ORDER BY reference_name",
                )
                .bind("search", &search)
                .all()
                .await?,
        };
        Ok(names)
    }

    pub async fn duplicate_project(&mut self, source: &str, new_name: &str) -> Result<(), ConnectionError> {
        self.require_project_database()?;
        self.require_writer()?;
        if self.member_edits.is_some() {
            return Err(Refusal::MemberCannotCreate.into());
        }
        let conn = self.scoped().await?;
        if !duplicate_project(&conn, source, new_name).await? {
            return Err(Refusal::ProjectGone.into());
        }
        Ok(())
    }

    pub fn require_project_database(&self) -> Result<(), Refusal> {
        if !self.has_metra_tables() {
            return Err(Refusal::DatabaseNotPrepared);
        }
        Ok(())
    }
}
