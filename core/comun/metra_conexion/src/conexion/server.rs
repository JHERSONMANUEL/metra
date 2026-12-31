//! A session with a database: where it is, who signed in and what is open. The parts live in
//! their own files: `connect.rs` (open one: local folder or Turso Cloud replica),
//! `access.rs` (what the user may do), `navigation.rs` (namespaces, databases, preparing),
//! `projects.rs`, `budget.rs` and `users.rs` (app-level accounts).

mod access;
mod budget;
mod connect;
mod navigation;
mod projects;
mod renewal;
mod users;

use std::{collections::HashMap, sync::Arc};

use crate::conexion::turso_cloud::TursoCloudClient;
use crate::proyecto::Project;
use metra_comun::{
    DbError,
    scoped_db::{DbScope, ScopedConn, SharedScope, SyncOutcome, SyncSnapshot, SyncStats},
};

pub use connect::default_replica_root;
pub use renewal::{Credentials, renewing, renewing_scoped};
pub use users::{DatabaseUser, ProjectMember, Role};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AuthMode {
    /// Turso Cloud Organization (Org slug + Platform API token): Groups and Databases with
    /// automatic offline-first sync and instant branching.
    Cloud,
    /// Direct Turso Cloud database URL + auth token (single database embedded replica).
    Token,
    /// An app-level project user (`users.rs`): sees or edits only the projects listed for it.
    Member,
}

impl AuthMode {
    pub const ALL: [Self; 3] = [Self::Cloud, Self::Token, Self::Member];

    pub fn key(self) -> &'static str {
        match self {
            Self::Cloud => "cloud",
            Self::Token => "token",
            Self::Member => "member",
        }
    }

    pub fn from_key(key: &str) -> Self {
        Self::ALL.into_iter().find(|mode| mode.key() == key).unwrap_or(Self::Cloud)
    }
}

/// What the user typed to reach a database: a folder on this computer, or the URL and token of a
/// Turso Cloud database. `username`/`secret` are the app-level credentials of a `Member`.
#[derive(Clone)]
pub struct RemoteLogin {
    pub url: String,
    pub mode: AuthMode,
    pub namespace: String,
    pub database: String,
    pub username: String,
    pub secret: String,
    pub access: String,
    pub params: String,
    /// Optional custom root folder on disk for Turso Cloud offline-first local replicas.
    pub replica_dir: Option<std::path::PathBuf>,
}

impl std::fmt::Debug for RemoteLogin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RemoteLogin")
            .field("url", &self.url)
            .field("mode", &self.mode)
            .field("namespace", &self.namespace)
            .field("database", &self.database)
            .field("username", &self.username)
            .field("replica_dir", &self.replica_dir)
            .field("secret", &"[REDACTED]")
            .field("access", &"[REDACTED]")
            .finish()
    }
}

#[derive(Clone)]
pub struct Session {
    /// The space: local files, or embedded replicas of one Turso Cloud database.
    shared: Arc<SharedScope>,
    remote: bool,
    mode: AuthMode,
    /// The folder of a local space, the URL of the Turso Cloud database.
    location: String,
    username: Option<String>,
    /// The namespace and database the saved settings keep: what was chosen last, kept while
    /// the same one is chosen again (`refresh_catalog`).
    saved_namespace: String,
    saved_database: String,
    pub namespaces: Vec<String>,
    pub databases: Vec<String>,
    pub namespace: Option<String>,
    pub database: Option<String>,
    pub projects: Arc<Vec<Project>>,
    pub total_projects: usize,
    pub project_search: String,
    pub project_cursor: Option<String>,
    pub project_history: Vec<Option<String>>,
    pub has_more_projects: bool,
    /// The database holds Metra's tables.
    pub metra_tables: Option<bool>,
    /// The Metra version that prepared the open database (its stamp): only this build's opens.
    pub db_version: Option<String>,
    pub can_create_namespace: bool,
    pub can_create_database: bool,
    pub can_initialize: bool,
    /// The app-level user may only read (a Viewer): changes are refused with a clear message.
    pub read_only: bool,
    /// May manage the database's app-level users (an Owner, or the only user of a local space).
    pub can_manage_users: bool,
    /// A project user: the projects it sees; `None` means it sees every project.
    pub member_sees: Option<Vec<String>>,
    /// A project user: the projects it may edit; the others it only sees.
    pub member_edits: Option<Vec<String>>,
    /// What signs this session in again; none for a local space.
    credentials: Option<Credentials>,
    /// Turso Cloud Platform API client when connected in `AuthMode::Cloud`.
    cloud: Option<Arc<TursoCloudClient>>,
    /// Primary Turso location used when creating new Groups in `AuthMode::Cloud`.
    cloud_default_location: String,
    /// Known Turso Cloud database URLs (`db_name` -> `https://...turso.io`) for the active Group.
    cloud_databases: HashMap<String, String>,
    /// Cached Group-level JWT tokens (`group_name` -> `jwt`) so switching DBs needs 1 token round-trip per group.
    cloud_group_tokens: HashMap<String, String>,
    /// Cached local filesystem stats populated off the UI thread so `render()` stays O(1).
    local_ns_stats: HashMap<String, (usize, u64)>,
    local_db_sizes: HashMap<String, u64>,
    /// What the last step has to tell; the window takes it.
    pub notice: Option<Notice>,
}

impl Session {
    fn new(shared: Arc<SharedScope>, remote: bool, mode: AuthMode, location: String, username: Option<String>) -> Self {
        Self {
            shared,
            remote,
            mode,
            location,
            username,
            saved_namespace: String::new(),
            saved_database: String::new(),
            namespaces: Vec::new(),
            databases: Vec::new(),
            namespace: None,
            database: None,
            projects: Arc::new(Vec::new()),
            total_projects: 0,
            project_search: String::new(),
            project_cursor: None,
            project_history: Vec::new(),
            has_more_projects: false,
            metra_tables: None,
            db_version: None,
            can_create_namespace: false,
            can_create_database: false,
            can_initialize: true,
            read_only: false,
            can_manage_users: false,
            member_sees: None,
            member_edits: None,
            credentials: None,
            cloud: None,
            cloud_default_location: "gru".into(),
            cloud_databases: HashMap::new(),
            cloud_group_tokens: HashMap::new(),
            local_ns_stats: HashMap::new(),
            local_db_sizes: HashMap::new(),
            notice: None,
        }
    }

    /// The folder of a local space, the URL of a Turso Cloud database.
    pub fn location(&self) -> &str {
        &self.location
    }

    /// Whether this session is linked to Turso Cloud rather than a local folder.
    pub fn is_remote(&self) -> bool {
        self.remote
    }

    /// The sign-in mode used by this session.
    pub fn mode(&self) -> AuthMode {
        self.mode
    }

    /// The namespace and database to remember in the saved settings.
    pub fn saved_selection(&self) -> (&str, &str) {
        (&self.saved_namespace, &self.saved_database)
    }

    /// The shared space the session runs on.
    pub fn shared_scope(&self) -> &Arc<SharedScope> {
        &self.shared
    }

    /// Active `(namespace, database)` currently selected in the session navigator.
    pub fn current_scope(&self) -> Option<DbScope> {
        Some(DbScope::new(self.namespace.as_deref()?, self.database.as_deref()?))
    }

    /// Acquires exclusive scoped access to the session's active `(namespace, database)`.
    pub async fn scoped_conn(&self) -> Result<ScopedConn<'_>, DbError> {
        let scope = self.current_scope().ok_or(DbError::NoConfig)?;
        self.shared.acquire(&scope).await
    }

    pub(super) async fn scoped(&self) -> Result<ScopedConn<'_>, DbError> {
        self.scoped_conn().await
    }

    /// Whether this session manages a full Turso Cloud organization (Groups + Databases).
    pub fn is_cloud_org(&self) -> bool {
        self.cloud.is_some()
    }

    /// The Turso Cloud organization slug when connected in `AuthMode::Cloud`.
    pub fn cloud_org(&self) -> Option<&str> {
        self.cloud.as_ref().map(|c| c.org())
    }

    /// Live sync status snapshot (non-blocking, safe for UI rendering).
    pub fn sync_status(&self) -> SyncSnapshot {
        self.shared.sync_status()
    }

    /// Sends the open database's changes to Turso Cloud (nothing on a local space).
    pub async fn sync(&self) -> Result<(), DbError> {
        match self.current_scope() {
            Some(scope) => self.shared.push(&scope).await,
            None => Ok(()),
        }
    }

    /// Full bidirectional sync (`push` + `pull` + WAL checkpoint when large) on the active database.
    pub async fn sync_now(&self) -> Result<SyncOutcome, DbError> {
        match self.current_scope() {
            Some(scope) => self.shared.sync_now(&scope).await,
            None => Ok(SyncOutcome::default()),
        }
    }

    /// Local folder on disk where the database files (or Turso Cloud embedded replicas) live.
    pub fn replica_root(&self) -> &std::path::Path {
        self.shared.root()
    }

    /// Lightweight pull from Turso Cloud on the active database (`false` for local spaces or when up to date).
    pub async fn pull_remote(&self) -> Result<bool, DbError> {
        if !self.is_remote() {
            return Ok(false);
        }
        match self.current_scope() {
            Some(scope) => self.shared.pull(&scope).await,
            None => Ok(false),
        }
    }

    /// Retrieves Turso sync engine stats for the active database (`None` for local spaces).
    pub async fn sync_stats(&self) -> Result<Option<SyncStats>, DbError> {
        match self.current_scope() {
            Some(scope) => self.shared.stats(&scope).await,
            None => Ok(None),
        }
    }

    /// Forces a WAL checkpoint on the active database to reclaim disk space.
    pub async fn checkpoint(&self) -> Result<(), DbError> {
        match self.current_scope() {
            Some(scope) => self.shared.checkpoint(&scope).await,
            None => Ok(()),
        }
    }

    /// Closes the connection and waits for it: a remote replica pushes its last changes first,
    /// then releases cached page memory before closing all handles.
    pub async fn close(self) -> Result<(), DbError> {
        let pushed = self.shared.push_all().await;
        self.shared.shrink_all_memory().await;
        self.shared.close();
        pushed
    }
}

use super::Notice;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::conexion::{ConnectionError, Refusal};

    #[tokio::test]
    async fn local_session_manages_catalog_projects_users_and_member_visibility() {
        let root = metra_comun::test_path("session_local");
        let mut session = Session::local(root.clone(), true).await.unwrap();
        assert!(!session.is_remote());
        session.create_namespace("obras".into()).await.unwrap();
        session.create_database("2026".into()).await.unwrap();
        assert_eq!(session.saved_selection(), ("obras", "2026"));

        session.save_project(None, Project::new("Obra A").unwrap()).await.unwrap();
        session.save_project(None, Project::new("Obra B").unwrap()).await.unwrap();
        session.save_project(None, Project::new("Obra C").unwrap()).await.unwrap();
        assert_eq!(session.project_list().await.unwrap(), ["Obra A", "Obra B", "Obra C"]);

        // Database users CRUD.
        session.save_database_user("ana", "clave-larga-1", Role::Editor, true).await.unwrap();
        session.save_database_user("ana", "", Role::Viewer, false).await.unwrap();
        let users = session.database_users().await.unwrap();
        assert_eq!(users.len(), 1);
        assert_eq!((users[0].name.as_str(), users[0].role), ("ana", Role::Viewer));
        session.remove_database_user("ana").await.unwrap();
        assert!(session.database_users().await.unwrap().is_empty());

        // Project member sees Obra A (read-only) and edits Obra B; does not see Obra C.
        session
            .save_project_member("luis", "clave-larga-2", &["Obra A".into()], &["Obra B".into()], true)
            .await
            .unwrap();
        let (_, members, projects) = session.users_overview().await.unwrap();
        assert_eq!(projects, ["Obra A", "Obra B", "Obra C"]);
        assert_eq!(members.len(), 1);
        assert_eq!(members[0].sees, ["Obra A", "Obra B"]);
        assert_eq!(members[0].edits, ["Obra B"]);

        // Simulate signing in as project member `luis`.
        let mut member = session.clone();
        assert!(matches!(member.read_member_edits("luis", "incorrecta").await, Err(ConnectionError::Refused(Refusal::TokenInvalid))));
        member.read_member_edits("luis", "clave-larga-2").await.unwrap();
        assert!(!member.may_manage_projects());
        assert!(member.may_see("Obra A") && !member.may_edit("Obra A"));
        assert!(member.may_see("Obra B") && member.may_edit("Obra B"));
        assert!(!member.may_see("Obra C") && !member.may_edit("Obra C"));
        assert_eq!(member.project_list().await.unwrap(), ["Obra A", "Obra B"]);
        member.refresh_projects().await.unwrap();
        assert_eq!(member.total_projects, 2);
        assert_eq!(member.projects.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Obra A", "Obra B"]);
        assert!(matches!(member.read_project("Obra C").await, Err(ConnectionError::Refused(Refusal::ProjectGone))));
        assert!(matches!(member.save_project(Some("Obra A".into()), Project::new("Obra A").unwrap()).await, Err(ConnectionError::Refused(Refusal::ReadOnlyProject))));
        assert!(matches!(member.save_project(None, Project::new("Obra D").unwrap()).await, Err(ConnectionError::Refused(Refusal::MemberCannotCreate))));
        assert!(matches!(member.remove_project("Obra B").await, Err(ConnectionError::Refused(Refusal::MemberCannotDelete))));

        // Renaming Obra B as member updates both the session and bix_member in the database.
        member.save_project(Some("Obra B".into()), Project::new("Obra B2").unwrap()).await.unwrap();
        assert!(member.may_see("Obra B2") && member.may_edit("Obra B2"));
        assert_eq!(member.project_list().await.unwrap(), ["Obra A", "Obra B2"]);
        let members = session.project_members().await.unwrap();
        assert_eq!(members[0].sees, ["Obra A", "Obra B2"]);
        assert_eq!(members[0].edits, ["Obra B2"]);

        // Deleting Obra A as owner removes it from bix_member too.
        session.remove_project("Obra A").await.unwrap();
        let members = session.project_members().await.unwrap();
        assert_eq!(members[0].sees, ["Obra B2"]);
        assert_eq!(members[0].edits, ["Obra B2"]);
        session.remove_project_member("luis").await.unwrap();
        assert!(session.project_members().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn local_session_imports_physical_metra_db_and_exports_copy() {
        let base = metra_comun::test_path("session_import_export");
        let space_a = base.join("origen.turso");
        let space_b = base.join("destino.turso");
        let exports = base.join("exports");
        std::fs::create_dir_all(&exports).unwrap();

        let mut origin = Session::local(space_a.clone(), true).await.unwrap();
        origin.create_namespace("grupo".into()).await.unwrap();
        origin.create_database("obra_origen".into()).await.unwrap();
        origin.save_project(None, Project::new("Obra Fisica").unwrap()).await.unwrap();
        let exported_db = exports.join("obra_fisica.db");
        origin.export_database_copy("obra_origen", &exported_db).await.unwrap();
        origin.close().await.unwrap();

        let mut dest = Session::local(space_b.clone(), true).await.unwrap();
        dest.create_namespace("obras".into()).await.unwrap();
        let imported_name = dest.import_local_metra_database(&exported_db, "obra_movida".into(), true).await.unwrap();
        assert_eq!(imported_name, "obra_movida");
        assert!(!exported_db.exists(), "physical move relocates the .db file");
        assert_eq!(dest.project_list().await.unwrap(), ["Obra Fisica"]);
        assert!(dest.database_size("obra_movida").is_some_and(|s| s > 0));

        // Copy mode leaves the exported copy intact.
        let copy_backup = exports.join("respaldo.db");
        dest.export_database_copy("obra_movida", &copy_backup).await.unwrap();
        dest.import_local_metra_database(&copy_backup, "obra_copiada".into(), false).await.unwrap();
        assert!(copy_backup.is_file());
        assert_eq!(dest.project_list().await.unwrap(), ["Obra Fisica"]);

        // Export an entire namespace to an external folder, then import it into another local space.
        let group_export_dir = base.join("exported_groups");
        let exported_count = dest.export_namespace_to_dir("obras", &group_export_dir, false).await.unwrap();
        assert_eq!(exported_count, 2);
        let imported_group_folder = group_export_dir.join("obras");
        assert!(imported_group_folder.join("obra_movida.db").is_file());
        assert!(imported_group_folder.join("obra_copiada.db").is_file());

        let space_c = base.join("tercero.turso");
        let mut third = Session::local(space_c, true).await.unwrap();
        let db_files = vec![
            ("obra_movida".to_owned(), imported_group_folder.join("obra_movida.db")),
            ("obra_copiada".to_owned(), imported_group_folder.join("obra_copiada.db")),
        ];
        let (ns_name, count) = third.import_local_namespace_from_dir(&imported_group_folder, "obras_importadas".into(), &db_files, false).await.unwrap();
        assert_eq!((ns_name.as_str(), count), ("obras_importadas", 2));
        assert_eq!(third.namespace_stats("obras_importadas").0, 2);
    }

    #[tokio::test]
    async fn local_session_crud_rename_duplicate_and_bulk_delete() {
        let root = metra_comun::test_path("session_crud_bulk");
        let mut session = Session::local(root, true).await.unwrap();
        session.create_namespace("grupo_uno".into()).await.unwrap();
        session.create_namespace("grupo_dos".into()).await.unwrap();
        session.create_namespace("grupo_tres".into()).await.unwrap();
        session.rename_namespace("grupo_dos", "grupo_b".into()).await.unwrap();
        assert_eq!(session.namespaces, ["grupo_b", "grupo_tres", "grupo_uno"]);

        session.select_namespace("grupo_uno".into()).await.unwrap();
        session.create_database("base_a".into()).await.unwrap();
        session.save_project(None, Project::new("P1").unwrap()).await.unwrap();
        session.save_project(None, Project::new("P2").unwrap()).await.unwrap();
        session.save_project(None, Project::new("P3").unwrap()).await.unwrap();
        session.save_project(None, Project::new("P4").unwrap()).await.unwrap();

        session.rename_project("P2", "P2_ren".into()).await.unwrap();
        assert_eq!(session.project_list().await.unwrap(), ["P1", "P2_ren", "P3", "P4"]);
        let deleted_except = session.remove_projects_except(&["P1".into(), "P3".into()], "").await.unwrap();
        assert_eq!(deleted_except, ["P2_ren", "P4"]);
        assert_eq!(session.project_list().await.unwrap(), ["P1", "P3"]);
        assert_eq!(session.remove_projects(&["P1".into()]).await.unwrap(), 1);
        assert_eq!(session.project_list().await.unwrap(), ["P3"]);

        session.duplicate_database("base_a", "base_b".into()).await.unwrap();
        session.create_database("base_c".into()).await.unwrap();
        session.rename_database("base_c", "base_z".into()).await.unwrap();
        assert_eq!(session.databases, ["base_a", "base_b", "base_z"]);
        assert_eq!(session.remove_databases(&["base_b".into(), "base_z".into()]).await.unwrap(), 2);
        assert_eq!(session.databases, ["base_a"]);

        assert_eq!(session.remove_namespaces(&["grupo_b".into(), "grupo_tres".into()]).await.unwrap(), 2);
        assert_eq!(session.namespaces, ["grupo_uno"]);
    }
}
