//! Signing in again when a server ends a session. Users and accesses may set
//! `DURATION FOR SESSION`: once it passes, every call fails until the session signs in again.
//! The driver already signs in again after a reconnection; this covers the session that expires
//! while connected, so a long working day does not ask for the password again.

use std::{future::Future, sync::Arc};

use super::{RemoteLogin, Session, connect::sign_in};
use crate::conexion::{Connection, ConnectionError, Expiry};

/// What the user typed to sign in, kept in memory only (never saved).
#[derive(Clone)]
pub struct Credentials(Arc<RemoteLogin>);

impl Credentials {
    pub(super) fn new(login: RemoteLogin) -> Self {
        Self(Arc::new(login))
    }

    /// Signs `connection` in again. A refusal means the password changed or the user was
    /// removed: the caller keeps the expiry message, which tells the user to sign in.
    pub async fn renew(&self, connection: &Connection) -> Result<(), ConnectionError> {
        sign_in(connection, &self.0).await
    }
}

/// Runs `work` and, if the server ended the session, signs `connection` in again and runs it
/// once more; `renewed` hears how signing in again went (the window logs it). Without
/// credentials (a local space, anonymous) the first result stands.
pub async fn renewing<T, E: Expiry, F: Future<Output = Result<T, E>>>(
    credentials: Option<&Credentials>,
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

impl Session {
    /// What signs this session in again; none for a local space or an anonymous one.
    pub fn credentials(&self) -> Option<Credentials> {
        self.credentials.clone()
    }
}
