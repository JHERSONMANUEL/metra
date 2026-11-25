use crate::comun::errores::SessionError;
use std::{
    fs::OpenOptions,
    net::{Ipv4Addr, TcpListener, UdpSocket},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use super::server::ServerSession;
use metra_core::conexion::{AuthMode, RemoteLogin};

pub mod process;
pub mod registry;
#[cfg(test)]
mod tests;

pub struct HostOptions {
    pub path: PathBuf,
    pub create: bool,
    pub port: u16,
    pub username: String,
    pub password: String,
    pub network: bool,
}

pub struct HostedServer {
    child: Mutex<Option<Child>>,
    /// The process that serves: SurrealDB 4's `surreal.exe` is a launcher that starts
    /// `surreal-db.exe`, so once ready this is whatever listens on the port.
    identity: process::ProcessIdentity,
    port: u16,
    keep_running: AtomicBool,
    pub endpoint: String,
    pub path: PathBuf,
    pub log_path: PathBuf,
    pub network_endpoint: Option<String>,
    username: String,
    password: String,
    connection_key: Mutex<Option<String>>,
    /// The key as saved (DPAPI) for a server found running at start: decrypted only when used,
    /// so it costs nothing at start and is never kept in plain text.
    pub(super) sealed_key: Vec<u8>,
}

impl HostedServer {
    pub async fn start(mut options: HostOptions) -> Result<Arc<Self>, SessionError> {
        if options.create && options.password.is_empty() {
            options.password = metra_core::comun::Uuid::new_v4().to_string();
        }
        let saved_key = if (options.password.starts_with("metra-connect:") || options.password.starts_with("bix-connect:")) && !options.create {
            let mut key = metra_core::conexion::access_key::ConnectionKey::decode(&options.password)?;
            key.url = format!("ws://127.0.0.1:{}", options.port);
            Some(key.encode()?)
        } else {
            None
        };
        if options.port == 0 || options.username.trim().is_empty() || options.password.is_empty() || (options.create && options.password.len() < 8) {
            return Err(t!("host.options_needed").into());
        }
        if options.create && options.path.exists() {
            return Err(t!("host.path_exists").into());
        }
        if !options.create {
            metra_core::conexion::selection::validate_existing_path(&options.path)?;
        }
        let network_endpoint = if options.network {
            let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).map_err(SessionError::from)?;
            // Route discovery only: UDP connect does not transmit a packet.
            socket.connect((Ipv4Addr::new(192, 0, 2, 1), 80)).map_err(|_| t!("host.no_network_address"))?;
            Some(format!("ws://{}:{}", socket.local_addr().map_err(SessionError::from)?.ip(), options.port))
        } else {
            None
        };
        let bind = if options.network { Ipv4Addr::UNSPECIFIED } else { Ipv4Addr::LOCALHOST };
        let reservation = TcpListener::bind((bind, options.port)).map_err(|_| t!("host.port_busy", port = options.port).to_string())?;
        let executable = find_executable()?;
        let log_path = options.path.with_extension("log");
        // Appended run after run; past 10 MB it starts over, so it never fills the disk.
        let full = std::fs::metadata(&log_path).is_ok_and(|meta| meta.len() > 10 << 20);
        let log = OpenOptions::new().create(true).write(true).append(!full).truncate(full).open(&log_path).map_err(SessionError::from)?;
        let mut command = Command::new(executable);
        command
            .args(["start", "--no-banner", "--log", "warn", "--bind"])
            .arg(format!("{bind}:{}", options.port))
            .arg(format!("surrealkv://{}", options.path.to_string_lossy().replace('\\', "/")))
            .env("SURREAL_USER", &options.username)
            .env("SURREAL_PASS", if saved_key.is_some() { metra_core::comun::Uuid::new_v4().to_string() } else { options.password.clone() })
            .env_remove("SURREAL_UNAUTHENTICATED")
            .env_remove("SURREAL_IMPORT_FILE")
            .stdin(Stdio::null())
            .stdout(Stdio::from(log.try_clone().map_err(SessionError::from)?))
            .stderr(Stdio::from(log));
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        drop(reservation);
        let child = command.spawn().map_err(|e| t!("host.not_started", error = e).to_string())?;
        let identity = match process::ProcessIdentity::capture(child.id()) {
            Ok(identity) => identity,
            Err(error) => {
                let mut child = child;
                let _ = child.kill();
                let _ = child.wait();
                return Err(error);
            }
        };
        let server = Arc::new(Self {
            child: Mutex::new(Some(child)),
            identity,
            port: options.port,
            keep_running: AtomicBool::new(false),
            endpoint: format!("ws://127.0.0.1:{}", options.port),
            path: options.path,
            log_path,
            network_endpoint,
            username: options.username,
            password: options.password,
            connection_key: Mutex::new(saved_key),
            sealed_key: Vec::new(),
        });
        let mut last_error = String::new();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        while tokio::time::Instant::now() < deadline {
            if !server.is_running()? && process::ProcessIdentity::listening_on(server.port).is_none() {
                return Err(t!("host.ended_early", log = server.log_path.display()).into());
            }
            match tokio::time::timeout(Duration::from_secs(2), server.connect()).await {
                Ok(Ok(session)) => {
                    let mut key = metra_core::conexion::access_key::ConnectionKey::decode(&session.create_connection_key(&server.username).await?)?;
                    if let Some(endpoint) = &server.network_endpoint {
                        key.url = endpoint.clone();
                    }
                    let key = key.encode()?;
                    *server.connection_key.lock().map_err(|_| t!("host.key_not_saved"))? = Some(key);
                    // The short-lived session is only used to wait for readiness,
                    // provision initial access, and create the default namespace.
                    // The app connection is an explicit user action after startup.
                    drop(session);
                    // Recorded as the process that listens, not the launcher: it is the one
                    // to watch and to stop, also after Metra is closed and opened again.
                    let Some(serving) = process::ProcessIdentity::listening_on(server.port) else {
                        return Ok(server);
                    };
                    return Ok(match Arc::try_unwrap(server) {
                        Ok(mut inner) => {
                            inner.identity = serving;
                            Arc::new(inner)
                        }
                        Err(server) => server,
                    });
                }
                Ok(Err(error)) => last_error = error.to_string(),
                Err(_) => last_error = t!("host.no_reply").into(),
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        Err(t!("host.not_connected", error = last_error, log = server.log_path.display()).into())
    }

    pub async fn connect(&self) -> Result<ServerSession, SessionError> {
        let key = self.connection_key().map(|key| metra_core::conexion::access_key::ConnectionKey::decode(&key)).transpose()?;
        let mut session = ServerSession::remote(RemoteLogin {
            url: self.endpoint.clone(),
            mode: if key.is_some() { AuthMode::Key } else { AuthMode::Root },
            username: self.username.clone(),
            secret: key.map(|key| key.key).unwrap_or_else(|| self.password.clone()),
            namespace: String::new(),
            database: String::new(),
            access: String::new(),
            params: "{}".into(),
        })
        .await?;
        session.profile.hosted = true;
        session.profile.host_network = self.network_endpoint.is_some();
        session.profile.path = Some(self.path.to_string_lossy().into_owned());
        if session.namespaces.len() == 1 {
            session.select_namespace(session.namespaces[0].clone()).await?;
            if session.databases.len() == 1 {
                session.select_database(session.databases[0].clone()).await?;
            }
        }
        Ok(session)
    }

    pub fn is_running(&self) -> Result<bool, SessionError> {
        self.identity.is_running()
    }

    pub fn keep_running_on_exit(&self, keep: bool) {
        self.keep_running.store(keep, Ordering::SeqCst);
    }

    /// A key to connect with is kept, without copying it.
    pub fn has_connection_key(&self) -> bool {
        !self.sealed_key.is_empty() || self.connection_key.lock().is_ok_and(|key| key.as_deref().is_some_and(|key| !key.is_empty()))
    }

    pub fn connection_key(&self) -> Option<String> {
        if let Some(key) = self.connection_key.lock().ok()?.clone() {
            return Some(key);
        }
        (!self.sealed_key.is_empty()).then(|| super::secrets::reveal(&self.sealed_key).ok()).flatten()
    }

    pub fn owns_session(&self, session: &ServerSession) -> bool {
        let location = session.location().replace("ws://localhost:", "ws://127.0.0.1:");
        session.profile.mode.as_deref() == Some("remote")
            && [Some(self.endpoint.as_str()), self.network_endpoint.as_deref()]
                .into_iter()
                .flatten()
                .any(|endpoint| location.trim_end_matches('/').trim_end_matches("/rpc") == endpoint.trim_end_matches('/'))
    }

    pub fn stop(&self) -> Result<(), SessionError> {
        let mut child = self.child.lock().map_err(|_| t!("host.process_unreachable").to_string())?;
        if let Some(child) = child.as_mut() {
            if child.try_wait().map_err(SessionError::from)?.is_none() {
                child.kill().map_err(SessionError::from)?;
            }
            child.wait().map_err(SessionError::from)?;
        }
        drop(child);
        // The serving process (it may be a child of the launcher killed above), then anything
        // still listening on this server's port: only a SurrealDB process is ever matched.
        if self.identity.is_running().unwrap_or(false) {
            self.identity.stop()?;
        }
        if let Some(serving) = process::ProcessIdentity::listening_on(self.port) {
            serving.stop()?;
        }
        Ok(())
    }
}

impl Drop for HostedServer {
    fn drop(&mut self) {
        if !self.keep_running.load(Ordering::SeqCst) {
            let _ = self.stop();
        }
    }
}

fn find_executable() -> Result<PathBuf, SessionError> {
    if let Some(path) = std::env::var_os("SURREALDB_BIN").map(PathBuf::from) {
        if path.is_file() {
            return Ok(path);
        }
        return Err(t!("host.bad_surrealdb_bin").into());
    }
    let binary = if cfg!(windows) { "surreal.exe" } else { "surreal" };
    let mut candidates = Vec::new();
    if let Some(path) = std::env::var_os("PATH") {
        candidates.extend(std::env::split_paths(&path).map(|p| p.join(binary)));
    }
    if let Some(path) = std::env::var_os("ProgramFiles") {
        candidates.push(PathBuf::from(path).join("SurrealDB").join(binary));
    }
    candidates.into_iter().find(|path| path.is_file()).ok_or_else(|| t!("host.no_surrealdb").into())
}
