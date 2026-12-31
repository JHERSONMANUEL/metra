//! Opening a session: a folder on this computer, a single Turso Cloud database (embedded replica),
//! or a full Turso Cloud organization (Groups as namespaces, Databases as synced `.db` replicas).

use std::{path::PathBuf, sync::Arc};

use metra_comun::scoped_db::{DbScope, Remote, SharedScope};

use crate::conexion::{
    AuthMode, Credentials, Notice, RemoteLogin, Session, access_key::is_remote_url, crud, embedded,
    selection::{validate_existing_path, write_space_marker},
    turso_cloud::TursoCloudClient,
};
use crate::conexion::{ConnectionError, Refusal};

/// The namespace a single-database remote session shows (there is one database per URL).
const REMOTE_NAMESPACE: &str = "turso";

impl Session {
    /// Opens any normal local folder as a Metra workspace: each subfolder is a Group (its folder
    /// name is the group name) containing `.db` databases. No `.turso` extension or marker file
    /// is required; only legacy SurrealKV `.server` folders and non-directory files are refused.
    pub async fn local_auto(path: PathBuf) -> Result<Self, ConnectionError> {
        if !path.exists() {
            tokio::fs::create_dir_all(&path).await.map_err(ConnectionError::FolderNotCreated)?;
        } else if !path.is_dir() {
            return Err(Refusal::NotAnExport.into());
        } else {
            crate::conexion::selection::validate_folder_not_legacy(&path)?;
        }
        let location = path.to_string_lossy().into_owned();
        let shared = Arc::new(embedded::scope_at(&location));
        let mut session = Self::new(shared, false, AuthMode::Token, location, None);
        session.namespaces = crud::list_namespaces(session.shared_scope())?;
        session.namespaces.sort();
        session.refresh_local_fs_cache();
        session.can_create_namespace = true;
        session.can_create_database = true;
        session.can_manage_users = true;
        Ok(session)
    }

    pub async fn local(path: PathBuf, create: bool) -> Result<Self, ConnectionError> {
        if create {
            if path.exists() {
                return Err(Refusal::LocalPathExists.into());
            }
            tokio::fs::create_dir_all(&path).await.map_err(ConnectionError::FolderNotCreated)?;
            if let Err(error) = write_space_marker(&path) {
                let _ = std::fs::remove_dir_all(&path);
                return Err(error);
            }
        } else {
            validate_existing_path(&path)?;
        }
        let location = path.to_string_lossy().into_owned();
        let shared = Arc::new(embedded::scope_at(&location));
        let mut session = Self::new(shared, false, AuthMode::Token, location, None);
        session.namespaces = crud::list_namespaces(session.shared_scope())?;
        session.namespaces.sort();
        session.refresh_local_fs_cache();
        session.can_create_namespace = true;
        session.can_create_database = true;
        session.can_manage_users = true;
        Ok(session)
    }

    /// Connects to Turso Cloud:
    /// - `AuthMode::Cloud`: Organization slug + Platform API token (Groups → Namespaces, Databases → DBs).
    /// - `AuthMode::Token` / `AuthMode::Member`: Direct Turso Cloud database URL + auth token (offline-first replica).
    pub async fn remote(login: RemoteLogin) -> Result<Self, ConnectionError> {
        if login.mode == AuthMode::Cloud {
            return Self::remote_cloud(login).await;
        }
        let url = login.url.trim().to_owned();
        if !is_remote_url(&url) {
            return Err(Refusal::WsAddress.into());
        }
        let (token, member) = match login.mode {
            AuthMode::Member => (login.access.trim(), true),
            _ => (login.secret.trim(), false),
        };
        if token.is_empty() {
            return Err(Refusal::TokenNeeded.into());
        }
        let database = if login.database.trim().is_empty() { database_name(&url) } else { sanitize(login.database.trim()) };
        let cache = resolve_replica_folder(&login, &database, false);
        tokio::fs::create_dir_all(&cache).await.map_err(ConnectionError::FolderNotCreated)?;
        let shared = Arc::new(SharedScope::new_remote(cache, Remote { url: url.clone(), token: Some(token.to_owned()) }));
        let mut session = Self::new(shared, true, if member { AuthMode::Member } else { AuthMode::Token }, url, (!login.username.is_empty()).then(|| login.username.clone()));
        session.credentials = Some(Credentials::new(login.clone()));
        session.namespaces = vec![REMOTE_NAMESPACE.into()];
        session.namespace = Some(REMOTE_NAMESPACE.into());
        session.saved_namespace = REMOTE_NAMESPACE.into();
        session.databases = vec![database.clone()];
        session.can_initialize = true;
        {
            let scope = DbScope::new(REMOTE_NAMESPACE, &database);
            session.shared.create_namespace(REMOTE_NAMESPACE)?;
            let had_replica = session.shared.database_exists(&scope) && session.shared.database_size(&scope).is_some_and(|s| s > 0);
            // Offline-first: pull latest cloud changes, but if offline and a non-empty local replica
            // already exists, open it cleanly so the user can keep working and push when back online.
            if let Err(error) = session.shared.pull(&scope).await {
                if had_replica {
                    tracing::warn!("turso cloud unreachable, opening cached replica offline: {error}");
                    session.shared.mark_offline(error.to_string());
                    session.notice = Some(Notice::Offline);
                } else {
                    return Err(error.into());
                }
            }
        }
        session.database = Some(database.clone());
        session.saved_database = database;
        if member {
            session.read_member_edits(&login.username, &login.secret).await?;
        } else {
            session.can_manage_users = true;
        }
        session.refresh_projects().await?;
        Ok(session)
    }

    /// Connects to a Turso Cloud Organization using a Platform API token: Groups appear as
    /// Namespaces and Databases appear as Databases, each synced as an offline-first `.db` replica.
    async fn remote_cloud(login: RemoteLogin) -> Result<Self, ConnectionError> {
        let client = Arc::new(TursoCloudClient::new(&login.url, &login.secret)?);
        let org = client.org().to_owned();
        let cache = resolve_replica_folder(&login, &org, true);
        tokio::fs::create_dir_all(&cache).await.map_err(ConnectionError::FolderNotCreated)?;
        let shared = Arc::new(SharedScope::new_cloud(cache));
        let location = format!("turso-cloud://{org}");
        let mut session = Self::new(shared, true, AuthMode::Cloud, location, Some(org));
        session.cloud = Some(client.clone());
        session.credentials = Some(Credentials::new(login.clone()));
        session.can_create_namespace = true;
        session.can_create_database = true;
        session.can_manage_users = true;
        session.can_initialize = true;

        match client.list_groups().await {
            Ok(groups) => {
                if let Some(primary) = groups.iter().find(|g| !g.primary.is_empty()).map(|g| g.primary.clone()) {
                    session.cloud_default_location = primary;
                }
                let mut names: Vec<String> = groups.into_iter().map(|g| g.name).collect();
                names.sort();
                session.namespaces = names;
            }
            Err(error) => {
                let cached = crud::list_namespaces(session.shared_scope()).unwrap_or_default();
                if cached.is_empty() {
                    return Err(error);
                }
                tracing::warn!("turso cloud unreachable, opening cached org offline: {error}");
                session.shared.mark_offline(error.to_string());
                session.notice = Some(Notice::Offline);
                session.namespaces = cached;
            }
        }

        // Auto-select the requested namespace (or the sole group, e.g. `default`) so the user lands
        // directly on their databases.
        let initial_ns = if !login.namespace.trim().is_empty() && session.namespaces.iter().any(|n| n == login.namespace.trim()) {
            Some(login.namespace.trim().to_owned())
        } else if session.namespaces.len() == 1 {
            session.namespaces.first().cloned()
        } else {
            None
        };
        if let Some(ns) = initial_ns {
            session.select_namespace(ns).await?;
            let wanted_db = login.database.trim();
            if !wanted_db.is_empty() && session.databases.iter().any(|d| d == wanted_db) {
                session.select_database(wanted_db.to_owned()).await?;
            }
        }
        Ok(session)
    }
}

/// The name of the database a Turso Cloud URL points at (`libsql://obra-org.turso.io` → `obra-org`).
fn database_name(url: &str) -> String {
    let without_query = url.split(['?', '#']).next().unwrap_or(url);
    let last = without_query.trim_end_matches('/').rsplit('/').next().unwrap_or_default();
    let name = last.split('.').next().unwrap_or_default();
    sanitize(name)
}

fn sanitize(name: &str) -> String {
    let mut out: String = name.chars().map(|c| if c.is_alphanumeric() || matches!(c, '_' | '-') { c } else { '-' }).collect();
    if out.is_empty() {
        out.push_str("remote");
    }
    out
}

/// Resolves the local replica folder for a remote login:
/// - If the user chose a custom `replica_dir`:
///   - Reuses it directly if it already ends with `slug` or already holds `<group>/<db>.db` replicas.
///   - Otherwise creates `<replica_dir>/<slug>`.
/// - If no custom folder is set, uses the default `<LOCALAPPDATA>/Metra/turso/[org/]<slug>`.
fn resolve_replica_folder(login: &RemoteLogin, slug: &str, is_org: bool) -> PathBuf {
    if let Some(custom) = login.replica_dir.as_deref().filter(|p| !p.as_os_str().is_empty()) {
        let same_leaf = custom
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case(slug));
        if same_leaf || folder_has_replicas(custom) {
            return custom.to_path_buf();
        }
        return custom.join(slug);
    }
    let root = default_replica_root();
    if is_org { root.join("org").join(slug) } else { root.join(slug) }
}

/// Returns `true` when `dir` already contains `<group>/<db>.db` replica files directly inside it.
fn folder_has_replicas(dir: &std::path::Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir()
            && let Ok(inner) = std::fs::read_dir(&path)
        {
            for file in inner.flatten() {
                if file.path().extension().is_some_and(|ext| ext == "db") {
                    return true;
                }
            }
        }
    }
    false
}

/// Default folder where Turso Cloud embedded replicas live when the user has not chosen a custom one.
/// Cached once so UI `render()` calls never touch environment variables or allocate repeatedly.
pub fn default_replica_root() -> PathBuf {
    static DEFAULT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DEFAULT
        .get_or_init(|| {
            let base = std::env::var_os("LOCALAPPDATA")
                .or_else(|| std::env::var_os("XDG_CACHE_HOME"))
                .map(PathBuf::from)
                .unwrap_or_else(std::env::temp_dir);
            base.join("Metra").join("turso")
        })
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cloud_url_names_its_database() {
        assert_eq!(database_name("libsql://obra-org.turso.io"), "obra-org");
        assert_eq!(database_name("https://presupuesto.turso.io/"), "presupuesto");
        assert_eq!(database_name("http://localhost:8080"), "localhost-8080");
        assert_eq!(sanitize("mi obra 2026"), "mi-obra-2026");
    }
}
