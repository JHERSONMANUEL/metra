//! An assistant described in YAML: who it is, what it knows about Metra, which part of the
//! context it reads and which operations it may propose. The defaults ship inside Metra; a copy
//! in the user's folder overrides them and is read on every request, so it can be improved
//! without touching code.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use serde::Deserialize;
use std::fmt::Write as _;

/// Assistants that ship with Metra: id and default YAML.
const BUILTIN: &[(&str, &str)] = &[
    ("metrados", include_str!("assistants/metrados.yaml")),
    ("acu", include_str!("assistants/acu.yaml")),
    ("especificaciones", include_str!("assistants/especificaciones.yaml")),
    ("presupuesto", include_str!("assistants/presupuesto.yaml")),
    ("insumos", include_str!("assistants/insumos.yaml")),
    ("cronograma", include_str!("assistants/cronograma.yaml")),
];

/// Knowledge files every profile may list in `shared`: name and default Markdown.
const SHARED: &[(&str, &str)] = &[("base_de_datos", include_str!("assistants/base_de_datos.md"))];

/// A part of `ItemContext` the assistant receives.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ContextPart {
    Project,
    Titles,
    Item,
    Specs,
    Acu,
    Measurements,
    Similar,
    /// This project's inputs with their prices.
    Inputs,
    /// Every title and partida of the budget with its quantity and cost.
    Sheet,
    /// What other projects pay for the same inputs.
    Prices,
    /// Every partida as the schedule has it (days, crews, predecesoras, dates, holgura).
    Schedule,
}

/// A change the assistant may propose. The app turns each one into a validated edit.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Operation {
    Add,
    Update,
    Delete,
    /// Rewrite a text whole (specifications).
    Replace,
    /// Change the partida's productivity and hours per day.
    Yield,
}

impl Operation {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::Update => "update",
            Self::Delete => "delete",
            Self::Replace => "replace",
            Self::Yield => "yield",
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssistantProfile {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub model: String,
    #[serde(default = "default_effort")]
    pub effort: String,
    pub context: Vec<ContextPart>,
    pub operations: BTreeMap<Operation, String>,
    pub system: String,
    #[serde(default)]
    pub knowledge: String,
    /// Whether the assistant may search the web (prices, yields...): `false`, `true`, or
    /// `when_asked`, only for requests that say one of `web_words`. Only through Claude Code;
    /// it takes longer and uses more of the plan.
    #[serde(default)]
    pub web: Web,
    #[serde(default = "default_web_words")]
    pub web_words: Vec<String>,
    /// The ways a request can be made, each with the hint the chat shows for it. The first
    /// listed is not special: the chat always starts in `real`.
    #[serde(default = "default_modes")]
    pub modes: BTreeMap<Mode, String>,
    /// Knowledge files (`<name>.md` in the same folder) read before this profile, so every
    /// assistant knows the data model and operations without repeating them.
    #[serde(default = "default_shared")]
    pub shared: Vec<String>,
    /// The text of `shared`, filled by `load`.
    #[serde(skip)]
    pub shared_text: String,
    /// The instructions for another AI (ChatGPT, Gemini...) when the data is exported instead of
    /// sent: `{schema}`, `{request}` and `{data}` are filled in. Empty: the assistant has none.
    #[serde(default)]
    pub export: String,
    /// What `export` asks for when the user asks for nothing in particular.
    #[serde(default)]
    pub export_request: String,
    /// The usual requests, one click each, by name (`complete`, `links`...).
    #[serde(default)]
    pub requests: BTreeMap<String, String>,
}

/// How a request is meant: with the user's own data, as a test with assumed values, or from
/// the web.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    // The chat lists them in this order: real data first, then the web, then a test.
    Real,
    Web,
    Test,
}

impl Mode {
    pub const ALL: [Mode; 3] = [Mode::Real, Mode::Web, Mode::Test];

    /// The line that tells the assistant which mode the request is in.
    pub fn instruction(self) -> &'static str {
        match self {
            Mode::Real => "Modo: DATOS REALES. Usa solo los datos que doy o que constan en el contexto; no inventes valores.",
            Mode::Test => "Modo: PRUEBA. Puedes asumir valores razonables; márcalos como estimados y dilo en las notas.",
            Mode::Web => "Modo: INTERNET. Busca en internet lo que haga falta y cita en las notas la fuente y la fecha de cada dato.",
        }
    }
}

fn default_modes() -> BTreeMap<Mode, String> {
    BTreeMap::from([(Mode::Real, "Pega tus datos o pide lo que necesites.".to_string())])
}

/// Why an assistant's profile does not load. Messages are data: the interface words them
/// (`profile_in_words`); the `Display` texts are for the log.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProfileError {
    #[error("there is no assistant called {0}")]
    UnknownAssistant(String),
    /// The YAML does not read: the parser's detail.
    #[error("the YAML could not be read: {0}")]
    Yaml(String),
    /// A copy in the user's folder does not work; `problem` says what.
    #[error("{path}: {problem}")]
    File { path: String, problem: Box<ProfileError> },
    /// `shared` names a file that the folder does not have.
    #[error("`shared` names {0}, which is not in the folder")]
    SharedMissing(String),
    #[error("effort {0:?} is not valid (low, medium, high, xhigh or max)")]
    Effort(String),
    #[error("operations cannot be empty")]
    NoOperations,
    #[error("system cannot be empty")]
    NoSystem,
    #[error("modes must include real, the mode the chat starts with")]
    NoRealMode,
    #[error("modes include web, but web is false")]
    WebWithoutWeb,
    #[error("web {0:?} is not valid (false, true or when_asked)")]
    WebValue(String),
}

/// When an assistant may search the web.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Web {
    #[default]
    Never,
    Always,
    WhenAsked,
}

impl<'de> Deserialize<'de> for Web {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Flag(bool),
            Mode(String),
        }
        match Raw::deserialize(deserializer)? {
            Raw::Flag(true) => Ok(Web::Always),
            Raw::Flag(false) => Ok(Web::Never),
            Raw::Mode(mode) => match mode.trim() {
                "when_asked" => Ok(Web::WhenAsked),
                "always" => Ok(Web::Always),
                "never" => Ok(Web::Never),
                other => Err(serde::de::Error::unknown_variant(other, &["when_asked", "always", "never"])),
            },
        }
    }
}

fn default_web_words() -> Vec<String> {
    ["internet", "web", "busca", "buscar", "en línea", "online", "google", "cotiza", "mercado"].map(String::from).to_vec()
}

fn default_shared() -> Vec<String> {
    vec!["base_de_datos".into()]
}

/// The user's copy of `<name>.<extension>` in `folder`, else `builtin`, written there so the
/// user can find and edit it.
fn read_or_write(folder: &Path, file: &str, builtin: &str) -> String {
    let path = folder.join(file);
    match std::fs::read_to_string(&path) {
        Ok(text) => text,
        // Only a missing file is written: one that can't be read now (UTF-16, locked by an
        // antivirus) is the user's and is never overwritten.
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => builtin.to_string(),
        Err(_) => {
            // Best effort: without a writable folder the default still works.
            let _ = std::fs::create_dir_all(folder).and_then(|_| std::fs::write(&path, builtin));
            builtin.to_string()
        }
    }
}

fn default_effort() -> String {
    "medium".into()
}

impl AssistantProfile {
    pub fn parse(text: &str) -> Result<Self, ProfileError> {
        let value: serde_norway::Value = serde_norway::from_str(text).map_err(|e| ProfileError::Yaml(e.to_string()))?;
        // Checked on the value, so the error names the bad value (the deserializer only says it is bad).
        if let Some(web) = value.get("web").and_then(serde_norway::Value::as_str)
            && !matches!(web.trim(), "when_asked" | "always" | "never")
        {
            return Err(ProfileError::WebValue(web.trim().to_owned()));
        }
        let profile: Self = serde_norway::from_value(value).map_err(|e| ProfileError::Yaml(e.to_string()))?;
        if !["low", "medium", "high", "xhigh", "max"].contains(&profile.effort.as_str()) {
            return Err(ProfileError::Effort(profile.effort));
        }
        if profile.operations.is_empty() {
            return Err(ProfileError::NoOperations);
        }
        if profile.system.trim().is_empty() {
            return Err(ProfileError::NoSystem);
        }
        if !profile.modes.contains_key(&Mode::Real) {
            return Err(ProfileError::NoRealMode);
        }
        if profile.modes.contains_key(&Mode::Web) && profile.web == Web::Never {
            return Err(ProfileError::WebWithoutWeb);
        }
        Ok(profile)
    }

    /// The default YAML of an assistant that ships with Metra.
    pub fn builtin_text(id: &str) -> Option<&'static str> {
        BUILTIN.iter().find(|(name, _)| *name == id).map(|(_, text)| *text)
    }

    /// Where the user's copy of an assistant lives inside `folder`.
    pub fn path(folder: &Path, id: &str) -> PathBuf {
        folder.join(format!("{id}.yaml"))
    }

    /// The user's copy in `folder` if there is one, else the default, which is also written
    /// there so the user can find and edit it. A broken copy is an error, never ignored.
    pub fn load(folder: &Path, id: &str) -> Result<Self, ProfileError> {
        let builtin = Self::builtin_text(id).ok_or_else(|| ProfileError::UnknownAssistant(id.to_owned()))?;
        let path = Self::path(folder, id).display().to_string();
        let in_file = |problem: ProfileError| ProfileError::File { path: path.clone(), problem: Box::new(problem) };
        let text = read_or_write(folder, &format!("{id}.yaml"), builtin);
        let mut profile = Self::parse(&text).map_err(in_file)?;
        // A copy written before these parts existed takes them from the default.
        if (profile.export.is_empty() || profile.requests.is_empty())
            && let Ok(default) = Self::parse(builtin)
        {
            if profile.export.is_empty() {
                profile.export = default.export;
                profile.export_request = default.export_request;
            }
            if profile.requests.is_empty() {
                profile.requests = default.requests;
            }
        }
        let mut shared = Vec::new();
        for name in &profile.shared {
            let file = format!("{name}.md");
            let text = match SHARED.iter().find(|(known, _)| known == name) {
                Some((_, builtin)) => read_or_write(folder, &file, builtin),
                None => std::fs::read_to_string(folder.join(&file)).map_err(|_| in_file(ProfileError::SharedMissing(file.clone())))?,
            };
            shared.push(text.trim().to_string());
        }
        profile.shared_text = shared.join("\n\n");
        Ok(profile)
    }

    /// Whether this request may search the web. With `when_asked`, only the current request
    /// counts (after "Pedido actual:" when the conversation comes first), not earlier turns.
    pub fn web_for(&self, request: &str) -> bool {
        match self.web {
            Web::Never => false,
            Web::Always => true,
            Web::WhenAsked => {
                // Only the user's words: after the context ("Instrucción del usuario:") and
                // after the earlier turns ("Pedido actual:").
                let asked = request.rsplit_once("Instrucción del usuario:").map_or(request, |(_, asked)| asked);
                let current = asked.rsplit_once("Pedido actual:").map_or(asked, |(_, now)| now).to_lowercase();
                // The INTERNET mode the chat sends, or the user's own words.
                self.modes.contains_key(&Mode::Web) && current.contains(&Mode::Web.instruction().to_lowercase()) || self.web_words.iter().any(|word| current.contains(&word.to_lowercase()))
            }
        }
    }

    pub fn reads(&self, part: ContextPart) -> bool {
        self.context.contains(&part)
    }

    /// The operation named `name` if the profile allows it.
    pub fn operation(&self, name: &str) -> Option<Operation> {
        self.operations.keys().copied().find(|op| op.as_str() == name)
    }

    pub fn allows(&self, operation: Operation) -> bool {
        self.operations.contains_key(&operation)
    }

    /// System prompt: who it is, what it knows about Metra and what it may propose.
    pub fn system_prompt(&self) -> String {
        let mut text = String::new();
        if !self.shared_text.is_empty() {
            text += &self.shared_text;
            text += "\n\n";
        }
        text += self.system.trim();
        if !self.knowledge.trim().is_empty() {
            text += "\n\n";
            text += self.knowledge.trim();
        }
        text += "\n\nOperaciones que puedes proponer (campo op):";
        for (operation, meaning) in &self.operations {
            let _ = write!(text, "\n- {}: {}", operation.as_str(), meaning.trim());
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_builtin_assistant_reads_and_a_user_copy_overrides_it() {
        let folder = metra_core::comun::test_path("ai_profiles");
        let profile = AssistantProfile::load(&folder, "metrados").unwrap();
        assert!(profile.allows(Operation::Delete) && profile.reads(ContextPart::Similar));
        assert!(profile.system_prompt().contains("- delete: Quitar"));
        assert!(profile.system_prompt().starts_with("# Conocimiento compartido"), "the shared knowledge comes first");
        // A shared file the user edits reaches every assistant; one that does not exist is an error.
        std::fs::write(folder.join("base_de_datos.md"), "Mis reglas propias.").unwrap();
        assert!(AssistantProfile::load(&folder, "acu").unwrap().system_prompt().starts_with("Mis reglas propias."));
        let path = AssistantProfile::path(&folder, "acu");
        let edited = std::fs::read_to_string(&path).unwrap().replace("shared: [base_de_datos]", "shared: [base_de_datos, normas]");
        std::fs::write(&path, edited).unwrap();
        assert!(matches!(
            AssistantProfile::load(&folder, "acu").unwrap_err(),
            ProfileError::File { problem, .. } if *problem == ProfileError::SharedMissing("normas.md".into())
        ));
        std::fs::write(folder.join("normas.md"), "RNE E.070").unwrap();
        assert!(AssistantProfile::load(&folder, "acu").unwrap().system_prompt().contains("RNE E.070"));
        // The default was written for the user to edit.
        let path = AssistantProfile::path(&folder, "metrados");
        let edited = std::fs::read_to_string(&path).unwrap().replace("  delete: Quitar la fila existente con el número indicado.\n", "").replace("effort: medium", "effort: high");
        std::fs::write(&path, edited).unwrap();
        let profile = AssistantProfile::load(&folder, "metrados").unwrap();
        assert!(!profile.allows(Operation::Delete));
        assert_eq!(profile.effort, "high");
        // A broken copy names its file instead of being silently replaced.
        std::fs::write(&path, "id: metrados\neffort: rapido\n").unwrap();
        assert!(matches!(AssistantProfile::load(&folder, "metrados").unwrap_err(), ProfileError::File { path, .. } if path.ends_with("metrados.yaml")));
        assert!(AssistantProfile::load(&folder, "nada").is_err());
        // Web: only when the current request asks for it.
        let mut asked = AssistantProfile::parse(AssistantProfile::builtin_text("acu").unwrap()).unwrap();
        assert_eq!(asked.web, Web::WhenAsked);
        assert!(asked.web_for("arma el ACU con rendimientos de INTERNET"));
        assert!(!asked.web_for("Proyecto: Mercado Central\n\nInstrucción del usuario:\narma el ACU de prueba"), "the context does not count");
        assert!(!asked.web_for("Conversación anterior:\n- Usuario: busca en internet\n\nPedido actual:\nsube la cuadrilla a 2"));
        asked.web = Web::Never;
        assert!(!asked.web_for("busca en internet"));
        let bad_web = AssistantProfile::builtin_text("metrados").unwrap().replace("web: false", "web: a veces");
        assert_eq!(AssistantProfile::parse(&bad_web).unwrap_err(), ProfileError::WebValue("a veces".into()));
        let _ = std::fs::remove_dir_all(&folder);
    }
}
