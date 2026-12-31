//! «Verificar»: what a budget still lacks or has wrong, read from the snapshot in one pass (no
//! query, nothing stored): each `Finding` is data, worded and grouped by the view, and names
//! the partida to open to fix it.

use metra_comun::RecordId;

use crate::{
    IndexedSnapshot,
    model::{BudgetItem, InputType, is_percent_of_labor},
};

/// What can be wrong, in the order the view lists it: the sheet, the metrado, the ACU, prices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Issue {
    /// A title that holds nothing.
    EmptyTitle,
    /// A partida without a unit.
    NoUnit,
    /// A partida whose metrado is zero.
    NoMeasure,
    /// A partida without ACU rows.
    NoAcu,
    /// An ACU row with neither quantity nor crew.
    ZeroRow,
    /// A `%mo` row (hand tools) in a partida without labor: its cost is always zero.
    ToolsWithoutLabor,
    /// An input in use whose price is zero.
    NoPrice,
}

impl Issue {
    pub const ALL: [Self; 7] = [Self::EmptyTitle, Self::NoUnit, Self::NoMeasure, Self::NoAcu, Self::ZeroRow, Self::ToolsWithoutLabor, Self::NoPrice];

    /// Whether it stops the budget from printing (an error); the rest are warnings: a title
    /// left empty or hand tools without labor print as they are.
    pub fn blocks(self) -> bool {
        !matches!(self, Self::EmptyTitle | Self::ToolsWithoutLabor)
    }

    /// Its key: what its texts are named after.
    pub fn key(self) -> &'static str {
        match self {
            Self::EmptyTitle => "empty_title",
            Self::NoUnit => "no_unit",
            Self::NoMeasure => "no_measure",
            Self::NoAcu => "no_acu",
            Self::ZeroRow => "zero_row",
            Self::ToolsWithoutLabor => "tools_without_labor",
            Self::NoPrice => "no_price",
        }
    }
}

/// One thing found: what, in which partida (the one to open), and the input it is about.
#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    pub issue: Issue,
    pub item: RecordId,
    pub input: Option<RecordId>,
}

/// The fingerprint of everything the budget prints: the sheet, the gastos generales and the
/// pie (see `comun::verificado`).
pub fn fingerprint(snapshot: &IndexedSnapshot) -> String {
    let sheet = &snapshot.sheet;
    metra_comun::verificado::fingerprint(&[&sheet.items, &sheet.subitems, &sheet.inputs, &sheet.acus, &sheet.subs, &*snapshot.overhead, &*snapshot.footer])
}

/// Whether the ACU of `item` has labor: what a `%mo` row is a percentage of.
pub fn has_labor(snapshot: &IndexedSnapshot, item: &RecordId) -> bool {
    snapshot.acu_rows(item).filter_map(|row| snapshot.input(&row.input_id)).any(|input| InputType::is_labor(&input.type_id) && !is_percent_of_labor(&input.unit_name))
}

/// Everything wrong in the budget, grouped by issue in `Issue::ALL`'s order.
pub fn review(snapshot: &IndexedSnapshot) -> Vec<Finding> {
    let mut found = Vec::new();
    let items = &snapshot.items;
    for (at, item) in items.iter().enumerate() {
        let finding = |issue| Finding { issue, item: item.id.clone(), input: None };
        if item.is_title() {
            if !items.get(at + 1).is_some_and(|next| item.contains(next)) {
                found.push(finding(Issue::EmptyTitle));
            }
            continue;
        }
        if item.unit.trim().is_empty() {
            found.push(finding(Issue::NoUnit));
        }
        if item.total_quantity.get() == 0. {
            found.push(finding(Issue::NoMeasure));
        }
        acu_findings(snapshot, item, &mut found);
    }
    for item in &snapshot.subitems {
        acu_findings(snapshot, item, &mut found);
    }
    // An input without price, once, at the first partida that uses it (a set: a budget imported
    // without prices has thousands of them over every ACU row).
    let mut unpriced: rustc_hash::FxHashSet<&RecordId> = rustc_hash::FxHashSet::default();
    for row in &snapshot.acus {
        let Some(input) = snapshot.input(&row.input_id) else { continue };
        if input.price.get() == 0. && !is_percent_of_labor(&input.unit_name) && unpriced.insert(&input.id) {
            found.push(Finding { issue: Issue::NoPrice, item: row.item_id.clone(), input: Some(input.id.clone()) });
        }
    }
    // A stable sort: inside an issue, the sheet's order stays.
    found.sort_by_key(|finding| Issue::ALL.iter().position(|issue| *issue == finding.issue));
    found
}

/// What the ACU of a partida or subpartida has wrong.
fn acu_findings(snapshot: &IndexedSnapshot, item: &BudgetItem, found: &mut Vec<Finding>) {
    let (mut rows, mut labor) = (0, false);
    let mut tools = Vec::new();
    for row in snapshot.acu_rows(&item.id) {
        rows += 1;
        let Some(input) = snapshot.input(&row.input_id) else { continue };
        let percent = is_percent_of_labor(&input.unit_name);
        labor |= !percent && InputType::is_labor(&input.type_id);
        if percent {
            tools.push(input.id.clone());
        }
        if row.quantity.get() == 0. && row.crew_size.get() == 0. {
            found.push(Finding { issue: Issue::ZeroRow, item: item.id.clone(), input: Some(input.id.clone()) });
        }
    }
    if rows == 0 && snapshot.sub_rows(&item.id).next().is_none() {
        found.push(Finding { issue: Issue::NoAcu, item: item.id.clone(), input: None });
    }
    if !labor {
        found.extend(tools.into_iter().map(|input| Finding { issue: Issue::ToolsWithoutLabor, item: item.id.clone(), input: Some(input) }));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::{AcuRow, Amount, BudgetSnapshot, ProjectInput, Sheet};

    fn item(code: &str, kind: &str, unit: &str, quantity: f64) -> BudgetItem {
        BudgetItem {
            id: RecordId::new("project_item", code),
            item: code.into(),
            code: code.into(),
            kind: kind.into(),
            parent: None,
            unit: unit.into(),
            specs: String::new(),
            productivity: Amount::new(8.),
            hours_per_day: Amount::new(8.),
            total_quantity: Amount::new(quantity),
            unit_cost: Amount::new(0.),
            total_cost: Amount::new(0.),
            quantities: Vec::new(),
            steel: Vec::new(),
        }
    }

    fn input(key: &str, kind: &str, unit: &str, price: f64) -> ProjectInput {
        ProjectInput {
            id: RecordId::new("project_input", key),
            input: RecordId::new("input", key),
            name: key.into(),
            price: Amount::new(price),
            unit_name: unit.into(),
            type_id: RecordId::new("input_type", kind),
            type_name: kind.into(),
            index: None,
        }
    }

    fn acu(item: &str, input: &str, quantity: f64, crew: f64) -> AcuRow {
        AcuRow {
            id: RecordId::new("project_acu", format!("{item}-{input}")),
            item_id: RecordId::new("project_item", item),
            input_id: RecordId::new("project_input", input),
            quantity: Amount::new(quantity),
            crew_size: Amount::new(crew),
            waste: Amount::new(0.),
            labor_base: Amount::new(0.),
            applied_price: Amount::new(0.),
            partial_cost: Amount::new(0.),
        }
    }

    #[test]
    fn a_budget_is_reviewed_issue_by_issue() {
        let sheet = Sheet {
            items: vec![
                item("01", "title", "", 0.),
                // Complete: labor, its tools, a metrado.
                item("01.01", "item", "m2", 10.),
                // Tools without labor, no metrado, no unit, a row without amount, a free input.
                item("01.02", "item", " ", 0.),
                // No ACU at all.
                item("01.03", "item", "m3", 5.),
                item("02", "title", "", 0.),
            ],
            subitems: Vec::new(),
            inputs: vec![input("peon", "labor", "hh", 20.), input("tools", "equipment", crate::PERCENT_OF_LABOR, 0.), input("sand", "material", "m3", 0.)],
            input_types: Vec::new(),
            acus: vec![acu("01.01", "peon", 0., 1.), acu("01.01", "tools", 3., 0.), acu("01.02", "tools", 3., 0.), acu("01.02", "sand", 0., 0.)],
            subs: Vec::new(),
        };
        let snapshot = IndexedSnapshot::new(BudgetSnapshot {
            project: RecordId::new("projects", "p"),
            sheet: Arc::new(sheet),
            overhead: Default::default(),
            footer: Default::default(),
            footer_templates: Default::default(),
            overhead_templates: Default::default(),
            steel_bars: Default::default(),
        });
        let found: Vec<(Issue, String)> = review(&snapshot).into_iter().map(|finding| (finding.issue, snapshot.item(&finding.item).map(|item| item.code.clone()).unwrap_or_default())).collect();
        assert_eq!(
            found,
            [
                (Issue::EmptyTitle, "02".to_owned()),
                (Issue::NoUnit, "01.02".to_owned()),
                (Issue::NoMeasure, "01.02".to_owned()),
                (Issue::NoAcu, "01.03".to_owned()),
                (Issue::ZeroRow, "01.02".to_owned()),
                (Issue::ToolsWithoutLabor, "01.02".to_owned()),
                (Issue::NoPrice, "01.02".to_owned()),
            ]
        );
        assert!(has_labor(&snapshot, &RecordId::new("project_item", "01.01")));
        assert!(!has_labor(&snapshot, &RecordId::new("project_item", "01.02")));
    }
}
