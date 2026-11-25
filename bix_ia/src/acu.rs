//! The ACU of one partida: the assistant proposes inputs to add (reusing this project's
//! inputs and prices by name), quantities or crews to fix, rows to remove, and the yield.

use bix_core::comun::rule::Rule;
use std::path::Path;

use bix_core::comun::RecordId;
use serde_json::{Value, json};

use crate::{
    AiClient, AiError, PreviewLine, Proposal, Tone, item,
    profile::{AssistantProfile, Operation},
    text,
};
use bix_core::presupuesto::{
    AcuRow, BudgetChange, BudgetSnapshot, ProjectInput
};
use crate::context::{ItemContext, type_key, uses_crew};

/// The profile id of this assistant (`acu.yaml`).
pub const PROFILE: &str = "acu";

/// Fixed input types an added row may take (a subpartida is not an input: it is added by hand).
const TYPES: [&str; 4] = ["labor", "material", "equipment", "subcontract"];

fn schema(profile: &AssistantProfile) -> Value {
    let operations: Vec<&str> = profile.operations.keys().filter(|op| **op != Operation::Yield).map(|op| op.as_str()).collect();
    let number = |about: &str| json!({ "type": ["number", "null"], "description": about });
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["actions", "productivity", "hours", "notes"],
        "properties": {
            "actions": {
                "type": "array",
                "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["op", "row", "input", "type", "unit", "price", "quantity", "crew", "waste"],
                    "properties": {
                        "op": { "type": "string", "enum": operations },
                        "row": { "type": ["integer", "null"], "description": "número del insumo en el ACU registrado (update, delete); null en add" },
                        "input": { "type": "string", "description": "nombre del insumo; el mismo de la lista del proyecto si ya existe" },
                        "type": { "type": "string", "enum": TYPES },
                        "unit": { "type": "string" },
                        "price": number("precio solo si el usuario lo dio y el insumo es nuevo; si no, null"),
                        "quantity": number("cantidad por unidad de partida (materiales, subcontratos, %mo)"),
                        "crew": number("cuadrilla (mano de obra y equipos)"),
                        "waste": number("desperdicio en % (materiales)")
                    }
                }
            },
            "productivity": number("nuevo rendimiento por día; null para no cambiarlo"),
            "hours": number("nueva jornada en horas; null para no cambiarla"),
            "notes": { "type": "string", "description": "supuestos, precios por definir o datos que faltan; vacío si no hay" }
        }
    })
}

/// The partida's ACU rows in the order the assistant numbered them.
fn rows<'a>(snapshot: &'a BudgetSnapshot, item: &RecordId) -> Vec<(&'a AcuRow, &'a ProjectInput)> {
    snapshot.acus.iter().filter(|line| &line.item_id == item).filter_map(|line| Some((line, snapshot.inputs.iter().find(|i| i.id == line.input_id)?))).collect()
}

fn amount_text(crew_row: bool, quantity: f64, crew: f64, waste: f64) -> String {
    let main = if crew_row { format!("cuadrilla {crew}") } else { format!("cantidad {quantity}") };
    if waste > 0. { format!("{main}, desperdicio {waste} %") } else { main }
}

/// Checks the answer against the partida as loaded and builds the changes.
pub fn parse(profile: &AssistantProfile, answer: &Value, context: &ItemContext, snapshot: &BudgetSnapshot) -> Result<Proposal, AiError> {
    let actions = answer["actions"].as_array().ok_or(AiError::MissingActions)?;
    let current = rows(snapshot, &context.id);
    let nonnegative = |value: Option<f64>| value.filter(|v| v.is_finite() && *v >= 0.);
    let mut proposal = Proposal { answer: String::new(), notes: text(answer, "notes"), dropped: 0, lines: Vec::new(), changes: Vec::new() };
    let mut adds = Vec::new();
    let mut touched = rustc_hash::FxHashSet::default();
    let mut dropped = 0;
    for action in actions {
        let Some(operation) = action["op"].as_str().and_then(|op| profile.operation(op)) else {
            dropped += 1;
            continue;
        };
        let row = action["row"].as_u64().and_then(|n| usize::try_from(n).ok()?.checked_sub(1)).filter(|index| *index < current.len());
        let (quantity, crew, waste) = (nonnegative(action["quantity"].as_f64()), nonnegative(action["crew"].as_f64()), nonnegative(action["waste"].as_f64()));
        match (operation, row) {
            (Operation::Delete, Some(index)) if touched.insert(index) => {
                let (line, input) = current[index];
                proposal.lines.push(PreviewLine { tone: Tone::Delete, label: format!("Quitar {}", index + 1), text: input.name.clone(), amount: None });
                proposal.changes.push(BudgetChange::DeleteAcu(line.id.clone()));
            }
            (Operation::Update, Some(index)) if touched.insert(index) => {
                let (line, input) = current[index];
                let crew_row = uses_crew(type_key(&input.type_id), &input.unit_name);
                let quantity = if crew_row { 0. } else { quantity.unwrap_or(line.quantity.get()) };
                let crew = if crew_row { crew.unwrap_or(line.crew_size.get()) } else { 0. };
                let waste = if type_key(&input.type_id) == "material" { waste.unwrap_or(line.waste.get()) } else { 0. };
                if (crew_row && crew == 0.) || (!crew_row && quantity == 0.) {
                    dropped += 1;
                    continue;
                }
                proposal.lines.push(PreviewLine {
                    tone: Tone::Update,
                    label: format!("Corregir {}", index + 1),
                    text: format!("{} · {}", input.name, amount_text(crew_row, quantity, crew, waste)),
                    amount: None,
                });
                proposal.changes.push(BudgetChange::SaveAcu { id: Some(line.id.clone()), item: context.id.clone(), input: input.id.clone(), quantity, crew, waste });
            }
            (Operation::Add, _) => adds.push(action),
            _ => dropped += 1,
        }
    }
    // New rows after the fixes; an input this project has keeps its own type, unit and price.
    for action in adds {
        let name = action["input"].as_str().unwrap_or_default().trim();
        // Lowercased once; each input compared char by char, without a String of its own.
        let wanted = name.to_lowercase();
        let known = snapshot.inputs.iter().find(|i| i.name.trim().chars().flat_map(char::to_lowercase).eq(wanted.chars()));
        let (key, unit) = match known {
            Some(input) => (type_key(&input.type_id).to_string(), input.unit_name.clone()),
            None => (action["type"].as_str().unwrap_or_default().to_string(), action["unit"].as_str().unwrap_or_default().trim().to_string()),
        };
        let already = known.is_some_and(|input| current.iter().any(|(_, used)| used.id == input.id));
        if name.is_empty() || unit.is_empty() || !TYPES.contains(&key.as_str()) || already {
            dropped += 1;
            continue;
        }
        let crew_row = uses_crew(&key, &unit);
        let quantity = if crew_row { 0. } else { nonnegative(action["quantity"].as_f64()).unwrap_or(0.) };
        let crew = if crew_row { nonnegative(action["crew"].as_f64()).unwrap_or(0.) } else { 0. };
        let waste = if key == "material" { nonnegative(action["waste"].as_f64()).unwrap_or(0.) } else { 0. };
        if (crew_row && crew == 0.) || (!crew_row && quantity == 0.) {
            dropped += 1;
            continue;
        }
        let price = match known {
            Some(input) => input.price.get(),
            None => nonnegative(action["price"].as_f64()).unwrap_or(0.),
        };
        let pending = known.is_none() && action["price"].as_f64().is_none();
        proposal.lines.push(PreviewLine {
            tone: Tone::Add,
            label: if known.is_some() { "Agregar".into() } else { "Agregar nuevo".into() },
            text: format!("{name} ({unit}) · {}{}", amount_text(crew_row, quantity, crew, waste), if pending { " · precio por definir" } else { "" }),
            amount: Some(price),
        });
        proposal.changes.push(BudgetChange::AddAcu {
            item: context.id.clone(),
            input: known.map(|input| input.id.clone()),
            kind: RecordId::new("input_type", key.as_str()),
            name: known.map_or(name.to_string(), |input| input.name.clone()),
            unit,
            price,
            quantity,
            crew,
            waste,
            index: None,
        });
    }
    let productivity = nonnegative(answer["productivity"].as_f64()).filter(|p| *p > 0.);
    let hours = nonnegative(answer["hours"].as_f64()).filter(|h| *h > 0. && *h <= 24.);
    if profile.allows(Operation::Yield) && (productivity.is_some() || hours.is_some()) {
        let productivity = productivity.unwrap_or(context.productivity);
        let hours = hours.unwrap_or(context.hours);
        proposal.lines.push(PreviewLine { tone: Tone::Update, label: "Rendimiento".into(), text: format!("{productivity} {}/día · jornada {hours} h", context.unit), amount: None });
        proposal.changes.push(BudgetChange::SaveYield { item: context.id.clone(), productivity, hours });
    }
    proposal.dropped = dropped;
    Ok(proposal)
}

pub async fn propose(client: &AiClient, folder: &Path, context: &ItemContext, snapshot: &BudgetSnapshot, instruction: &str) -> Result<Proposal, AiError> {
    if context.is_title {
        return Err(AiError::Rule(Rule::TitleNoAcu));
    }
    let profile = AssistantProfile::load(folder, PROFILE)?;
    let answer = client.structured(&profile, &item::prompt(&profile, context, instruction), schema(&profile)).await?;
    parse(&profile, &answer, context, snapshot)
}
