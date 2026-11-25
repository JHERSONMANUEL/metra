use std::sync::Arc;

use super::Session;
use crate::conexion::{ConnectionError, Refusal};
use crate::menu_proyecto::{
    CatalogChange, CatalogEntry, CatalogList, Project, Usage, change_catalog, clean_catalogs, create_project, delete_project, get_project, list_catalog, list_projects_page, similar_catalog,
    update_project_named,
};

impl Session {
    /// A page of one of the database's catalogs, for what is typed: the rows `usage` keeps.
    pub async fn catalog(&self, list: CatalogList, typed: &str, usage: Usage) -> Result<(Vec<CatalogEntry>, bool), ConnectionError> {
        Ok(list_catalog(&self.connection, list, typed, usage).await?)
    }

    /// Entries of a catalog (inputs, partidas, units) that look written twice, in groups.
    pub async fn similar_catalog(&self, list: CatalogList) -> Result<Vec<Vec<CatalogEntry>>, ConnectionError> {
        Ok(similar_catalog(&self.connection, list).await?)
    }

    /// The user may change the catalogs: they reach every project, so a project user, who edits
    /// only some, may not.
    pub fn may_edit_catalogs(&self) -> bool {
        self.may_manage_projects()
    }

    /// Changes a catalog for every project; returns how many rows a delete took.
    pub async fn change_catalog(&self, change: CatalogChange) -> Result<usize, ConnectionError> {
        self.require_project_database()?;
        self.require_writer()?;
        if self.member_edits.is_some() {
            return Err(Refusal::MemberCannotEditCatalogs.into());
        }
        Ok(change_catalog(&self.connection, change).await?)
    }

    /// Removes every unused row of every catalog, for every project; returns how many left.
    pub async fn clean_catalogs(&self) -> Result<usize, ConnectionError> {
        self.require_project_database()?;
        self.require_writer()?;
        if self.member_edits.is_some() {
            return Err(Refusal::MemberCannotEditCatalogs.into());
        }
        Ok(clean_catalogs(&self.connection).await?)
    }

    pub(super) async fn load_project_page(&mut self) -> Result<(), ConnectionError> {
        let (projects, more) = list_projects_page(&self.connection, self.project_cursor.as_deref(), &self.project_search).await?;
        self.projects = Arc::new(projects);
        self.has_more_projects = more;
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
        if let Some(original) = original {
            if !update_project_named(&self.connection, &original, project).await? {
                return Err(Refusal::ProjectGone.into());
            }
        } else {
            create_project(&self.connection, project).await?;
        }
        Ok(())
    }

    pub async fn read_project(&self, name: &str) -> Result<Project, ConnectionError> {
        self.require_project_database()?;
        get_project(&self.connection, name).await?.ok_or_else(|| Refusal::ProjectGone.into())
    }

    pub async fn remove_project(&mut self, name: &str) -> Result<(), ConnectionError> {
        self.require_project_database()?;
        self.require_writer()?;
        if self.member_edits.is_some() {
            return Err(Refusal::MemberCannotDelete.into());
        }
        if !delete_project(&self.connection, name).await? {
            return Err(Refusal::ProjectGone.into());
        }
        Ok(())
    }

    pub(crate) fn require_project_database(&self) -> Result<(), Refusal> {
        if !self.has_bix_tables() {
            return Err(Refusal::DatabaseNotPrepared);
        }
        Ok(())
    }
}
