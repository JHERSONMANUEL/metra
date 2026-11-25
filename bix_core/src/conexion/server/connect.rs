//! Opening a session: a space on this computer (SurrealKV) or a server over WebSocket, with
//! each sign-in mode.

use std::path::PathBuf;

use surrealdb::{
    engine::any,
    opt::auth::{Database, Namespace, Record, Root},
};

use super::{
    AuthMode, Credentials, RemoteLogin, Session,
    access::{only_viewer, owner, signed_in_definition},
};
use crate::comun::error::Said;
use crate::conexion::{Connection, ConnectionError, Notice, Refusal, access_key::BearerLogin, crud, embedded, selection::validate_existing_path};

impl Session {
    pub async fn local(path: PathBuf, create: bool) -> Result<Self, ConnectionError> {
        if create {
            if path.exists() {
                return Err(Refusal::LocalPathExists.into());
            }
            tokio::fs::create_dir(&path).await.map_err(ConnectionError::FolderNotCreated)?;
        } else {
            validate_existing_path(&path)?;
        }
        let location = path.to_string_lossy().into_owned();
        let connection = embedded::connect_to_path(&location).await?;
        let mut session = Self::new(connection, false, AuthMode::Root, location, None);
        session.namespaces = crud::list_namespaces(&session.connection).await?;
        session.namespaces.sort();
        session.can_create_namespace = true;
        session.can_create_database = true;
        Ok(session)
    }

    pub async fn remote(login: RemoteLogin) -> Result<Self, ConnectionError> {
        let url = login.url.trim().to_owned();
        check_login(&login, &url)?;
        let conn = any::connect(url.as_str()).await.map_err(|e| match Said::of(&e) {
            Said::ConnectionLost => ConnectionError::Unreachable(url.clone()),
            _ => ConnectionError::from(e),
        })?;
        sign_in(&conn, &login).await?;
        let mut session = Self::new(conn, true, login.mode, url, Some(login.username.clone()));
        session.can_initialize = !matches!(login.mode, AuthMode::Record | AuthMode::Member);
        match login.mode {
            AuthMode::Namespace => {
                session.namespaces = vec![login.namespace.clone()];
                session.can_create_database = true;
            }
            AuthMode::Database | AuthMode::Record | AuthMode::Member => {
                session.namespaces = vec![login.namespace.clone()];
                session.databases = vec![login.database.clone()];
            }
            _ => match crud::list_namespaces(&session.connection).await {
                Ok(mut names) => {
                    names.sort();
                    session.namespaces = names;
                    session.can_create_namespace = true;
                    session.can_create_database = true;
                }
                Err(error) if login.mode == AuthMode::Root => return Err(error.into()),
                Err(_) => {
                    if login.namespace.is_empty() {
                        return Err(Refusal::CannotListNamespaces.into());
                    }
                    session.namespaces = vec![login.namespace.clone()];
                    session.notice = Some(Notice::LimitedScope);
                }
            },
        }
        if !login.namespace.is_empty() {
            session.select_namespace(login.namespace.clone()).await?;
            if !login.database.is_empty() {
                if !session.databases.contains(&login.database) && matches!(login.mode, AuthMode::Token | AuthMode::Anonymous) {
                    session.databases.push(login.database.clone());
                }
                session.select_database(login.database.clone()).await?;
            }
        }
        if matches!(login.mode, AuthMode::Root | AuthMode::Namespace | AuthMode::Database | AuthMode::Key)
            && let Some(definition) = signed_in_definition(&session.connection).await
        {
            session.can_manage_users = owner(&definition);
            if only_viewer(&definition) {
                session.read_only = true;
                session.can_create_namespace = false;
                session.can_create_database = false;
                session.can_initialize = false;
                session.notice = Some(Notice::Viewer);
            }
        }
        if login.mode != AuthMode::Anonymous {
            session.credentials = Some(Credentials::new(login));
        }
        Ok(session)
    }
}

/// What a sign-in mode needs, checked before anything is sent.
fn check_login(login: &RemoteLogin, url: &str) -> Result<(), Refusal> {
    if !(url.starts_with("ws://") || url.starts_with("wss://")) {
        return Err(Refusal::WsAddress);
    }
    if !login.database.is_empty() && login.namespace.is_empty() {
        return Err(Refusal::DatabaseNeedsNamespace);
    }
    if matches!(login.mode, AuthMode::Namespace | AuthMode::Database | AuthMode::Record | AuthMode::Member) && login.namespace.is_empty() {
        return Err(Refusal::ModeNeedsNamespace);
    }
    if matches!(login.mode, AuthMode::Database | AuthMode::Record | AuthMode::Member) && login.database.is_empty() {
        return Err(Refusal::ModeNeedsDatabase);
    }
    if matches!(login.mode, AuthMode::Root | AuthMode::Namespace | AuthMode::Database | AuthMode::Member) && (login.username.is_empty() || login.secret.is_empty()) {
        return Err(Refusal::UserAndPassword);
    }
    Ok(())
}

/// Signs `conn` in as `login` says. Also used to sign in again when a session expires.
pub(super) async fn sign_in(conn: &Connection, login: &RemoteLogin) -> Result<(), ConnectionError> {
    match login.mode {
        AuthMode::Root => {
            conn.signin(Root { username: login.username.clone(), password: login.secret.clone() }).await?;
        }
        AuthMode::Key => {
            conn.signin(BearerLogin { ac: "bix_connect".into(), key: login.secret.clone() }).await.map_err(|_| Refusal::KeyNotAccepted)?;
        }
        AuthMode::Namespace => {
            conn.signin(Namespace { namespace: login.namespace.clone(), username: login.username.clone(), password: login.secret.clone() }).await?;
        }
        AuthMode::Database => {
            conn.signin(Database { namespace: login.namespace.clone(), database: login.database.clone(), username: login.username.clone(), password: login.secret.clone() }).await?;
        }
        AuthMode::Token => {
            if login.secret.trim().is_empty() {
                return Err(Refusal::TokenNeeded.into());
            }
            conn.authenticate(login.secret.clone()).await.map_err(|e| match Said::of(&e) {
                Said::BadCredentials => Refusal::TokenInvalid.into(),
                _ => ConnectionError::from(e),
            })?;
        }
        AuthMode::Record => {
            if login.access.is_empty() {
                return Err(Refusal::RecordAccessNeeded.into());
            }
            let params: serde_json::Value = serde_json::from_str(&login.params).map_err(|_| Refusal::ParamsInvalidJson)?;
            let object = params.as_object().ok_or(Refusal::ParamsNotObject)?;
            if ["ns", "db", "ac"].iter().any(|key| object.contains_key(*key)) {
                return Err(Refusal::ParamsReserved.into());
            }
            conn.signin(Record { namespace: login.namespace.clone(), database: login.database.clone(), access: login.access.clone(), params }).await?;
        }
        AuthMode::Member => {
            conn.signin(Record {
                namespace: login.namespace.clone(),
                database: login.database.clone(),
                access: "bix_member".into(),
                params: serde_json::json!({ "name": login.username, "pass": login.secret }),
            })
            .await?;
        }
        AuthMode::Anonymous => {}
    }
    Ok(())
}
