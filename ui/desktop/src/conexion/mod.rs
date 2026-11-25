//! The connection as the window shows it: the session it keeps (`server.rs`, over
//! `metra_core::conexion`), remembered sign-in and own servers. The saved settings
//! (`comun::config`) and the errors in words (`comun::errores`) are every screen's. What talks to
//! the database is in `metra_core::conexion`.

pub mod hosting;
pub mod remembered;
pub use metra_app::secrets;
pub mod server;
/// The connection's screens of the first window: saved connections, own servers and users.
pub mod vista;
