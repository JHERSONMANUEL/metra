//! The inputs of a project: the assistant reviews prices (against what other projects pay and,
//! if its profile allows the web, current market prices), names and units, and proposes new
//! prices, renames, or removing inputs nobody uses. A new price reaches every partida using it.

use std::fmt::Write as _;
use std::path::Path;

use serde_json::{Value, json};

use crate::{
    AiClient, AiError, PreviewLine, Proposal, Tone,
    profile::{AssistantProfile, ContextPart, Operation},
    text,
};
use bix_core::presupuesto::{
    BudgetChange
};
use crate::context::{InputsContext, record_text};

/// The profile id of this assistant (`insumos.yaml`).
pub const PROFILE: &str = "insumos";

fn schema(profile: &AssistantProfile) -> Value {
    let operations: Vec<&str> = profile.operations.keys().filter(|op| matches!(op, Operation::Update | Operation::Delete)).map(|op| op.as_str()).collect();
    let keep = |about: &str| json!({ "type": ["string", "null"], "description": about });
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["answer", "actions", "notes"],
        "properties": {
            "answer": { "type": "string", "description": "respuesta al usuario; breve" },
            "actions": {
                "type": "array",
                "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["op", "row", "name", "unit", "price"],
                    "properties": {
                        "op": { "type": "string", "enum": operations },
                        "row": { "type": "integer", "description": "número del insumo en la lista" },
                        "name": keep("nombre nuevo; null para no cambiarlo"),
                        "unit": keep("unidad nueva; null para no cambiarla"),
                        "price": { "type": ["number", "null"], "description": "precio nuevo; null para no cambiarlo" }
                    }
                }
            },
            "notes": { "type": "string", "description": "fuentes de los precios, supuestos o advertencias; vacío si no hay" }
        }
    })
}

pub fn prompt(profile: &AssistantProfile, context: &InputsContext, instruction: &str) -> String {
    let mut parts = Vec::new();
    for part in &profile.context {
        match part {
            ContextPart::Project if context.place.is_empty() => parts.push(format!("Proyecto: {} (id {})", context.project, context.project_id)),
            ContextPart::Project => parts.push(format!("Proyecto: {} ({}) (id {})", context.project, context.place, context.project_id)),
            ContextPart::Inputs if context.rows.is_empty() => parts.push("El proyecto todavía no tiene insumos.".into()),
            ContextPart::Inputs => {
                let prices = profile.reads(ContextPart::Prices);
                let rows: Vec<_> = context
                    .rows
                    .iter()
                    .enumerate()
                    .map(|(index, row)| {
                        let mut line = format!(
                            "{}. {} ({}, {}) precio {:.2} | {} | id {}",
                            index + 1,
                            row.name,
                            row.kind,
                            row.unit,
                            row.price,
                            if row.uses == 0 { "sin uso".to_string() } else { format!("usado en {} filas de ACU", row.uses) },
                            record_text(&row.id)
                        );
                        if prices && !row.others.is_empty() {
                            let others: Vec<_> = row.others.iter().map(|(project, price)| format!("{project} {price:.2}")).collect();
                            let _ = write!(line, " | otros proyectos: {}", others.join(", "));
                        }
                        line
                    })
                    .collect();
                parts.push(format!("Insumos del proyecto:\n{}", rows.join("\n")));
            }
            _ => {}
        }
    }
    parts.push(format!("Instrucción del usuario:\n{}", instruction.trim()));
    parts.join("\n\n")
}

/// Checks each action against the list and builds the changes. An input in use is never removed.
pub fn parse(profile: &AssistantProfile, answer: &Value, context: &InputsContext) -> Result<Proposal, AiError> {
    let actions = answer["actions"].as_array().ok_or(AiError::MissingActions)?;
    let mut proposal = Proposal { answer: text(answer, "answer"), notes: text(answer, "notes"), dropped: 0, lines: Vec::new(), changes: Vec::new() };
    let mut touched = rustc_hash::FxHashSet::default();
    let mut dropped = 0;
    for action in actions {
        let operation = action["op"].as_str().and_then(|op| profile.operation(op));
        let row = action["row"].as_u64().and_then(|n| usize::try_from(n).ok()?.checked_sub(1)).filter(|index| *index < context.rows.len());
        let (Some(operation), Some(index)) = (operation, row) else {
            dropped += 1;
            continue;
        };
        let input = &context.rows[index];
        if !touched.insert(index) {
            dropped += 1;
            continue;
        }
        match operation {
            Operation::Delete if input.uses == 0 => {
                proposal.lines.push(PreviewLine { tone: Tone::Delete, label: "Quitar".into(), text: input.name.clone(), amount: None });
                proposal.changes.push(BudgetChange::DeleteInput(input.id.clone()));
            }
            Operation::Update => {
                let name = action["name"].as_str().map(str::trim).filter(|n| !n.is_empty()).unwrap_or(&input.name).to_string();
                let unit = action["unit"].as_str().map(str::trim).filter(|u| !u.is_empty()).unwrap_or(&input.unit).to_string();
                let price = action["price"].as_f64().filter(|p| p.is_finite() && *p >= 0.).unwrap_or(input.price);
                let same = name == input.name && unit == input.unit && (price - input.price).abs() < 1e-9;
                if same || name.chars().count() > 255 || unit.chars().count() > 32 {
                    dropped += 1;
                    continue;
                }
                let mut what = Vec::new();
                if name != input.name {
                    what.push(format!("{} → {name}", input.name));
                }
                if unit != input.unit {
                    what.push(format!("{} → {unit}", input.unit));
                }
                if (price - input.price).abs() >= 1e-9 {
                    what.push(format!("{:.2} → {price:.2}", input.price));
                }
                proposal.lines.push(PreviewLine {
                    tone: Tone::Update,
                    label: if what.len() == 1 && (price - input.price).abs() >= 1e-9 { "Precio".into() } else { "Corregir".into() },
                    text: format!("{} · {}", input.name, what.join(" · ")),
                    amount: Some(price),
                });
                proposal.changes.push(BudgetChange::SaveInput { id: input.id.clone(), name, unit, price });
            }
            _ => dropped += 1,
        }
    }
    proposal.dropped = dropped;
    Ok(proposal)
}

pub async fn propose(client: &AiClient, folder: &Path, context: &InputsContext, instruction: &str) -> Result<Proposal, AiError> {
    let profile = AssistantProfile::load(folder, PROFILE)?;
    let answer = client.structured(&profile, &prompt(&profile, context, instruction), schema(&profile)).await?;
    parse(&profile, &answer, context)
}
