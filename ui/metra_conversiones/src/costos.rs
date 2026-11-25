//! The costs Metra computes from a `.metra` file, walked over the file's rows: each row is costed by
//! `metra_calc::costo`, the very rule Metra's core uses, so a converted project adds up to the cent
//! as Metra shows it. Used to check a conversion from Delphin and to write Delphin's stored costs
//! when converting to it.

use std::collections::HashMap;

use metra_backup::metra_files::ProjectFile;
pub use metra_calc::costo::{PERCENT_OF_LABOR, is_percent_of_labor as is_percent};
use metra_calc::costo::{bar_extra, dimensions, measurement_partial, percent_partial, priced_partial, row_quantity, steel_kilos};
pub use metra_calc::numero::rounded;
use metra_calc::numero::{MONEY, QUANTITY};

/// An analysis by who owns it: a partida's code (`false`) or a subpartida's name (`true`).
pub type Key = (String, bool);

#[derive(Debug, Default)]
pub struct Costs {
    /// The unit cost of each partida and subpartida.
    pub unit: HashMap<Key, f64>,
    /// Each analysis row (`file.acus`, same order): quantity per unit and partial.
    pub rows: Vec<(f64, f64)>,
    /// Each subpartida row (`file.subs`, same order): its partial.
    pub subs: Vec<f64>,
    /// The labor subtotal of each analysis (what `%mo` rows take their percentage of).
    pub labor: HashMap<Key, f64>,
}

/// Every cost of `file`.
pub fn of(file: &ProjectFile) -> Costs {
    let prices: HashMap<&str, (f64, bool, bool)> = file
        .inputs
        .iter()
        .map(|i| {
            let percent = is_percent(&i.unit);
            (i.name.as_str(), (rounded(i.price, MONEY), percent, !percent && i.kind == "labor"))
        })
        .collect();
    let mut yields: HashMap<Key, (f64, f64)> = HashMap::new();
    for item in file.items.iter().filter(|i| !i.title) {
        yields.insert((item.code.clone(), false), (item.productivity, item.hours));
    }
    for item in &file.subitems {
        yields.insert((item.name.clone(), true), (item.productivity, item.hours));
    }
    let mut costs = Costs { rows: vec![(0., 0.); file.acus.len()], ..Costs::default() };
    let mut own: HashMap<Key, f64> = HashMap::new();
    // Two passes: `%mo` rows need the labor subtotal of their analysis, known after the first.
    for percent_pass in [false, true] {
        for (at, row) in file.acus.iter().enumerate() {
            let Some(&(price, percent, is_labor)) = prices.get(row.input.as_str()) else { continue };
            if percent != percent_pass {
                continue;
            }
            let key = (row.item.clone(), row.subitem);
            let (per_unit, partial) = if percent {
                (row.quantity, percent_partial(row.quantity, costs.labor.get(&key).copied().unwrap_or(0.)))
            } else {
                let (productivity, hours) = yields.get(&key).copied().unwrap_or((1., 8.));
                let per_unit = row_quantity(row.quantity, row.crew, hours, productivity);
                (per_unit, priced_partial(per_unit, row.waste, price))
            };
            costs.rows[at] = (per_unit, partial);
            if is_labor {
                *costs.labor.entry(key.clone()).or_default() += partial;
            }
            *own.entry(key).or_default() += partial;
        }
    }
    let keys: Vec<Key> = yields.keys().cloned().collect();
    for key in keys {
        cost_of(&key, file, &own, &mut costs.unit, &mut Vec::new());
    }
    costs.subs = file
        .subs
        .iter()
        .map(|row| {
            let price = costs.unit.get(&(row.sub.clone(), row.sub_is_subitem)).copied().unwrap_or(0.);
            priced_partial(rounded(row.quantity, QUANTITY), row.waste, price)
        })
        .collect();
    costs
}

/// A unit cost with the subpartidas it uses, each costed once; a cycle adds nothing.
fn cost_of(key: &Key, file: &ProjectFile, own: &HashMap<Key, f64>, done: &mut HashMap<Key, f64>, open: &mut Vec<Key>) -> f64 {
    if let Some(&cost) = done.get(key) {
        return cost;
    }
    if open.contains(key) {
        return 0.;
    }
    open.push(key.clone());
    let mut unit = own.get(key).copied().unwrap_or(0.);
    for row in file.subs.iter().filter(|s| s.item == key.0 && s.subitem == key.1) {
        let price = rounded(cost_of(&(row.sub.clone(), row.sub_is_subitem), file, own, done, open), MONEY);
        unit += priced_partial(rounded(row.quantity, QUANTITY), row.waste, price);
    }
    open.pop();
    let unit = rounded(unit, MONEY);
    done.insert(key.clone(), unit);
    unit
}

/// The metrado of a partida as Metra adds it: its rows (a row's missing dimension counts 1) and
/// its steel in kilos. A row worked out by its own formula is not evaluated here: it counts
/// in `formulas`.
pub fn quantity(item: &metra_backup::metra_files::ItemInfo) -> (f64, usize) {
    let mut formulas = 0;
    let mut total = 0.;
    for row in &item.quantities {
        if row.formula.as_deref().is_some_and(|f| !f.trim().is_empty()) {
            formulas += 1;
            continue;
        }
        total += measurement_partial(row.times, row.count, dimensions(row.length, row.width, row.height));
    }
    for row in &item.steel {
        let bar = row.length + bar_extra(row.hooks, row.hook_count, row.hook_length) + bar_extra(row.splices, row.splice_count, row.splice_length);
        total += steel_kilos(row.similar, row.count, bar, row.weight);
    }
    (rounded(total, MONEY), formulas)
}
