//! Assistants that work on one part of the budget: measurements, ACU, specifications, the
//! whole sheet, or its schedule (`cronograma`, which proposes task settings, not changes). Each one is a YAML profile (what it knows and may do) plus a module that builds
//! its request from what SurrealDB knows, checks the answer and turns it into a `Proposal`:
//! a preview and the `BudgetChange`s that apply it. Nothing is written until the user applies it.
//!
//! What they read of the project (`context`) and their conversations (`memory`) come from
//! SurrealDB through `metra_core`'s `BudgetRepository`; the core knows nothing of assistants.
//!
//! The model is reached over the Claude Messages API with raw HTTP (Rust has no official
//! SDK). The key comes from `ANTHROPIC_API_KEY` in the environment and is never stored.

pub mod acu;
pub mod budget;
pub mod context;
pub mod cronograma;
pub mod inputs;
mod item;
pub mod measurements;
pub mod memory;
pub mod profile;
pub mod specs;

use serde_json::{Value, json};
use thiserror::Error;

use metra_core::{comun::rule::Rule, presupuesto::BudgetChange};
use profile::{AssistantProfile, ProfileError};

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

/// What an assistant answers: text for the user, and the changes it proposes with their
/// preview. `changes` are the same validated edits the interface makes.
pub struct Proposal {
    pub answer: String,
    /// The model's own notes.
    pub notes: String,
    /// How many proposed changes were left out because they are not valid.
    pub dropped: usize,
    pub lines: Vec<PreviewLine>,
    pub changes: Vec<BudgetChange>,
}

impl Proposal {
    /// What the assistant said and proposed, as the memory keeps it for later requests.
    pub fn summary(&self) -> String {
        format_summary(&self.answer, &self.lines, &self.notes)
    }
}

/// Formats an assistant's reply, preview lines, and notes into the memory summary string.
pub(crate) fn format_summary(answer: &str, lines: &[PreviewLine], notes: &str) -> String {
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
fn text(answer: &Value, key: &str) -> String {
    answer[key].as_str().unwrap_or_default().trim().to_string()
}

const ENDPOINT: &str = "https://api.anthropic.com/v1/messages";
const API_VERSION: &str = "2026-10-21";
/// Routes a refused request to another model chosen by the server.
const FALLBACK_BETA: &str = "server-side-fallback-2026-07-01";
/// The newest Haiku: fast and the cheapest, enough for these focused requests. A profile's
/// `model`, the settings or `METRA_AI_MODEL` choose another.
pub const DEFAULT_MODEL: &str = "claude-haiku-5-5";
/// The models the settings offer, cheapest first.
pub const MODELS: [&str; 3] = [DEFAULT_MODEL, "claude-sonnet-5-5", "claude-opus-5-5"];

/// Which way to reach Claude, as the user chose it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Provider {
    /// The API when there is a key, else Claude Code when it is installed.
    #[default]
    Auto,
    /// The Messages API with the user's key (pay per use).
    Api,
    /// The Claude Code CLI with the user's own login (a Pro or Max plan).
    ClaudeCode,
}

impl Provider {
    /// `api` or `claude-code` (`METRA_AI_PROVIDER`); anything else is `Auto`.
    pub fn parse(text: &str) -> Self {
        match text.trim() {
            "api" => Self::Api,
            "claude-code" => Self::ClaudeCode,
            _ => Self::Auto,
        }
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

/// How Metra reaches Claude.
#[derive(Clone)]
enum Backend {
    /// The Messages API with an API key (pay per use).
    Api { http: reqwest::Client, key: String },
    /// The Claude Code CLI on this computer, with the user's own login (for example a Pro plan).
    ClaudeCode(ClaudeCode),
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

/// One run of `claude -p`, as the core asks for it.
pub struct ClaudeCodeCall {
    pub args: Vec<String>,
    pub system: String,
    pub prompt: String,
    /// Unique per request: two at once (two windows) do not swap their prompts.
    pub name: String,
    pub limit: std::time::Duration,
}

pub struct ClaudeCodeOutput {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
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

/// A Claude client. Cheap to clone.
#[derive(Clone)]
pub struct AiClient {
    backend: Backend,
    /// Default model; a profile's `model` overrides it.
    model: Option<String>,
}

impl AiClient {
    /// A client for `provider`: `key` for the API, `claude_code` (looked for only when needed)
    /// for the local program, `model` or `DEFAULT_MODEL`. `None` when the way chosen is not there.
    pub fn new(provider: Provider, key: Option<String>, model: Option<String>, claude_code: impl FnOnce() -> Option<ClaudeCode>) -> Option<Self> {
        let key = key.filter(|key| !key.trim().is_empty());
        let model = Some(model.filter(|model| !model.trim().is_empty()).unwrap_or_else(|| DEFAULT_MODEL.into()));
        // A request that hangs (network gone) ends with an error instead of thinking forever.
        let api = |key: String| Backend::Api { http: reqwest::Client::builder().connect_timeout(std::time::Duration::from_secs(15)).timeout(ANSWER_LIMIT).build().unwrap_or_default(), key };
        let backend = match (provider, key) {
            (Provider::ClaudeCode, _) | (Provider::Auto, None) => Backend::ClaudeCode(claude_code()?),
            (Provider::Api | Provider::Auto, key) => api(key?),
        };
        Some(Self { backend, model })
    }

    /// As `new`, from the environment: `METRA_AI_PROVIDER`, `ANTHROPIC_API_KEY`, `METRA_AI_MODEL`.
    pub fn from_env(claude_code: impl FnOnce() -> Option<ClaudeCode>) -> Option<Self> {
        let provider = Provider::parse(&std::env::var("METRA_AI_PROVIDER").unwrap_or_default());
        Self::new(provider, std::env::var("ANTHROPIC_API_KEY").ok(), std::env::var("METRA_AI_MODEL").ok(), claude_code)
    }

    /// A request as small as can be: whether Claude answers this way (the key, the login, the
    /// network), and if not, why.
    pub async fn check(&self) -> Result<(), AiError> {
        match &self.backend {
            Backend::Api { http, key } => {
                let body = json!({ "model": self.model.as_deref().unwrap_or(DEFAULT_MODEL), "max_tokens": 8, "messages": [{ "role": "user", "content": "ok" }] });
                api_post(http, key, &body).await.map(drop)
            }
            Backend::ClaudeCode(local) => {
                let mut args: Vec<String> = ["-p", "--output-format", "json", "--no-session-persistence", "--strict-mcp-config", "--tools", ""].map(str::to_owned).into();
                if let Some(model) = &self.model {
                    args.extend(["--model".to_owned(), model.clone()]);
                }
                let call = ClaudeCodeCall { args, system: "Responde solo: ok".to_owned(), prompt: "ok".to_owned(), name: format!("check-{}", metra_core::comun::Uuid::new_v4()), limit: CHECK_LIMIT };
                let result = claude_run(local, call).await?;
                if result["is_error"] == true {
                    let reason = result["result"].as_str().or(result["subtype"].as_str()).unwrap_or("sin respuesta");
                    return Err(AiError::ClaudeCode(reason.chars().take(400).collect()));
                }
                Ok(())
            }
        }
    }

    /// Which way Metra reaches Claude, for the interface.
    pub fn provider(&self) -> &'static str {
        match self.backend {
            Backend::Api { .. } => "API de Anthropic",
            Backend::ClaudeCode(_) => "Claude Code",
        }
    }

    /// One request for `profile` whose answer must follow `schema` (structured outputs). The
    /// web is searched only if the profile allows it for this request and the way to Claude
    /// can (Claude Code); the assistant is told which.
    pub async fn structured(&self, profile: &AssistantProfile, prompt: &str, schema: Value) -> Result<Value, AiError> {
        let model = Some(profile.model.trim()).filter(|m| !m.is_empty()).map(str::to_string).or_else(|| self.model.clone());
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
            Backend::Api { http, key } => api_request(http, key, model.as_deref().unwrap_or(DEFAULT_MODEL), &system, profile, prompt, schema).await,
            Backend::ClaudeCode(local) => claude_code_request(local, model.as_deref(), system, web, profile, prompt, &schema).await,
        }
    }
}

async fn api_request(http: &reqwest::Client, key: &str, model: &str, system: &str, profile: &AssistantProfile, prompt: &str, schema: Value) -> Result<Value, AiError> {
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
    read_structured(&api_post(http, key, &body).await?)
}

/// Posts `body` to the Messages API: the answer, or the service's error.
async fn api_post(http: &reqwest::Client, key: &str, body: &Value) -> Result<Value, AiError> {
    let response = http
        .post(ENDPOINT)
        .header("x-api-key", key)
        .header("anthropic-version", API_VERSION)
        .header("anthropic-beta", FALLBACK_BETA)
        .json(body)
        .send()
        .await
        .map_err(|e| AiError::Network(e.to_string()))?;
    let status = response.status();
    let answer: Value = response.json().await.map_err(|e| AiError::Network(e.to_string()))?;
    if !status.is_success() {
        let message = answer["error"]["message"].as_str().unwrap_or("error desconocido").to_string();
        return Err(AiError::Api { status: status.as_u16(), message });
    }
    Ok(answer)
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
    let call = ClaudeCodeCall { args, system, prompt: prompt.to_owned(), name: format!("{}-{}", profile.id, metra_core::comun::Uuid::new_v4()), limit: ANSWER_LIMIT };
    read_claude_code(&claude_run(local, call).await?)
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
mod store_tests;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::context::{AcuLine, InputLine, ItemContext, SimilarItem};
    use metra_core::comun::RecordId;
    use metra_core::presupuesto::Amount;
    use metra_core::presupuesto::{AcuRow, BudgetItem, BudgetSnapshot, InputType, Measurement, ProjectInput};

    fn number(value: f64) -> Amount {
        Amount::new(value)
    }

    fn measurement(description: &str, count: f64, length: Option<f64>) -> Measurement {
        Measurement { description: description.into(), times: number(1.), count: number(count), length: length.map(number), width: None, height: None, formula: None }
    }

    /// Partida 2.1.1 of "Casa": one measurement row, a peón in its ACU, and the same partida
    /// measured and analysed in "Colegio".
    pub(crate) fn item_context() -> ItemContext {
        ItemContext {
            id: RecordId::new("project_item", "muro"),
            project_id: "projects:casa".into(),
            project: "Casa".into(),
            place: "Wanchaq, Cusco".into(),
            titles: vec!["2 ARQUITECTURA".into(), "2.1 MUROS".into()],
            code: "2.1.1".into(),
            name: "Muro de ladrillo King Kong de soga".into(),
            unit: "m2".into(),
            is_title: false,
            specs: "Mortero 1:4".into(),
            productivity: 10.,
            hours: 8.,
            quantities: vec![measurement("Muro eje B", 1., Some(5.))],
            acu: vec![AcuLine { input: "Peón".into(), kind: "Mano de obra".into(), unit: "hh".into(), quantity: 0., crew: 1., waste: 0. }],
            inputs: vec![
                InputLine { name: "Peón".into(), kind: "Mano de obra".into(), unit: "hh".into(), price: 20. },
                InputLine { name: "Cemento".into(), kind: "Materiales".into(), unit: "bls".into(), price: 30. },
            ],
            similar: vec![SimilarItem {
                project: "Colegio".into(),
                unit: "m2".into(),
                productivity: 8.,
                quantities: vec![measurement("Muro eje A", 2., Some(4.))],
                acu: vec![AcuLine { input: "Ladrillo KK".into(), kind: "Materiales".into(), unit: "und".into(), quantity: 39., crew: 0., waste: 5. }],
            }],
        }
    }

    /// The same partida as loaded: titles 2 and 2.1, the partida, its peón row, and cemento.
    pub(crate) fn snapshot() -> BudgetSnapshot {
        let row = |code: &str, id: &str, title: bool| BudgetItem {
            id: RecordId::new("project_item", id),
            item: id.into(),
            code: code.into(),
            kind: if title { "title" } else { "item" }.into(),
            parent: None,
            unit: if title { String::new() } else { "m2".into() },
            specs: String::new(),
            productivity: number(10.),
            hours_per_day: number(8.),
            total_quantity: number(5.),
            unit_cost: number(16.),
            total_cost: number(80.),
            quantities: Vec::new(),
            steel: Vec::new(),
        };
        let input = |id: &str, name: &str, kind: &str, unit: &str, price: f64| ProjectInput {
            id: RecordId::new("project_input", id),
            input: RecordId::new("input", id),
            name: name.into(),
            price: number(price),
            unit_name: unit.into(),
            type_id: RecordId::new("input_type", kind),
            type_name: kind.into(),
            index: None,
        };
        BudgetSnapshot {
            project: RecordId::new("projects", "casa"),
            sheet: std::sync::Arc::new(metra_core::presupuesto::Sheet {
                items: vec![row("02", "arquitectura", true), row("02.01", "muros", true), row("02.01.01", "muro", false), row("03", "pintura", false)],
                inputs: vec![input("peon", "Peón", "labor", "hh", 20.), input("cemento", "Cemento", "material", "bls", 30.)],
                input_types: Vec::<InputType>::new(),
                acus: vec![AcuRow {
                    id: RecordId::new("project_acu", "peon_muro"),
                    item_id: RecordId::new("project_item", "muro"),
                    input_id: RecordId::new("project_input", "peon"),
                    quantity: number(0.8),
                    crew_size: number(1.),
                    waste: number(0.),
                    labor_base: number(0.),
                    applied_price: number(20.),
                    partial_cost: number(16.),
                }],
                subitems: Vec::new(),
                subs: Vec::new(),
            }),
            overhead: Default::default(),
            footer: Default::default(),
            footer_templates: Default::default(),
            overhead_templates: Default::default(),
            steel_bars: Default::default(),
        }
    }

    fn builtin(id: &str) -> AssistantProfile {
        AssistantProfile::parse(AssistantProfile::builtin_text(id).unwrap()).unwrap()
    }

    #[test]
    fn every_builtin_assistant_reads() {
        for id in [measurements::PROFILE, acu::PROFILE, specs::PROFILE, budget::PROFILE, inputs::PROFILE] {
            builtin(id);
        }
    }

    #[test]
    fn acu_answers_reuse_this_projects_inputs_and_prices() {
        let answer = json!({
            "actions": [
                { "op": "update", "row": 1, "input": "Peón", "type": "labor", "unit": "hh", "price": null, "quantity": null, "crew": 2, "waste": null },
                { "op": "add", "row": null, "input": "cemento", "type": "material", "unit": "kg", "price": 99, "quantity": 0.25, "crew": null, "waste": 5 },
                { "op": "add", "row": null, "input": "Arena gruesa", "type": "material", "unit": "m3", "price": null, "quantity": 0.03, "crew": null, "waste": 10 },
                { "op": "add", "row": null, "input": "Peón", "type": "labor", "unit": "hh", "price": null, "quantity": null, "crew": 1, "waste": null },
                { "op": "add", "row": null, "input": "Oficial", "type": "labor", "unit": "hh", "price": null, "quantity": 3, "crew": null, "waste": null }
            ],
            "productivity": 12,
            "hours": null,
            "notes": ""
        });
        let proposal = acu::parse(&builtin(acu::PROFILE), &answer, &item_context(), &snapshot()).unwrap();
        assert_eq!(proposal.changes.len(), 4, "the peón already in the ACU and a crew row without crew are left out");
        assert_eq!((proposal.notes.as_str(), proposal.dropped), ("", 2));
        let [
            BudgetChange::SaveAcu { crew, .. },
            BudgetChange::AddAcu { input: Some(cemento), price, unit, waste, .. },
            BudgetChange::AddAcu { input: None, price: arena, name, .. },
            BudgetChange::SaveYield { productivity, hours, .. },
        ] = proposal.changes.as_slice()
        else {
            panic!("unexpected changes: {} lines", proposal.lines.len());
        };
        assert_eq!(*crew, 2.);
        assert_eq!((cemento, *price, unit.as_str(), *waste), (&RecordId::new("project_input", "cemento"), 30., "bls", 5.), "an input of the project keeps its price and unit");
        assert_eq!((name.as_str(), *arena), ("Arena gruesa", 0.), "a new input without a price waits for one");
        assert!(proposal.lines[2].text.contains("precio por definir"));
        assert_eq!((*productivity, *hours), (12., 8.));
    }

    #[test]
    fn specs_answers_replace_the_text_only_when_it_changes() {
        let context = item_context();
        let profile = builtin(specs::PROFILE);
        let same = json!({ "text": "Mortero 1:4", "notes": "" });
        assert!(specs::parse(&profile, &same, &context).unwrap().changes.is_empty());
        let written = json!({ "text": "DESCRIPCIÓN\nMuro de ladrillo.", "notes": "Confirmar mortero." });
        let proposal = specs::parse(&profile, &written, &context).unwrap();
        assert!(matches!(proposal.changes.as_slice(), [BudgetChange::SaveSpecs { text, .. }] if text.starts_with("DESCRIPCIÓN")));
        assert_eq!(proposal.lines[0].label, "Reemplazar");
    }

    #[test]
    fn budget_answers_follow_the_sheet() {
        let answer = json!({
            "answer": "Falta la partida de tarrajeo.",
            "actions": [
                { "op": "add", "code": "2.1.2", "kind": "item", "name": "Tarrajeo", "unit": "m2" },
                { "op": "add", "code": "4", "kind": "title", "name": "INSTALACIONES", "unit": "" },
                { "op": "add", "code": "4.1", "kind": "item", "name": "Salida de luz", "unit": "pto" },
                { "op": "add", "code": "5.1", "kind": "item", "name": "Sin título", "unit": "m" },
                { "op": "add", "code": "3.1", "kind": "item", "name": "Dentro de una partida", "unit": "m" },
                { "op": "update", "code": "3", "kind": "item", "name": "Pintura látex", "unit": "" },
                { "op": "delete", "code": "2", "kind": "title", "name": "", "unit": "" },
                { "op": "delete", "code": "2.1", "kind": "title", "name": "", "unit": "" }
            ],
            "notes": ""
        });
        let proposal = budget::parse(&builtin(budget::PROFILE), &answer, &snapshot()).unwrap();
        assert_eq!(proposal.answer, "Falta la partida de tarrajeo.");
        let labels: Vec<_> = proposal.lines.iter().map(|l| l.label.as_str()).collect();
        // 2.1 goes with 2; 2.1.2 has no title left, 5.1 never had one, 3 is a partida.
        assert_eq!(labels, ["Renombrar 3", "Quitar 2", "Título 4", "Partida 4.1"]);
        assert_eq!((proposal.notes.as_str(), proposal.dropped), ("", 3));
        assert!(matches!(&proposal.changes[0], BudgetChange::SaveItem { unit, .. } if unit == "m2"), "a rename keeps the unit it was not given");
    }

    #[test]
    fn claude_code_results_give_their_structured_output_or_the_reason() {
        let ok = json!({ "type": "result", "subtype": "success", "is_error": false, "result": "", "structured_output": { "rows": [] } });
        assert_eq!(read_claude_code(&ok).unwrap(), json!({ "rows": [] }));
        let logged_out = json!({ "type": "result", "subtype": "success", "is_error": true, "result": "Not logged in · Please run /login" });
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
    fn input_answers_change_prices_and_never_remove_what_is_used() {
        use crate::context::{InputRow, InputsContext};
        let row = |id: &str, name: &str, price: f64, uses: usize| InputRow {
            id: RecordId::new("project_input", id),
            name: name.into(),
            kind: "Materiales".into(),
            unit: "bls".into(),
            price,
            uses,
            others: vec![("Colegio".into(), 32.5)],
        };
        let context = InputsContext {
            project_id: "projects:casa".into(),
            project: "Casa".into(),
            place: "Cusco".into(),
            rows: vec![row("cemento", "Cemento", 30., 3), row("yeso", "Yeso", 12., 0), row("cal", "Cal", 8., 2)],
        };
        let profile = builtin(inputs::PROFILE);
        let text = inputs::prompt(&profile, &context, "actualiza el cemento");
        assert!(text.contains("1. Cemento (Materiales, bls) precio 30.00 | usado en 3 filas de ACU | id project_input:cemento | otros proyectos: Colegio 32.50"), "{text}");
        let answer = json!({
            "answer": "El cemento está bajo.",
            "actions": [
                { "op": "update", "row": 1, "name": null, "unit": null, "price": 32.5 },
                { "op": "delete", "row": 2, "name": null, "unit": null, "price": null },
                { "op": "delete", "row": 3, "name": null, "unit": null, "price": null },
                { "op": "update", "row": 3, "name": null, "unit": null, "price": 8 }
            ],
            "notes": "Precio de Colegio."
        });
        let proposal = inputs::parse(&profile, &answer, &context).unwrap();
        assert_eq!(proposal.changes.len(), 2, "cal is used, and its unchanged price changes nothing");
        assert!(matches!(&proposal.changes[0], BudgetChange::SaveInput { price, name, .. } if *price == 32.5 && name == "Cemento"));
        assert!(matches!(&proposal.changes[1], BudgetChange::DeleteInput(id) if *id == RecordId::new("project_input", "yeso")));
        assert_eq!(proposal.lines[0].text, "Cemento · 30.00 → 32.50");
    }
    /// Asks Claude for real (no mocks): run with `cargo test -p metra_core -- --ignored live_`
    /// with `ANTHROPIC_API_KEY` set (Claude Code is the app's: the core starts no process).
    #[tokio::test]
    #[ignore]
    async fn live_measurements_round_trip() {
        let client = AiClient::from_env(|| None).expect("no ANTHROPIC_API_KEY");
        let folder = metra_core::comun::test_path("live_profiles");
        let context = item_context();
        let proposal = measurements::propose(&client, &folder, &context, "Agrega 2 muros de 4.00 m de largo por 2.50 m de alto.").await.unwrap_or_else(|e| panic!("{} failed: {e}", client.provider()));
        println!("via {}: {} · {:?}", client.provider(), proposal.answer, proposal.lines.iter().map(|l| (&l.label, &l.text, l.amount)).collect::<Vec<_>>());
        assert!(!proposal.changes.is_empty(), "no change proposed; notes: {}", proposal.notes);
        let added: f64 = proposal.lines.iter().filter(|l| l.tone == Tone::Add).filter_map(|l| l.amount).sum();
        assert!((added - 20.).abs() < 1e-6, "2 × 4.00 × 2.50 = 20, got {added}");
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// A request without measurements that asks for an example gets estimated rows, marked.
    #[tokio::test]
    #[ignore]
    async fn live_measurements_estimate_on_request() {
        let client = AiClient::from_env(|| None).expect("no ANTHROPIC_API_KEY");
        let folder = metra_core::comun::test_path("live_estimate");
        let proposal = measurements::propose(&client, &folder, &item_context(), "crea metrados random").await.unwrap_or_else(|e| panic!("{} failed: {e}", client.provider()));
        println!("via {}: {:?} · {}", client.provider(), proposal.lines.iter().map(|l| &l.text).collect::<Vec<_>>(), proposal.notes);
        assert!(!proposal.changes.is_empty(), "no rows; notes: {}", proposal.notes);
        assert!(proposal.lines.iter().all(|l| l.text.contains("(estimado)")), "estimates are marked");
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// INTERNET mode: the ACU assistant searches the web and cites where its data came from.
    #[tokio::test]
    #[ignore]
    async fn live_acu_from_the_web() {
        use profile::Mode;
        let client = AiClient::from_env(|| None).expect("no ANTHROPIC_API_KEY");
        let folder = metra_core::comun::test_path("live_acu_web");
        let request = format!("{}\n\narma el ACU de esta partida", Mode::Web.instruction());
        let started = std::time::Instant::now();
        let proposal = acu::propose(&client, &folder, &item_context(), &snapshot(), &request).await.unwrap_or_else(|e| panic!("{} failed: {e}", client.provider()));
        println!("via {} in {:?}: {:?}\nnotes: {}", client.provider(), started.elapsed(), proposal.lines.iter().map(|l| &l.text).collect::<Vec<_>>(), proposal.notes);
        assert!(!proposal.changes.is_empty(), "no changes; notes: {}", proposal.notes);
        let _ = std::fs::remove_dir_all(&folder);
    }
}
