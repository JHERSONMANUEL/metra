//! A remote sign-in remembered on this computer, only when the user asks: the whole login
//! (address, mode, user, password or key, access parameters) encrypted for the current Windows
//! user (`secrets`, DPAPI) in `remembered.bin` next to `config.json`. Another user or computer
//! cannot read it, and it is never written in plain text. One login: the last remembered.

use crate::comun::errores::SessionError;
use std::path::{Path, PathBuf};

use metra_core::conexion::{AuthMode, RemoteLogin};
use serde::{Deserialize, Serialize};

use super::secrets;
use crate::comun::config::config_path;

/// Whether this system can keep it (DPAPI is Windows only): elsewhere the option is hidden.
pub const AVAILABLE: bool = cfg!(windows);

fn path() -> PathBuf {
    config_path().with_file_name("remembered.bin")
}

#[derive(Serialize, Deserialize)]
struct Stored {
    url: String,
    mode: String,
    namespace: String,
    database: String,
    username: String,
    secret: String,
    access: String,
    params: String,
}

pub fn save(login: &RemoteLogin) -> Result<(), SessionError> {
    save_to(&path(), login)
}

fn save_to(path: &Path, login: &RemoteLogin) -> Result<(), SessionError> {
    let stored = Stored {
        url: login.url.clone(),
        mode: login.mode.key().into(),
        namespace: login.namespace.clone(),
        database: login.database.clone(),
        username: login.username.clone(),
        secret: login.secret.clone(),
        access: login.access.clone(),
        params: login.params.clone(),
    };
    let raw = serde_json::to_string(&stored).map_err(SessionError::from)?;
    let protected = secrets::protect(&raw)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(SessionError::from)?;
    }
    crate::comun::write_whole(path, protected).map_err(SessionError::from)
}

/// The remembered login; none when there is none or it cannot be read here (another user,
/// another computer, a damaged file).
pub fn load() -> Option<RemoteLogin> {
    load_from(&path())
}

fn load_from(path: &Path) -> Option<RemoteLogin> {
    let protected = std::fs::read(path).ok()?;
    let stored: Stored = serde_json::from_str(&secrets::reveal(&protected).ok()?).ok()?;
    Some(RemoteLogin {
        url: stored.url,
        mode: AuthMode::from_key(&stored.mode),
        namespace: stored.namespace,
        database: stored.database,
        username: stored.username,
        secret: stored.secret,
        access: stored.access,
        params: stored.params,
    })
}

pub fn exists() -> bool {
    path().exists()
}

pub fn forget() -> Result<(), SessionError> {
    forget_at(&path())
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
        let login = RemoteLogin {
            url: "wss://obra.example:8000".into(),
            mode: AuthMode::Database,
            namespace: "obra".into(),
            database: "a".into(),
            username: "editor".into(),
            secret: "metra-private-test-password".into(),
            access: String::new(),
            params: "{}".into(),
        };
        save_to(&path, &login).unwrap();
        let raw = std::fs::read(&path).unwrap();
        for plain in ["metra-private-test-password", "editor", "obra.example"] {
            assert!(!raw.windows(plain.len()).any(|part| part == plain.as_bytes()), "{plain} is not written in plain text");
        }
        let back = load_from(&path).unwrap();
        assert_eq!((back.url, back.username, back.secret), (login.url, login.username, login.secret));
        assert!(back.mode == AuthMode::Database && back.database == "a");

        let mut damaged = raw;
        damaged[0] ^= 1;
        std::fs::write(&path, damaged).unwrap();
        assert!(load_from(&path).is_none(), "a file it cannot read is no login");
        forget_at(&path).unwrap();
        assert!(!path.exists());
        forget_at(&path).unwrap();
    }
}
