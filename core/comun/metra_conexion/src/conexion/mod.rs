//! Everything that talks to a database before a budget opens: a space on this computer
//! (`embedded.rs`) or a Turso Cloud replica, namespaces and databases, projects and app-level
//! users (`server.rs`, a `Session`). The window keeps what it shows (desktop
//! `conexion::server::ServerSession`) and says these answers in words.

pub mod access_key;
mod crud;
mod embedded;
pub mod error;
pub mod inspect;
pub mod selection;
pub mod server;
pub mod turso_cloud;

pub use error::{ConnectionError, Expiry, Notice, Refusal};
pub use server::{AuthMode, Credentials, DatabaseUser, ProjectMember, RemoteLogin, Role, Session, default_replica_root, renewing, renewing_scoped};

use metra_comun::db::Conn;

/// A connection to one database of the session.
pub type Connection = Conn;
