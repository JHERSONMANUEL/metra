//! Technical specifications of a title or partida: the assistant writes or rewrites the text,
//! using what the partida is, contains and costs; the user reviews it before it replaces theirs.

use std::path::Path;

use serde_json::{Value, json};

use crate::{
    AiClient, AiError, PreviewLine, Proposal, Tone, item,
    profile::{AssistantProfile, Operation},
    text,
};
use bix_core::presupuesto::{BudgetChange};
use crate::context::ItemContext;

/// The profile id of this assistant (`especificaciones.yaml`).
pub const PROFILE: &str = "especificaciones";

/// The longest text the sheet keeps (the same limit as typing it).
const MAX_CHARS: usize = 20_000;

fn schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["text", "notes"],
        "properties": {
            "text": { "type": "string", "description": "especificación completa que reemplaza la actual; vacío si no hay que cambiarla" },
            "notes": { "type": "string", "description": "supuestos o datos a confirmar; vacío si no hay" }
        }
    })
}

pub fn parse(profile: &AssistantProfile, answer: &Value, context: &ItemContext) -> Result<Proposal, AiError> {
    let mut proposal = Proposal { answer: String::new(), notes: text(answer, "notes"), dropped: 0, lines: Vec::new(), changes: Vec::new() };
    let written = text(answer, "text");
    if written.is_empty() || written == context.specs.trim() {
        return Ok(proposal);
    }
    if !profile.allows(Operation::Replace) || written.chars().count() > MAX_CHARS {
        proposal.dropped = 1;
        return Ok(proposal);
    }
    let words = written.split_whitespace().count();
    proposal.answer = written.clone();
    proposal.lines.push(PreviewLine {
        tone: if context.specs.trim().is_empty() { Tone::Add } else { Tone::Update },
        label: if context.specs.trim().is_empty() { "Escribir".into() } else { "Reemplazar".into() },
        text: format!("Especificaciones de {} {} ({words} palabras)", context.code, context.name),
        amount: None,
    });
    proposal.changes.push(BudgetChange::SaveSpecs { item: context.id.clone(), text: written });
    Ok(proposal)
}

pub async fn propose(client: &AiClient, folder: &Path, context: &ItemContext, instruction: &str) -> Result<Proposal, AiError> {
    let profile = AssistantProfile::load(folder, PROFILE)?;
    let answer = client.structured(&profile, &item::prompt(&profile, context, instruction), schema()).await?;
    parse(&profile, &answer, context)
}
