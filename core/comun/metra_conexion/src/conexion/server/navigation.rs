//! Moving inside a session: namespaces (folders locally, Turso Groups in Cloud) and databases
//! (`.db` files locally, Turso Databases in Cloud), branching, and preparing a database for Metra.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use super::Session;
use crate::conexion::{
    ConnectionError, Notice, Refusal, crud,
    inspect::{SqliteOrigin, inspect_sqlite},
    turso_cloud::TursoCloudClient,
};
use metra_comun::scoped_db::{DbScope, Remote};

impl Session {
    /// Returns a cached Group JWT token (or mints and caches one, falling back to a per-database
    /// token if the Group endpoint is restricted) so opening multiple DBs in a Group uses 1 RT.
    async fn cloud_token_for(&mut self, cloud: &TursoCloudClient, group: &str, db_name: &str) -> Result<String, ConnectionError> {
        if let Some(cached) = self.cloud_group_tokens.get(group) {
            return Ok(cached.clone());
        }
        match cloud.create_group_token(group, false, None).await {
            Ok(token) => {
                self.cloud_group_tokens.insert(group.to_owned(), token.clone());
                Ok(token)
            }
            Err(_) => cloud.create_database_token(db_name, false, None).await,
        }
    }

    fn clear_database(&mut self) {
        self.database = None;
        self.projects = Arc::new(Vec::new());
        self.total_projects = 0;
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
        self.clear_database();
        self.namespace = None;
        self.saved_namespace.clear();
        self.cloud_databases.clear();

        if let Some(cloud) = self.cloud.clone() {
            let org = cloud.org().to_owned();
            match cloud.list_databases(Some(&name)).await {
                Ok(list) => {
                    let mut databases = Vec::with_capacity(list.len());
                    for db in list {
                        self.cloud_databases.insert(db.name.clone(), db.remote_url(&org));
                        databases.push(db.name);
                    }
                    databases.sort();
                    self.databases = databases;
                }
                Err(error) => {
                    let cached = crud::list_databases(self.shared_scope(), &name).unwrap_or_default();
                    if cached.is_empty() {
                        return Err(error);
                    }
                    tracing::warn!("turso cloud unreachable listing databases, using local cache: {error}");
                    self.shared.mark_offline(error.to_string());
                    self.notice = Some(Notice::Offline);
                    self.databases = cached;
                }
            }
        } else if self.remote {
            self.databases = vec![self.saved_database_or_url_database()];
        } else {
            let mut databases = crud::list_databases(self.shared_scope(), &name)?;
            databases.sort();
            self.databases = databases;
        }
        self.namespace = Some(name.clone());
        self.saved_namespace = name;
        self.refresh_local_fs_cache();
        Ok(())
    }

    /// A single-DB remote session has one database: the one its URL names.
    fn saved_database_or_url_database(&self) -> String {
        self.databases.first().cloned().unwrap_or_default()
    }

    pub async fn select_database(&mut self, name: String) -> Result<(), ConnectionError> {
        if self.namespace.is_none() {
            return Err(Refusal::PickNamespaceFirst.into());
        }
        if !self.databases.contains(&name) {
            return Err(Refusal::DatabaseUnavailable.into());
        }
        self.clear_database();
        let namespace = self.namespace.as_deref().unwrap_or_default().to_owned();
        let scope = DbScope::new(&namespace, &name);

        if let Some(cloud) = self.cloud.clone()
            && self.shared.remote_for(&scope).is_none()
        {
            let url = self.cloud_databases.get(&name).cloned().unwrap_or_else(|| format!("https://{name}-{}.turso.io", cloud.org()));
            match self.cloud_token_for(&cloud, &namespace, &name).await {
                Ok(token) => {
                    self.shared.register_remote(scope.clone(), Remote { url, token: Some(token) });
                }
                Err(error) => {
                    if self.shared.database_exists(&scope) {
                        tracing::warn!("turso cloud unreachable minting token, opening cached replica offline: {error}");
                        self.shared.mark_offline(error.to_string());
                        self.notice = Some(Notice::Offline);
                    } else {
                        return Err(error);
                    }
                }
            }
        }

        if self.remote {
            self.shared.create_namespace(&namespace)?;
            let had_replica = self.shared.database_exists(&scope) && self.shared.database_size(&scope).is_some_and(|s| s > 0);
            if let Err(error) = self.shared.pull(&scope).await {
                if had_replica {
                    tracing::warn!("turso cloud unreachable on pull, opening cached replica offline: {error}");
                    self.shared.mark_offline(error.to_string());
                    self.notice = Some(Notice::Offline);
                } else {
                    return Err(error.into());
                }
            }
        }
        self.database = Some(name.clone());
        self.saved_database = name;
        let (found, sig, page) = {
            let conn = self.shared.acquire(&scope).await?;
            let found = conn.has_table("projects").await?;
            if found {
                match metra_comun::schema::signature_checked(&conn, self.read_only).await {
                    Ok(version) => {
                        let page = crate::proyecto::list_projects_page_for(&conn, self.project_cursor.as_deref(), &self.project_search, self.member_sees.as_deref()).await?;
                        (true, Some(Ok(version)), Some(page))
                    }
                    Err(other) => (true, Some(Err(other)), None),
                }
            } else {
                (false, None, None)
            }
        };
        self.metra_tables = Some(found);
        match (sig, page) {
            (Some(Ok(version)), Some(page)) => {
                self.db_version = Some(version);
                self.set_project_page(page);
            }
            (Some(Err(other)), _) => {
                self.clear_database();
                return Err(ConnectionError::OtherVersion(other));
            }
            _ => {
                self.set_project_page((Vec::new(), false, 0));
            }
        }
        self.refresh_local_fs_cache();
        Ok(())
    }

    pub async fn refresh_projects(&mut self) -> Result<(), ConnectionError> {
        if self.database.is_none() {
            return Err(Refusal::PickDatabase.into());
        }
        self.metra_tables = None;
        let found = {
            let conn = self.scoped().await?;
            conn.has_table("projects").await?
        };
        self.metra_tables = Some(found);
        if !found {
            self.projects = Arc::new(Vec::new());
            self.has_more_projects = false;
            return Ok(());
        }
        self.load_project_page().await
    }

    pub async fn refresh_catalog(&mut self) -> Result<(), ConnectionError> {
        let namespace = self.namespace.clone();
        let database = self.database.clone();
        if let Some(cloud) = self.cloud.clone() {
            match cloud.list_groups().await {
                Ok(groups) => {
                    if let Some(primary) = groups.iter().find(|g| !g.primary.is_empty()).map(|g| g.primary.clone()) {
                        self.cloud_default_location = primary;
                    }
                    let mut names: Vec<String> = groups.into_iter().map(|g| g.name).collect();
                    names.sort();
                    self.namespaces = names;
                }
                Err(error) => {
                    self.shared.mark_offline(error.to_string());
                    self.notice = Some(Notice::Offline);
                }
            }
        } else if !self.remote {
            let mut namespaces = crud::list_namespaces(self.shared_scope())?;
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
        self.refresh_local_fs_cache();
        Ok(())
    }

    pub async fn create_namespace(&mut self, name: String) -> Result<(), ConnectionError> {
        self.require_writer()?;
        if !self.can_create_namespace {
            return Err(Refusal::CannotManageNamespaces.into());
        }
        let name = resource_name(&name)?;
        if let Some(cloud) = self.cloud.clone() {
            let cloud_name = cloud_resource_name(&name);
            if self.namespaces.contains(&cloud_name) {
                return Err(Refusal::NamespaceExists.into());
            }
            cloud.create_group(&cloud_name, &self.cloud_default_location).await?;
            self.shared.create_namespace(&cloud_name)?;
            self.namespaces.push(cloud_name.clone());
            self.namespaces.sort();
            self.clear_database();
            self.databases.clear();
            self.cloud_databases.clear();
            self.namespace = Some(cloud_name.clone());
            self.saved_namespace = cloud_name;
            return Ok(());
        }
        if self.namespaces.contains(&name) {
            return Err(Refusal::NamespaceExists.into());
        }
        self.shared.create_namespace(&name)?;
        self.namespaces.push(name.clone());
        self.namespaces.sort();
        self.clear_database();
        self.databases.clear();
        self.namespace = Some(name.clone());
        self.saved_namespace = name;
        self.refresh_local_fs_cache();
        Ok(())
    }

    pub async fn create_database(&mut self, name: String) -> Result<(), ConnectionError> {
        self.require_writer()?;
        if !self.can_create_database {
            return Err(Refusal::CannotCreateDatabases.into());
        }
        let namespace = self.namespace.as_ref().ok_or(Refusal::PickNamespaceFirst)?.clone();
        let raw_name = resource_name(&name)?;
        let name = if self.cloud.is_some() { cloud_resource_name(&raw_name) } else { raw_name };
        if self.databases.contains(&name) {
            return Err(Refusal::DatabaseExists.into());
        }
        let scope = DbScope::new(&namespace, &name);

        if let Some(cloud) = self.cloud.clone() {
            let created = cloud.create_database(&name, &namespace).await?;
            let url = created.remote_url(cloud.org());
            let token = self.cloud_token_for(&cloud, &namespace, &name).await?;
            self.cloud_databases.insert(name.clone(), url.clone());
            self.shared.create_namespace(&namespace)?;
            self.shared.register_remote(scope.clone(), Remote { url, token: Some(token) });
        }

        let prepare = async {
            self.require_writer()?;
            if !self.can_initialize {
                return Err(Refusal::NeedsSchemaRights.into());
            }
            let conn = self.shared.acquire(&scope).await?;
            metra_comun::schema::initialize_fresh(&conn).await?;
            drop(conn);
            if self.remote {
                self.shared.push(&scope).await?;
            }
            Ok::<(), ConnectionError>(())
        }
        .await;
        prepare.map_err(|error| ConnectionError::CreatedNotPrepared(Box::new(error)))?;
        self.databases.push(name.clone());
        self.databases.sort();
        self.database = Some(name.clone());
        self.saved_database = name;
        self.metra_tables = Some(true);
        self.db_version = Some(metra_comun::schema::VERSION.into());
        self.refresh_projects().await?;
        self.refresh_local_fs_cache();
        Ok(())
    }

    /// Creates an instant Turso Cloud branch (clone) of `source` database as `new_name` in the
    /// active Group. Available in `AuthMode::Cloud`.
    pub async fn branch_database(&mut self, source: &str, new_name: String) -> Result<(), ConnectionError> {
        self.require_writer()?;
        let Some(cloud) = self.cloud.clone() else {
            return Err(Refusal::CannotCreateDatabases.into());
        };
        let namespace = self.namespace.as_ref().ok_or(Refusal::PickNamespaceFirst)?.clone();
        let name = cloud_resource_name(&resource_name(&new_name)?);
        if self.databases.contains(&name) {
            return Err(Refusal::DatabaseExists.into());
        }
        let created = cloud.branch_database(source, &name, &namespace).await?;
        let url = created.remote_url(cloud.org());
        self.cloud_databases.insert(name.clone(), url);
        self.databases.push(name.clone());
        self.databases.sort();
        self.select_database(name).await
    }

    /// Creates a copy (locally) or an instant branch (in Turso Cloud) of `source` database.
    pub async fn duplicate_database(&mut self, source: &str, new_name: String) -> Result<(), ConnectionError> {
        if self.cloud.is_some() {
            return self.branch_database(source, new_name).await;
        }
        self.require_writer()?;
        if self.remote || !self.can_create_database {
            return Err(Refusal::CannotCreateDatabases.into());
        }
        let namespace = self.namespace.clone().ok_or(Refusal::PickNamespaceFirst)?;
        let new_name = resource_name(&new_name)?;
        if !self.databases.iter().any(|known| known == source) {
            return Err(Refusal::DatabaseUnavailable.into());
        }
        if self.databases.contains(&new_name) {
            return Err(Refusal::DatabaseExists.into());
        }
        self.shared.duplicate_database(&DbScope::new(&namespace, source), &new_name).await?;
        self.databases.push(new_name);
        self.databases.sort();
        self.refresh_local_fs_cache();
        Ok(())
    }

    /// Renames a local namespace folder `old` -> `new_name`.
    pub async fn rename_namespace(&mut self, old: &str, new_name: String) -> Result<(), ConnectionError> {
        self.require_writer()?;
        if self.remote || !self.can_create_namespace {
            return Err(Refusal::CannotManageNamespaces.into());
        }
        let new_name = resource_name(&new_name)?;
        if old == new_name {
            return Ok(());
        }
        let at = self.namespaces.iter().position(|known| known == old).ok_or(Refusal::NamespaceUnavailable)?;
        if self.namespaces.contains(&new_name) {
            return Err(Refusal::NamespaceExists.into());
        }
        self.shared.rename_namespace(old, &new_name).await?;
        self.namespaces[at] = new_name.clone();
        self.namespaces.sort();
        if self.namespace.as_deref() == Some(old) {
            self.namespace = Some(new_name.clone());
            self.saved_namespace = new_name;
        }
        self.refresh_local_fs_cache();
        Ok(())
    }

    /// Renames a local database `.db` file `old` -> `new_name` in the active namespace.
    pub async fn rename_database(&mut self, old: &str, new_name: String) -> Result<(), ConnectionError> {
        self.require_writer()?;
        if self.remote || !self.can_create_database {
            return Err(Refusal::CannotCreateDatabases.into());
        }
        let namespace = self.namespace.clone().ok_or(Refusal::PickNamespaceFirst)?;
        let new_name = resource_name(&new_name)?;
        if old == new_name {
            return Ok(());
        }
        let at = self.databases.iter().position(|known| known == old).ok_or(Refusal::DatabaseUnavailable)?;
        if self.databases.contains(&new_name) {
            return Err(Refusal::DatabaseExists.into());
        }
        self.shared.rename_database(&namespace, old, &new_name).await?;
        self.databases[at] = new_name.clone();
        self.databases.sort();
        if self.database.as_deref() == Some(old) {
            self.database = Some(new_name.clone());
            self.saved_database = new_name;
        }
        self.refresh_local_fs_cache();
        Ok(())
    }

    /// Removes the namespace `name` with all its databases. The one in use leaves the session on
    /// no namespace.
    pub async fn remove_namespace(&mut self, name: &str) -> Result<(), ConnectionError> {
        if !self.can_create_namespace {
            return Err(Refusal::CannotManageNamespaces.into());
        }
        let at = self.namespaces.iter().position(|known| known == name).ok_or(Refusal::NamespaceUnavailable)?;
        if let Some(cloud) = self.cloud.clone() {
            cloud.delete_group(name).await?;
        }
        self.shared.remove_namespace(name).await?;
        self.cloud_group_tokens.remove(name);
        self.namespaces.remove(at);
        if self.namespace.as_deref() == Some(name) {
            self.clear_database();
            self.namespace = None;
            self.saved_namespace.clear();
            self.databases.clear();
            self.cloud_databases.clear();
        }
        self.refresh_local_fs_cache();
        Ok(())
    }

    /// Removes every namespace named in `names`, returning how many were deleted.
    pub async fn remove_namespaces(&mut self, names: &[String]) -> Result<usize, ConnectionError> {
        let mut deleted = 0;
        for name in names {
            if self.namespaces.iter().any(|known| known == name) {
                self.remove_namespace(name).await?;
                deleted += 1;
            }
        }
        Ok(deleted)
    }

    /// Removes the database `name` of the namespace in use, with all its projects. The one in
    /// use leaves the session on no database.
    pub async fn remove_database(&mut self, name: &str) -> Result<(), ConnectionError> {
        if !self.can_create_database {
            return Err(Refusal::CannotCreateDatabases.into());
        }
        let namespace = self.namespace.clone().ok_or(Refusal::PickNamespaceFirst)?;
        let at = self.databases.iter().position(|known| known == name).ok_or(Refusal::DatabaseUnavailable)?;
        if let Some(cloud) = self.cloud.clone() {
            cloud.delete_database(name).await?;
        }
        self.shared.remove_database(&DbScope::new(&namespace, name)).await?;
        self.cloud_databases.remove(name);
        self.databases.remove(at);
        if self.database.as_deref() == Some(name) {
            self.clear_database();
        }
        self.refresh_local_fs_cache();
        Ok(())
    }

    /// Removes every database named in `names` from the active namespace, returning how many were deleted.
    pub async fn remove_databases(&mut self, names: &[String]) -> Result<usize, ConnectionError> {
        let mut deleted = 0;
        for name in names {
            if self.databases.iter().any(|known| known == name) {
                self.remove_database(name).await?;
                deleted += 1;
            }
        }
        Ok(deleted)
    }

    pub async fn initialize(&mut self) -> Result<(), ConnectionError> {
        self.require_writer()?;
        if self.database.is_none() || !self.can_initialize {
            return Err(Refusal::NeedsSchemaRights.into());
        }
        {
            let conn = self.scoped().await?;
            metra_comun::schema::initialize(&conn).await?;
        }
        if self.remote {
            self.sync().await?;
        }
        self.db_version = Some(metra_comun::schema::VERSION.into());
        self.refresh_projects().await
    }

    /// Populates cached group stats and active-group `.db` file sizes off the UI thread.
    /// For remote sessions, reports the size of any local offline-first replica `.db` already on disk.
    pub(crate) fn refresh_local_fs_cache(&mut self) {
        self.local_ns_stats.clear();
        self.local_db_sizes.clear();
        for ns in &self.namespaces {
            let dbs = if self.remote && self.namespace.as_deref() == Some(ns.as_str()) {
                self.databases.clone()
            } else {
                crud::list_databases(&self.shared, ns).unwrap_or_default()
            };
            let mut total_bytes = 0u64;
            let active = self.namespace.as_deref() == Some(ns.as_str());
            for db in &dbs {
                if let Some(size) = self.shared.database_size(&DbScope::new(ns, db)) {
                    total_bytes += size;
                    if active {
                        self.local_db_sizes.insert(db.clone(), size);
                    }
                }
            }
            self.local_ns_stats.insert(ns.clone(), (dbs.len(), total_bytes));
        }
    }

    /// Cached size in bytes of database `name` in the active namespace (O(1), zero `std::fs` in UI render).
    pub fn database_size(&self, name: &str) -> Option<u64> {
        self.local_db_sizes.get(name).copied()
    }

    /// Cached database count and total `.db` bytes for `namespace` (O(1), zero `std::fs` in UI render).
    pub fn namespace_stats(&self, name: &str) -> (usize, u64) {
        self.local_ns_stats.get(name).copied().unwrap_or_else(|| {
            if self.namespace.as_deref() == Some(name) {
                (self.databases.len(), 0)
            } else {
                (0, 0)
            }
        })
    }

    /// Exports a self-contained `.db` copy of database `name` in the active namespace to `dest`.
    pub async fn export_database_copy(&mut self, name: &str, dest: &Path) -> Result<(), ConnectionError> {
        self.export_database_file(name, dest, false).await
    }

    /// Exports database `name` in the active namespace to `dest`, optionally moving it out of
    /// local storage (`move_file = true`). For Turso Cloud organizations, ensures the latest
    /// replica is registered and pulled before exporting so unopened databases export cleanly.
    pub async fn export_database_file(&mut self, name: &str, dest: &Path, move_file: bool) -> Result<(), ConnectionError> {
        let namespace = self.namespace.clone().ok_or(Refusal::PickNamespaceFirst)?;
        if !self.databases.iter().any(|known| known == name) {
            return Err(Refusal::DatabaseUnavailable.into());
        }
        let scope = DbScope::new(&namespace, name);
        if let Some(cloud) = self.cloud.clone() {
            self.shared.create_namespace(&namespace)?;
            if self.shared.remote_for(&scope).is_none() {
                let url = if let Some(known) = self.cloud_databases.get(name) {
                    known.clone()
                } else {
                    let list = cloud.list_databases(Some(&namespace)).await?;
                    let org = cloud.org().to_owned();
                    for db in &list {
                        self.cloud_databases.insert(db.name.clone(), db.remote_url(&org));
                    }
                    self.cloud_databases.get(name).cloned().ok_or(Refusal::DatabaseUnavailable)?
                };
                let token = self.cloud_token_for(&cloud, &namespace, name).await?;
                self.shared.register_remote(scope.clone(), Remote { url, token: Some(token) });
            }
            let _ = self.shared.pull(&scope).await;
        }
        self.shared.export_database_file(&scope, dest, move_file && !self.remote).await?;
        Ok(())
    }

    /// Exports an entire `namespace` as `<dest_parent>/<namespace>/<db>.db`, optionally moving it
    /// physically when on a local space (`move_files = true`).
    pub async fn export_namespace_to_dir(&mut self, namespace: &str, dest_parent: &Path, move_files: bool) -> Result<usize, ConnectionError> {
        if !self.namespaces.iter().any(|known| known == namespace) {
            return Err(Refusal::NamespaceUnavailable.into());
        }
        let dbs = if let Some(cloud) = self.cloud.clone() {
            let org = cloud.org().to_owned();
            let list = cloud.list_databases(Some(namespace)).await?;
            self.shared.create_namespace(namespace)?;
            let mut names = Vec::with_capacity(list.len());
            for db in list {
                let scope = DbScope::new(namespace, &db.name);
                if self.shared.remote_for(&scope).is_none() {
                    let url = db.remote_url(&org);
                    let token = self.cloud_token_for(&cloud, namespace, &db.name).await?;
                    self.shared.register_remote(scope.clone(), Remote { url, token: Some(token) });
                }
                let _ = self.shared.pull(&scope).await;
                names.push(db.name);
            }
            names
        } else if self.remote {
            if self.namespace.as_deref() == Some(namespace) {
                self.databases.clone()
            } else {
                Vec::new()
            }
        } else {
            crud::list_databases(&self.shared, namespace)?
        };

        let target_dir = dest_parent.join(namespace);
        std::fs::create_dir_all(&target_dir)?;
        let mut count = 0usize;
        for db in &dbs {
            let dest = target_dir.join(format!("{db}.db"));
            self.shared.export_database_copy(&DbScope::new(namespace, db), &dest).await?;
            count += 1;
        }
        if move_files && !self.remote {
            self.remove_namespace(namespace).await?;
        }
        Ok(count)
    }

    /// Imports a local group folder (`source_dir` containing Metra `.db`/`.sqlite` files) as a new
    /// namespace `target_name`, moving or copying its physical `.db` files directly.
    pub async fn import_local_namespace_from_dir(
        &mut self,
        source_dir: &Path,
        target_name: String,
        db_files: &[(String, PathBuf)],
        move_files: bool,
    ) -> Result<(String, usize), ConnectionError> {
        self.require_writer()?;
        if self.remote || !self.can_create_namespace {
            return Err(Refusal::CannotManageNamespaces.into());
        }
        let target_name = resource_name(&target_name)?;
        if self.namespaces.contains(&target_name) {
            return Err(Refusal::NamespaceExists.into());
        }
        self.create_namespace(target_name.clone()).await?;
        let mut count = 0usize;
        for (db_slug, path) in db_files {
            let db_name = resource_name(db_slug)?;
            self.shared
                .import_local_database_file(&DbScope::new(&target_name, &db_name), path, move_files)
                .await?;
            self.databases.push(db_name);
            count += 1;
        }
        self.databases.sort();
        if move_files {
            let _ = std::fs::remove_dir(source_dir);
        }
        if let Some(first_db) = self.databases.first().cloned() {
            self.select_database(first_db).await?;
        } else {
            self.refresh_local_fs_cache();
        }
        Ok((target_name, count))
    }

    /// Imports an external Metra `.db` file physically (move or copy) into the active namespace of
    /// a local space, validates its schema, and selects it.
    pub async fn import_local_metra_database(&mut self, source: &Path, name: String, move_file: bool) -> Result<String, ConnectionError> {
        self.require_writer()?;
        if self.remote || !self.can_create_database {
            return Err(Refusal::CannotCreateDatabases.into());
        }
        let namespace = self.namespace.as_ref().ok_or(Refusal::PickNamespaceFirst)?.clone();
        let name = resource_name(&name)?;
        if self.databases.contains(&name) {
            return Err(Refusal::DatabaseExists.into());
        }
        match inspect_sqlite(source).await? {
            SqliteOrigin::Metra { compatible: true, .. } => {}
            SqliteOrigin::Metra { compatible: false, version, .. } => {
                return Err(ConnectionError::OtherVersion(version));
            }
            _ => return Err(Refusal::NotMetraDatabase.into()),
        }
        self.shared.import_local_database_file(&DbScope::new(&namespace, &name), source, move_file).await?;
        self.databases.push(name.clone());
        self.databases.sort();
        self.select_database(name.clone()).await?;
        Ok(name)
    }
}

fn resource_name(name: &str) -> Result<String, Refusal> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 64 || !name.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '-') {
        return Err(Refusal::ResourceName);
    }
    Ok(name.into())
}

/// Turso Cloud requires lowercase DNS-safe names (`a-z`, `0-9`, `-`).
fn cloud_resource_name(name: &str) -> String {
    name.chars()
        .map(|c| if c == '_' { '-' } else { c.to_ascii_lowercase() })
        .collect()
}
