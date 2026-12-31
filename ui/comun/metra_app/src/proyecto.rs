//! An open project as its screens reach it (the budget and the cronograma): its repository, the
//! credentials that sign its session in again and the tokio runtime it runs on. One value,
//! cloned cheaply (two `Arc`s and the credentials), instead of three fields copied by hand.

use std::{future::Future, sync::Arc};

use metra_conexion::conexion::{self, Connection, ConnectionError, Credentials, Expiry};
use metra_datos::BudgetRepository;
use tokio::runtime::Runtime;

use crate::errores::connection_in_words;

/// Runs `work` and, if the server ended the session, signs in again and runs it once more
/// (`metra_conexion::conexion::renewing`); how signing in again went goes to the log.
pub async fn renewing<T, E: Expiry, F: Future<Output = Result<T, E>>>(credentials: Option<&Credentials>, connection: &Connection, work: impl FnMut() -> F) -> Result<T, E> {
    conexion::renewing(credentials, connection, work, log_renewal).await
}

pub fn log_renewal(signed: &Result<(), ConnectionError>) {
    match signed {
        Ok(()) => tracing::info!("session expired: signed in again"),
        Err(error) => tracing::warn!("session expired and could not sign in again: {}", connection_in_words(error)),
    }
}

#[derive(Clone)]
pub struct ProjectContext {
    /// Shared by every call, so they all use one session: signing it in again renews them all.
    pub repository: Arc<BudgetRepository>,
    /// Signs that session in again when the server ends it (none for a local space).
    pub credentials: Option<Credentials>,
    pub runtime: Arc<Runtime>,
}

impl ProjectContext {
    pub fn new(repository: Arc<BudgetRepository>, credentials: Option<Credentials>, runtime: Arc<Runtime>) -> Self {
        Self { repository, credentials, runtime }
    }

    /// Runs `work` on this project's session, signing in again once if the server ended it.
    pub async fn renewing<T, E: Expiry, F: Future<Output = Result<T, E>>>(&self, mut work: impl FnMut() -> F) -> Result<T, E> {
        let result = work().await;
        let Some(credentials) = self.credentials.as_ref() else {
            return result;
        };
        if !result.as_ref().is_err_and(Expiry::expired) {
            return result;
        }
        let signed = match self.repository.scoped().await {
            Ok(conn) => credentials.renew(&conn).await,
            Err(error) => Err(ConnectionError::from(error)),
        };
        log_renewal(&signed);
        match signed {
            Ok(()) => work().await,
            Err(_) => result,
        }
    }
}
