//! "Relación de insumos": the project's inputs by type (in the order of the types) and name,
//! with their unit and price, and what the whole budget takes of each: its quantity (by the
//! metrados and the analyses, subpartidas included) and what that costs. Each type adds up, so
//! the report says what goes to labor, materials and equipment.

use crate::comun::RecordId;
use bix_reports::{Align, Block, Column, Document, Row, RowStyle, Table};

use super::{PageSetup, ReportHeader, Words, amount, document, money};
use crate::presupuesto::{
    IndexedSnapshot, PERCENT_OF_LABOR, ProjectInput,
    format::{MONEY, rounded},
    formula::input_costs,
};
use rustc_hash::FxHashMap;

pub fn inputs(header: &ReportHeader, setup: &PageSetup, words: Words, snapshot: &IndexedSnapshot) -> Document {
    let order = |input: &ProjectInput| snapshot.input_types.iter().position(|kind| kind.id == input.type_id).unwrap_or(usize::MAX);
    let mut inputs: Vec<&ProjectInput> = snapshot.inputs.iter().collect();
    inputs.sort_by_cached_key(|input| (order(input), input.name.to_lowercase()));
    let costs = in_cents(input_costs(snapshot), snapshot.direct_cost());
    let cost = |input: &ProjectInput| costs.get(&input.id).copied().unwrap_or(0.);
    let mut table = Table::new(vec![
        Column::new(&words("report.input"), None, Align::Left),
        Column::new(&words("report.unit"), Some(8.), Align::Center),
        Column::new(&words("report.quantity"), Some(14.), Align::Right),
        Column::new(&words("report.price"), Some(12.), Align::Right),
        Column::new(&words("report.partial"), Some(15.), Align::Right),
    ]);
    let mut group: Option<&RecordId> = None;
    let mut total = 0.;
    for (at, input) in inputs.iter().enumerate() {
        if group != Some(&input.type_id) {
            group = Some(&input.type_id);
            let subtotal: f64 = inputs[at..].iter().take_while(|other| other.type_id == input.type_id).map(|other| cost(other)).sum();
            total += subtotal;
            table.rows.push(Row::spanning(RowStyle::Group, input.type_name.to_uppercase(), 4, [money(subtotal)]));
        }
        let spent = cost(input);
        // The price the costs use (as shown): quantity × price printed gives the amount.
        let price = rounded(input.price.get(), MONEY);
        // A share of the labor has no quantity of its own; nor has what costs nothing.
        let quantity = if price > 0. && input.unit_name.trim() != PERCENT_OF_LABOR { money(spent / price) } else { String::new() };
        table.rows.push(Row::new(RowStyle::Plain, [input.name.to_uppercase(), input.unit_name.clone(), quantity, amount(&input.price, 2), money(spent)]));
    }
    table.rows.push(Row::spanning(RowStyle::Total, words("report.total_upper").into_owned(), 4, [money(total)]));
    let mut document = document(header, setup, words, "report.inputs", Vec::new());
    document.blocks.push(Block::Table(table));
    document
}

/// Each input's cost to the cent, the cents rounding leaves over or short given to the largest:
/// the rows add up to their types, and the types to the costo directo of the pie, exactly.
fn in_cents(costs: FxHashMap<RecordId, f64>, direct: f64) -> FxHashMap<RecordId, f64> {
    let mut costs: FxHashMap<RecordId, f64> = costs.into_iter().map(|(id, cost)| (id, rounded(cost, MONEY))).collect();
    let left = rounded(direct - costs.values().sum::<f64>(), MONEY);
    if left != 0.
        && let Some(largest) = costs.values_mut().max_by(|a, b| a.abs().total_cmp(&b.abs()))
    {
        *largest = rounded(*largest + left, MONEY);
    }
    costs
}
