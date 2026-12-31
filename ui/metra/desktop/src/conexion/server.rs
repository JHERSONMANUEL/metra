//! The session the window shows: `metra_conexion::conexion::Session` (what talks to the database)
//! with the settings saved for it and the notice in the user's language. Steps that change the
//! session go through here, so its notice and saved selection follow; the rest is read straight
//! from the core session.

use metra_transferencia::TransferStore;
#[cfg(test)]
mod tests;

use std::{
    ops::Deref,
    path::{Path, PathBuf},
};

use metra_conexion::conexion::{AuthMode, ConnectionError, Expiry, RemoteLogin, Role, Session};
use metra_conexion::proyecto::Project;

use crate::comun::config::{self, Config};
use crate::comun::errores::{SessionError, notice_in_words};
pub use metra_app::proyecto::log_renewal;

/// A sign-in mode's words in the sign-in form.
pub trait AuthModeText {
    /// Its name, in the user's language.
    fn label(self) -> String;
    /// What it is for, under the sign-in modes.
    fn description(self) -> String;
}

impl AuthModeText for AuthMode {
    fn label(self) -> String {
        t!(format!("auth.{}", self.key())).to_string()
    }

    fn description(self) -> String {
        t!(format!("auth.{}_hint", self.key())).to_string()
    }
}

/// A database user's role on screen, in the user's language.
pub fn role_label(role: Role) -> String {
    t!(format!("users.role_{}", role.keyword().to_lowercase())).to_string()
}

#[derive(Clone)]
pub struct ServerSession {
    session: Session,
    pub profile: Config,
    pub notice: Option<String>,
}

impl Deref for ServerSession {
    type Target = Session;

    fn deref(&self) -> &Session {
        &self.session
    }
}

impl ServerSession {
    /// The listed project `name`, to keep the list in step with an edit saved elsewhere (the
    /// cronograma's dates). The list is shared (`Arc`): it is copied only while someone else
    /// still holds the old one.
    pub fn listed_project_mut(&mut self, name: &str) -> Option<&mut Project> {
        std::sync::Arc::make_mut(&mut self.session.projects).iter_mut().find(|project| project.name == name)
    }
}

/// A test grants what a real server would (an Owner's rights on a local space).
#[cfg(test)]
impl std::ops::DerefMut for ServerSession {
    fn deref_mut(&mut self) -> &mut Session {
        &mut self.session
    }
}

impl ServerSession {
    fn new(session: Session, profile: Config) -> Self {
        let mut shown = Self { session, profile, notice: None };
        shown.settle(Ok(())).ok();
        shown
    }

    /// After a step: its notice in words, and the selection the saved settings keep.
    fn settle<T>(&mut self, done: Result<T, ConnectionError>) -> Result<T, SessionError> {
        if let Some(notice) = self.session.notice.take() {
            self.notice = Some(notice_in_words(&notice));
        }
        let (namespace, database) = self.session.saved_selection();
        namespace.clone_into(&mut self.profile.namespace);
        database.clone_into(&mut self.profile.database);
        done.map_err(SessionError::from)
    }

    #[cfg(test)]
    pub async fn local(path: PathBuf, create: bool) -> Result<Self, SessionError> {
        let session = Session::local(path, create).await?;
        let profile = Config { mode: Some("local".into()), path: Some(session.location().to_owned()), ..Config::default() };
        Ok(Self::new(session, profile))
    }

    pub async fn local_auto(path: PathBuf) -> Result<Self, SessionError> {
        let session = Session::local_auto(path).await?;
        let profile = Config { mode: Some("local".into()), path: Some(session.location().to_owned()), ..Config::default() };
        Ok(Self::new(session, profile))
    }

    pub async fn saved_local() -> Result<Self, SessionError> {
        let config = config::read_config().ok_or(t!("session.no_saved_config"))?;
        if config.mode.as_deref() == Some("remote") {
            return Err(t!("session.reenter_credentials").into());
        }
        let path = config.path.as_deref().ok_or(t!("session.pick_local_first"))?;
        let mut session = Self::local_auto(path.into()).await?;
        if !config.namespace.is_empty() {
            if let Err(error) = session.select_namespace(config.namespace).await {
                session.notice = Some(t!("session.opened_pick_namespace", error = error).to_string());
                return Ok(session);
            }
            if !config.database.is_empty()
                && let Err(error) = session.select_database(config.database).await
            {
                session.notice = Some(t!("session.opened_pick_database", error = error).to_string());
            }
        }
        Ok(session)
    }

    pub async fn remote(login: RemoteLogin) -> Result<Self, SessionError> {
        let profile = Config {
            mode: Some("remote".into()),
            url: Some(login.url.trim().to_owned()),
            auth_type: Some(login.mode.key().into()),
            username: Some(login.username.clone()),
            access: None,
            replica_dir: login.replica_dir.as_ref().map(|p| p.to_string_lossy().into_owned()),
            ..Config::default()
        };
        let session = Session::remote(login).await?;
        Ok(Self::new(session, profile))
    }

    /// Closes the connection and waits for it (`Session::close`).
    pub async fn close(self) {
        if let Err(error) = self.session.close().await {
            tracing::warn!("database not closed cleanly: {error}");
        }
    }

    /// Remembers this connection as the last one (its password never).
    pub async fn persist(&self) -> Result<(), SessionError> {
        config::save_connection(&self.profile)
    }

    /// Runs `work` and, if a remote session reports expiry, renews and retries once.
    /// With embedded Turso (local or Turso Cloud replica) the token stands for the whole window.
    pub async fn renewing<T, E: Expiry, F: Future<Output = Result<T, E>>>(&self, mut work: impl FnMut() -> F) -> Result<T, E> {
        let result = work().await;
        let Some(credentials) = self.session.credentials() else {
            return result;
        };
        if !result.as_ref().is_err_and(Expiry::expired) {
            return result;
        }
        let Ok(conn) = self.session.scoped_conn().await else {
            return result;
        };
        let signed = credentials.renew(&conn).await;
        drop(conn);
        log_renewal(&signed);
        match signed {
            Ok(()) => work().await,
            Err(_) => result,
        }
    }

    /// `renewing`, with the core's error as the window's: `session.call(|| session.project_list())`.
    pub async fn call<T, E, F: Future<Output = Result<T, E>>>(&self, mut work: impl FnMut() -> F) -> Result<T, SessionError>
    where
        SessionError: From<E>,
    {
        self.renewing(|| {
            let work = work();
            async move { work.await.map_err(SessionError::from) }
        })
        .await
    }

    /// Signs this session in again after it expired: false when it cannot.
    pub async fn renew(&self) -> bool {
        let Some(credentials) = self.session.credentials() else {
            return false;
        };
        let Ok(conn) = self.session.scoped_conn().await else {
            return false;
        };
        let signed = credentials.renew(&conn).await;
        log_renewal(&signed);
        signed.is_ok()
    }

    pub async fn select_namespace(&mut self, name: String) -> Result<(), SessionError> {
        let done = self.session.select_namespace(name).await;
        self.settle(done)
    }

    pub async fn select_database(&mut self, name: String) -> Result<(), SessionError> {
        let done = self.session.select_database(name).await;
        self.settle(done)
    }

    pub async fn refresh_catalog(&mut self) -> Result<(), SessionError> {
        let done = self.session.refresh_catalog().await;
        self.settle(done)
    }

    pub async fn create_namespace(&mut self, name: String) -> Result<(), SessionError> {
        let done = self.session.create_namespace(name).await;
        self.settle(done)
    }

    pub async fn create_database(&mut self, name: String) -> Result<(), SessionError> {
        let done = self.session.create_database(name).await;
        self.settle(done)
    }

    pub async fn branch_database(&mut self, source: &str, new_name: String) -> Result<(), SessionError> {
        let done = self.session.branch_database(source, new_name).await;
        self.settle(done)
    }

    pub async fn duplicate_database(&mut self, source: &str, new_name: String) -> Result<(), SessionError> {
        let done = self.session.duplicate_database(source, new_name).await;
        self.settle(done)
    }

    pub async fn rename_namespace(&mut self, old: &str, new_name: String) -> Result<(), SessionError> {
        let done = self.session.rename_namespace(old, new_name).await;
        self.settle(done)
    }

    pub async fn rename_database(&mut self, old: &str, new_name: String) -> Result<(), SessionError> {
        let done = self.session.rename_database(old, new_name).await;
        self.settle(done)
    }

    pub async fn remove_namespace(&mut self, name: &str) -> Result<(), SessionError> {
        let done = self.session.remove_namespace(name).await;
        self.settle(done)
    }

    pub async fn remove_namespaces(&mut self, names: &[String]) -> Result<usize, SessionError> {
        let done = self.session.remove_namespaces(names).await;
        self.settle(done)
    }

    pub async fn remove_database(&mut self, name: &str) -> Result<(), SessionError> {
        let done = self.session.remove_database(name).await;
        self.settle(done)
    }

    pub async fn remove_databases(&mut self, names: &[String]) -> Result<usize, SessionError> {
        let done = self.session.remove_databases(names).await;
        self.settle(done)
    }

    pub async fn initialize(&mut self) -> Result<(), SessionError> {
        let done = self.session.initialize().await;
        self.settle(done)
    }

    pub async fn search_projects(&mut self, query: String) -> Result<(), SessionError> {
        let done = self.session.search_projects(query).await;
        self.settle(done)
    }

    pub async fn next_projects(&mut self) -> Result<(), SessionError> {
        let done = self.session.next_projects().await;
        self.settle(done)
    }

    pub async fn previous_projects(&mut self) -> Result<(), SessionError> {
        let done = self.session.previous_projects().await;
        self.settle(done)
    }

    pub async fn save_project(&mut self, original: Option<String>, project: Project) -> Result<(), SessionError> {
        let done = self.session.save_project(original, project).await;
        self.settle(done)
    }

    pub async fn rename_project(&mut self, original: &str, new_name: String) -> Result<(), SessionError> {
        let done = self.session.rename_project(original, new_name).await;
        self.settle(done)
    }

    pub async fn remove_project(&mut self, name: &str) -> Result<(), SessionError> {
        let done = self.session.remove_project(name).await;
        self.settle(done)
    }

    pub async fn remove_projects(&mut self, names: &[String]) -> Result<usize, SessionError> {
        let done = self.session.remove_projects(names).await;
        self.settle(done)
    }

    pub async fn duplicate_project(&mut self, source: &str, new_name: &str) -> Result<(), SessionError> {
        let done = self.session.duplicate_project(source, new_name).await;
        self.settle(done)
    }

    pub async fn import_project_file(&mut self, file: metra_backup::metra_files::ProjectFile) -> Result<String, SessionError> {
        let done = self.session.import_project_file(file).await;
        self.settle(done)
    }

    pub async fn import_local_metra_database(&mut self, source: &Path, name: String, move_file: bool) -> Result<String, SessionError> {
        let done = self.session.import_local_metra_database(source, name, move_file).await;
        self.settle(done)
    }

    pub async fn export_database_copy(&mut self, name: &str, dest: &Path) -> Result<(), SessionError> {
        self.session.export_database_copy(name, dest).await.map_err(SessionError::from)
    }

    pub async fn export_database_file(&mut self, name: &str, dest: &Path, move_file: bool) -> Result<(), SessionError> {
        self.session.export_database_file(name, dest, move_file).await.map_err(SessionError::from)
    }

    pub async fn export_namespace_to_dir(&mut self, namespace: &str, dest_parent: &Path, move_files: bool) -> Result<usize, SessionError> {
        let done = self.session.export_namespace_to_dir(namespace, dest_parent, move_files).await;
        self.settle(done)
    }

    pub async fn import_local_namespace_from_dir(
        &mut self,
        source_dir: &Path,
        target_name: String,
        db_files: &[(String, PathBuf)],
        move_files: bool,
    ) -> Result<(String, usize), SessionError> {
        let done = self.session.import_local_namespace_from_dir(source_dir, target_name, db_files, move_files).await;
        self.settle(done)
    }

    /// Full bidirectional sync (`push` + `pull` + WAL checkpoint) against Turso Cloud; refreshes
    /// the project list when remote changes arrive.
    pub async fn sync_now(&mut self) -> Result<bool, SessionError> {
        let outcome = self.session.sync_now().await?;
        if outcome.pulled_changes && self.session.database.is_some() {
            let done = self.session.refresh_projects().await;
            self.settle(done)?;
        }
        self.notice = None;
        Ok(outcome.pulled_changes)
    }

    /// Lightweight background pull against Turso Cloud; refreshes the project list only if new
    /// frames arrived (`Ok(true)`).
    pub async fn pull_remote(&mut self) -> Result<bool, SessionError> {
        let pulled = self.session.pull_remote().await?;
        if pulled && self.session.database.is_some() {
            let done = self.session.refresh_projects().await;
            self.settle(done)?;
        }
        Ok(pulled)
    }
}
