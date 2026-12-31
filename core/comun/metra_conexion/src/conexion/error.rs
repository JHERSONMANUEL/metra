//! What a connection refuses or tells, as data: the window says it in the user's language
//! (desktop `conexion/error.rs`). The `Display` texts are for the log, in English.

use std::sync::Arc;

use thiserror::Error;

use metra_comun::{DbError, Rule, error::Said};

/// A step Metra refuses, checked before or after asking the database.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    // A connection key (`access_key.rs`).
    KeyNotPrepared,
    KeyIncomplete,
    KeyInvalid,
    // A folder on this computer (`selection.rs`, `server/connect.rs`).
    PathNotFound,
    NotAnExport,
    LegacySurrealSpace,
    InvalidTursoSpace,
    FolderEmpty,
    LocalPathExists,
    // Connecting to Turso Cloud (`server/connect.rs`).
    CannotListNamespaces,
    WsAddress,
    DatabaseNeedsNamespace,
    ModeNeedsNamespace,
    ModeNeedsDatabase,
    UserAndPassword,
    KeyNotAccepted,
    TokenNeeded,
    TokenInvalid,
    RecordAccessNeeded,
    ParamsInvalidJson,
    ParamsNotObject,
    ParamsReserved,
    // What the signed-in user may do (`server/access.rs`).
    ReadOnly,
    NoAccessKey,
    // Namespaces and databases (`server/navigation.rs`).
    NamespaceUnavailable,
    PickNamespaceFirst,
    DatabaseUnavailable,
    PickDatabase,
    SchemaUnreadable,
    NoDatabaseInfo,
    PreviousNamespaceGone,
    PreviousDatabaseGone,
    CannotManageNamespaces,
    NamespaceExists,
    CannotCreateDatabases,
    DatabaseExists,
    NeedsSchemaRights,
    ResourceName,
    NotMetraDatabase,
    // Projects (`server/projects.rs`).
    MemberCannotCreate,
    ReadOnlyProject,
    ProjectGone,
    MemberCannotDelete,
    MemberCannotEditCatalogs,
    DatabaseNotPrepared,
    // Users (`server/users.rs`).
    BadUserName,
    ShortPassword,
    NotOwner,
    UserExists,
    UserGone,
    PasswordNeeded,
    NotYourself,
}

/// An error of a connection step.
#[derive(Debug, Error)]
pub enum ConnectionError {
    #[error("refused: {0:?}")]
    Refused(Refusal),

    /// What the database answered, or a rule Metra checked.
    #[error("{0}")]
    Db(#[from] DbError),

    /// The server does not answer at this address.
    #[error("{0} does not answer")]
    Unreachable(String),

    /// A new local space's folder could not be created.
    #[error("folder not created: {0}")]
    FolderNotCreated(std::io::Error),

    /// The database was created and chosen, but preparing it failed.
    #[error("database created, not prepared: {0}")]
    CreatedNotPrepared(Box<ConnectionError>),

    /// The database was prepared by another Metra version (`None`: one before versions were
    /// stamped) and is not opened: there are no migrations.
    #[error("database of Metra {0:?}, not this version")]
    OtherVersion(Option<String>),

    /// Turso Cloud Platform API returned an error.
    #[error("Turso Cloud: {0}")]
    CloudApi(String),

    #[error("{0}")]
    Io(#[from] std::io::Error),

    #[error("{0}")]
    Json(#[from] serde_json::Error),
}

impl From<Refusal> for ConnectionError {
    fn from(refusal: Refusal) -> Self {
        Self::Refused(refusal)
    }
}

impl From<Rule> for ConnectionError {
    fn from(rule: Rule) -> Self {
        Self::Db(DbError::Rule(rule))
    }
}

impl From<turso::Error> for ConnectionError {
    fn from(error: turso::Error) -> Self {
        Self::Db(DbError::from(error))
    }
}

/// What a session tells the user once a step went through: shown until the next one.
#[derive(Debug, Clone)]
pub enum Notice {
    /// Signed in, but the namespaces could not be listed: only the one typed is offered.
    LimitedScope,
    /// A Viewer: Metra opens read-only.
    Viewer,
    /// The databases of the namespace could not be listed.
    CannotListDatabases(Arc<DbError>),
    /// A RECORD, token or anonymous user the tables let read only.
    RecordReadOnly,
    /// Turso Cloud was unreachable, so Metra opened the cached local replica offline.
    Offline,
}

/// Whether the server ended the session, so signing in again may let the call through.
pub trait Expiry {
    fn expired(&self) -> bool;
}

impl Expiry for DbError {
    fn expired(&self) -> bool {
        self.said() == Some(Said::SessionExpired)
    }
}

impl Expiry for ConnectionError {
    fn expired(&self) -> bool {
        matches!(self, Self::Db(error) if error.expired())
    }
}
