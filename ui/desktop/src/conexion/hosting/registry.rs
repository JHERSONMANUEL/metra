use super::{HostOptions, HostedServer, process::ProcessIdentity};
use crate::comun::config;
use crate::comun::errores::SessionError;
use crate::conexion::secrets;
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::AtomicBool},
};

#[derive(Clone, Serialize, Deserialize)]
pub struct ServerProfile {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    pub port: u16,
    pub username: String,
    pub network: bool,
    pub keep_running: bool,
    #[serde(default)]
    pub create: bool,
    #[serde(default)]
    pub(crate) credential: Vec<u8>,
    #[serde(default)]
    pub(crate) process: Option<ProcessIdentity>,
    #[serde(default)]
    pub(crate) network_endpoint: Option<String>,
}

#[derive(Clone)]
pub struct ServerEntry {
    pub profile: ServerProfile,
    pub host: Option<Arc<HostedServer>>,
    /// Whether its process ran when last looked at (`check`): the screen reads this, never
    /// the OS, so drawing a card costs no system call.
    running: bool,
    /// It has a Metra key to connect with (read once, not on every frame).
    has_key: bool,
}

impl ServerProfile {
    pub fn new(name: String, options: &HostOptions, keep_running: bool) -> Self {
        Self {
            id: metra_core::comun::Uuid::new_v4().to_string(),
            name,
            path: options.path.clone(),
            port: options.port,
            username: options.username.clone(),
            network: options.network,
            keep_running,
            create: options.create,
            credential: Vec::new(),
            process: None,
            network_endpoint: None,
        }
    }

    pub fn has_credential(&self) -> bool {
        !self.credential.is_empty()
    }

    pub fn set_network_endpoint(&mut self, endpoint: Option<String>) {
        self.network_endpoint = endpoint;
    }

    pub fn options(&self, credential: String, create: bool) -> Result<HostOptions, SessionError> {
        let password = if !credential.is_empty() {
            credential
        } else if self.has_credential() {
            secrets::reveal(&self.credential)?
        } else {
            String::new()
        };
        Ok(HostOptions { path: self.path.clone(), create, port: self.port, username: self.username.clone(), password, network: self.network })
    }

    pub fn save_credential(&mut self, credential: &str) -> Result<(), SessionError> {
        self.credential = secrets::protect(credential)?;
        Ok(())
    }
}

impl ServerEntry {
    /// A saved server and the handle to its process, looked at once.
    pub fn new(profile: ServerProfile, host: Option<Arc<HostedServer>>) -> Self {
        let mut entry = Self { profile, host, running: false, has_key: false };
        entry.check();
        entry
    }

    /// Whether it ran when last checked: cheap, for drawing.
    pub fn is_running(&self) -> bool {
        self.running
    }

    pub fn has_key(&self) -> bool {
        self.has_key
    }

    /// Looks at the process again (one system call per server) and keeps the answer.
    pub fn check(&mut self) -> bool {
        self.running = self.host.as_ref().is_some_and(|host| host.is_running().unwrap_or(false));
        self.has_key = self.host.as_ref().is_some_and(|host| host.has_connection_key());
        self.running
    }

    pub fn recover(mut profile: ServerProfile) -> Self {
        // A recorded process that ended (or none recorded): the SurrealDB listening on this
        // server's port is adopted, so a server left running can always be stopped from here.
        let mut alive = profile.process.as_ref().is_some_and(|process| process.is_running().unwrap_or(false));
        if !alive && let Some(found) = ProcessIdentity::listening_on(profile.port) {
            profile.process = Some(found);
            alive = true;
        }
        // Keep a handle descriptor even if the credential is unavailable, so a tracked
        // live process can still be stopped safely by its verified identity.
        let host = alive.then(|| profile.process.clone()).flatten().map(|identity| {
            Arc::new(HostedServer {
                child: Mutex::new(None),
                identity,
                port: profile.port,
                keep_running: AtomicBool::new(profile.keep_running),
                endpoint: format!("ws://127.0.0.1:{}", profile.port),
                path: profile.path.clone(),
                log_path: profile.path.with_extension("log"),
                network_endpoint: profile.network_endpoint.clone(),
                username: profile.username.clone(),
                password: String::new(),
                connection_key: Mutex::new(None),
                sealed_key: profile.credential.clone(),
            })
        });
        Self::new(profile, host)
    }

    pub async fn start(mut profile: ServerProfile, options: HostOptions) -> Result<Self, SessionError> {
        let host = HostedServer::start(options).await?;
        profile.save_credential(&host.connection_key().ok_or(t!("host.no_server_key"))?)?;
        profile.process = Some(host.identity.clone());
        profile.network_endpoint = host.network_endpoint.clone();
        profile.create = false;
        // From now, not only once the list is saved: closing Metra keeps it running.
        host.keep_running_on_exit(profile.keep_running);
        Ok(Self::new(profile, Some(host)))
    }

    pub fn stopped(&mut self) {
        self.host = None;
        self.profile.process = None;
        self.running = false;
        self.has_key = false;
    }
}

pub fn same_storage(left: &Path, right: &Path) -> bool {
    fn normalize(path: &Path) -> String {
        let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        path.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase()
    }
    normalize(left) == normalize(right)
}

pub fn load() -> Result<Vec<ServerEntry>, SessionError> {
    load_reusing(&[])
}

pub fn load_reusing(existing: &[ServerEntry]) -> Result<Vec<ServerEntry>, SessionError> {
    let path = config::config_path().with_file_name("servers.json");
    if path.exists() {
        return load_from_reusing(&path, existing);
    }
    // Migrate only the user's real registry, never an arbitrary path passed to load_from.
    if let Some(config) = config::read_host_config().filter(|config| config.hosted)
        && let Some(path_value) = config.path
    {
        let options = HostOptions {
            path: path_value.into(),
            create: false,
            port: config.url.as_deref().and_then(|url| url.rsplit(':').next()?.parse().ok()).unwrap_or(8000),
            username: config.username.unwrap_or_else(|| "metra_admin".into()),
            password: String::new(),
            network: config.host_network,
        };
        let name = options.path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let entries = vec![ServerEntry::recover(ServerProfile::new(name, &options, true))];
        save_to(&path, &entries)?;
        return Ok(entries);
    }
    Ok(Vec::new())
}

#[cfg(test)]
pub fn load_from(path: &Path) -> Result<Vec<ServerEntry>, SessionError> {
    load_from_reusing(path, &[])
}

pub fn load_from_reusing(path: &Path, existing: &[ServerEntry]) -> Result<Vec<ServerEntry>, SessionError> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let raw = std::fs::read(path).map_err(SessionError::from)?;
    let profiles: Vec<ServerProfile> = serde_json::from_slice(&raw).map_err(|_| t!("host.list_invalid").to_string())?;
    Ok(profiles
        .into_iter()
        .map(|profile| {
            let host = existing
                .iter()
                .filter(|entry| entry.profile.id == profile.id)
                .filter_map(|entry| entry.host.as_ref())
                .find(|host| profile.process.as_ref().is_some_and(|process| process.pid == host.identity.pid && process.created == host.identity.created));
            if let Some(host) = host {
                host.keep_running_on_exit(profile.keep_running);
                ServerEntry::new(profile, Some(host.clone()))
            } else {
                ServerEntry::recover(profile)
            }
        })
        .collect())
}

pub fn save(entries: &[ServerEntry]) -> Result<(), SessionError> {
    save_to(&config::config_path().with_file_name("servers.json"), entries)
}

pub fn save_to(path: &Path, entries: &[ServerEntry]) -> Result<(), SessionError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(SessionError::from)?;
    }
    let profiles: Vec<_> = entries.iter().map(|entry| &entry.profile).collect();
    let raw = serde_json::to_vec_pretty(&profiles).map_err(SessionError::from)?;
    crate::comun::write_whole(path, raw).map_err(|e| t!("host.list_not_saved", error = e).into())
}
