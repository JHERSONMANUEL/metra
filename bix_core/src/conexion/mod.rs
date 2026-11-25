//! Everything that talks to a database before a budget opens: a space on this computer
//! (`embedded.rs`) or a server, signing in, namespaces and databases, projects and users
//! (`server.rs`, a `Session`). The window keeps what it shows (desktop
//! `conexion::server::ServerSession`) and says these answers in words.

pub mod access_key;
mod crud;
mod embedded;
pub mod error;
pub mod selection;
pub mod server;

pub use error::{ConnectionError, Expiry, Notice, Refusal};
pub use server::{AuthMode, Credentials, DatabaseUser, ProjectMember, RemoteLogin, Role, Session, renewing};

/// A connection to a database, on this computer or on a server.
pub type Connection = surrealdb::Surreal<surrealdb::engine::any::Any>;
