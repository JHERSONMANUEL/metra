//! Assistants that work on one part of the budget: measurements, ACU, specifications, the
//! whole sheet, or its schedule (`cronograma`, which proposes task settings, not changes). Each one is a YAML profile (what it knows and may do) plus a module that builds
//! its request from what the database knows, checks the answer and turns it into a `Proposal`:
//! a preview and the `BudgetChange`s that apply it. Nothing is written until the user applies it.
//!
//! What they read of the project (`context`) and their conversations (`memory`) come from
//! the database through `metra_core`'s `BudgetRepository`; the core knows nothing of assistants.
//!
//! The model is reached over the Claude Messages API with raw HTTP (Rust has no official
//! SDK). The key comes from `ANTHROPIC_API_KEY` in the environment and is never stored.

pub mod context;
pub mod memory;
pub mod profile;

use serde_json::{Value, json};
use thiserror::Error;

use metra_comun::rule::Rule;
use profile::{AssistantProfile, ProfileError};

/// What an assistant proposes: what the memory keeps of it and whether it changes anything.
pub trait Answer {
    /// The answer and a summary of what it proposes, as the memory stores it.
    fn summary(&self) -> String;
    /// It proposes changes (else it only answers).
    fn proposes(&self) -> bool;
}

/// How a preview line reads: something added, changed or removed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Add,
    Update,
    Delete,
}

/// One line of what an assistant proposes, as the user reviews it.
#[derive(Clone, Debug)]
pub struct PreviewLine {
    pub tone: Tone,
    pub label: String,
    pub text: String,
    pub amount: Option<f64>,
}

/// Formats an assistant's reply, preview lines, and notes into the memory summary string.
pub fn format_summary(answer: &str, lines: &[PreviewLine], notes: &str) -> String {
    let mut parts = Vec::with_capacity(3);
    if !answer.is_empty() {
        parts.push(answer.to_owned());
    }
    if !lines.is_empty() {
        let mut proposed = String::from("Propuso: ");
        for (at, line) in lines.iter().enumerate() {
            if at > 0 {
                proposed.push_str("; ");
            }
            proposed.push_str(&line.label);
            proposed.push_str(": ");
            proposed.push_str(&line.text);
        }
        parts.push(proposed);
    }
    if !notes.is_empty() {
        parts.push(format!("Notas: {notes}"));
    }
    parts.join("\n")
}

/// The text field of the answer, trimmed.
pub fn text(answer: &Value, key: &str) -> String {
    answer[key].as_str().unwrap_or_default().trim().to_string()
}

const ANTHROPIC_ENDPOINT: &str = "https://api.anthropic.com/v1/messages";
const ANTHROPIC_API_VERSION: &str = "2026-10-21";
/// Routes a refused request to another model chosen by the server.
const FALLBACK_BETA: &str = "server-side-fallback-2026-07-01";
const GEMINI_ENDPOINT_BASE: &str = "https://generativelanguage.googleapis.com/v1beta/models";
const OPENAI_ENDPOINT: &str = "https://api.openai.com/v1/chat/completions";

/// Default Claude model (basic/fastest Haiku).
pub const DEFAULT_MODEL: &str = "claude-haiku-5-5";
/// Claude models offered in Settings, basic/fastest first.
pub const MODELS: [&str; 3] = [DEFAULT_MODEL, "claude-sonnet-5-6", "claude-opus-5-6"];
/// Google Gemini models offered in Settings, basic/fastest first.
pub const GEMINI_MODELS: [&str; 3] = ["gemini-3.5-flash-lite", "gemini-3.8-flash", "gemini-3.1-pro-preview"];
/// OpenAI (ChatGPT) models offered in Settings, basic/fastest first.
pub const OPENAI_MODELS: [&str; 3] = ["gpt-6-luna", "gpt-6.1-terra", "gpt-5.4-mini"];

/// Which AI provider Metra uses, as chosen by the user.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Provider {
    /// Automatically uses whichever configured local CLI or API key is available.
    #[default]
    Auto,
    /// Local Claude Code CLI with the user's own login (Pro or Max plan, no API key).
    ClaudeCode,
    /// Local Google Gemini CLI (`gemini`) with the user's Google account (no API key).
    GeminiCli,
    /// Local OpenAI Codex CLI (`codex`) with the user's ChatGPT Plus/Pro account (no API key).
    #[serde(alias = "codex", alias = "chatgpt-cli")]
    CodexCli,
    /// Anthropic Messages API with the user's API key (Claude).
    Api,
    /// Google Gemini API with the user's API key.
    Gemini,
    /// OpenAI Chat Completions API with the user's API key (ChatGPT).
    #[serde(alias = "openai", alias = "chatgpt")]
    OpenAi,
}

impl Provider {
    /// Parses `METRA_AI_PROVIDER`; anything unrecognized falls back to `Auto`.
    pub fn parse(text: &str) -> Self {
        match text.trim().to_ascii_lowercase().as_str() {
            "api" | "claude" | "anthropic" => Self::Api,
            "claude-code" => Self::ClaudeCode,
            "gemini-cli" => Self::GeminiCli,
            "codex-cli" | "codex" | "chatgpt-cli" => Self::CodexCli,
            "gemini" | "google" => Self::Gemini,
            "openai" | "open-ai" | "chatgpt" => Self::OpenAi,
            _ => Self::Auto,
        }
    }

    /// Whether this provider runs a local CLI using the user's account login (no API key).
    pub const fn is_cli(self) -> bool {
        matches!(self, Self::ClaudeCode | Self::GeminiCli | Self::CodexCli)
    }

    /// Models offered in Settings for this provider.
    pub const fn models(self) -> &'static [&'static str] {
        match self {
            Self::Gemini | Self::GeminiCli => &GEMINI_MODELS,
            Self::OpenAi | Self::CodexCli => &OPENAI_MODELS,
            Self::Auto | Self::Api | Self::ClaudeCode => &MODELS,
        }
    }

    /// Default model for this provider.
    pub const fn default_model(self) -> &'static str {
        self.models()[0]
    }
}
/// The longest an answer may take (a web search of current prices included); past it the
/// request ends with an error and the assistant is free again.
const ANSWER_LIMIT: std::time::Duration = std::time::Duration::from_secs(300);
/// The longest the settings' «Probar» waits.
const CHECK_LIMIT: std::time::Duration = std::time::Duration::from_secs(60);

/// Why an assistant gave no proposal. Messages are data: the interface words them
/// (`ai_in_words` in desktop). The `Display` texts are for the log, in English.
#[derive(Debug, Error)]
pub enum AiError {
    /// The service could not be reached or its answer could not be read (its own words).
    #[error("the AI service could not be reached: {0}")]
    Network(String),
    /// The service answered with an error: its status and message.
    #[error("the AI service answered {status}: {message}")]
    Api { status: u16, message: String },
    #[error("Claude Code did not answer: {0}")]
    ClaudeCode(String),
    #[error("the AI refused this request")]
    Refused,
    #[error("the AI answer was cut short")]
    Truncated,
    /// The answer is not the JSON the request asked for (the parser's detail).
    #[error("the AI answer does not have the expected format: {0}")]
    Format(String),
    #[error("the AI answer has no actions")]
    MissingActions,
    /// What the AI proposed breaks a rule of the budget (for example a title with an ACU).
    #[error("{0:?}")]
    Rule(Rule),
    #[error("{0}")]
    Profile(#[from] ProfileError),
}

/// Which local CLI binary a [`ClaudeCodeCall`] invokes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CliKind {
    Claude,
    Gemini,
    Codex,
}

/// How Metra reaches the configured AI provider.
#[derive(Clone)]
enum Backend {
    /// Anthropic Messages API with an API key (Claude).
    Api { http: reqwest::Client, key: String },
    /// Local Claude Code CLI with the user's own login.
    ClaudeCode(ClaudeCode),
    /// Local Google Gemini CLI with the user's Google account login (no API key).
    GeminiCli(ClaudeCode),
    /// Local OpenAI Codex CLI with the user's ChatGPT Plus/Pro login (no API key).
    CodexCli(ClaudeCode),
    /// Google Gemini REST API with an API key.
    Gemini { http: reqwest::Client, key: String },
    /// OpenAI Chat Completions API with an API key (ChatGPT).
    OpenAi { http: reqwest::Client, key: String },
}

impl Backend {
    /// Returns `true` when `model` belongs to this backend's model family so a profile's
    /// Claude-specific override never gets sent to Gemini or OpenAI.
    fn accepts_model(&self, model: &str) -> bool {
        let lower = model.trim().to_ascii_lowercase();
        match self {
            Self::Api { .. } | Self::ClaudeCode(_) => lower.starts_with("claude"),
            Self::Gemini { .. } | Self::GeminiCli(_) => lower.starts_with("gemini"),
            Self::OpenAi { .. } | Self::CodexCli(_) => lower.starts_with("gpt") || lower.starts_with("o1") || lower.starts_with("o3") || lower.starts_with("o4"),
        }
    }

    fn default_model(&self) -> &'static str {
        match self {
            Self::Api { .. } | Self::ClaudeCode(_) => DEFAULT_MODEL,
            Self::Gemini { .. } | Self::GeminiCli(_) => GEMINI_MODELS[0],
            Self::OpenAi { .. } | Self::CodexCli(_) => OPENAI_MODELS[0],
        }
    }
}

/// The local `claude` program and how this platform runs it. Given by the app (desktop); the
/// core never starts a process, so it builds for any platform (the web has no `claude`).
#[derive(Clone)]
pub struct ClaudeCode {
    pub program: std::path::PathBuf,
    pub run: ClaudeCodeRun,
}

/// Runs `program` for one request and returns what it wrote, or why it could not (its own
/// words). It writes `call.system` to a file of its own named after `call.name`, adds
/// `--system-prompt-file <file>`, sends `call.prompt` on stdin, keeps from the environment no
/// variable `claude_code_drops` names, and gives up (ending what it started) after `call.limit`.
pub type ClaudeCodeRun = fn(&std::path::Path, ClaudeCodeCall) -> std::pin::Pin<Box<dyn Future<Output = Result<ClaudeCodeOutput, String>> + Send>>;

/// One run of a local AI CLI (`claude`, `gemini`, or `codex`), as the core asks for it.
pub struct ClaudeCodeCall {
    pub kind: CliKind,
    pub args: Vec<String>,
    pub system: String,
    pub prompt: String,
    /// Optional JSON schema file payload (used by Codex CLI `--output-schema`).
    pub schema: Option<String>,
    /// Unique per request: two at once (two windows) do not swap their prompts.
    pub name: String,
    pub limit: std::time::Duration,
}

pub struct ClaudeCodeOutput {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Environment variables dropped for a local CLI child so it uses the user's own subscription
/// login rather than billing an API key from the environment.
pub fn cli_drops(kind: CliKind, name: &str) -> bool {
    match kind {
        CliKind::Claude => claude_code_drops(name),
        CliKind::Gemini => ["GEMINI_API_KEY", "GOOGLE_API_KEY"].iter().any(|k| name.eq_ignore_ascii_case(k)),
        CliKind::Codex => ["OPENAI_API_KEY", "OPENAI_BASE_URL"].iter().any(|k| name.eq_ignore_ascii_case(k)),
    }
}

/// A variable of the environment the `claude` child must not see. When Metra itself was started
/// from inside a Claude app, its variables would make this `claude` act as that app's child
/// session and look for the app's login instead of the user's own. Only what says where the
/// login is (`CLAUDE_CONFIG_DIR`) or is the login itself (`CLAUDE_CODE_OAUTH_TOKEN`, from
/// `claude setup-token`) is kept; an API key or token would bill by use instead of the user's
/// login. Case is ignored (Windows names ignore it).
pub fn claude_code_drops(name: &str) -> bool {
    const KEPT: [&str; 2] = ["CLAUDE_CONFIG_DIR", "CLAUDE_CODE_OAUTH_TOKEN"];
    const DROPPED: [&str; 3] = ["ANTHROPIC_BASE_URL", "ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN"];
    let claude = name.get(..6).is_some_and(|start| start.eq_ignore_ascii_case("CLAUDE")) && !KEPT.iter().any(|kept| name.eq_ignore_ascii_case(kept));
    claude || DROPPED.iter().any(|dropped| name.eq_ignore_ascii_case(dropped))
}

/// Multi-provider AI client (Claude, Gemini, ChatGPT). Cheap to clone.
#[derive(Clone)]
pub struct AiClient {
    backend: Backend,
    /// Default model for the active backend; a matching profile `model` overrides it.
    model: Option<String>,
}

impl AiClient {
    /// Builds a client for `provider`: `key` for HTTP APIs (Claude, Gemini, OpenAI), `claude_code`
    /// (looked up lazily only when needed) for local Claude Code, and `model` or the provider's
    /// default. Returns `None` when the chosen provider lacks credentials/binary.
    pub fn new(provider: Provider, key: Option<String>, model: Option<String>, claude_code: impl FnOnce() -> Option<ClaudeCode>) -> Option<Self> {
        let key = key.filter(|key| !key.trim().is_empty());
        let build_http = || {
            reqwest::Client::builder()
                .connect_timeout(std::time::Duration::from_secs(15))
                .timeout(ANSWER_LIMIT)
                .build()
                .ok()
        };
        let backend = match (provider, key) {
            (Provider::ClaudeCode, _) | (Provider::Auto, None) => Backend::ClaudeCode(claude_code()?),
            (Provider::GeminiCli, _) => Backend::GeminiCli(claude_code()?),
            (Provider::CodexCli, _) => Backend::CodexCli(claude_code()?),
            (Provider::Api | Provider::Auto, Some(key)) => Backend::Api { http: build_http()?, key },
            (Provider::Gemini, Some(key)) => Backend::Gemini { http: build_http()?, key },
            (Provider::OpenAi, Some(key)) => Backend::OpenAi { http: build_http()?, key },
            (Provider::Api | Provider::Gemini | Provider::OpenAi, None) => return None,
        };
        let is_cli = matches!(backend, Backend::ClaudeCode(_) | Backend::GeminiCli(_) | Backend::CodexCli(_));
        let custom = model.map(|m| m.trim().to_owned()).filter(|m| !m.is_empty());
        let chosen = if is_cli {
            // For local CLIs, None means "do not pass --model/-m: let the CLI pick its own current default".
            custom
        } else {
            Some(
                custom
                    .filter(|m| backend.accepts_model(m))
                    .unwrap_or_else(|| backend.default_model().to_owned()),
            )
        };
        Some(Self { backend, model: chosen })
    }

    /// As `new`, from environment variables (`METRA_AI_PROVIDER`, provider-specific API key, `METRA_AI_MODEL`).
    pub fn from_env(claude_code: impl FnOnce() -> Option<ClaudeCode>) -> Option<Self> {
        let env = |name: &str| std::env::var(name).ok().filter(|v| !v.trim().is_empty());
        let provider = Provider::parse(&env("METRA_AI_PROVIDER").unwrap_or_default());
        let key = match provider {
            Provider::Gemini => env("GEMINI_API_KEY").or_else(|| env("GOOGLE_API_KEY")),
            Provider::OpenAi => env("OPENAI_API_KEY"),
            Provider::Api | Provider::Auto => env("ANTHROPIC_API_KEY"),
            Provider::ClaudeCode | Provider::GeminiCli | Provider::CodexCli => None,
        };
        Self::new(provider, key, env("METRA_AI_MODEL"), claude_code)
    }

    /// Sends the smallest possible request to verify credentials, model, and network connectivity.
    pub async fn check(&self) -> Result<(), AiError> {
        let model = self.model.as_deref().unwrap_or_else(|| self.backend.default_model());
        match &self.backend {
            Backend::Api { http, key } => {
                let body = json!({ "model": model, "max_tokens": 8, "messages": [{ "role": "user", "content": "ok" }] });
                anthropic_post(http, key, &body, Some(CHECK_LIMIT)).await.map(drop)
            }
            Backend::Gemini { http, key } => {
                let body = json!({
                    "contents": [{ "role": "user", "parts": [{ "text": "ok" }] }],
                    "generationConfig": { "maxOutputTokens": 8 }
                });
                gemini_post(http, key, model, &body, Some(CHECK_LIMIT)).await.map(drop)
            }
            Backend::OpenAi { http, key } => {
                let body = json!({
                    "model": model,
                    "max_completion_tokens": 8,
                    "messages": [{ "role": "user", "content": "ok" }]
                });
                openai_post(http, key, &body, Some(CHECK_LIMIT)).await.map(drop)
            }
            Backend::ClaudeCode(local) => {
                let mut args: Vec<String> = ["-p", "--output-format", "json", "--no-session-persistence", "--strict-mcp-config", "--tools", ""].map(str::to_owned).into();
                if let Some(model) = &self.model {
                    args.extend(["--model".to_owned(), model.clone()]);
                }
                let call = ClaudeCodeCall {
                    kind: CliKind::Claude,
                    args,
                    system: "Responde solo: ok".to_owned(),
                    prompt: "ok".to_owned(),
                    schema: None,
                    name: format!("check-{}", metra_comun::Uuid::new_v4()),
                    limit: CHECK_LIMIT,
                };
                let result = claude_run(local, call).await?;
                if result["is_error"] == true {
                    let reason = result["result"].as_str().or(result["subtype"].as_str()).unwrap_or("sin respuesta");
                    return Err(AiError::ClaudeCode(reason.chars().take(400).collect()));
                }
                Ok(())
            }
            Backend::GeminiCli(local) => {
                let mut args: Vec<String> = ["-p", "Responde solo: ok", "--output-format", "json"].map(str::to_owned).into();
                if let Some(model) = &self.model {
                    args.extend(["-m".to_owned(), model.clone()]);
                }
                let call = ClaudeCodeCall {
                    kind: CliKind::Gemini,
                    args,
                    system: String::new(),
                    prompt: String::new(),
                    schema: None,
                    name: format!("check-gemini-{}", metra_comun::Uuid::new_v4()),
                    limit: CHECK_LIMIT,
                };
                let output = (local.run)(&local.program, call).await.map_err(AiError::ClaudeCode)?;
                let stdout = String::from_utf8_lossy(&output.stdout);
                if stdout.trim().is_empty() {
                    let stderr = String::from_utf8_lossy(&output.stderr);
                    return Err(AiError::ClaudeCode(stderr.trim().chars().take(400).collect()));
                }
                Ok(())
            }
            Backend::CodexCli(local) => {
                let mut args: Vec<String> = ["exec", "--skip-git-repo-check", "--sandbox", "read-only"].map(str::to_owned).into();
                if let Some(model) = &self.model {
                    args.extend(["-m".to_owned(), model.clone()]);
                }
                let call = ClaudeCodeCall {
                    kind: CliKind::Codex,
                    args,
                    system: String::new(),
                    prompt: "Responde solo: ok".to_owned(),
                    schema: None,
                    name: format!("check-codex-{}", metra_comun::Uuid::new_v4()),
                    limit: CHECK_LIMIT,
                };
                let output = (local.run)(&local.program, call).await.map_err(AiError::ClaudeCode)?;
                let stdout = String::from_utf8_lossy(&output.stdout);
                if stdout.trim().is_empty() {
                    let stderr = String::from_utf8_lossy(&output.stderr);
                    return Err(AiError::ClaudeCode(stderr.trim().chars().take(400).collect()));
                }
                Ok(())
            }
        }
    }

    /// Human-readable active provider name for the UI.
    pub fn provider(&self) -> &'static str {
        match self.backend {
            Backend::Api { .. } => "Claude (API)",
            Backend::ClaudeCode(_) => "Claude Code",
            Backend::GeminiCli(_) => "Gemini CLI",
            Backend::CodexCli(_) => "ChatGPT (Codex CLI)",
            Backend::Gemini { .. } => "Gemini (API)",
            Backend::OpenAi { .. } => "ChatGPT (API)",
        }
    }

    /// One request for `profile` whose answer must follow `schema` (structured JSON outputs).
    pub async fn structured(&self, profile: &AssistantProfile, prompt: &str, schema: Value) -> Result<Value, AiError> {
        let is_cli = matches!(self.backend, Backend::ClaudeCode(_) | Backend::GeminiCli(_) | Backend::CodexCli(_));
        let model = if is_cli {
            // When the user leaves model empty (automatic), let the CLI choose its own default.
            self.model.clone()
        } else {
            Some(profile.model.trim())
                .filter(|m| !m.is_empty() && self.backend.accepts_model(m))
                .map(str::to_owned)
                .or_else(|| self.model.clone())
        };
        let model_name = model.as_deref().unwrap_or_else(|| self.backend.default_model());
        let web = profile.web_for(prompt) && matches!(self.backend, Backend::ClaudeCode(_));
        let system = format!(
            "{}\n\n{}",
            profile.system_prompt(),
            if web {
                "En este pedido puedes buscar en internet (WebSearch, WebFetch). Cita en las notas la fuente y la fecha de cada dato que tomes de ahí."
            } else {
                "En este pedido no tienes acceso a internet: no digas que buscaste ni cites páginas."
            }
        );
        match &self.backend {
            Backend::Api { http, key } => anthropic_request(http, key, model_name, &system, profile, prompt, schema).await,
            Backend::Gemini { http, key } => gemini_request(http, key, model_name, &system, prompt, schema).await,
            Backend::OpenAi { http, key } => openai_request(http, key, model_name, &system, prompt, schema).await,
            Backend::ClaudeCode(local) => claude_code_request(local, model.as_deref(), system, web, profile, prompt, &schema).await,
            Backend::GeminiCli(local) => gemini_cli_request(local, model.as_deref(), &system, profile, prompt, &schema).await,
            Backend::CodexCli(local) => codex_cli_request(local, model.as_deref(), &system, profile, prompt, &schema).await,
        }
    }
}

async fn read_json_response(mut response: reqwest::Response) -> Result<(reqwest::StatusCode, Value), AiError> {
    const MAX_API_BYTES: usize = 8 << 20;
    let status = response.status();
    let mut bytes = Vec::with_capacity(response.content_length().unwrap_or(4096).min(MAX_API_BYTES as u64) as usize);
    while let Some(chunk) = response.chunk().await.map_err(|e| AiError::Network(e.to_string()))? {
        if bytes.len().saturating_add(chunk.len()) > MAX_API_BYTES {
            return Err(AiError::Network("respuesta de API demasiado grande".into()));
        }
        bytes.extend_from_slice(&chunk);
    }
    let answer: Value = serde_json::from_slice(&bytes).map_err(|e| AiError::Format(e.to_string()))?;
    Ok((status, answer))
}

async fn anthropic_request(http: &reqwest::Client, key: &str, model: &str, system: &str, profile: &AssistantProfile, prompt: &str, schema: Value) -> Result<Value, AiError> {
    let body = json!({
        "model": model,
        "max_tokens": 16000,
        "system": system,
        "messages": [{ "role": "user", "content": prompt }],
        "output_config": {
            "effort": profile.effort,
            "format": { "type": "json_schema", "schema": schema }
        },
        "fallbacks": "default"
    });
    read_structured(&anthropic_post(http, key, &body, None).await?)
}

async fn anthropic_post(http: &reqwest::Client, key: &str, body: &Value, timeout: Option<std::time::Duration>) -> Result<Value, AiError> {
    let mut req = http
        .post(ANTHROPIC_ENDPOINT)
        .header("x-api-key", key)
        .header("anthropic-version", ANTHROPIC_API_VERSION)
        .header("anthropic-beta", FALLBACK_BETA)
        .json(body);
    if let Some(limit) = timeout {
        req = req.timeout(limit);
    }
    let response = req.send().await.map_err(|e| AiError::Network(e.to_string()))?;
    let (status, answer) = read_json_response(response).await?;
    if !status.is_success() {
        let message = answer["error"]["message"].as_str().unwrap_or("error desconocido").to_string();
        return Err(AiError::Api { status: status.as_u16(), message });
    }
    Ok(answer)
}

async fn gemini_request(http: &reqwest::Client, key: &str, model: &str, system: &str, prompt: &str, mut schema: Value) -> Result<Value, AiError> {
    strip_schema_meta(&mut schema);
    let body = json!({
        "systemInstruction": { "parts": [{ "text": system }] },
        "contents": [{ "role": "user", "parts": [{ "text": prompt }] }],
        "generationConfig": {
            "maxOutputTokens": 16000,
            "responseMimeType": "application/json",
            "responseJsonSchema": schema
        }
    });
    read_gemini_structured(&gemini_post(http, key, model, &body, None).await?)
}

async fn gemini_post(http: &reqwest::Client, key: &str, model: &str, body: &Value, timeout: Option<std::time::Duration>) -> Result<Value, AiError> {
    let url = format!("{GEMINI_ENDPOINT_BASE}/{model}:generateContent");
    let mut req = http.post(url).header("x-goog-api-key", key).json(body);
    if let Some(limit) = timeout {
        req = req.timeout(limit);
    }
    let response = req.send().await.map_err(|e| AiError::Network(e.to_string()))?;
    let (status, answer) = read_json_response(response).await?;
    if !status.is_success() {
        let message = answer["error"]["message"].as_str().unwrap_or("error desconocido").to_string();
        return Err(AiError::Api { status: status.as_u16(), message });
    }
    Ok(answer)
}

async fn openai_request(http: &reqwest::Client, key: &str, model: &str, system: &str, prompt: &str, schema: Value) -> Result<Value, AiError> {
    let body = json!({
        "model": model,
        "max_completion_tokens": 16000,
        "messages": [
            { "role": "system", "content": system },
            { "role": "user", "content": prompt }
        ],
        "response_format": {
            "type": "json_schema",
            "json_schema": {
                "name": "metra_response",
                "strict": false,
                "schema": schema
            }
        }
    });
    read_openai_structured(&openai_post(http, key, &body, None).await?)
}

async fn openai_post(http: &reqwest::Client, key: &str, body: &Value, timeout: Option<std::time::Duration>) -> Result<Value, AiError> {
    let mut req = http.post(OPENAI_ENDPOINT).bearer_auth(key).json(body);
    if let Some(limit) = timeout {
        req = req.timeout(limit);
    }
    let response = req.send().await.map_err(|e| AiError::Network(e.to_string()))?;
    let (status, answer) = read_json_response(response).await?;
    if !status.is_success() {
        let message = answer["error"]["message"].as_str().unwrap_or("error desconocido").to_string();
        return Err(AiError::Api { status: status.as_u16(), message });
    }
    Ok(answer)
}

/// Removes top-level `$schema` metadata that Gemini's `responseJsonSchema` rejects.
fn strip_schema_meta(value: &mut Value) {
    if let Some(obj) = value.as_object_mut() {
        obj.remove("$schema");
    }
}

fn read_gemini_structured(answer: &Value) -> Result<Value, AiError> {
    let Some(candidate) = answer["candidates"].as_array().and_then(|c| c.first()) else {
        if answer["promptFeedback"]["blockReason"].is_string() {
            return Err(AiError::Refused);
        }
        return Err(AiError::Format("respuesta sin candidatos".into()));
    };
    match candidate["finishReason"].as_str() {
        Some("SAFETY" | "RECITATION" | "PROHIBITED_CONTENT" | "BLOCKLIST") => return Err(AiError::Refused),
        Some("MAX_TOKENS") => return Err(AiError::Truncated),
        _ => {}
    }
    let text = candidate["content"]["parts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|part| part.get("thought") != Some(&Value::Bool(true)))
        .filter_map(|part| part["text"].as_str())
        .collect::<String>();
    serde_json::from_str(text.trim()).map_err(|e| AiError::Format(e.to_string()))
}

fn read_openai_structured(answer: &Value) -> Result<Value, AiError> {
    let Some(choice) = answer["choices"].as_array().and_then(|c| c.first()) else {
        return Err(AiError::Format("respuesta sin opciones".into()));
    };
    if choice["message"]["refusal"].as_str().is_some_and(|r| !r.is_empty()) {
        return Err(AiError::Refused);
    }
    if choice["finish_reason"].as_str() == Some("length") {
        return Err(AiError::Truncated);
    }
    let text = choice["message"]["content"].as_str().unwrap_or_default().trim();
    serde_json::from_str(text).map_err(|e| AiError::Format(e.to_string()))
}

/// `claude -p` with the user's login. It runs in an empty folder of its own, with no tools and
/// no MCP servers, Metra's system prompt in place of Claude Code's, the context on stdin and the
/// answer validated against `schema` (`--json-schema`).
async fn claude_code_request(local: &ClaudeCode, model: Option<&str>, system: String, web: bool, profile: &AssistantProfile, prompt: &str, schema: &Value) -> Result<Value, AiError> {
    let mut args: Vec<String> = ["-p", "--output-format", "json", "--no-session-persistence", "--strict-mcp-config", "--json-schema"].map(str::to_owned).into();
    args.push(schema.to_string());
    if let Some(model) = model {
        args.extend(["--model".to_owned(), model.to_owned()]);
    }
    // No tools, except web search and fetch for a profile that asks for them (current prices).
    if web {
        args.extend(["--tools", "WebSearch,WebFetch", "--allowedTools", "WebSearch,WebFetch", "--max-turns", "12"].map(str::to_owned));
    } else {
        args.extend(["--tools".to_owned(), String::new()]);
    }
    let call = ClaudeCodeCall {
        kind: CliKind::Claude,
        args,
        system,
        prompt: prompt.to_owned(),
        schema: None,
        name: format!("{}-{}", profile.id, metra_comun::Uuid::new_v4()),
        limit: ANSWER_LIMIT,
    };
    read_claude_code(&claude_run(local, call).await?)
}

/// Runs Google's `gemini` CLI using the user's Google account login (no API key).
async fn gemini_cli_request(local: &ClaudeCode, model: Option<&str>, system: &str, profile: &AssistantProfile, prompt: &str, schema: &Value) -> Result<Value, AiError> {
    let mut args: Vec<String> = ["-p", "", "--output-format", "json"].map(str::to_owned).into();
    if let Some(model) = model {
        args.extend(["-m".to_owned(), model.to_owned()]);
    }
    let full_prompt = format!(
        "{system}\n\nIMPORTANTE: Responde ÚNICAMENTE con un objeto JSON válido (sin texto adicional ni bloques markdown) que cumpla estrictamente este esquema JSON:\n{schema}\n\nPedido del usuario:\n{prompt}"
    );
    let call = ClaudeCodeCall {
        kind: CliKind::Gemini,
        args,
        system: String::new(),
        prompt: full_prompt,
        schema: None,
        name: format!("gemini-{}-{}", profile.id, metra_comun::Uuid::new_v4()),
        limit: ANSWER_LIMIT,
    };
    let output = (local.run)(&local.program, call).await.map_err(AiError::ClaudeCode)?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(AiError::ClaudeCode(stderr.trim().chars().take(400).collect()));
    }
    read_gemini_cli_output(trimmed)
}

/// Runs OpenAI's `codex exec` CLI using the user's ChatGPT Plus/Pro login (no API key).
async fn codex_cli_request(local: &ClaudeCode, model: Option<&str>, system: &str, profile: &AssistantProfile, prompt: &str, schema: &Value) -> Result<Value, AiError> {
    let mut args: Vec<String> = ["exec", "--skip-git-repo-check", "--sandbox", "read-only"].map(str::to_owned).into();
    if let Some(model) = model {
        args.extend(["-m".to_owned(), model.to_owned()]);
    }
    let full_prompt = format!("{system}\n\nPedido del usuario:\n{prompt}");
    let call = ClaudeCodeCall {
        kind: CliKind::Codex,
        args,
        system: String::new(),
        prompt: full_prompt,
        schema: Some(schema.to_string()),
        name: format!("codex-{}-{}", profile.id, metra_comun::Uuid::new_v4()),
        limit: ANSWER_LIMIT,
    };
    let output = (local.run)(&local.program, call).await.map_err(AiError::ClaudeCode)?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(AiError::ClaudeCode(stderr.trim().chars().take(400).collect()));
    }
    extract_json_object(trimmed)
}

fn read_gemini_cli_output(stdout: &str) -> Result<Value, AiError> {
    if let Ok(envelope) = serde_json::from_str::<Value>(stdout) {
        if let Some(err) = envelope.get("error").and_then(|e| e.get("message").and_then(Value::as_str).or_else(|| e.as_str())) {
            return Err(AiError::ClaudeCode(err.chars().take(400).collect()));
        }
        if let Some(response) = envelope.get("response").and_then(Value::as_str) {
            return extract_json_object(response);
        }
        if envelope.is_object() && envelope.get("response").is_none() {
            return Ok(envelope);
        }
    }
    extract_json_object(stdout)
}

/// Extracts a JSON object from raw text or a ```json ... ``` fenced block.
fn extract_json_object(raw: &str) -> Result<Value, AiError> {
    let trimmed = raw.trim();
    if let Ok(val) = serde_json::from_str::<Value>(trimmed)
        && val.is_object()
    {
        return Ok(val);
    }
    let unfenced = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```JSON"))
        .or_else(|| trimmed.strip_prefix("```"))
        .and_then(|s| s.trim_start().strip_suffix("```"))
        .map(str::trim)
        .unwrap_or(trimmed);
    if let Ok(val) = serde_json::from_str::<Value>(unfenced)
        && val.is_object()
    {
        return Ok(val);
    }
    if let (Some(start), Some(end)) = (unfenced.find('{'), unfenced.rfind('}'))
        && start < end
        && let Ok(val) = serde_json::from_str::<Value>(&unfenced[start..=end])
    {
        return Ok(val);
    }
    Err(AiError::Format(trimmed.chars().take(240).collect()))
}

/// Runs `call` and reads what `claude` wrote: its JSON result, or why there is none.
async fn claude_run(local: &ClaudeCode, call: ClaudeCodeCall) -> Result<Value, AiError> {
    let output = (local.run)(&local.program, call).await.map_err(AiError::ClaudeCode)?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    serde_json::from_str(stdout.trim()).map_err(|_| {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = if stderr.trim().is_empty() { stdout.trim() } else { stderr.trim() };
        AiError::ClaudeCode(detail.chars().take(400).collect())
    })
}

/// The validated object of a `claude -p --output-format json` result, or why there is none.
fn read_claude_code(result: &Value) -> Result<Value, AiError> {
    match result.get("structured_output") {
        Some(output) if !output.is_null() && result["is_error"] != true => Ok(output.clone()),
        _ => {
            let reason = result["result"].as_str().or(result["subtype"].as_str()).unwrap_or("sin respuesta");
            Err(AiError::ClaudeCode(reason.chars().take(400).collect()))
        }
    }
}
/// The JSON object in the text of a Messages API answer, after checking why it stopped.
fn read_structured(answer: &Value) -> Result<Value, AiError> {
    match answer["stop_reason"].as_str() {
        Some("refusal") => return Err(AiError::Refused),
        Some("max_tokens") => return Err(AiError::Truncated),
        _ => {}
    }
    let text = answer["content"].as_array().into_iter().flatten().filter(|block| block["type"] == "text").filter_map(|block| block["text"].as_str()).collect::<String>();
    serde_json::from_str(&text).map_err(|e| AiError::Format(e.to_string()))
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_code_results_give_their_structured_output_or_the_reason() {
        let ok = json!({ "type": "result", "subtype": "success", "is_error": false, "result": "", "structured_output": { "rows": [] } });
        assert_eq!(read_claude_code(&ok).unwrap(), json!({ "rows": [] }));
        let logged_out = json!({ "type": "result", "subtype": "success", "is_error": true, "result": "Not logged in - Please run /login" });
        assert!(read_claude_code(&logged_out).unwrap_err().to_string().contains("Not logged in"));
        let retries = json!({ "type": "result", "subtype": "error_max_structured_output_retries", "is_error": true });
        assert!(read_claude_code(&retries).unwrap_err().to_string().contains("error_max_structured_output_retries"));
    }

    #[test]
    fn reads_the_text_of_an_answer_and_its_stop_reason() {
        let answer = json!({
            "stop_reason": "end_turn",
            "content": [
                { "type": "thinking", "thinking": "" },
                { "type": "text", "text": "{\"rows\": []}" }
            ]
        });
        assert_eq!(read_structured(&answer).unwrap(), json!({ "rows": [] }));
        assert!(matches!(read_structured(&json!({ "stop_reason": "refusal", "content": [] })), Err(AiError::Refused)));
        assert!(matches!(read_structured(&json!({ "stop_reason": "max_tokens", "content": [] })), Err(AiError::Truncated)));
        let broken = json!({ "stop_reason": "end_turn", "content": [{ "type": "text", "text": "hola" }] });
        assert!(matches!(read_structured(&broken), Err(AiError::Format(_))));
    }

    #[test]
    fn reads_gemini_and_openai_structured_answers() {
        let gem_ok = json!({
            "candidates": [{
                "finishReason": "STOP",
                "content": { "parts": [{ "text": "{\"rows\": [1]}" }] }
            }]
        });
        assert_eq!(read_gemini_structured(&gem_ok).unwrap(), json!({ "rows": [1] }));
        assert!(matches!(read_gemini_structured(&json!({ "candidates": [{ "finishReason": "SAFETY" }] })), Err(AiError::Refused)));
        assert!(matches!(read_gemini_structured(&json!({ "candidates": [{ "finishReason": "MAX_TOKENS" }] })), Err(AiError::Truncated)));

        let oai_ok = json!({
            "choices": [{
                "finish_reason": "stop",
                "message": { "content": "{\"rows\": [2]}" }
            }]
        });
        assert_eq!(read_openai_structured(&oai_ok).unwrap(), json!({ "rows": [2] }));
        assert!(matches!(read_openai_structured(&json!({ "choices": [{ "finish_reason": "stop", "message": { "refusal": "no" } }] })), Err(AiError::Refused)));
        assert!(matches!(read_openai_structured(&json!({ "choices": [{ "finish_reason": "length", "message": { "content": "{" } }] })), Err(AiError::Truncated)));
    }
}