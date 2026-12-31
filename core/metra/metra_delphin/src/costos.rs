//! The costs Metra computes from a `.metra` file, walked over the file's rows: each row is costed by
//! `metra_calc::costo`, the very rule Metra's core uses, so a converted project adds up to the cent
//! as Metra shows it. Used to check a conversion from Delphin and to write Delphin's stored costs
//! when converting to it.

use metra_backup::metra_files::ProjectFile;
pub use metra_calc::costo::{PERCENT_OF_LABOR, is_percent_of_labor as is_percent};
use metra_calc::costo::{bar_extra, dimensions, measurement_partial, percent_partial, priced_partial, row_quantity, steel_kilos};
pub use metra_calc::numero::rounded;
use metra_calc::numero::{MONEY, QUANTITY};
use rustc_hash::FxHashMap;

/// An analysis by who owns it: a partida's code (`false`) or a subpartida's name (`true`).
pub type Key = (String, bool);

#[derive(Debug, Default)]
pub struct Costs {
    /// The unit cost of each partida and subpartida.
    pub unit: FxHashMap<Key, f64>,
    /// Each analysis row (`file.acus`, same order): quantity per unit and partial.
    pub rows: Vec<(f64, f64)>,
    /// Each subpartida row (`file.subs`, same order): its partial.
    pub subs: Vec<f64>,
    /// The labor subtotal of each analysis (what `%mo` rows take their percentage of).
    pub labor: FxHashMap<Key, f64>,
}

/// Every cost of `file`.
pub fn of(file: &ProjectFile) -> Costs {
    let mut prices: FxHashMap<&str, (f64, bool, bool)> = FxHashMap::with_capacity_and_hasher(file.inputs.len(), Default::default());
    for i in &file.inputs {
        let percent = is_percent(&i.unit);
        prices.insert(i.name.as_str(), (rounded(i.price, MONEY), percent, !percent && i.kind == "labor"));
    }
    let owner_cap = file.items.len() + file.subitems.len();
    let mut yields: FxHashMap<(&str, bool), (f64, f64)> = FxHashMap::with_capacity_and_hasher(owner_cap, Default::default());
    for item in file.items.iter().filter(|i| !i.title) {
        yields.insert((item.code.as_str(), false), (item.productivity, item.hours));
    }
    for item in &file.subitems {
        yields.insert((item.name.as_str(), true), (item.productivity, item.hours));
    }
    let mut rows = vec![(0., 0.); file.acus.len()];
    let mut own: FxHashMap<(&str, bool), f64> = FxHashMap::with_capacity_and_hasher(owner_cap, Default::default());
    let mut labor: FxHashMap<(&str, bool), f64> = FxHashMap::default();
    let mut deferred_percent: Vec<usize> = Vec::new();
    // Single pass: defer `%mo` rows until labor subtotals are known.
    for (at, row) in file.acus.iter().enumerate() {
        let Some(&(price, percent, is_labor)) = prices.get(row.input.as_str()) else { continue };
        if percent {
            deferred_percent.push(at);
            continue;
        }
        let key = (row.item.as_str(), row.subitem);
        let (productivity, hours) = yields.get(&key).copied().unwrap_or((1., 8.));
        let per_unit = row_quantity(row.quantity, row.crew, hours, productivity);
        let partial = priced_partial(per_unit, row.waste, price);
        rows[at] = (per_unit, partial);
        if is_labor {
            *labor.entry(key).or_default() += partial;
        }
        *own.entry(key).or_default() += partial;
    }
    for at in deferred_percent {
        let row = &file.acus[at];
        let key = (row.item.as_str(), row.subitem);
        let partial = percent_partial(row.quantity, labor.get(&key).copied().unwrap_or(0.));
        rows[at] = (row.quantity, partial);
        *own.entry(key).or_default() += partial;
    }
    let mut subs_by_owner: FxHashMap<(&str, bool), Vec<usize>> = FxHashMap::default();
    for (at, row) in file.subs.iter().enumerate() {
        subs_by_owner.entry((row.item.as_str(), row.subitem)).or_default().push(at);
    }
    let mut unit_borrowed: FxHashMap<(&str, bool), f64> = FxHashMap::with_capacity_and_hasher(yields.len(), Default::default());
    let mut open: Vec<(&str, bool)> = Vec::new();
    for &key in yields.keys() {
        cost_of(key, file, &subs_by_owner, &own, &mut unit_borrowed, &mut open);
    }
    let subs = file
        .subs
        .iter()
        .map(|row| {
            let price = unit_borrowed.get(&(row.sub.as_str(), row.sub_is_subitem)).copied().unwrap_or(0.);
            priced_partial(rounded(row.quantity, QUANTITY), row.waste, price)
        })
        .collect();
    let unit = unit_borrowed.into_iter().map(|((k, b), v)| ((k.to_owned(), b), v)).collect();
    let labor = labor.into_iter().map(|((k, b), v)| ((k.to_owned(), b), v)).collect();
    Costs { unit, rows, subs, labor }
}

/// A unit cost with the subpartidas it uses, each costed once; a cycle adds nothing.
fn cost_of<'a>(
    key: (&'a str, bool),
    file: &'a ProjectFile,
    subs_by_owner: &FxHashMap<(&'a str, bool), Vec<usize>>,
    own: &FxHashMap<(&'a str, bool), f64>,
    done: &mut FxHashMap<(&'a str, bool), f64>,
    open: &mut Vec<(&'a str, bool)>,
) -> f64 {
    if let Some(&cost) = done.get(&key) {
        return cost;
    }
    if open.contains(&key) {
        return 0.;
    }
    open.push(key);
    let mut unit = own.get(&key).copied().unwrap_or(0.);
    if let Some(indices) = subs_by_owner.get(&key) {
        for &at in indices {
            let row = &file.subs[at];
            let price = rounded(cost_of((row.sub.as_str(), row.sub_is_subitem), file, subs_by_owner, own, done, open), MONEY);
            unit += priced_partial(rounded(row.quantity, QUANTITY), row.waste, price);
        }
    }
    open.pop();
    let unit = rounded(unit, MONEY);
    done.insert(key, unit);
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
