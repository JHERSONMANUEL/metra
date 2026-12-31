//! A remote sign-in remembered on this computer, only when the user asks: the whole login
//! (address, mode, user, password or key, access parameters) encrypted for the current Windows
//! user (`secrets`, DPAPI) in `remembered.bin` next to `config.json`. Another user or computer
//! cannot read it, and it is never written in plain text. One login: the last remembered.

use crate::comun::errores::SessionError;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use metra_conexion::conexion::{AuthMode, RemoteLogin};
use serde::{Deserialize, Serialize};

use super::secrets;
use crate::comun::config::config_path;

/// Whether this system can keep it (DPAPI is Windows only): elsewhere the option is hidden.
pub const AVAILABLE: bool = cfg!(windows);

fn path() -> PathBuf {
    config_path().with_file_name("remembered.turso.bin")
}

#[derive(Clone, Serialize, Deserialize)]
struct Stored {
    url: String,
    mode: String,
    namespace: String,
    database: String,
    username: String,
    secret: String,
    access: String,
    params: String,
    #[serde(default)]
    replica_dir: Option<String>,
}

impl From<&RemoteLogin> for Stored {
    fn from(login: &RemoteLogin) -> Self {
        Self {
            url: login.url.clone(),
            mode: login.mode.key().into(),
            namespace: login.namespace.clone(),
            database: login.database.clone(),
            username: login.username.clone(),
            secret: login.secret.clone(),
            access: login.access.clone(),
            params: login.params.clone(),
            replica_dir: login.replica_dir.as_ref().map(|p| p.to_string_lossy().into_owned()),
        }
    }
}

impl From<Stored> for RemoteLogin {
    fn from(stored: Stored) -> Self {
        Self {
            url: stored.url,
            mode: AuthMode::from_key(&stored.mode),
            namespace: stored.namespace,
            database: stored.database,
            username: stored.username,
            secret: stored.secret,
            access: stored.access,
            params: stored.params,
            replica_dir: stored.replica_dir.filter(|s| !s.trim().is_empty()).map(PathBuf::from),
        }
    }
}

/// Encrypted vault storing one independent last login per remote `AuthMode`
/// (`cloud`, `token`, `member`) plus the most recently used mode.
#[derive(Clone, Default, Serialize, Deserialize)]
struct Vault {
    #[serde(default)]
    last: Option<String>,
    #[serde(default)]
    by_mode: BTreeMap<String, Stored>,
}

/// In-memory cache of the decrypted default vault so switching modes or checking summaries on the
/// UI thread never touches disk or calls Windows DPAPI repeatedly.
static VAULT_CACHE: std::sync::RwLock<Option<Vault>> = std::sync::RwLock::new(None);

fn with_cached_vault<R>(f: impl FnOnce(&Vault) -> R) -> R {
    {
        let guard = VAULT_CACHE.read().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(vault) = guard.as_ref() {
            return f(vault);
        }
    }
    let loaded = load_vault(&path());
    let mut guard = VAULT_CACHE.write().unwrap_or_else(std::sync::PoisonError::into_inner);
    let vault = guard.get_or_insert(loaded);
    f(vault)
}

fn set_cached_vault(vault: Vault) {
    *VAULT_CACHE.write().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(vault);
}

fn load_vault(path: &Path) -> Vault {
    let Ok(protected) = std::fs::read(path) else {
        return Vault::default();
    };
    let Ok(plain) = secrets::reveal(&protected) else {
        return Vault::default();
    };
    if let Ok(vault) = serde_json::from_str::<Vault>(&plain)
        && !vault.by_mode.is_empty()
    {
        return vault;
    }
    // Backward compatibility with single-login `Stored` format.
    if let Ok(legacy) = serde_json::from_str::<Stored>(&plain) {
        let key = legacy.mode.clone();
        let mut by_mode = BTreeMap::new();
        by_mode.insert(key.clone(), legacy);
        return Vault { last: Some(key), by_mode };
    }
    Vault::default()
}

fn write_vault(path: &Path, vault: &Vault) -> Result<(), SessionError> {
    if vault.by_mode.is_empty() {
        return forget_at(path);
    }
    let raw = serde_json::to_string(vault).map_err(SessionError::from)?;
    let protected = secrets::protect(&raw)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(SessionError::from)?;
    }
    crate::comun::write_whole(path, protected).map_err(SessionError::from)
}

pub fn save(login: &RemoteLogin) -> Result<(), SessionError> {
    let p = path();
    let mut vault = with_cached_vault(Clone::clone);
    let key = login.mode.key().to_owned();
    vault.by_mode.insert(key.clone(), Stored::from(login));
    vault.last = Some(key);
    write_vault(&p, &vault)?;
    set_cached_vault(vault);
    Ok(())
}

#[cfg(test)]
fn save_to(path: &Path, login: &RemoteLogin) -> Result<(), SessionError> {
    let mut vault = load_vault(path);
    let key = login.mode.key().to_owned();
    vault.by_mode.insert(key.clone(), Stored::from(login));
    vault.last = Some(key);
    write_vault(path, &vault)
}

/// The most recently remembered remote login across all modes.
pub fn load() -> Option<RemoteLogin> {
    with_cached_vault(|vault| {
        if let Some(last) = &vault.last
            && let Some(stored) = vault.by_mode.get(last)
        {
            return Some(stored.clone().into());
        }
        vault.by_mode.values().next().cloned().map(Into::into)
    })
}

#[cfg(test)]
fn load_from(path: &Path) -> Option<RemoteLogin> {
    let vault = load_vault(path);
    if let Some(last) = &vault.last
        && let Some(stored) = vault.by_mode.get(last)
    {
        return Some(stored.clone().into());
    }
    vault.by_mode.into_values().next().map(Into::into)
}

/// The last remembered login specifically for `mode` (`Cloud`, `Token`, or `Member`).
pub fn load_for_mode(mode: AuthMode) -> Option<RemoteLogin> {
    with_cached_vault(|vault| vault.by_mode.get(mode.key()).cloned().map(Into::into))
}

#[cfg(test)]
fn load_for_mode_from(path: &Path, mode: AuthMode) -> Option<RemoteLogin> {
    let vault = load_vault(path);
    vault.by_mode.get(mode.key()).cloned().map(Into::into)
}

/// Non-secret summaries of all currently remembered remote modes (zero disk I/O after first load).
pub fn saved_summaries() -> Vec<(AuthMode, String)> {
    with_cached_vault(|vault| {
        AuthMode::ALL
            .into_iter()
            .filter_map(|mode| {
                let stored = vault.by_mode.get(mode.key())?;
                let summary = match mode {
                    AuthMode::Cloud => {
                        if stored.database.is_empty() {
                            stored.url.clone()
                        } else {
                            format!("{} · {}", stored.url, stored.database)
                        }
                    }
                    AuthMode::Member => {
                        if stored.username.is_empty() {
                            stored.url.clone()
                        } else {
                            format!("{} @ {}", stored.username, stored.url)
                        }
                    }
                    _ => stored.url.clone(),
                };
                Some((mode, summary))
            })
            .collect()
    })
}

/// Forgets only the remembered login for `mode`, preserving the other remote modes.
pub fn forget_mode(mode: AuthMode) -> Result<(), SessionError> {
    let p = path();
    let mut vault = with_cached_vault(Clone::clone);
    vault.by_mode.remove(mode.key());
    if vault.last.as_deref() == Some(mode.key()) {
        vault.last = vault.by_mode.keys().next().cloned();
    }
    write_vault(&p, &vault)?;
    set_cached_vault(vault);
    Ok(())
}

pub fn exists() -> bool {
    with_cached_vault(|vault| !vault.by_mode.is_empty())
}

pub fn forget() -> Result<(), SessionError> {
    forget_at(&path())?;
    set_cached_vault(Vault::default());
    Ok(())
}

fn forget_at(path: &Path) -> Result<(), SessionError> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn a_remembered_login_is_encrypted_read_back_and_forgotten() {
        let path = crate::comun::test_path("remembered").join("remembered.bin");
        let _ = forget_at(&path);
        let token_login = RemoteLogin {
            url: "libsql://obra-org.turso.io".into(),
            mode: AuthMode::Token,
            namespace: String::new(),
            database: "a".into(),
            username: "editor".into(),
            secret: "metra-private-test-password".into(),
            access: String::new(),
            params: "{}".into(),
            replica_dir: None,
        };
        let cloud_login = RemoteLogin {
            url: "jherson".into(),
            mode: AuthMode::Cloud,
            namespace: String::new(),
            database: "viales".into(),
            username: String::new(),
            secret: "platform-token-secret".into(),
            access: String::new(),
            params: "{}".into(),
            replica_dir: None,
        };
        save_to(&path, &token_login).unwrap();
        save_to(&path, &cloud_login).unwrap();
        let raw = std::fs::read(&path).unwrap();
        for plain in ["metra-private-test-password", "platform-token-secret", "editor", "obra-org.turso.io"] {
            assert!(!raw.windows(plain.len()).any(|part| part == plain.as_bytes()), "{plain} is not written in plain text");
        }
        // Latest is Cloud, while Token is independently preserved.
        let latest = load_from(&path).unwrap();
        assert_eq!(latest.mode, AuthMode::Cloud);
        assert_eq!(latest.url, "jherson");
        let back_token = load_for_mode_from(&path, AuthMode::Token).unwrap();
        assert_eq!((back_token.url, back_token.username, back_token.secret), (token_login.url, token_login.username, token_login.secret));
        assert!(back_token.mode == AuthMode::Token && back_token.database == "a");

        let mut damaged = raw;
        damaged[0] ^= 1;
        std::fs::write(&path, damaged).unwrap();
        assert!(load_from(&path).is_none(), "a file it cannot read is no login");
        forget_at(&path).unwrap();
        assert!(!path.exists());
        forget_at(&path).unwrap();
    }
}
