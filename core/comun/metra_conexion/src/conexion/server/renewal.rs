//! Running a call again when a session ends. With the database embedded (a local space or a
//! Turso Cloud replica) there is no server session to renew: the token the replica was opened
//! with stands for the whole window. The machinery stays so the screens keep one shape, and so a
//! future remote token that does expire can be renewed without touching them.

use std::{future::Future, sync::Arc};

use super::{RemoteLogin, Session};
use crate::conexion::{Connection, ConnectionError, Expiry};

/// What the user typed to sign in, kept in memory only (never saved).
#[derive(Clone)]
pub struct Credentials(Arc<RemoteLogin>);

impl Credentials {
    pub(super) fn new(login: RemoteLogin) -> Self {
        Self(Arc::new(login))
    }

    /// The login details kept in memory to renew the session or hand off to a satellite plugin.
    pub fn login(&self) -> &RemoteLogin {
        &self.0
    }

    /// Signs `connection` in again. The embedded engine signs in when the replica opens, so
    /// there is nothing to send here; a retry is harmless and keeps the callers' shape.
    pub async fn renew(&self, _connection: &Connection) -> Result<(), ConnectionError> {
        Ok(())
    }
}

/// Runs `work` and, if the session ended, runs it once more after `renewed` hears how renewing
/// went. Without credentials (a local space) the first result stands.
pub async fn renewing_scoped<T, E: Expiry, F: Future<Output = Result<T, E>>>(
    credentials: Option<&Credentials>,
    _shared: Option<&metra_comun::scoped_db::SharedScope>,
    connection: &Connection,
    mut work: impl FnMut() -> F,
    renewed: impl FnOnce(&Result<(), ConnectionError>),
) -> Result<T, E> {
    let result = work().await;
    let Some(credentials) = credentials else {
        return result;
    };
    if !result.as_ref().is_err_and(Expiry::expired) {
        return result;
    }
    let signed = credentials.renew(connection).await;
    renewed(&signed);
    match signed {
        Ok(()) => work().await,
        Err(_) => result,
    }
}

/// Runs `work` and, if the session ended, renews and runs it once more; `renewed` hears how
/// renewing went (the window logs it).
pub async fn renewing<T, E: Expiry, F: Future<Output = Result<T, E>>>(
    credentials: Option<&Credentials>,
    connection: &Connection,
    work: impl FnMut() -> F,
    renewed: impl FnOnce(&Result<(), ConnectionError>),
) -> Result<T, E> {
    renewing_scoped(credentials, None, connection, work, renewed).await
}

impl Session {
    /// What signs this session in again; none for a local space.
    pub fn credentials(&self) -> Option<Credentials> {
        self.credentials.clone()
    }
}
