//! A session with a database: where it is, who signed in and what is open. The parts live in
//! their own files: `connect.rs` (open one: local or remote, each sign-in mode), `access.rs`
//! (roles, permissions, the Metra key), `navigation.rs` (namespaces, databases, preparing),
//! `projects.rs`, `budget.rs`, `transfer.rs`, `users.rs` and `renewal.rs` (signing in again when
//! the session expires).

mod access;
mod budget;
mod connect;
mod navigation;
mod projects;
mod renewal;
#[cfg(test)]
mod tests;
mod transfer;
mod users;

use std::sync::Arc;

use crate::comun::DbError;
use crate::proyecto::Project;

use super::{Connection, Notice};

pub use renewal::{Credentials, renewing};
pub use users::{DatabaseUser, ProjectMember, Role};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AuthMode {
    Root,
    Namespace,
    Database,
    Record,
    /// A Metra project user (`users.rs`): sees or edits only the projects listed for it.
    Member,
    Token,
    Key,
    Anonymous,
}

impl AuthMode {
    pub const ALL: [Self; 8] = [Self::Key, Self::Root, Self::Namespace, Self::Database, Self::Member, Self::Token, Self::Record, Self::Anonymous];

    pub fn key(self) -> &'static str {
        match self {
            Self::Root => "root",
            Self::Namespace => "namespace",
            Self::Database => "database",
            Self::Record => "record",
            Self::Member => "member",
            Self::Token => "token",
            Self::Key => "key",
            Self::Anonymous => "anonymous",
        }
    }

    pub fn from_key(key: &str) -> Self {
        Self::ALL.into_iter().find(|mode| mode.key() == key).unwrap_or(Self::Root)
    }
}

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
}

#[derive(Clone)]
pub struct Session {
    connection: Connection,
    /// What the user typed, to sign in again when the server ends the session.
    credentials: Option<Credentials>,
    remote: bool,
    mode: AuthMode,
    /// The folder of a local space, the address of a server.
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
    pub project_search: String,
    pub project_cursor: Option<String>,
    pub project_history: Vec<Option<String>>,
    pub has_more_projects: bool,
    /// The database holds Metra's tables: `None` while not known (a remote user may not read it).
    pub metra_tables: Option<bool>,
    /// The Metra version that prepared the open database (its stamp): only this build's opens.
    pub db_version: Option<String>,
    pub can_create_namespace: bool,
    pub can_create_database: bool,
    pub can_initialize: bool,
    /// The user's roles allow reading only (Viewer): Metra refuses changes with a clear message,
    /// since SurrealDB skips a viewer's writes without an error.
    pub read_only: bool,
    /// An Owner of this database (or above): may manage its users (`users.rs`).
    pub can_manage_users: bool,
    /// A project user: the projects it may edit; the others it only sees.
    pub member_edits: Option<Vec<String>>,
    /// What the last step has to tell; the window takes it.
    pub notice: Option<Notice>,
}

impl Session {
    fn new(connection: Connection, remote: bool, mode: AuthMode, location: String, username: Option<String>) -> Self {
        Self {
            connection,
            credentials: None,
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
            member_edits: None,
            notice: None,
        }
    }

    /// The folder of a local space, the address of a server.
    pub fn location(&self) -> &str {
        &self.location
    }

    /// The namespace and database to remember in the saved settings.
    pub fn saved_selection(&self) -> (&str, &str) {
        (&self.saved_namespace, &self.saved_database)
    }

    /// The connection itself, for `renewing` and for what a test checks in the database.
    pub fn connection(&self) -> &Connection {
        &self.connection
    }

    /// Closes the connection and waits for it: a local space writes what it holds in memory and
    /// releases its folder; a remote one ends its session. Every clone of it (an open budget's)
    /// fails afterwards.
    pub async fn close(self) -> Result<(), DbError> {
        Ok(self.connection.shutdown().await?)
    }
}
