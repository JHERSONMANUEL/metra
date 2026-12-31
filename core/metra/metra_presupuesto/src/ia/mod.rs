//! Budget AI assistants: measurements, ACU, specifications, inputs and full budget sheet.
//! Built on the shared `metra_ia` base (client, context, memory, profiles).

pub mod acu;
pub mod budget;
pub mod inputs;
mod item;
pub mod measurements;
pub mod specs;
#[cfg(test)]
mod store_tests;

pub use metra_ia::{AiClient, AiError, Answer, PreviewLine, Tone, context, format_summary, memory, profile, text};

use crate::BudgetChange;

/// What a budget assistant answers: text for the user, and the changes it proposes with their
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

impl Answer for Proposal {
    fn summary(&self) -> String {
        Proposal::summary(self)
    }

    fn proposes(&self) -> bool {
        !self.changes.is_empty()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use crate::{AcuRow, Amount, BudgetItem, BudgetSnapshot, InputType, Measurement, ProjectInput, Sheet};
    use metra_comun::RecordId;
    use metra_ia::context::{AcuLine, InputLine, ItemContext, SimilarItem};

    fn number(value: f64) -> Amount {
        Amount::new(value)
    }

    fn measurement(description: &str, count: f64, length: Option<f64>) -> Measurement {
        Measurement { description: description.into(), times: number(1.), count: number(count), length: length.map(number), width: None, height: None, formula: None }
    }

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
            sheet: std::sync::Arc::new(Sheet {
                items: vec![row("02", "arquitectura", true), row("02.01", "muros", true), row("02.01.01", "muro", false), row("03", "pintura", false)],
                inputs: vec![input("peon", "Peón", "labor", "hh", 20.), input("cemento", "Cemento", "material", "bls", 30.)],
                input_types: Vec::<InputType>::new(),
                acus: vec![AcuRow {
                    id: RecordId::new("project_acu", "peon_muro"),
                    item_id: RecordId::new("project_item", "muro"),
                    input_id: RecordId::new("project_input", "peon"),
                    quantity: number(0.),
                    crew_size: number(1.),
                    waste: number(0.),
                    labor_base: number(0.),
                    applied_price: number(20.),
                    partial_cost: number(16.),
                }],
                subs: Vec::new(),
                subitems: Vec::new(),
            }),
            overhead: Default::default(),
            footer: Default::default(),
            footer_templates: Default::default(),
            overhead_templates: Default::default(),
            steel_bars: Default::default(),
        }
    }

    fn builtin(id: &str) -> metra_ia::profile::AssistantProfile {
        metra_ia::profile::AssistantProfile::parse(metra_ia::profile::AssistantProfile::builtin_text(id).unwrap()).unwrap()
    }

    #[test]
    fn every_builtin_assistant_reads() {
        for id in [super::measurements::PROFILE, super::acu::PROFILE, super::specs::PROFILE, super::budget::PROFILE, super::inputs::PROFILE] {
            builtin(id);
        }
    }

    #[test]
    fn acu_answers_reuse_this_projects_inputs_and_prices() {
        use crate::BudgetChange;
        use serde_json::json;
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
        let proposal = super::acu::parse(&builtin(super::acu::PROFILE), &answer, &item_context(), &snapshot()).unwrap();
        assert_eq!(proposal.changes.len(), 4);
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
        assert_eq!((cemento, *price, unit.as_str(), *waste), (&RecordId::new("project_input", "cemento"), 30., "bls", 5.));
        assert_eq!((name.as_str(), *arena), ("Arena gruesa", 0.));
        assert!(proposal.lines[2].text.contains("precio por definir"));
        assert_eq!((*productivity, *hours), (12., 8.));
    }

    #[test]
    fn specs_answers_replace_the_text_only_when_it_changes() {
        use crate::BudgetChange;
        use serde_json::json;
        let context = item_context();
        let profile = builtin(super::specs::PROFILE);
        let same = json!({ "text": "Mortero 1:4", "notes": "" });
        assert!(super::specs::parse(&profile, &same, &context).unwrap().changes.is_empty());
        let written = json!({ "text": "DESCRIPCIÓN\nMuro de ladrillo.", "notes": "Confirmar mortero." });
        let proposal = super::specs::parse(&profile, &written, &context).unwrap();
        assert!(matches!(proposal.changes.as_slice(), [BudgetChange::SaveSpecs { text, .. }] if text.starts_with("DESCRIPCIÓN")));
        assert_eq!(proposal.lines[0].label, "Reemplazar");
    }

    #[test]
    fn budget_answers_follow_the_sheet() {
        use crate::BudgetChange;
        use serde_json::json;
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
        let proposal = super::budget::parse(&builtin(super::budget::PROFILE), &answer, &snapshot()).unwrap();
        assert_eq!(proposal.answer, "Falta la partida de tarrajeo.");
        let labels: Vec<_> = proposal.lines.iter().map(|l| l.label.as_str()).collect();
        assert_eq!(labels, ["Renombrar 3", "Quitar 2", "Título 4", "Partida 4.1"]);
        assert_eq!((proposal.notes.as_str(), proposal.dropped), ("", 3));
        assert!(matches!(&proposal.changes[0], BudgetChange::SaveItem { unit, .. } if unit == "m2"));
    }

    #[test]
    fn input_answers_change_prices_and_never_remove_what_is_used() {
        use crate::BudgetChange;
        use metra_ia::context::{InputRow, InputsContext};
        use serde_json::json;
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
        let profile = builtin(super::inputs::PROFILE);
        let text = super::inputs::prompt(&profile, &context, "actualiza el cemento");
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
        let proposal = super::inputs::parse(&profile, &answer, &context).unwrap();
        assert_eq!(proposal.changes.len(), 2);
        assert!(matches!(&proposal.changes[0], BudgetChange::SaveInput { price, name, .. } if *price == 32.5 && name == "Cemento"));
        assert!(matches!(&proposal.changes[1], BudgetChange::DeleteInput(id) if *id == RecordId::new("project_input", "yeso")));
        assert_eq!(proposal.lines[0].text, "Cemento · 30.00 → 32.50");
    }
}
