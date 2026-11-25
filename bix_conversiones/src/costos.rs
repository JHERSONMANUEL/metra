//! The costs BIX computes from a `.bix` file, restated here because this program does not
//! depend on BIX's core (`bix_core::presupuesto::costs` is the rule): crew rows
//! `crew × hours / yield × price`, `%mo` rows a percentage of the labor subtotal, the rest
//! `quantity × (1 + waste/100) × price`, subpartidas `quantity × (1 + waste/100) × their unit
//! cost`; quantities to 4 decimals, money to 2. Used to check a conversion from Delphin and to
//! write Delphin's stored costs when converting to it.

use std::collections::HashMap;

use bix_backup::bix_files::ProjectFile;

/// BIX's unit for a percentage of the labor subtotal.
pub const PERCENT_OF_LABOR: &str = "%mo";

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

pub fn rounded(value: f64, decimals: i32) -> f64 {
    let scale = 10f64.powi(decimals);
    (value * scale).round() / scale
}

pub fn is_percent(unit: &str) -> bool {
    unit.trim().eq_ignore_ascii_case(PERCENT_OF_LABOR)
}

/// Every cost of `file`.
pub fn of(file: &ProjectFile) -> Costs {
    let prices: HashMap<&str, (f64, bool, bool)> = file
        .inputs
        .iter()
        .map(|i| {
            let percent = is_percent(&i.unit);
            (i.name.as_str(), (rounded(i.price, 2), percent, !percent && i.kind == "labor"))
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
                (row.quantity, rounded(row.quantity / 100. * rounded(costs.labor.get(&key).copied().unwrap_or(0.), 2), 2))
            } else {
                let (productivity, hours) = yields.get(&key).copied().unwrap_or((1., 8.));
                let per_unit = if row.crew > 0. { if productivity > 0. { row.crew * hours / productivity } else { 0. } } else { row.quantity };
                let per_unit = rounded(per_unit, 4);
                (per_unit, rounded(per_unit * (1. + row.waste / 100.) * price, 2))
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
            rounded(rounded(row.quantity, 4) * (1. + row.waste / 100.) * price, 2)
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
        let price = rounded(cost_of(&(row.sub.clone(), row.sub_is_subitem), file, own, done, open), 2);
        unit += rounded(rounded(row.quantity, 4) * (1. + row.waste / 100.) * price, 2);
    }
    open.pop();
    let unit = rounded(unit, 2);
    done.insert(key.clone(), unit);
    unit
}

/// The metrado of a partida as BIX adds it: its rows (a row's missing dimension counts 1) and
/// its steel in kilos. A row worked out by its own formula is not evaluated here: it counts
/// in `formulas`.
pub fn quantity(item: &bix_backup::bix_files::ItemInfo) -> (f64, usize) {
    let mut formulas = 0;
    let mut total = 0.;
    for row in &item.quantities {
        if row.formula.as_deref().is_some_and(|f| !f.trim().is_empty()) {
            formulas += 1;
            continue;
        }
        total += rounded(row.times * row.count * row.length.unwrap_or(1.) * row.width.unwrap_or(1.) * row.height.unwrap_or(1.), 2);
    }
    for row in &item.steel {
        let extra = |on: bool, count: f64, length: f64| if on { count * length } else { 0. };
        let partial = row.length + extra(row.hooks, row.hook_count, row.hook_length) + extra(row.splices, row.splice_count, row.splice_length);
        total += rounded(row.similar * row.count * rounded(partial, 2) * rounded(row.weight, 3), 2);
    }
    (rounded(total, 2), formulas)
}
