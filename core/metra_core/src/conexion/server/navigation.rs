//! Moving inside a session: namespaces and databases (listing, choosing, creating) and
//! preparing a database for Metra.

use std::sync::Arc;

use super::{AuthMode, Session, access::may_write};
use crate::conexion::{ConnectionError, Notice, Refusal, crud};

impl Session {
    fn clear_database(&mut self) {
        self.database = None;
        self.projects = Arc::new(Vec::new());
        self.project_cursor = None;
        self.project_history.clear();
        self.project_search.clear();
        self.has_more_projects = false;
        self.metra_tables = None;
        self.db_version = None;
        self.saved_database.clear();
    }

    pub async fn select_namespace(&mut self, name: String) -> Result<(), ConnectionError> {
        if !self.namespaces.contains(&name) {
            return Err(Refusal::NamespaceUnavailable.into());
        }
        if self.namespace.as_ref() == Some(&name) {
            return Ok(());
        }
        let previous_namespace = self.saved_namespace.clone();
        let previous_database = self.saved_database.clone();
        self.clear_database();
        self.namespace = None;
        self.saved_namespace.clear();
        self.connection.use_ns(&name).await?;
        let mode = self.mode;
        let fixed_database = matches!(mode, AuthMode::Database | AuthMode::Record | AuthMode::Member);
        if !fixed_database {
            self.databases.clear();
            match crud::list_databases(&self.connection, &name).await {
                Ok(mut databases) => {
                    databases.sort();
                    self.databases = databases;
                    if mode == AuthMode::Token {
                        self.can_create_database = true;
                    }
                }
                Err(error) if matches!(mode, AuthMode::Token | AuthMode::Anonymous) => {
                    if previous_namespace == name && !previous_database.is_empty() {
                        self.databases.push(previous_database);
                    }
                    self.notice = Some(Notice::CannotListDatabases(Arc::new(error)));
                }
                Err(error) => return Err(error.into()),
            }
        }
        self.namespace = Some(name.clone());
        self.saved_namespace = name;
        Ok(())
    }

    pub async fn select_database(&mut self, name: String) -> Result<(), ConnectionError> {
        if self.namespace.is_none() {
            return Err(Refusal::PickNamespaceFirst.into());
        }
        if !self.databases.contains(&name) {
            return Err(Refusal::DatabaseUnavailable.into());
        }
        self.clear_database();
        self.connection.use_db(&name).await?;
        self.database = Some(name.clone());
        self.saved_database = name;
        self.refresh_projects().await?;
        // System users are checked by their roles once signed in (`remote`); these others by
        // the permissions of each database's tables.
        let mode = self.mode;
        if mode == AuthMode::Member {
            self.read_member_edits().await?;
        } else if matches!(mode, AuthMode::Record | AuthMode::Token | AuthMode::Anonymous) {
            let reads_only = may_write(&self.connection).await == Some(false);
            self.read_only = reads_only;
            self.can_initialize = mode != AuthMode::Record && !reads_only;
            if reads_only {
                self.notice = Some(Notice::RecordReadOnly);
            }
        }
        // No migrations: a database opens only with the schema it was prepared with.
        if self.metra_tables == Some(true) {
            match crate::comun::schema::signature(&self.connection).await {
                Ok(version) => self.db_version = Some(version),
                Err(found) => {
                    self.clear_database();
                    return Err(ConnectionError::OtherVersion(found));
                }
            }
        }
        Ok(())
    }

    pub async fn refresh_projects(&mut self) -> Result<(), ConnectionError> {
        if self.database.is_none() {
            return Err(Refusal::PickDatabase.into());
        }
        self.metra_tables = None;
        match self.connection.query("INFO FOR DB;").await {
            Ok(mut response) => match response.take::<Option<serde_json::Value>>(0) {
                Ok(Some(info)) => {
                    let tables = info.get("tables").and_then(|t| t.as_object()).ok_or(Refusal::SchemaUnreadable)?;
                    let found = tables.contains_key("projects");
                    self.metra_tables = Some(found);
                    if !found {
                        self.projects = Arc::new(Vec::new());
                        self.has_more_projects = false;
                        return Ok(());
                    }
                }
                Ok(None) => return Err(Refusal::NoDatabaseInfo.into()),
                Err(_) if self.remote => {}
                Err(error) => return Err(error.into()),
            },
            Err(_) if self.remote => {}
            Err(error) => return Err(error.into()),
        }
        self.load_project_page().await
    }

    pub async fn refresh_catalog(&mut self) -> Result<(), ConnectionError> {
        let namespace = self.namespace.clone();
        let database = self.database.clone();
        if self.can_create_namespace {
            let mut namespaces = crud::list_namespaces(&self.connection).await?;
            namespaces.sort();
            self.namespaces = namespaces;
        }
        if let Some(namespace) = namespace {
            self.namespace = None;
            if !self.namespaces.contains(&namespace) {
                self.clear_database();
                self.databases.clear();
                self.saved_namespace.clear();
                return Err(Refusal::PreviousNamespaceGone.into());
            }
            self.select_namespace(namespace).await?;
            if let Some(database) = database {
                if !self.databases.contains(&database) {
                    return Err(Refusal::PreviousDatabaseGone.into());
                }
                self.select_database(database).await?;
            }
        }
        Ok(())
    }

    pub async fn create_namespace(&mut self, name: String) -> Result<(), ConnectionError> {
        if !self.can_create_namespace {
            return Err(Refusal::CannotManageNamespaces.into());
        }
        let name = resource_name(&name)?;
        if self.namespaces.contains(&name) {
            return Err(Refusal::NamespaceExists.into());
        }
        self.connection.query(format!("DEFINE NAMESPACE `{name}`;")).await?.check()?;
        self.namespaces.push(name.clone());
        self.namespaces.sort();
        self.select_namespace(name).await
    }

    pub async fn create_database(&mut self, name: String) -> Result<(), ConnectionError> {
        if !self.can_create_database {
            return Err(Refusal::CannotCreateDatabases.into());
        }
        let namespace = self.namespace.as_ref().ok_or(Refusal::PickNamespaceFirst)?.clone();
        let name = resource_name(&name)?;
        if self.databases.contains(&name) {
            return Err(Refusal::DatabaseExists.into());
        }
        self.connection.use_ns(&namespace).await?;
        self.connection.query(format!("DEFINE DATABASE `{name}`;")).await?.check()?;
        self.databases.push(name.clone());
        self.databases.sort();
        self.select_database(name).await?;
        self.initialize().await.map_err(|error| ConnectionError::CreatedNotPrepared(Box::new(error)))
    }

    /// Removes the namespace `name` with all its databases (SurrealDB: no way back). The one in
    /// use leaves the session on no namespace.
    pub async fn remove_namespace(&mut self, name: &str) -> Result<(), ConnectionError> {
        if !self.can_create_namespace {
            return Err(Refusal::CannotManageNamespaces.into());
        }
        let at = self.namespaces.iter().position(|known| known == name).ok_or(Refusal::NamespaceUnavailable)?;
        self.connection.query(format!("REMOVE NAMESPACE {};", quoted(name))).await?.check()?;
        self.namespaces.remove(at);
        if self.namespace.as_deref() == Some(name) {
            self.clear_database();
            self.namespace = None;
            self.saved_namespace.clear();
            self.databases.clear();
        }
        Ok(())
    }

    /// Removes the database `name` of the namespace in use, with all its projects. The one in
    /// use leaves the session on no database.
    pub async fn remove_database(&mut self, name: &str) -> Result<(), ConnectionError> {
        if !self.can_create_database {
            return Err(Refusal::CannotCreateDatabases.into());
        }
        let namespace = self.namespace.clone().ok_or(Refusal::PickNamespaceFirst)?;
        let at = self.databases.iter().position(|known| known == name).ok_or(Refusal::DatabaseUnavailable)?;
        self.connection.use_ns(&namespace).await?;
        self.connection.query(format!("REMOVE DATABASE {};", quoted(name))).await?.check()?;
        self.databases.remove(at);
        if self.database.as_deref() == Some(name) {
            self.clear_database();
        }
        Ok(())
    }

    pub async fn initialize(&mut self) -> Result<(), ConnectionError> {
        self.require_writer()?;
        if self.database.is_none() || !self.can_initialize {
            return Err(Refusal::NeedsSchemaRights.into());
        }
        crate::comun::schema::initialize(&self.connection).await?;
        self.db_version = Some(crate::comun::schema::VERSION.into());
        self.refresh_member_permissions().await?;
        self.refresh_projects().await
    }
}

/// A name the server listed, as an identifier: between backticks, its own escaped.
fn quoted(name: &str) -> String {
    format!("`{}`", name.replace('\\', "\\\\").replace('`', "\\`"))
}

fn resource_name(name: &str) -> Result<String, Refusal> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 64 || !name.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '-') {
        return Err(Refusal::ResourceName);
    }
    Ok(name.into())
}
