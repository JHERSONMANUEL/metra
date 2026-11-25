//! The user's saved settings: `config.json` (last connection, language) and `host.json`.

use crate::errores::SessionError;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub fn config_path() -> PathBuf {
    if let Some(path) = std::env::var_os("BIX_CONFIG_PATH") {
        return PathBuf::from(path);
    }
    // The shell is asked once (SHGetKnownFolderPath reads the registry): Settings asks every frame.
    static DEFAULT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DEFAULT.get_or_init(|| crate::settings_folder().unwrap_or_else(|| ".".into()).join("bix").join("config.json")).clone()
}

/// `config.json` (the last connection and the language) and `host.json`. A field left out takes
/// its default.
#[derive(Clone, Deserialize, Serialize, Default)]
#[serde(default)]
pub struct Config {
    pub mode: Option<String>,
    pub path: Option<String>,
    pub url: Option<String>,
    pub namespace: String,
    pub database: String,
    pub auth_type: Option<String>,
    pub username: Option<String>,
    pub password: Option<String>,
    pub access: Option<String>,
    pub hosted: bool,
    pub host_network: bool,
    pub locale: Option<String>,
    /// How reports are printed: paper, orientation, margins, printer and copies, as last chosen.
    pub print: bix_reports::PrintSettings,
    /// How the budget's sheet looks, level by level (Settings).
    pub sheet_style: crate::estilo::sheet_style::SheetStyle,
    /// The text size of the whole app, in pixels (Settings); none for BIX's own.
    pub text_size: Option<u8>,
    /// How BIX reaches Claude (Settings → IA). The API key is not here: `ia::key`, encrypted.
    pub ai: AiSettings,
    /// The project opened last, and in which database: Proyectos shows it first.
    pub last_project: Option<LastProject>,
}

/// The project opened last: its name and the database it lives in (`place`: where, namespace
/// and database), so another database never shows it.
#[derive(Clone, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
pub struct LastProject {
    pub place: String,
    pub name: String,
}

/// Settings → IA, but for the key.
#[derive(Clone, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
pub struct AiSettings {
    pub provider: bix_ia::Provider,
    /// None: BIX's own (`DEFAULT_MODEL`).
    pub model: Option<String>,
    /// Where `claude` is, when BIX does not find it on its own.
    pub claude_path: Option<String>,
}
/// Cached `(path, config)` so repeated `read_config()` calls never re-read or re-parse JSON on
/// the UI thread. Keyed by path so tests overriding `BIX_CONFIG_PATH` always read their own file.
static CACHE: std::sync::Mutex<Option<(PathBuf, Option<Config>)>> = std::sync::Mutex::new(None);

fn read_config_from_disk(path: &std::path::Path) -> Option<Config> {
    if !path.exists() {
        return None;
    }
    let raw = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(raw.trim_start_matches('\u{feff}')).ok()
}

pub fn read_config() -> Option<Config> {
    let path = config_path();
    let mut cache = CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((cached_path, cached)) = cache.as_ref()
        && *cached_path == path
    {
        return cached.clone();
    }
    let loaded = read_config_from_disk(&path);
    *cache = Some((path, loaded.clone()));
    loaded
}

pub fn save_locale(locale: &str) -> Result<(), SessionError> {
    update_config(|config| config.locale = Some(locale.to_string()))
}

/// Remembers how reports are printed.
pub fn save_print(print: &bix_reports::PrintSettings) -> Result<(), SessionError> {
    update_config(|config| config.print = print.clone())
}

/// Remembers how the budget's sheet looks.
pub fn save_sheet_style(style: crate::estilo::sheet_style::SheetStyle) -> Result<(), SessionError> {
    update_config(|config| config.sheet_style = style)
}

/// Remembers the app's text size (none: BIX's own).
pub fn save_text_size(size: Option<u8>) -> Result<(), SessionError> {
    update_config(|config| config.text_size = size)
}

/// Remembers the project opened last.
pub fn save_last_project(last: LastProject) -> Result<(), SessionError> {
    update_config(|config| config.last_project = Some(last))
}

/// Remembers Settings → IA (the key apart).
pub fn save_ai(ai: AiSettings) -> Result<(), SessionError> {
    update_config(|config| config.ai = ai)
}

/// The print settings saved, or the defaults.
pub fn print_settings() -> bix_reports::PrintSettings {
    read_config().map(|config| config.print).unwrap_or_default()
}

/// Removes the temporary copies a save cut off (power, crash) left beside `config.json`: only
/// stale ones, since another BIX open now may be writing its own.
pub fn clean_leftovers() {
    let path = config_path();
    let (Some(folder), Some(name)) = (path.parent(), path.file_name().and_then(|name| name.to_str())) else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    let prefix = format!("{name}.");
    for entry in entries.flatten() {
        let file = entry.file_name();
        let leftover = file.to_str().is_some_and(|file| file.starts_with(&prefix) && file.ends_with(".tmp"));
        let stale = entry.metadata().and_then(|meta| meta.modified()).is_ok_and(|at| at.elapsed().is_ok_and(|age| age.as_secs() > 60 * 60));
        if leftover && stale {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Reads `config.json`, changes it and writes it back (never with a password in it).
fn update_config(change: impl FnOnce(&mut Config)) -> Result<(), SessionError> {
    // Two saves at once (the sheet style and the language) would each write back what it read,
    // and the later one would drop the other's change.
    static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _writing = WRITING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let path = config_path();
    let mut config = match read_config_from_disk(&path) {
        Some(config) => config,
        None => {
            // A file there that does not read is kept beside it, not written over with defaults.
            if path.exists() {
                let _ = std::fs::copy(&path, path.with_extension("json.bak"));
            }
            Config::default()
        }
    };
    change(&mut config);
    config.password = None;
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let data = serde_json::to_string_pretty(&config).map_err(|e| t!("session.config_not_serialized", error = e).to_string())?;
    // Written beside it and moved over it: a crash halfway leaves the old file, not half of one
    // (read back as nothing, with every setting lost).
    crate::write_whole(&path, data).map_err(|e| t!("session.config_not_saved", error = e).to_string())?;
    *CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some((path, Some(config)));
    Ok(())
}

/// Remembers the connection of `profile` (where and as whom), leaving the rest of the file as
/// it is now: language, printing, sheet style and text size may have changed since it was read.
pub fn save_connection(profile: &Config) -> Result<(), SessionError> {
    update_config(|config| {
        config.mode = profile.mode.clone();
        config.path = profile.path.clone();
        config.url = profile.url.clone();
        config.namespace = profile.namespace.clone();
        config.database = profile.database.clone();
        config.auth_type = profile.auth_type.clone();
        config.username = profile.username.clone();
        config.access = profile.access.clone();
        config.hosted = profile.hosted;
        config.host_network = profile.host_network;
    })
}

pub fn read_host_config() -> Option<Config> {
    let raw = std::fs::read_to_string(config_path().with_file_name("host.json")).ok()?;
    serde_json::from_str(&raw).ok()
}
