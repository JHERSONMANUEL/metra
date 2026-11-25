//! The connection as the window shows it: the session it keeps (`server.rs`, over
//! `bix_core::conexion`), saved settings, remembered sign-in, own servers, and the errors in
//! words. What talks to the database is in `bix_core::conexion`.

pub mod config;
pub mod error;
pub mod hosting;
pub mod remembered;
pub(crate) mod secrets;
pub mod server;
/// The connection's screens of the first window: saved connections, own servers and users.
pub mod vista;
