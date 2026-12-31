//! Costs of a budget, computed from what the database stores: prices, quantities, crews,
//! yields and measurements. Nothing derived is saved, so changing a price is one write
//! however many partidas use it, and the whole budget is costed in one pass when it loads.
//!
//! Partial cost of an ACU row:
//! - with a crew (labor, equipment): crew × hours per day / productivity × price
//! - unit `%mo` (e.g. tools):        quantity / 100 × labor subtotal of the item
//! - any other row:                  quantity × (1 + waste / 100) × price
//!
//! Crew rows take the waste factor too (0 unless typed). The labor subtotal is the sum of
//! the item's labor rows that are not `%mo`. Unit cost = sum of the partial costs; total cost =
//! measured quantity × unit cost. Titles cost the sum of what they contain (`BudgetSnapshot::totals`).
//!
//! Every value is computed with the decimals it is shown with (`format::rounded`): prices,
//! partials, unit costs, metrados and totals with 2, ACU quantities with 4. So what is seen
//! adds up to the cent: a partial is the quantity × price shown, a unit cost the sum of the
//! partials shown, a total the metrado × unit cost shown, a metrado the sum of its rows.
//!
//! A subpartida row adds quantity × (1 + waste / 100) × the unit cost of the partida it uses,
//! which may use others in turn: those are costed first (depth first, once each). It is not
//! labor, so `%mo` rows leave it out. Without subpartidas that pass is skipped.

use metra_calc::costo::{percent_partial, priced_partial, row_quantity};
use metra_comun::RecordId;
use rustc_hash::FxHashMap as HashMap;

use crate::Amount;
use crate::format::{MONEY, QUANTITY, rounded};
use crate::model::{BudgetSnapshot, InputType, Sheet, SubRow, is_percent_of_labor};

/// What a row needs from its input.
#[derive(Clone, Copy)]
struct Price {
    price: f64,
    percent: bool,
    labor: bool,
}

/// What a row needs from its item, and what the item adds up.
#[derive(Clone, Copy, Default)]
struct Totals {
    hours: f64,
    productivity: f64,
    labor: f64,
    unit: f64,
}

/// Positions of `items` followed by `subitems`, indexed by `RecordId` without storing key
/// pointers in the hash table (4 bytes/entry using `u32`).
struct ItemPositions {
    table: hashbrown::HashTable<u32>,
}

impl ItemPositions {
    fn new(items: &[crate::BudgetItem], subitems: &[crate::BudgetItem]) -> Self {
        let total = items.len() + subitems.len();
        let mut table = hashbrown::HashTable::with_capacity(total);
        let id_at = |at: u32| -> &RecordId {
            let at = at as usize;
            if at < items.len() { &items[at].id } else { &subitems[at - items.len()].id }
        };
        for (at, item) in items.iter().chain(subitems.iter()).enumerate() {
            if !item.is_title() {
                let hash = hash_id(&item.id);
                table.insert_unique(hash, at as u32, |&other| hash_id(id_at(other)));
            }
        }
        Self { table }
    }

    #[inline]
    fn get<'a>(&self, items: &'a [crate::BudgetItem], subitems: &'a [crate::BudgetItem], wanted: &RecordId) -> Option<(&'a RecordId, usize)> {
        let id_at = |at: u32| -> &'a RecordId {
            let at = at as usize;
            if at < items.len() { &items[at].id } else { &subitems[at - items.len()].id }
        };
        let at = *self.table.find(hash_id(wanted), |&at| id_at(at) == wanted)?;
        Some((id_at(at), at as usize))
    }
}

#[inline(always)]
fn hash_id(id: &RecordId) -> u64 {
    use std::hash::BuildHasher;
    rustc_hash::FxBuildHasher.hash_one(id)
}

/// Fills every derived value of `snapshot`: price, labor base and partial cost of each ACU
/// and subpartida row, unit and total cost of each item and subpartida.
pub fn calculate(snapshot: &mut BudgetSnapshot) {
    let scratch = bumpalo::Bump::with_capacity(1024);
    calculate_with_scratch(snapshot, &scratch);
}

/// Same as `calculate`, reusing caller-provided arena `scratch` for short-lived buffers.
pub fn calculate_with_scratch(snapshot: &mut BudgetSnapshot, scratch: &bumpalo::Bump) {
    let Sheet { items, subitems, inputs, acus, subs, .. } = std::sync::Arc::make_mut(&mut snapshot.sheet);
    let mut prices: HashMap<&RecordId, Price> = HashMap::with_capacity_and_hasher(inputs.len(), Default::default());
    for input in inputs.iter() {
        let percent = is_percent_of_labor(&input.unit_name);
        let price = Price { price: rounded(float(input.price), MONEY), percent, labor: !percent && InputType::is_labor(&input.type_id) };
        prices.insert(&input.id, price);
    }
    let positions = ItemPositions::new(items, subitems);
    let total_items = items.len() + subitems.len();
    let mut totals = bumpalo::collections::Vec::with_capacity_in(total_items, scratch);
    for item in items.iter().chain(subitems.iter()) {
        totals.push(Totals { hours: float(item.hours_per_day), productivity: float(item.productivity), ..Totals::default() });
    }
    // Pass 1: cost every non-`%mo` row in place and defer only the `%mo` rows (typically 5–10%)
    // until each item's labor subtotal is known. Rows arrive grouped by partida, so the previous
    // item lookup is reused without hashing its id.
    let mut previous: Option<(&RecordId, usize)> = None;
    let mut percent_rows: bumpalo::collections::Vec<'_, (usize, Price, usize)> = bumpalo::collections::Vec::new_in(scratch);
    for (row_at, row) in acus.iter_mut().enumerate() {
        row.applied_price = Amount::new(0.);
        row.labor_base = Amount::new(0.);
        row.partial_cost = Amount::new(0.);
        let Some(&input) = prices.get(&row.input_id) else {
            continue;
        };
        let at = match previous {
            Some((id, at)) if *id == row.item_id => at,
            _ => {
                let Some((id, at)) = positions.get(items, subitems, &row.item_id) else {
                    continue;
                };
                previous = Some((id, at));
                at
            }
        };
        if input.percent {
            percent_rows.push((row_at, input, at));
            continue;
        }
        let item = &mut totals[at];
        let per_unit = row_quantity(float(row.quantity), float(row.crew_size), item.hours, item.productivity);
        let partial = priced_partial(per_unit, float(row.waste), input.price);
        if input.labor {
            item.labor += partial;
        }
        item.unit += partial;
        row.applied_price = Amount::new(input.price);
        row.partial_cost = Amount::new(partial);
    }
    // Pass 2: `%mo` rows now that every item's labor subtotal is complete.
    for (row_at, input, at) in percent_rows {
        let row = &mut acus[row_at];
        let item = &mut totals[at];
        let partial = percent_partial(float(row.quantity), item.labor);
        let labor_base = rounded(item.labor, MONEY);
        item.unit += partial;
        row.applied_price = Amount::new(input.price);
        row.labor_base = Amount::new(labor_base);
        row.partial_cost = Amount::new(partial);
    }
    if !subs.is_empty() {
        add_subitems(&mut totals, &positions, items, subitems, subs, scratch);
    }
    drop(positions);
    // Titles and items without rows add nothing: their unit stays 0.
    for (item, totals) in items.iter_mut().chain(subitems.iter_mut()).zip(totals.iter()) {
        let unit = rounded(totals.unit, MONEY);
        // The metrado shown: the sum of its rows (each with its shown decimals), or the typed or
        // imported quantity of a partida without rows.
        let quantity = if !item.steel.is_empty() {
            // Measured as steel: the kilos of its bars.
            crate::metrados::steel::kilos(&item.steel)
        } else if item.quantities.is_empty() {
            rounded(float(item.total_quantity), MONEY)
        } else {
            crate::metrados::measurement::rows_total(&item.quantities)
        };
        item.total_quantity = Amount::new(quantity);
        item.unit_cost = Amount::new(unit);
        item.total_cost = Amount::new(rounded(quantity * unit, MONEY));
    }
}

/// Adds each subpartida row to the unit cost of the partida that uses it, costing what it uses
/// first: an explicit stack, so a long chain cannot overflow. The database refuses cycles
/// (add_sub.surql); one found anyway takes the unit reached so far instead of looping.
fn add_subitems(totals: &mut [Totals], positions: &ItemPositions, items: &[crate::BudgetItem], subitems: &[crate::BudgetItem], subs: &mut [SubRow], scratch: &bumpalo::Bump) {
    // Sparse adjacency map: only items that actually reference subpartidas allocate entries,
    // avoiding a `totals.len()`-sized Vec<Vec<_>> when few partidas use subpartidas.
    let mut calls: HashMap<usize, bumpalo::collections::Vec<'_, (usize, usize)>> = HashMap::with_capacity_and_hasher(subs.len().min(totals.len()), Default::default());
    for (at, row) in subs.iter_mut().enumerate() {
        row.applied_price = Amount::new(0.);
        row.partial_cost = Amount::new(0.);
        if let (Some((_, from)), Some((_, to))) = (positions.get(items, subitems, &row.item_id), positions.get(items, subitems, &row.sub_id)) {
            calls.entry(from).or_insert_with(|| bumpalo::collections::Vec::new_in(scratch)).push((at, to));
        }
    }
    if calls.is_empty() {
        return;
    }
    const NEW: u8 = 0;
    const OPEN: u8 = 1;
    const DONE: u8 = 2;
    // One byte per item in arena: lookup without hashing or heap alloc.
    let mut state = bumpalo::collections::Vec::with_capacity_in(totals.len(), scratch);
    state.resize(totals.len(), NEW);
    let mut stack: bumpalo::collections::Vec<'_, (usize, usize)> = bumpalo::collections::Vec::new_in(scratch);
    for &start in calls.keys() {
        if state[start] != NEW {
            continue;
        }
        state[start] = OPEN;
        stack.push((start, 0));
        while let Some((node, next)) = stack.last_mut() {
            let node = *node;
            if let Some(&(_, to)) = calls.get(&node).and_then(|edges| edges.get(*next)) {
                *next += 1;
                if state[to] == NEW && calls.contains_key(&to) {
                    state[to] = OPEN;
                    stack.push((to, 0));
                }
                continue;
            }
            // Everything it uses is costed: add them.
            if let Some(edges) = calls.get(&node) {
                for &(at, to) in edges {
                    let row = &mut subs[at];
                    let price = rounded(totals[to].unit, MONEY);
                    let quantity = rounded(float(row.quantity), QUANTITY);
                    let partial = priced_partial(quantity, float(row.waste), price);
                    totals[node].unit += partial;
                    row.applied_price = Amount::new(price);
                    row.partial_cost = Amount::new(partial);
                }
            }
            state[node] = DONE;
            stack.pop();
        }
    }
}

#[inline]
fn float(value: Amount) -> f64 {
    Some(value.get()).filter(|value| value.is_finite()).unwrap_or_default()
}

/// What each input of the project costs in the whole budget: metrado × partial of every ACU
/// row of every partida, and per unit of each subpartida it uses: quantity (as costed, with
/// four decimals) × (1 + waste / 100), nested. A cycle (refused when saved) adds nothing more.
pub fn input_costs(snapshot: &crate::IndexedSnapshot) -> rustc_hash::FxHashMap<RecordId, f64> {
    let mut dense = vec![0.0_f64; snapshot.inputs.len()];
    let mut extra: rustc_hash::FxHashMap<RecordId, f64> = rustc_hash::FxHashMap::default();
    item_input_costs(snapshot, |_, input, cost| {
        if let Some(at) = snapshot.input_at(input) {
            dense[at] += cost;
        } else {
            *extra.entry(input.clone()).or_insert(0.0) += cost;
        }
    });
    let non_zero = dense.iter().filter(|&&c| c != 0.0).count() + extra.len();
    let mut costs: rustc_hash::FxHashMap<RecordId, f64> = rustc_hash::FxHashMap::with_capacity_and_hasher(non_zero, Default::default());
    for (at, &cost) in dense.iter().enumerate() {
        if cost != 0.0 {
            costs.insert(snapshot.inputs[at].id.clone(), cost);
        }
    }
    for (id, cost) in extra {
        if cost != 0.0 {
            costs.insert(id, cost);
        }
    }
    costs
}

/// What each partida of the sheet spends on each input, as `input_costs` adds them up.
pub fn item_input_costs(snapshot: &crate::IndexedSnapshot, mut each: impl FnMut(usize, &RecordId, f64)) {
    let mut memo: rustc_hash::FxHashMap<&RecordId, Vec<(&RecordId, f64)>> = rustc_hash::FxHashMap::default();
    let mut direct: Vec<(&RecordId, f64)> = Vec::new();
    let mut nested: Vec<(&RecordId, f64)> = Vec::new();
    let mut scratch = PerUnitScratch::default();
    for (at, item) in snapshot.items.iter().enumerate().filter(|(_, item)| !item.is_title()) {
        let metrado = item.total_quantity.get();
        if metrado == 0. {
            continue;
        }
        direct.clear();
        nested.clear();
        direct.extend(snapshot.acu_rows(&item.id).map(|row| (&row.input_id, metrado * row.partial_cost.get())));
        for row in snapshot.sub_rows(&item.id) {
            let factor = metrado * rounded(row.quantity.get(), QUANTITY) * (1. + rounded(row.waste.get(), MONEY) / 100.);
            per_unit(snapshot, &item.id, &row.sub_id, &mut memo, &mut scratch);
            if let Some(known) = memo.get(&row.sub_id) {
                nested.extend(known.iter().map(|&(input, cost)| (input, factor * cost)));
            }
        }
        let raw: f64 = direct.iter().map(|(_, cost)| cost).chain(nested.iter().map(|(_, cost)| cost)).sum();
        let scale = if raw != 0. { item.total_cost.get() / raw } else { 1. };
        for &(input, cost) in &direct {
            each(at, input, cost * scale);
        }
        for &(input, cost) in &nested {
            each(at, input, cost * scale);
        }
    }
}

#[derive(Default)]
struct PerUnitScratch<'a> {
    stack: Vec<(&'a RecordId, bool)>,
    open: rustc_hash::FxHashSet<&'a RecordId>,
    spent: rustc_hash::FxHashMap<&'a RecordId, f64>,
}

fn per_unit<'a>(
    snapshot: &'a crate::IndexedSnapshot,
    top: &'a RecordId,
    root: &'a RecordId,
    memo: &mut rustc_hash::FxHashMap<&'a RecordId, Vec<(&'a RecordId, f64)>>,
    scratch: &mut PerUnitScratch<'a>,
) {
    if memo.contains_key(root) {
        return;
    }
    scratch.stack.clear();
    scratch.open.clear();
    scratch.stack.push((root, false));
    scratch.open.insert(top);
    let factor = |row: &SubRow| rounded(row.quantity.get(), QUANTITY) * (1. + rounded(row.waste.get(), MONEY) / 100.);
    while let Some((item, ready)) = scratch.stack.pop() {
        if ready {
            scratch.spent.clear();
            for row in snapshot.acu_rows(item) {
                *scratch.spent.entry(&row.input_id).or_default() += row.partial_cost.get();
            }
            for row in snapshot.sub_rows(item) {
                let Some(known) = memo.get(&row.sub_id) else { continue };
                let scale = factor(row);
                for &(input, cost) in known {
                    *scratch.spent.entry(input).or_default() += scale * cost;
                }
            }
            scratch.open.remove(item);
            memo.insert(item, scratch.spent.iter().filter(|&(_, &cost)| cost != 0.).map(|(&id, &cost)| (id, cost)).collect());
            continue;
        }
        if memo.contains_key(item) || scratch.open.contains(item) {
            continue;
        }
        scratch.open.insert(item);
        scratch.stack.push((item, true));
        scratch
            .stack
            .extend(snapshot.sub_rows(item).map(|row| (&row.sub_id, false)).filter(|(sub, _)| !memo.contains_key(sub) && !scratch.open.contains(sub)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AcuRow, BudgetItem, InputType, ProjectInput};

    fn n(value: f64) -> Amount {
        Amount::new(value)
    }

    fn item(key: &str, kind: &str, productivity: f64, hours: f64, quantity: f64) -> BudgetItem {
        BudgetItem {
            id: RecordId::new("project_item", key),
            item: key.into(),
            code: key.into(),
            kind: kind.into(),
            parent: None,
            unit: "m2".into(),
            specs: String::new(),
            productivity: n(productivity),
            hours_per_day: n(hours),
            total_quantity: n(quantity),
            unit_cost: n(999.),
            total_cost: n(999.),
            quantities: Vec::new(),
            steel: Vec::new(),
        }
    }

    fn input(key: &str, kind: &str, unit: &str, price: f64) -> ProjectInput {
        ProjectInput {
            id: RecordId::new("project_input", key),
            input: RecordId::new("input", key),
            name: key.into(),
            price: n(price),
            unit_name: unit.into(),
            type_id: RecordId::new("input_type", kind),
            type_name: kind.into(),
            index: None,
        }
    }

    fn acu(item: &str, input: &str, quantity: f64, crew: f64, waste: f64) -> AcuRow {
        AcuRow {
            id: RecordId::new("project_acu", format!("{item}-{input}")),
            item_id: RecordId::new("project_item", item),
            input_id: RecordId::new("project_input", input),
            quantity: n(quantity),
            crew_size: n(crew),
            waste: n(waste),
            labor_base: n(999.),
            applied_price: n(999.),
            partial_cost: n(999.),
        }
    }

    fn costed(items: Vec<BudgetItem>, inputs: Vec<ProjectInput>, acus: Vec<AcuRow>) -> BudgetSnapshot {
        let mut snapshot = BudgetSnapshot {
            project: RecordId::new("projects", "p"),
            sheet: std::sync::Arc::new(Sheet { items, subitems: Vec::new(), inputs, input_types: Vec::<InputType>::new(), acus, subs: Vec::new() }),
            overhead: Default::default(),
            footer: Default::default(),
            footer_templates: Default::default(),
            overhead_templates: Default::default(),
            steel_bars: Default::default(),
        };
        calculate(&mut snapshot);
        snapshot
    }

    fn partial(snapshot: &BudgetSnapshot, key: &str) -> f64 {
        let id = RecordId::new("project_acu", key);
        float(snapshot.acus.iter().find(|row| row.id == id).unwrap().partial_cost)
    }

    fn close(actual: f64, expected: f64) {
        assert!((actual - expected).abs() < 1e-9, "{actual} != {expected}");
    }

    #[test]
    fn crew_rows_use_hours_and_productivity_and_ignore_the_quantity() {
        // 4 × 8 h / 2 = 16 per unit × 10 = 160; the typed quantity 2 does not count.
        let snapshot = costed(vec![item("wall", "item", 2., 8., 3.)], vec![input("mason", "labor", "hh", 10.)], vec![acu("wall", "mason", 2., 4., 0.)]);
        close(partial(&snapshot, "wall-mason"), 160.);
        close(float(snapshot.acus[0].applied_price), 10.);
        close(float(snapshot.items[0].unit_cost), 160.);
        close(float(snapshot.items[0].total_cost), 480.);
    }

    #[test]
    fn materials_take_their_waste_and_items_add_every_row() {
        // 2 × 1.05 × 30 = 63 cement, plus 1 × 8 / 1 × 20 = 160 labor.
        let snapshot = costed(
            vec![item("slab", "item", 1., 8., 2.)],
            vec![input("cement", "material", "bls", 30.), input("peon", "labor", "hh", 20.)],
            vec![acu("slab", "cement", 2., 0., 5.), acu("slab", "peon", 0., 1., 0.)],
        );
        close(partial(&snapshot, "slab-cement"), 63.);
        close(float(snapshot.items[0].unit_cost), 223.);
        close(float(snapshot.items[0].total_cost), 446.);
    }

    #[test]
    fn percent_rows_take_their_share_of_labor_only() {
        // Labor 160 + 40 = 200; tools 5 % = 10 whatever their price or order; the material
        // and the equipment crew stay out of the base.
        let snapshot = costed(
            vec![item("wall", "item", 1., 8., 1.)],
            vec![
                input("tools", "equipment", "%mo", 99.),
                input("peon", "labor", "hh", 20.),
                input("foreman", "labor", "hh", 5.),
                input("mixer", "equipment", "hm", 7.),
                input("sand", "material", "m3", 50.),
            ],
            vec![acu("wall", "tools", 5., 0., 0.), acu("wall", "peon", 0., 1., 0.), acu("wall", "foreman", 0., 1., 0.), acu("wall", "mixer", 0., 1., 0.), acu("wall", "sand", 1., 0., 0.)],
        );
        close(partial(&snapshot, "wall-tools"), 10.);
        close(float(snapshot.acus[0].labor_base), 200.);
        close(float(snapshot.acus[1].labor_base), 0.);
        close(float(snapshot.items[0].unit_cost), 10. + 160. + 40. + 56. + 50.);
    }

    #[test]
    fn titles_and_items_without_acu_cost_nothing_and_stale_values_are_replaced() {
        let snapshot = costed(
            vec![item("01", "title", 1., 8., 0.), item("empty", "item", 1., 8., 5.)],
            vec![input("cement", "material", "bls", 30.)],
            // A row of a title or of an unknown input is not costed.
            vec![acu("01", "cement", 1., 0., 0.), acu("empty", "gone", 1., 0., 0.)],
        );
        for item in &snapshot.items {
            close(float(item.unit_cost), 0.);
            close(float(item.total_cost), 0.);
        }
        for row in &snapshot.acus {
            close(float(row.partial_cost), 0.);
        }
    }

    /// 10 000 partidas under 100 titles, three ACU rows each: every cost, every title total and
    /// the lookups of the view, in one pass. `--nocapture` prints the time.
    #[test]
    fn ten_thousand_items_cost_in_one_pass() {
        use crate::IndexedSnapshot;
        let mut items = Vec::new();
        let mut acus = Vec::new();
        for title in 1..=99 {
            items.push(item(&format!("{title:02}"), "title", 1., 8., 0.));
            for row in 1..=99 {
                let key = format!("{title:02}.{row:02}");
                items.push(item(&key, "item", 2., 8., 10.));
                acus.push(acu(&key, "peon", 0., 1., 0.));
                acus.push(acu(&key, "cement", 2., 0., 5.));
                acus.push(acu(&key, "tools", 5., 0., 0.));
            }
        }
        let inputs = vec![input("peon", "labor", "hh", 20.), input("cement", "material", "bls", 30.), input("tools", "equipment", "%mo", 0.)];
        let rows = items.len() - 99;
        let started = std::time::Instant::now();
        let snapshot = IndexedSnapshot::new(costed(items, inputs, acus));
        let elapsed = started.elapsed();
        // 80 labor + 63 cement + 4 tools = 147 per unit; × 10 × 99 rows per title.
        close(float(snapshot.items[1].unit_cost), 147.);
        close(snapshot.title_total("01"), 147. * 10. * 99.);
        close(snapshot.direct_cost(), 147. * 10. * rows as f64);
        println!("{rows} partidas, {} ACU rows costed and indexed in {elapsed:?}", snapshot.acus.len());
        assert!(elapsed.as_secs_f64() < 2., "{elapsed:?}");
    }

    fn sub(item: &str, used: &str, quantity: f64, waste: f64) -> SubRow {
        SubRow {
            id: RecordId::new("project_sub", format!("{item}-{used}")),
            item_id: RecordId::new("project_item", item),
            sub_id: RecordId::new("project_item", used),
            quantity: n(quantity),
            waste: n(waste),
            applied_price: n(999.),
            partial_cost: n(999.),
        }
    }

    fn with_subs(items: Vec<BudgetItem>, subitems: Vec<BudgetItem>, acus: Vec<AcuRow>, subs: Vec<SubRow>) -> BudgetSnapshot {
        let mut snapshot = BudgetSnapshot {
            project: RecordId::new("projects", "p"),
            sheet: std::sync::Arc::new(Sheet {
                items,
                subitems,
                inputs: vec![input("cement", "material", "bls", 10.), input("peon", "labor", "hh", 20.), input("tools", "equipment", "%mo", 0.)],
                input_types: Vec::new(),
                acus,
                subs,
            }),
            overhead: Default::default(),
            footer: Default::default(),
            footer_templates: Default::default(),
            overhead_templates: Default::default(),
            steel_bars: Default::default(),
        };
        calculate(&mut snapshot);
        snapshot
    }

    #[test]
    fn subpartidas_take_codes_under_the_first_partida_using_them() {
        let coded = |key: &str, code: &str| BudgetItem { code: code.into(), ..item(key, "item", 1., 8., 1.) };
        let snapshot = crate::IndexedSnapshot::new(with_subs(
            vec![coded("wall", "10.01.01"), coded("floor", "10.01.02")],
            ["block", "concrete", "mortar", "unused"].into_iter().map(|key| item(key, "subitem", 1., 8., 0.)).collect(),
            Vec::new(),
            vec![sub("wall", "concrete", 1., 0.), sub("concrete", "mortar", 1., 0.), sub("floor", "concrete", 1., 0.), sub("floor", "block", 1., 0.)],
        ));
        let order: Vec<(&str, &str)> = snapshot.subitems_by_code().map(|(sub, code)| (sub.item.as_str(), code)).collect();
        assert_eq!(order, [("concrete", "10.1.1.1"), ("mortar", "10.1.1.1.1"), ("block", "10.1.2.1"), ("unused", "")]);
        assert_eq!(snapshot.subitem_code(&RecordId::new("project_item", "block")), "10.1.2.1");
        assert_eq!(snapshot.sub_callers(&RecordId::new("project_item", "concrete")).count(), 2);
    }

    #[test]
    fn subpartidas_add_their_unit_cost_nested_and_stay_out_of_labor() {
        // mortar = 2 × 10 = 20; concrete = 3 × 10 + 0.5 × 20 = 40;
        // wall = 8 labor + 5 % of 8 + 2 × 1.1 × 40 (concrete is not labor) = 8.4 + 88.
        let snapshot = with_subs(
            vec![item("wall", "item", 1., 8., 2.)],
            vec![item("concrete", "subitem", 1., 8., 0.), item("mortar", "subitem", 1., 8., 0.)],
            vec![acu("wall", "peon", 0.05, 0., 0.), acu("wall", "tools", 5., 0., 0.), acu("concrete", "cement", 3., 0., 0.), acu("mortar", "cement", 2., 0., 0.)],
            vec![sub("wall", "concrete", 2., 10.), sub("concrete", "mortar", 0.5, 0.)],
        );
        close(float(snapshot.subitems[1].unit_cost), 20.);
        close(float(snapshot.subitems[0].unit_cost), 40.);
        close(float(snapshot.subs[0].applied_price), 40.);
        close(float(snapshot.subs[0].partial_cost), 88.);
        close(float(snapshot.items[0].unit_cost), 1. + 0.05 + 88.);
        close(float(snapshot.items[0].total_cost), 2. * 89.05);
        // A subpartida is not in the sheet: its total is not counted.
        close(snapshot.totals().1, 2. * 89.05);
    }

    #[test]
    fn a_cycle_or_a_missing_end_never_loops_or_costs() {
        let snapshot = with_subs(
            vec![item("a", "item", 1., 8., 1.)],
            vec![item("b", "subitem", 1., 8., 0.)],
            vec![acu("a", "cement", 1., 0., 0.), acu("b", "cement", 1., 0., 0.)],
            vec![sub("a", "b", 1., 0.), sub("b", "a", 1., 0.), sub("a", "gone", 1., 0.)],
        );
        for item in snapshot.items.iter().chain(&snapshot.subitems) {
            assert!(float(item.unit_cost).is_finite());
        }
        close(float(snapshot.subs[2].partial_cost), 0.);
    }

    #[test]
    fn a_long_chain_of_subpartidas_does_not_overflow() {
        // s0 uses s1 … uses s49 999: each adds its own 10, so s0 costs 500 000.
        let count = 50_000;
        let subitems = Vec::from_fn(count, |at| item(&format!("s{at}"), "subitem", 1., 8., 0.));
        let acus = Vec::from_fn(count, |at| acu(&format!("s{at}"), "cement", 1., 0., 0.));
        let subs = Vec::from_fn(count - 1, |at| sub(&format!("s{at}"), &format!("s{}", at + 1), 1., 0.));
        let snapshot = with_subs(Vec::new(), subitems, acus, subs);
        close(float(snapshot.subitems[0].unit_cost), 10. * count as f64);
    }

    #[test]
    fn whole_numbers_divide_as_fractions() {
        // 1 × 8 / 16 = 0.5 h × 30 = 15; 2 × 1.05 × 10 = 21; 5 % of 15 = 0.75.
        // As the load reads them: the engine keeps these as integers.
        let int = |value: i64| Amount::new(value as f64);
        let mut wall = item("wall", "item", 1., 8., 1.);
        wall.productivity = int(16);
        wall.hours_per_day = int(8);
        let mut mason = acu("wall", "mason", 0., 0., 0.);
        mason.crew_size = int(1);
        let mut sand = acu("wall", "sand", 0., 0., 0.);
        sand.quantity = int(2);
        sand.waste = int(5);
        let mut tools = acu("wall", "tools", 0., 0., 0.);
        tools.quantity = int(5);
        let snapshot = costed(vec![wall], vec![input("mason", "labor", "hh", 30.), input("sand", "material", "m3", 10.), input("tools", "equipment", "%mo", 0.)], vec![mason, sand, tools]);
        close(partial(&snapshot, "wall-mason"), 15.);
        close(partial(&snapshot, "wall-sand"), 21.);
        close(partial(&snapshot, "wall-tools"), 0.75);
        close(float(snapshot.items[0].unit_cost), 36.75);
    }

    /// What is shown adds up, to the cent, over 500 partidas with awkward values: each partial is
    /// the quantity × price shown, a unit cost the sum of the partials shown, a metrado the sum
    /// of its rows shown, a total the metrado × unit cost shown, a title the sum of its totals.
    #[test]
    fn what_is_shown_adds_up_to_the_cent() {
        use crate::format::money;
        use crate::metrados::measurement::Measurement;
        let shown = |value: &Amount, decimals: usize| money(float(*value), decimals).replace(',', "").parse::<f64>().unwrap();
        let cents = |value: f64| (crate::format::rounded(value, 2) * 100.).round() as i64;
        let mut seed = 7u64;
        let mut next = move |low: f64, high: f64| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            low + (seed >> 11) as f64 / (1u64 << 53) as f64 * (high - low)
        };
        let mut title = item("t", "title", 1., 8., 0.);
        title.code = "01".into();
        let (mut items, mut inputs, mut acus) = (vec![title], Vec::new(), Vec::new());
        for at in 0..500 {
            let key = format!("i{at}");
            let mut partida = item(&key, "item", next(0.5, 37.), 8., 0.);
            partida.code = format!("01.{at:04}");
            partida.quantities = (0..3)
                .map(|_| Measurement {
                    description: String::new(),
                    times: n(1.),
                    count: n(next(1., 4.).round()),
                    length: Some(n(next(0.1, 12.))),
                    width: Some(n(next(0.1, 3.))),
                    height: None,
                    formula: None,
                })
                .collect();
            items.push(partida);
            for (kind, unit) in [("labor", "hh"), ("material", "bls"), ("equipment", "%mo")] {
                let name = format!("{key}-{kind}");
                inputs.push(input(&name, kind, unit, next(0.5, 80.)));
                let (quantity, crew, waste) = match kind {
                    "labor" => (0., next(0.1, 3.), 0.),
                    "material" => (next(0.01, 9.), 0., 5.),
                    _ => (3., 0., 0.),
                };
                acus.push(acu(&key, &name, quantity, crew, waste));
            }
        }
        let snapshot = costed(items, inputs, acus);
        let mut sheet = 0;
        for partida in snapshot.items.iter().filter(|item| !item.is_title()) {
            let mut partials = 0;
            for row in snapshot.acus.iter().filter(|row| row.item_id == partida.id) {
                let crew = float(row.crew_size);
                let percent = format!("{:?}", row.input_id.key).contains("equipment");
                let quantity = if crew > 0. { crew * float(partida.hours_per_day) / float(partida.productivity) } else { float(row.quantity) };
                let quantity = shown(&Amount::new(quantity), 4);
                let price = shown(if percent { &row.labor_base } else { &row.applied_price }, 2);
                let factor = if percent { 1. / 100. } else { 1. + float(row.waste) / 100. };
                let partial = cents(shown(&row.partial_cost, 2));
                assert_eq!(partial, cents(quantity * factor * price), "{:?}: {quantity} × {price}", row.id);
                partials += partial;
            }
            assert_eq!(cents(shown(&partida.unit_cost, 2)), partials, "unit cost of {}", partida.item);
            let rows: i64 = partida.quantities.iter().map(|row| cents(row.total())).sum();
            let metrado = shown(&partida.total_quantity, 2);
            assert_eq!(cents(metrado), rows, "metrado of {}", partida.item);
            let total = cents(shown(&partida.total_cost, 2));
            assert_eq!(total, cents(metrado * shown(&partida.unit_cost, 2)), "total of {}", partida.item);
            sheet += total;
        }
        {
            // The relación de insumos adds up to the costo directo of the pie.
            let (_, direct) = snapshot.totals();
            let indexed = crate::IndexedSnapshot::new(snapshot.clone());
            let inputs: f64 = input_costs(&indexed).values().sum();
            assert!((inputs - direct).abs() < 1e-6, "inputs {inputs} against direct {direct}");
        }
        let (titles, direct) = snapshot.totals();
        assert_eq!(cents(titles["01"]), sheet);
        assert_eq!(cents(direct), sheet);
    }

    /// What every change pays in Rust after its query: costing the whole budget and indexing it
    /// for the view. `cargo test -p metra_presupuesto costing_ten_thousand -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn costing_ten_thousand_partidas() {
        use crate::IndexedSnapshot;
        let inputs: Vec<ProjectInput> = (0..60)
            .map(|i| match i % 3 {
                0 => input(&format!("labor{i}"), "labor", "hh", 20.),
                1 => input(&format!("material{i}"), "material", "bls", 30.),
                _ => input(&format!("tools{i}"), "equipment", "%mo", 0.),
            })
            .collect();
        let items = Vec::from_fn(9_800, |i| item(&format!("{i:05}"), "item", 4., 8., 12.5));
        let acus: Vec<AcuRow> = items
            .iter()
            .enumerate()
            .flat_map(|(i, item)| {
                let key = item.code.clone();
                (0..3).map(move |r| acu(&key, &inputs_key((i + r * 7) % 60), 1.25, if r == 0 { 2. } else { 0. }, 5.))
            })
            .collect();
        fn inputs_key(i: usize) -> String {
            match i % 3 {
                0 => format!("labor{i}"),
                1 => format!("material{i}"),
                _ => format!("tools{i}"),
            }
        }
        let snapshot = costed(items, inputs, acus);
        let mut times = Vec::new();
        // What a partial reload pays before costing: its own copy of the sheet (`Reach::patch`).
        let mut copies = Vec::new();
        for _ in 0..5 {
            let mut copy = snapshot.clone();
            let started = std::time::Instant::now();
            std::sync::Arc::make_mut(&mut copy.sheet);
            copies.push(started.elapsed());
            let started = std::time::Instant::now();
            calculate(&mut copy);
            times.push(started.elapsed());
        }
        let mut snapshot = snapshot;
        for (at, input) in std::sync::Arc::make_mut(&mut snapshot.sheet).inputs.iter_mut().enumerate() {
            input.index = Some(format!("{:02}", at % 30 + 1));
        }
        let started = std::time::Instant::now();
        let indexed = IndexedSnapshot::new(snapshot);
        let index = started.elapsed();
        assert_eq!(indexed.acus.len(), 29_400);
        println!("BENCH costs 9 800 partidas × 3 ACU rows: copy {copies:?} · calculate {times:?} · index {index:?}");
    }
}
