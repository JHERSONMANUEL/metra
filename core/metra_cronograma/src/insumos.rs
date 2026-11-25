//! Cronograma de adquisición de insumos: what the works spend on each input in each period,
//! from what each partida spends on it (as the fórmula polinómica weighs them, subpartidas
//! included) spread over the partida's days, bought `lead` working days ahead. Quantities are
//! amounts ÷ price (none for inputs priced as a percentage, `%mo`).

use metra_comun::RecordId;

use super::ruta_critica::Plan;
use super::valorizado::{Period, Span, Spreader, periods, to_cents};
use metra_presupuesto::format::{MONEY, rounded};
use metra_presupuesto::formula::item_input_costs;
use metra_presupuesto::{IndexedSnapshot, is_percent_of_labor};

/// One input of the cronograma de adquisiciones.
#[derive(Clone, Debug, PartialEq)]
pub struct Supply {
    pub input: RecordId,
    pub name: String,
    pub unit: String,
    pub type_id: RecordId,
    pub price: f64,
    /// What the whole works spend on it.
    pub total: f64,
}

impl Supply {
    /// How much of it an amount buys; none when it has no price or is priced as a percentage.
    pub fn quantity(&self, amount: f64) -> Option<f64> {
        (self.price > 0. && !is_percent_of_labor(&self.unit)).then(|| amount / self.price)
    }
}

/// Each input's amounts by period.
#[derive(Clone, Debug, Default)]
pub struct Supplies {
    pub periods: Vec<Span>,
    /// By type (labor, materials, equipment, subcontracts), then by name.
    pub inputs: Vec<Supply>,
    /// `inputs × periods`, input by input.
    amounts: Vec<f64>,
    /// What every input costs in each period.
    pub totals: Vec<f64>,
}

impl Supplies {
    pub fn row(&self, at: usize) -> &[f64] {
        let width = self.periods.len();
        self.amounts.get(at * width..(at + 1) * width).unwrap_or(&[])
    }
}

/// The cronograma de adquisiciones of the budget scheduled as `plan`, `lead` working days ahead.
pub fn supplies(snapshot: &IndexedSnapshot, plan: &Plan, period: Period, lead: u32) -> Supplies {
    let spans = periods(plan, period);
    let width = spans.len();
    let spreader = Spreader::new(plan, &spans);
    // Row of each input by its position in the snapshot: a dense list, no map of copied ids.
    let mut rows: Vec<u32> = vec![u32::MAX; snapshot.inputs.len()];
    let mut inputs: Vec<Option<Supply>> = Vec::new();
    // Per-input row avoids O(R² · W) flat-vec reallocations as new inputs are discovered.
    let mut amounts: Vec<Vec<f64>> = Vec::new();
    item_input_costs(snapshot, |at, input, cost| {
        let Some(task) = plan.tasks.get(at).and_then(Option::as_ref) else { return };
        let Some(position) = snapshot.input_at(input) else { return };
        let row = match rows[position] {
            u32::MAX => {
                let found = &snapshot.inputs[position];
                rows[position] = inputs.len() as u32;
                inputs.push(Some(Supply { input: input.clone(), name: found.name.clone(), unit: found.unit_name.clone(), type_id: found.type_id.clone(), price: found.price.get(), total: 0. }));
                amounts.push(vec![0.; width]);
                inputs.len() - 1
            }
            row => row as usize,
        };
        inputs[row].as_mut().unwrap().total += cost;
        let (es, ef) = (task.es.saturating_sub(lead), task.ef.saturating_sub(lead).max(task.es.saturating_sub(lead)));
        spreader.spread(es, ef, cost, &mut amounts[row]);
    });
    let mut order: Vec<usize> = (0..inputs.len()).filter(|&row| inputs[row].as_ref().unwrap().total != 0.).collect();
    order.sort_by(|&a, &b| {
        let ia = inputs[a].as_ref().unwrap();
        let ib = inputs[b].as_ref().unwrap();
        type_rank(&ia.type_id).cmp(&type_rank(&ib.type_id)).then_with(|| ia.name.cmp(&ib.name))
    });
    let mut sorted_amounts = Vec::with_capacity(order.len() * width);
    let mut sorted_inputs = Vec::with_capacity(order.len());
    let mut totals = vec![0.; width];
    for &row in &order {
        // Every partida's share is in: the input's periods in cents, adding up to its total.
        let line = &mut amounts[row];
        to_cents(line);
        let mut supply = inputs[row].take().unwrap();
        supply.total = rounded(supply.total, MONEY);
        sorted_amounts.extend_from_slice(line);
        for (total, amount) in totals.iter_mut().zip(line.iter()) {
            *total += amount;
        }
        sorted_inputs.push(supply);
    }
    for total in &mut totals {
        *total = rounded(*total, MONEY);
    }
    Supplies { periods: spans, inputs: sorted_inputs, amounts: sorted_amounts, totals }
}

/// The types in the order of an ACU: labor, materials, equipment, subcontracts.
pub(super) fn type_rank(id: &RecordId) -> u8 {
    match id.key_str() {
        "labor" => 0,
        "material" => 1,
        "equipment" => 2,
        _ => 3,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendario::{Calendar, Date};
    use crate::ruta_critica::schedule;
    use crate::tareas::tests::item;
    use metra_presupuesto::{AcuRow, Amount, BudgetSnapshot, ProjectInput, Sheet};
    use rustc_hash::FxHashMap;
    use std::sync::Arc;

    fn input(key: &str, kind: &str, unit: &str, price: f64) -> ProjectInput {
        ProjectInput {
            id: RecordId::new("project_input", key),
            input: RecordId::new("input", key),
            name: key.to_owned(),
            price: Amount::new(price),
            unit_name: unit.to_owned(),
            type_id: RecordId::new("input_type", kind),
            type_name: kind.to_owned(),
            index: None,
        }
    }

    #[test]
    fn inputs_are_bought_as_their_partidas_go_and_ahead_if_asked() {
        // A: 10 m3 at 1 m3/day (10 days from Monday 2026-01-26, Monday to Friday), each m3 with
        // 2 bags of cement at 25 and 0.5 h of labor at 20.
        let mut a = item("01", 10., 1.);
        a.total_cost = Amount::new(10. * (50. + 10.));
        let cement = input("cemento", "material", "bls", 25.);
        let labor = input("peon", "labor", "hh", 20.);
        let acu = |key: &str, input: &ProjectInput, partial: f64| AcuRow {
            id: RecordId::new("project_acu", key),
            item_id: a.id.clone(),
            input_id: input.id.clone(),
            quantity: Amount::default(),
            crew_size: Amount::default(),
            waste: Amount::default(),
            labor_base: Amount::default(),
            applied_price: Amount::default(),
            partial_cost: Amount::new(partial),
        };
        let acus = vec![acu("1", &cement, 50.), acu("2", &labor, 10.)];
        let sheet = Sheet { items: vec![a.clone()], inputs: vec![cement, labor], acus, ..Default::default() };
        let snapshot = IndexedSnapshot::new(BudgetSnapshot {
            project: RecordId::new("projects", "p"),
            sheet: Arc::new(sheet),
            overhead: Default::default(),
            footer: Default::default(),
            footer_templates: Default::default(),
            overhead_templates: Default::default(),
            steel_bars: Default::default(),
        });
        let calendar = Calendar::new(0b1_1111, Vec::new()).unwrap();
        let plan = schedule(&snapshot.items, &FxHashMap::default(), &calendar, Date::parse("2026-01-26").unwrap());
        let supplies = supplies(&snapshot, &plan, Period::Month, 0);
        assert_eq!(supplies.inputs.iter().map(|supply| supply.name.as_str()).collect::<Vec<_>>(), ["peon", "cemento"], "labor first");
        assert_eq!(supplies.row(1), [250., 250.], "half the cement in each month");
        assert_eq!(supplies.inputs[1].quantity(250.), Some(10.), "ten bags");
        assert_eq!(supplies.totals, [300., 300.]);
        // Bought five working days ahead: all in January.
        let ahead = super::supplies(&snapshot, &plan, Period::Month, 5);
        assert_eq!(ahead.row(1), [500., 0.]);
        let tools = Supply {
            input: RecordId::new("input", "h"),
            name: "Herramientas".into(),
            unit: metra_presupuesto::PERCENT_OF_LABOR.into(),
            type_id: RecordId::new("input_type", "equipment"),
            price: 5.,
            total: 1.,
        };
        assert_eq!(tools.quantity(10.), None, "a percentage buys no quantity");
    }
}
