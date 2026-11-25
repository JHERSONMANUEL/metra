//! Measurement rows ("metrados") of one partida: the assistant proposes rows to add, fix or
//! remove, as its YAML profile allows; the user sees them and the app applies them.

use std::path::Path;

use metra_core::presupuesto::Amount;
use serde_json::{Value, json};

use crate::context::ItemContext;
use crate::{
    AiClient, AiError, PreviewLine, Proposal, Tone, item,
    profile::{AssistantProfile, Operation},
    text,
};
use metra_core::presupuesto::{BudgetChange, Measurement, rows_total};

/// The profile id of this assistant (`metrados.yaml`).
pub const PROFILE: &str = "metrados";

/// One proposed change; row numbers are 0-based positions in the current measurements.
#[derive(Clone, Debug)]
pub enum MeasurementAction {
    Add(Measurement),
    Update(usize, Measurement),
    Delete(usize),
}

/// The measurements after `actions`: fixes in place, removals, then new rows at the end.
pub fn apply(actions: &[MeasurementAction], current: &[Measurement]) -> Vec<Measurement> {
    let mut rows: Vec<Option<Measurement>> = current.iter().cloned().map(Some).collect();
    let mut added = Vec::new();
    for action in actions {
        match action {
            MeasurementAction::Add(row) => added.push(row.clone()),
            MeasurementAction::Update(index, row) => rows[*index] = Some(row.clone()),
            MeasurementAction::Delete(index) => rows[*index] = None,
        }
    }
    rows.into_iter().flatten().chain(added).collect()
}

/// The answer's schema, offering only the operations the profile allows.
fn schema(profile: &AssistantProfile) -> Value {
    let operations: Vec<&str> = profile.operations.keys().map(|op| op.as_str()).collect();
    let number = |about: &str| json!({ "type": ["number", "null"], "description": about });
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["actions", "notes"],
        "properties": {
            "actions": {
                "type": "array",
                "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["op", "row", "description", "count", "length", "width", "height"],
                    "properties": {
                        "op": { "type": "string", "enum": operations },
                        "row": { "type": ["integer", "null"], "description": "número de la fila registrada (update, delete); null en add" },
                        "description": { "type": "string" },
                        "count": number("número de veces; null en delete"),
                        "length": number("metros; null si no aplica"),
                        "width": number("metros; null si no aplica"),
                        "height": number("metros; null si no aplica")
                    }
                }
            },
            "notes": { "type": "string", "description": "supuestos, datos que faltan o filas a restar; vacío si no hay" }
        }
    })
}

/// Checked actions from the answer, and how many were left out (operation not allowed, row
/// that does not exist or changes twice, values not valid).
pub fn parse(profile: &AssistantProfile, answer: &Value, current: &[Measurement]) -> Result<(Vec<MeasurementAction>, usize), AiError> {
    let actions = answer["actions"].as_array().ok_or(AiError::MissingActions)?;
    let mut accepted = Vec::new();
    let mut touched = rustc_hash::FxHashSet::default();
    let mut dropped = 0;
    for action in actions {
        let Some(operation) = action["op"].as_str().and_then(|op| profile.operation(op)) else {
            dropped += 1;
            continue;
        };
        // The number the assistant read (from 1) → the row's position.
        let row = action["row"].as_u64().and_then(|n| usize::try_from(n).ok()?.checked_sub(1)).filter(|index| *index < current.len());
        let dim = |key: &str| action[key].as_f64().filter(|v| v.is_finite()).map(Amount::new);
        let measurement = Measurement {
            description: action["description"].as_str().unwrap_or_default().trim().chars().take(200).collect(),
            // Not asked of the assistant: a fixed row keeps its own, a new one counts once.
            times: dim("times").or(row.map(|index| current[index].times)).unwrap_or(Amount::one()),
            count: Amount::new(action["count"].as_f64().unwrap_or(0.)),
            length: dim("length"),
            width: dim("width"),
            height: dim("height"),
            formula: None,
        };
        let valid = measurement.validate().is_ok() && measurement.count.get() > 0. && !measurement.description.is_empty();
        let proposed = match (operation, row) {
            (Operation::Add, _) if valid => Some(MeasurementAction::Add(measurement)),
            (Operation::Update, Some(index)) if valid && touched.insert(index) => Some(MeasurementAction::Update(index, measurement)),
            (Operation::Delete, Some(index)) if touched.insert(index) => Some(MeasurementAction::Delete(index)),
            _ => None,
        };
        match proposed {
            Some(action) => accepted.push(action),
            None => dropped += 1,
        }
    }
    Ok((accepted, dropped))
}

fn dims(row: &Measurement) -> String {
    let dim = |v: Option<&Amount>| v.map_or("—".to_string(), |v| metra_core::presupuesto::format::dimension(v.get()));
    format!("{:.2} × {:.2} × {} × {} × {}", row.times.get(), row.count.get(), dim(row.length.as_ref()), dim(row.width.as_ref()), dim(row.height.as_ref()))
}

fn proposal(context: &ItemContext, actions: &[MeasurementAction], notes: String, dropped: usize) -> Proposal {
    let lines = actions
        .iter()
        .map(|action| match action {
            MeasurementAction::Add(row) => PreviewLine { tone: Tone::Add, label: "Agregar".into(), text: format!("{} · {}", row.description, dims(row)), amount: Some(row.total()) },
            MeasurementAction::Update(index, row) => {
                PreviewLine { tone: Tone::Update, label: format!("Corregir {}", index + 1), text: format!("{} · {}", row.description, dims(row)), amount: Some(row.total()) }
            }
            MeasurementAction::Delete(index) => {
                let old = &context.quantities[*index];
                PreviewLine { tone: Tone::Delete, label: format!("Quitar {}", index + 1), text: old.description.clone(), amount: Some(-old.total()) }
            }
        })
        .collect();
    let rows = apply(actions, &context.quantities);
    let (before, after) = (rows_total(&context.quantities), rows_total(&rows));
    let changes = if actions.is_empty() { Vec::new() } else { vec![BudgetChange::Measurements { item: context.id.clone(), rows, expected: context.quantities.clone() }] };

    Proposal { answer: if actions.is_empty() { String::new() } else { format!("Metrado: {before:.2} → {after:.2} {}", context.unit) }, notes, dropped, lines, changes }
}

/// Reads the profile from `folder` (so edits apply at once), asks, and checks the answer.
pub async fn propose(client: &AiClient, folder: &Path, context: &ItemContext, instruction: &str) -> Result<Proposal, AiError> {
    let profile = AssistantProfile::load(folder, PROFILE)?;
    let answer = client.structured(&profile, &item::prompt(&profile, context, instruction), schema(&profile)).await?;
    let (actions, dropped) = parse(&profile, &answer, &context.quantities)?;
    Ok(proposal(context, &actions, text(&answer, "notes"), dropped))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::item_context;

    fn profile() -> AssistantProfile {
        AssistantProfile::parse(AssistantProfile::builtin_text(PROFILE).unwrap()).unwrap()
    }

    #[test]
    fn answers_become_checked_actions_and_one_change() {
        let context = item_context();
        let answer = json!({
            "actions": [
                { "op": "add", "row": null, "description": "Muros perimetrales", "count": 4, "length": 3.5, "width": null, "height": 2.6 },
                { "op": "update", "row": 1, "description": "Muro eje B corregido", "count": 1, "length": 6, "width": null, "height": null },
                { "op": "delete", "row": 1, "description": "", "count": null, "length": null, "width": null, "height": null },
                { "op": "delete", "row": 9, "description": "", "count": null, "length": null, "width": null, "height": null },
                { "op": "add", "row": null, "description": "Negativo", "count": 1, "length": -2, "width": null, "height": null }
            ],
            "notes": "Faltan los vanos."
        });
        let (actions, dropped) = parse(&profile(), &answer, &context.quantities).unwrap();
        assert_eq!((actions.len(), dropped), (2, 3), "row 1 changes once; row 9 does not exist; negatives are out");
        let proposal = proposal(&context, &actions, text(&answer, "notes"), dropped);
        assert_eq!((proposal.notes.as_str(), proposal.dropped), ("Faltan los vanos.", 3));
        let [BudgetChange::Measurements { rows, .. }] = proposal.changes.as_slice() else { panic!("one change") };
        assert_eq!(rows.iter().map(|r| r.description.as_str()).collect::<Vec<_>>(), ["Muro eje B corregido", "Muros perimetrales"]);
        assert!((rows[1].total() - 36.4).abs() < 1e-9, "4 × 3.5 × 2.6");

        // An operation the profile does not list is refused even if the model sends it.
        let mut strict = profile();
        strict.operations.remove(&Operation::Delete);
        let only_delete = json!({ "actions": [{ "op": "delete", "row": 1, "description": "", "count": null, "length": null, "width": null, "height": null }], "notes": "" });
        assert!(parse(&strict, &only_delete, &context.quantities).unwrap().0.is_empty());
        assert!(schema(&strict).to_string().contains("[\"add\",\"update\"]"));
    }

    #[test]
    fn the_prompt_follows_the_parts_the_profile_reads() {
        let mut profile = profile();
        let context = item_context();
        let text = item::prompt(&profile, &context, "4 muros de 3.5 x 2.6");
        for expected in [
            "Casa (Wanchaq, Cusco) (id projects:casa)",
            "2 ARQUITECTURA > 2.1 MUROS",
            "Partida 2.1.1",
            "(id project_item:muro)",
            "Mortero 1:4",
            "1. Muro eje B",
            "proyecto Colegio",
            "4 muros de 3.5 x 2.6",
        ] {
            assert!(text.contains(expected), "missing {expected:?} in:\n{text}");
        }
        profile.context = vec![crate::profile::ContextPart::Item];
        let text = item::prompt(&profile, &context, "medir");
        assert!(!text.contains("Colegio") && !text.contains("Mortero") && text.contains("Partida 2.1.1"));
    }
}
