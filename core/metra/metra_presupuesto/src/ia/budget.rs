//! The whole budget: the assistant answers questions about the sheet (totals, partidas without
//! measurements or ACU, what is missing) and proposes titles and partidas to add, rename or
//! remove. Codes place them, as when typing in the sheet.

use std::{collections::HashMap, path::Path};

use serde_json::{Value, json};

use metra_ia::context::BudgetContext;
use super::{
    AiClient, AiError, PreviewLine, Proposal, Tone,
    profile::{AssistantProfile, ContextPart, Operation},
    text,
};
use crate::format::display_code as shown;
use crate::{BudgetChange, BudgetItem, BudgetSnapshot, ItemKind, normalize_code};

/// The profile id of this assistant (`presupuesto.yaml`).
pub const PROFILE: &str = "presupuesto";

fn schema(profile: &AssistantProfile) -> Value {
    let operations: Vec<&str> = profile.operations.keys().filter(|op| matches!(op, Operation::Add | Operation::Update | Operation::Delete)).map(|op| op.as_str()).collect();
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
                    "required": ["op", "code", "kind", "name", "unit"],
                    "properties": {
                        "op": { "type": "string", "enum": operations },
                        "code": { "type": "string", "description": "código como se muestra, por ejemplo 2.3.1" },
                        "kind": { "type": "string", "enum": ["title", "item"] },
                        "name": { "type": "string" },
                        "unit": { "type": "string", "description": "unidad de la partida; vacío en títulos" }
                    }
                }
            },
            "notes": { "type": "string", "description": "supuestos o advertencias; vacío si no hay" }
        }
    })
}

pub fn prompt(profile: &AssistantProfile, context: &BudgetContext, instruction: &str) -> String {
    let mut parts = Vec::new();
    for part in &profile.context {
        match part {
            ContextPart::Project if context.place.is_empty() => parts.push(format!("Proyecto: {} (id {})", context.project, context.project_id)),
            ContextPart::Project => parts.push(format!("Proyecto: {} ({}) (id {})", context.project, context.place, context.project_id)),
            ContextPart::Sheet if context.rows.is_empty() => parts.push("El presupuesto está vacío.".into()),
            ContextPart::Sheet => {
                let rows: Vec<_> = context
                    .rows
                    .iter()
                    .map(|row| {
                        if row.is_title {
                            format!("{} [T] {} | total {:.2} | id {}", row.code, row.name, row.total, row.id)
                        } else {
                            let mut flags = Vec::new();
                            if !row.measured {
                                flags.push("sin metrado");
                            }
                            if !row.analysed {
                                flags.push("sin ACU");
                            }
                            format!(
                                "{} [P] {} | {} | metrado {:.2} | CU {:.2} | total {:.2}{} | id {}",
                                row.code,
                                row.name,
                                if row.unit.is_empty() { "sin unidad" } else { &row.unit },
                                row.quantity,
                                row.unit_cost,
                                row.total,
                                if flags.is_empty() { String::new() } else { format!(" | {}", flags.join(", ")) },
                                row.id
                            )
                        }
                    })
                    .collect();
                parts.push(format!("Hoja del presupuesto (costo directo {:.2}):\n{}", context.direct_cost, rows.join("\n")));
            }
            _ => {}
        }
    }
    parts.push(format!("Instrucción del usuario:\n{}", instruction.trim()));
    parts.join("\n\n")
}

/// Checks each action against the sheet and builds the changes: renames, then removals (a row
/// whose title is also removed goes with it), then additions in code order so a new title
/// exists before what it contains.
pub fn parse(profile: &AssistantProfile, answer: &Value, snapshot: &BudgetSnapshot) -> Result<Proposal, AiError> {
    let actions = answer["actions"].as_array().ok_or(AiError::MissingActions)?;
    let by_code: HashMap<&str, &BudgetItem> = snapshot.items.iter().map(|i| (i.code.as_str(), i)).collect();
    let mut proposal = Proposal { answer: text(answer, "answer"), notes: text(answer, "notes"), dropped: 0, lines: Vec::new(), changes: Vec::new() };
    let (mut updates, mut deletes, mut adds) = (Vec::new(), Vec::new(), Vec::new());
    let mut dropped = 0;
    for action in actions {
        let operation = action["op"].as_str().and_then(|op| profile.operation(op));
        let code = action["code"].as_str().and_then(normalize_code);
        let title = action["kind"].as_str() == Some("title");
        let name = action["name"].as_str().unwrap_or_default().trim().to_string();
        let unit = if title { String::new() } else { action["unit"].as_str().unwrap_or_default().trim().to_string() };
        match (operation, code) {
            (Some(Operation::Update), Some(code)) if by_code.contains_key(code.as_str()) && !name.is_empty() => updates.push((code, name, unit)),
            (Some(Operation::Delete), Some(code)) if by_code.contains_key(code.as_str()) => deletes.push(code),
            (Some(Operation::Add), Some(code)) if !name.is_empty() && (title || !unit.is_empty()) => adds.push((code, title, name, unit)),
            _ => dropped += 1,
        }
    }
    for (code, name, unit) in updates {
        let item = by_code[code.as_str()];
        let unit = if item.is_title() || unit.is_empty() { item.unit.clone() } else { unit };
        proposal.lines.push(PreviewLine { tone: Tone::Update, label: format!("Renombrar {}", shown(&code)), text: format!("{name} {unit}"), amount: None });
        proposal.changes.push(BudgetChange::SaveItem {
            id: Some(item.id.clone()),
            parent: item.parent.clone(),
            kind: if item.is_title() { ItemKind::Title } else { ItemKind::Item },
            code: None,
            name,
            unit,
            productivity: item.productivity.get(),
        });
    }
    let inside = |code: &str, title: &str| code.strip_prefix(title).is_some_and(|rest| rest.starts_with('.'));
    let removed: Vec<String> = deletes.clone();
    for code in deletes {
        if removed.iter().any(|other| inside(&code, other)) {
            continue;
        }
        let item = by_code[code.as_str()];
        let child_prefix = format!("{code}.");
        let start = snapshot.items.partition_point(|other| other.code < child_prefix);
        let contained = snapshot.items[start..].iter().take_while(|other| other.code.starts_with(&child_prefix)).count();
        let text = if contained > 0 { format!("{} y {contained} filas que contiene", item.item) } else { item.item.clone() };
        proposal.lines.push(PreviewLine { tone: Tone::Delete, label: format!("Quitar {}", shown(&code)), text, amount: None });
        proposal.changes.push(BudgetChange::DeleteItem(item.id.clone()));
    }
    adds.sort_by(|a, b| a.0.cmp(&b.0));
    let mut new_titles: Vec<String> = Vec::new();
    for (code, title, name, unit) in adds {
        let parent = code.rsplit_once('.').map(|(parent, _)| parent.to_string());
        let parent_ok = parent.as_ref().is_none_or(|parent| {
            let kept = by_code.get(parent.as_str()).is_some_and(|p| p.is_title() && !removed.iter().any(|r| r == parent || inside(parent, r)));
            kept || new_titles.contains(parent)
        });
        if !parent_ok {
            dropped += 1;
            continue;
        }
        if title {
            new_titles.push(code.clone());
        }
        proposal.lines.push(PreviewLine {
            tone: Tone::Add,
            label: format!("{} {}", if title { "Título" } else { "Partida" }, shown(&code)),
            text: if unit.is_empty() { name.clone() } else { format!("{name} ({unit})") },
            amount: None,
        });
        proposal.changes.push(BudgetChange::SaveItem { id: None, parent: None, kind: if title { ItemKind::Title } else { ItemKind::Item }, code: Some(code), name, unit, productivity: 1. });
    }
    proposal.dropped = dropped;
    Ok(proposal)
}

pub async fn propose(client: &AiClient, folder: &Path, context: &BudgetContext, snapshot: &BudgetSnapshot, instruction: &str) -> Result<Proposal, AiError> {
    let profile = AssistantProfile::load(folder, PROFILE)?;
    let answer = client.structured(&profile, &prompt(&profile, context, instruction), schema(&profile)).await?;
    parse(&profile, &answer, snapshot)
}
