//! What any module needs to use the assistants (`metra_ia`): their errors in words, the
//! `IA` badge, the folder with the user's copies of the assistants and what both chats share
//! (`chat`). The budget's assistant panel is `presupuesto::ia`; the cronograma's, `cronograma::ia`.

pub mod assistant_error;
pub mod chat;
mod claude_code;

use claude_code::local_cli;
use metra_ia::{AiClient, CliKind, Provider};

use crate::config::{AiSettings, read_config};
use crate::errores::SessionError;
use crate::secrets;

/// The client every assistant uses, built once from Settings → IA (and, for what is not set
/// there, the environment: `METRA_AI_PROVIDER`, `ANTHROPIC_API_KEY`, `METRA_AI_MODEL`). Built again
/// after the settings change (`reset`). `None` inside: no way to Claude.
static CLIENT: std::sync::Mutex<Option<Option<AiClient>>> = std::sync::Mutex::new(None);

/// Non-blocking snapshot of the active provider name for GPUI `render()` frames.
/// Updated right after `build()` completes so `render()` never blocks on mutexes, disk, or PATH scans.
static PROVIDER_NAME: std::sync::RwLock<Option<&'static str>> = std::sync::RwLock::new(None);

fn publish_provider(client: &Option<AiClient>) {
    let label = client.as_ref().map(AiClient::provider);
    *PROVIDER_NAME.write().unwrap_or_else(std::sync::PoisonError::into_inner) = label;
}

fn ensure_client() -> Option<AiClient> {
    {
        let guard = CLIENT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(existing) = guard.as_ref() {
            return existing.clone();
        }
    }
    // Build completely off-lock (reads config, DPAPI-decrypts key, scans PATH for claude).
    let built = build(&read_config().map(|config| config.ai).unwrap_or_default());
    publish_provider(&built);
    let mut guard = CLIENT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    *guard = Some(built.clone());
    built
}

/// The client, to send a request with.
pub fn client() -> Option<AiClient> {
    ensure_client()
}

/// Which way Metra reaches Claude, for the panels (lock-free/non-blocking during `render()`).
pub fn provider() -> Option<&'static str> {
    PROVIDER_NAME.try_read().ok().and_then(|guard| *guard)
}

/// The settings changed: the client is built again, off the UI thread.
pub fn reset() {
    *CLIENT.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    *PROVIDER_NAME.write().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    std::thread::spawn(warm_up);
}

/// Builds the client ahead (reads the settings, decrypts the key, looks for `claude` along the
/// PATH), so the panels that ask `provider()` while drawing never do that work on the UI thread.
pub fn warm_up() {
    let _ = ensure_client();
}

/// A client from `settings` and the saved encrypted keys; what they leave unset comes from the
/// environment (`METRA_AI_PROVIDER`, `ANTHROPIC_API_KEY`, `GEMINI_API_KEY`, `OPENAI_API_KEY`,
/// `METRA_AI_MODEL`).
pub fn build(settings: &AiSettings) -> Option<AiClient> {
    let env = |name: &str| std::env::var(name).ok().filter(|value| !value.trim().is_empty());
    let provider = match settings.provider {
        Provider::Auto => Provider::parse(&env("METRA_AI_PROVIDER").unwrap_or_default()),
        chosen => chosen,
    };
    let model = settings.model.clone().or_else(|| env("METRA_AI_MODEL"));
    let path = settings.claude_path.as_deref().map(str::trim).filter(|path| !path.is_empty()).map(PathBuf::from);
    let claude_key = || key_for(Provider::Api).or_else(|| env("ANTHROPIC_API_KEY"));
    let gemini_key = || key_for(Provider::Gemini).or_else(|| env("GEMINI_API_KEY")).or_else(|| env("GOOGLE_API_KEY"));
    let openai_key = || key_for(Provider::OpenAi).or_else(|| env("OPENAI_API_KEY"));

    match provider {
        Provider::ClaudeCode => AiClient::new(Provider::ClaudeCode, None, model, || local_cli(CliKind::Claude, path)),
        Provider::GeminiCli => AiClient::new(Provider::GeminiCli, None, model, || local_cli(CliKind::Gemini, path)),
        Provider::CodexCli => AiClient::new(Provider::CodexCli, None, model, || local_cli(CliKind::Codex, path)),
        Provider::Api => AiClient::new(Provider::Api, claude_key(), model, || None),
        Provider::Gemini => AiClient::new(Provider::Gemini, gemini_key(), model, || None),
        Provider::OpenAi => AiClient::new(Provider::OpenAi, openai_key(), model, || None),
        Provider::Auto => {
            // Prefer installed zero-API local CLIs first, then any configured API key.
            if let Some(cli) = local_cli(CliKind::Claude, path.clone()) {
                AiClient::new(Provider::ClaudeCode, None, model, || Some(cli))
            } else if let Some(cli) = local_cli(CliKind::Gemini, None) {
                AiClient::new(Provider::GeminiCli, None, model, || Some(cli))
            } else if let Some(cli) = local_cli(CliKind::Codex, None) {
                AiClient::new(Provider::CodexCli, None, model, || Some(cli))
            } else if let Some(k) = claude_key() {
                AiClient::new(Provider::Api, Some(k), model, || None)
            } else if let Some(k) = gemini_key() {
                AiClient::new(Provider::Gemini, Some(k), model, || None)
            } else if let Some(k) = openai_key() {
                AiClient::new(Provider::OpenAi, Some(k), model, || None)
            } else {
                None
            }
        }
    }
}

/// Checks whether the local CLI for `kind` is installed on this PC.
pub fn has_cli(kind: CliKind) -> bool {
    claude_code::find(kind).is_some()
}

/// Auto-detected path of the local CLI for `kind`, if installed.
pub fn detected_cli_path(kind: CliKind) -> Option<String> {
    claude_code::find(kind).map(|p| p.to_string_lossy().into_owned())
}

fn key_path_for(provider: Provider) -> PathBuf {
    let file = match provider {
        Provider::Gemini => "ai_key_gemini.bin",
        Provider::OpenAi => "ai_key_openai.bin",
        Provider::Auto | Provider::Api | Provider::ClaudeCode | Provider::GeminiCli | Provider::CodexCli => "ai_key.bin",
    };
    config_path().with_file_name(file)
}

/// Whether an encrypted API key is saved for `provider` (metadata check only, no decryption).
pub fn has_key_for(provider: Provider) -> bool {
    std::fs::metadata(key_path_for(provider)).is_ok_and(|file| file.len() > 0)
}

/// The saved API key for `provider`, decrypted via Windows DPAPI.
pub fn key_for(provider: Provider) -> Option<String> {
    std::fs::read(key_path_for(provider))
        .ok()
        .and_then(|protected| secrets::reveal(&protected).ok())
        .filter(|key| !key.trim().is_empty())
}

/// Saves the API key for `provider` encrypted, or removes it (`None`). Never written in plain text.
pub fn save_key_for(provider: Provider, key: Option<&str>) -> Result<(), SessionError> {
    let path = key_path_for(provider);
    match key.map(str::trim).filter(|key| !key.is_empty()) {
        Some(key) => {
            if let Some(folder) = path.parent() {
                std::fs::create_dir_all(folder)?;
            }
            crate::write_whole(&path, secrets::protect(key)?).map_err(SessionError::from)
        }
        None => match std::fs::remove_file(path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        },
    }
}

/// A Claude API key is saved (compatibility wrapper around [`has_key_for`]).
pub fn has_key() -> bool {
    has_key_for(Provider::Api)
}

/// The saved Claude API key (compatibility wrapper around [`key_for`]).
pub fn key() -> Option<String> {
    key_for(Provider::Api)
}

/// Saves or removes the Claude API key (compatibility wrapper around [`save_key_for`]).
pub fn save_key(key: Option<&str>) -> Result<(), SessionError> {
    save_key_for(Provider::Api, key)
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
