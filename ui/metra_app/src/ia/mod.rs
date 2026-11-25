//! What any module needs to use the assistants (`metra_ia`): their errors in words, the
//! `IA` badge, the folder with the user's copies of the assistants and what both chats share
//! (`chat`). The budget's assistant panel is `presupuesto::ia`; the cronograma's, `cronograma::ia`.

pub mod assistant_error;
pub mod chat;
mod claude_code;

use claude_code::claude_code;
use metra_ia::{AiClient, Provider};

use crate::config::{AiSettings, read_config};
use crate::errores::SessionError;
use crate::secrets;

/// The client every assistant uses, built once from Settings → IA (and, for what is not set
/// there, the environment: `METRA_AI_PROVIDER`, `ANTHROPIC_API_KEY`, `METRA_AI_MODEL`). Built again
/// after the settings change (`reset`). `None` inside: no way to Claude.
static CLIENT: std::sync::Mutex<Option<Option<AiClient>>> = std::sync::Mutex::new(None);

fn with_client<R>(f: impl FnOnce(&Option<AiClient>) -> R) -> R {
    let mut client = CLIENT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    f(client.get_or_insert_with(|| build(&read_config().map(|config| config.ai).unwrap_or_default())))
}

/// The client, to send a request with.
pub fn client() -> Option<AiClient> {
    with_client(Clone::clone)
}

/// Which way Metra reaches Claude, for the panels (no copy of the client).
pub fn provider() -> Option<&'static str> {
    with_client(|client| client.as_ref().map(AiClient::provider))
}

/// The settings changed: the client is built again, off the UI thread.
pub fn reset() {
    *CLIENT.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    std::thread::spawn(warm_up);
}

/// Builds the client ahead (reads the settings, decrypts the key, looks for `claude` along the
/// PATH), so the panels that ask `provider()` while drawing never do that work on the UI thread.
pub fn warm_up() {
    with_client(|_| ());
}

/// A client from `settings` and the saved key; what they leave unset comes from the environment.
pub fn build(settings: &AiSettings) -> Option<AiClient> {
    let env = |name: &str| std::env::var(name).ok().filter(|value| !value.trim().is_empty());
    let provider = match settings.provider {
        Provider::Auto => Provider::parse(&env("METRA_AI_PROVIDER").unwrap_or_default()),
        chosen => chosen,
    };
    let key = key().or_else(|| env("ANTHROPIC_API_KEY"));
    let model = settings.model.clone().or_else(|| env("METRA_AI_MODEL"));
    let path = settings.claude_path.as_deref().map(str::trim).filter(|path| !path.is_empty()).map(PathBuf::from);
    AiClient::new(provider, key, model, || claude_code(path))
}

fn key_path() -> PathBuf {
    config_path().with_file_name("ai_key.bin")
}

/// A key is saved: the file alone is looked at, nothing is decrypted (Settings opens with it).
pub fn has_key() -> bool {
    std::fs::metadata(key_path()).is_ok_and(|file| file.len() > 0)
}

/// The saved API key, read back (encrypted for this Windows user: `secrets`, DPAPI).
pub fn key() -> Option<String> {
    std::fs::read(key_path()).ok().and_then(|protected| secrets::reveal(&protected).ok()).filter(|key| !key.trim().is_empty())
}

/// Saves the API key encrypted, or removes it (`None`). Never written in plain text.
pub fn save_key(key: Option<&str>) -> Result<(), SessionError> {
    match key.map(str::trim).filter(|key| !key.is_empty()) {
        Some(key) => {
            let path = key_path();
            if let Some(folder) = path.parent() {
                std::fs::create_dir_all(folder)?;
            }
            crate::write_whole(&path, secrets::protect(key)?).map_err(SessionError::from)
        }
        None => match std::fs::remove_file(key_path()) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        },
    }
}

use std::path::PathBuf;

use gpui_kit::{base::StyledExt, *};
use rust_i18n::t;

use crate::config::config_path;

/// The folder with the user's copies of the assistants (`metrados.yaml`, `base_de_datos.md`...).
pub fn profiles_folder() -> PathBuf {
    config_path().with_file_name("assistants")
}

/// The `IA` badge: a violet-to-blue gradient with a spark, the same wherever it appears.
pub fn assistant_badge() -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap_0p5()
        .px_1p5()
        .py_0p5()
        .rounded_md()
        .bg(linear_gradient(135., linear_color_stop(rgb(0x8b5cf6), 0.), linear_color_stop(rgb(0x3b82f6), 1.)))
        .text_color(rgb(0xffffff))
        .text_xs()
        .font_semibold()
        .shadow_sm()
        .child("✦")
        .child(t!("ai.badge"))
}
