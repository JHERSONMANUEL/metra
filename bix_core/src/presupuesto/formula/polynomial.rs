//! The formula computed from the budget on screen: what each input costs in the whole budget,
//! the indices' weights, the proposed or saved grouping into monomials, the coefficients and K.

use super::*;
use crate::presupuesto::SubRow;

/// What each input of the project costs in the whole budget: metrado × partial of every ACU
/// row of every partida, and per unit of each subpartida it uses: quantity (as costed, with
/// four decimals) × (1 + waste / 100), nested. A cycle (refused when saved) adds nothing more.
///
/// Each partida's share is scaled to its total as the sheet shows it (rounded to the cent, its
/// subpartidas at their rounded unit cost): the inputs add up to the costo directo, not to a
/// sum a few cents away from it.
pub fn input_costs(snapshot: &IndexedSnapshot) -> FxHashMap<RecordId, f64> {
    let mut costs: FxHashMap<RecordId, f64> = FxHashMap::default();
    item_input_costs(snapshot, |_, input, cost| match costs.get_mut(input) {
        Some(sum) => *sum += cost,
        None => {
            costs.insert(input.clone(), cost);
        }
    });
    costs.retain(|_, cost| *cost != 0.);
    costs
}

/// What each partida of the sheet spends on each input, as `input_costs` adds them up: `each`
/// gets the partida's position in `snapshot.items`, the input and the amount (an input may come
/// more than once for one partida: directly and through subpartidas). The cronograma de
/// adquisiciones spreads these over each partida's days.
pub(crate) fn item_input_costs(snapshot: &IndexedSnapshot, mut each: impl FnMut(usize, &RecordId, f64)) {
    // Only subpartidas are memoized, and read in place: a partida of the sheet is visited once.
    let mut memo: FxHashMap<&RecordId, Vec<(RecordId, f64)>> = FxHashMap::default();
    // One partida's shares, reused: its own rows borrow their ids (one clone per input, not per
    // ACU row); what comes through subpartidas is owned.
    let mut direct: Vec<(&RecordId, f64)> = Vec::new();
    let mut nested: Vec<(RecordId, f64)> = Vec::new();
    for (at, item) in snapshot.items.iter().enumerate().filter(|(_, item)| !item.is_title()) {
        let metrado = item.total_quantity.get();
        if metrado == 0. {
            continue;
        }
        direct.clear();
        nested.clear();
        direct.extend(snapshot.acu_rows(&item.id).map(|row| (&row.input_id, metrado * row.partial_cost.get())));
        for row in snapshot.sub_rows(&item.id) {
            let factor = metrado * rounded(row.quantity.get(), QUANTITY) * (1. + rounded(row.waste.get(), crate::presupuesto::format::MONEY) / 100.);
            per_unit(snapshot, &item.id, &row.sub_id, &mut memo);
            if let Some(known) = memo.get(&row.sub_id) {
                nested.extend(known.iter().map(|(input, cost)| (input.clone(), factor * cost)));
            }
        }
        let raw: f64 = direct.iter().map(|(_, cost)| cost).chain(nested.iter().map(|(_, cost)| cost)).sum();
        let scale = if raw != 0. { item.total_cost.get() / raw } else { 1. };
        for &(input, cost) in &direct {
            each(at, input, cost * scale);
        }
        for (input, cost) in &nested {
            each(at, input, cost * scale);
        }
    }
}

/// Leaves in `memo` what one unit of the subpartida `root` spends on each input, nested
/// through its own subpartidas, walked with a stack (no recursion, however deep the nesting).
/// `top`, the partida of the sheet that uses it, and the subpartidas on the way down are open:
/// a cycle back to them (refused when saved) adds nothing.
fn per_unit<'a>(snapshot: &'a IndexedSnapshot, top: &'a RecordId, root: &'a RecordId, memo: &mut FxHashMap<&'a RecordId, Vec<(RecordId, f64)>>) {
    if memo.contains_key(root) {
        return;
    }
    // `(item, false)` is still to open; `(item, true)` has every subpartida below it computed.
    let mut stack: Vec<(&RecordId, bool)> = vec![(root, false)];
    let mut open: Vec<&RecordId> = vec![top];
    let factor = |row: &SubRow| rounded(row.quantity.get(), QUANTITY) * (1. + rounded(row.waste.get(), crate::presupuesto::format::MONEY) / 100.);
    while let Some((item, ready)) = stack.pop() {
        if ready {
            let mut spent: FxHashMap<RecordId, f64> = FxHashMap::default();
            for row in snapshot.acu_rows(item) {
                *spent.entry(row.input_id.clone()).or_default() += row.partial_cost.get();
            }
            for row in snapshot.sub_rows(item) {
                let Some(known) = memo.get(&row.sub_id) else { continue };
                let scale = factor(row);
                for (input, cost) in known {
                    *spent.entry(input.clone()).or_default() += scale * cost;
                }
            }
            open.pop();
            memo.insert(item, spent.into_iter().filter(|(_, cost)| *cost != 0.).collect());
            continue;
        }
        if memo.contains_key(item) || open.contains(&item) {
            continue;
        }
        open.push(item);
        stack.push((item, true));
        stack.extend(snapshot.sub_rows(item).map(|row| (&row.sub_id, false)).filter(|(sub, _)| !memo.contains_key(sub) && !open.contains(sub)));
    }
}

/// An index with what it weighs in the budget.
#[derive(Clone, Debug)]
pub struct Element {
    pub code: String,
    pub amount: f64,
}

/// An input that costs something and has no index: left out of the formula until it has one.
#[derive(Clone, Debug)]
pub struct Unassigned {
    pub input: RecordId,
    pub amount: f64,
}

/// An index inside a monomial, with its share of it.
#[derive(Clone, Debug)]
pub struct Term {
    pub code: String,
    pub amount: f64,
    pub weight: f64,
}

#[derive(Clone, Debug)]
pub struct Monomial {
    pub symbol: String,
    pub amount: f64,
    pub coefficient: f64,
    pub terms: Vec<Term>,
}

/// What breaks a rule of the formula, or keeps it from being complete.
#[derive(Clone, Debug, PartialEq)]
pub enum Warning {
    /// No index has been imported into this database yet.
    NoIndices,
    /// Inputs that cost something without an index, and their share of the budget.
    Unassigned { inputs: usize, share: f64 },
    /// More than `MAX_MONOMIALS` monomials.
    TooMany(usize),
    /// A monomial under `MIN_COEFFICIENT`.
    Small { symbol: String, coefficient: f64 },
    /// A monomial grouping more than `MAX_GROUPED` indices.
    Crowded { symbol: String, indices: usize },
    /// A code that is not in the imported list.
    Unknown(String),
    /// An index without a value in the base month and area.
    NoBase(String),
}

/// The budget's formula: what each index weighs, the monomials with their coefficients, and
/// what keeps it from following the rules.
#[derive(Clone, Debug, Default)]
pub struct Polynomial {
    /// What the coefficients are shares of: the inputs with an index and the pie lines with one.
    pub total: f64,
    /// Every index with a weight, heaviest first.
    pub elements: Vec<Element>,
    /// Inputs without an index, the most expensive first.
    pub unassigned: Vec<Unassigned>,
    pub monomials: Vec<Monomial>,
    /// The grouping is the one proposed, not one saved for the project.
    pub automatic: bool,
    pub warnings: Vec<Warning>,
}

impl Polynomial {
    /// The formula of `snapshot` with `data`, read only when the formula is shown: nothing
    /// else in the budget waits for it.
    pub fn of(snapshot: &IndexedSnapshot, data: &FormulaData) -> Self {
        let mut amounts: FxHashMap<String, f64> = FxHashMap::default();
        let mut unassigned = Vec::new();
        for (input, cost) in input_costs(snapshot) {
            if cost <= 0. {
                continue;
            }
            match snapshot.input(&input).and_then(|input| input.index.clone()) {
                Some(code) => *amounts.entry(code).or_default() += cost,
                None => unassigned.push(Unassigned { input, amount: cost }),
            }
        }
        for line in &snapshot.pie().lines {
            if let Some(code) = line.row.index.clone().filter(|_| line.amount > 0.) {
                *amounts.entry(code).or_default() += line.amount;
            }
        }
        let mut elements: Vec<Element> = amounts.into_iter().map(|(code, amount)| Element { code, amount }).collect();
        elements.sort_by(|a, b| b.amount.total_cmp(&a.amount).then_with(|| a.code.cmp(&b.code)));
        unassigned.sort_by(|a, b| b.amount.total_cmp(&a.amount));
        let total: f64 = elements.iter().map(|element| element.amount).sum();
        let automatic = data.monomials.is_empty();
        let groups = if automatic { propose(&elements, total, data) } else { follow(&data.monomials, &elements, data) };
        let monomials = weigh(groups, &elements);
        let mut formula = Self { total, elements, unassigned, monomials, automatic, warnings: Vec::new() };
        formula.warnings = formula.check(data);
        formula
    }

    fn check(&self, data: &FormulaData) -> Vec<Warning> {
        let mut warnings = Vec::new();
        if data.indices.is_empty() {
            warnings.push(Warning::NoIndices);
        }
        if !self.unassigned.is_empty() {
            let left: f64 = self.unassigned.iter().map(|input| input.amount).sum();
            let share = rounded(left / (left + self.total) * 100., 2);
            warnings.push(Warning::Unassigned { inputs: self.unassigned.len(), share });
        }
        if self.monomials.len() > MAX_MONOMIALS {
            warnings.push(Warning::TooMany(self.monomials.len()));
        }
        for monomial in &self.monomials {
            if monomial.coefficient < MIN_COEFFICIENT {
                warnings.push(Warning::Small { symbol: monomial.symbol.clone(), coefficient: monomial.coefficient });
            }
            if monomial.terms.len() > MAX_GROUPED {
                warnings.push(Warning::Crowded { symbol: monomial.symbol.clone(), indices: monomial.terms.len() });
            }
        }
        for element in &self.elements {
            if !data.indices.is_empty() && data.index_name(&element.code).is_none() {
                warnings.push(Warning::Unknown(element.code.clone()));
            } else if data.has_base() && data.base_value(&element.code).is_none() {
                warnings.push(Warning::NoBase(element.code.clone()));
            }
        }
        warnings
    }

    /// The grouping on screen, as it would be saved.
    pub fn grouping(&self) -> Vec<MonomialRow> {
        self.monomials.iter().map(|monomial| MonomialRow { symbol: monomial.symbol.clone(), codes: monomial.terms.iter().map(|term| term.code.clone()).collect() }).collect()
    }

    /// The grouping with `code` moved into the monomial at `to`, or into one of its own with
    /// `symbol` (`None`); a monomial left empty goes.
    pub fn moved(&self, code: &str, to: Option<usize>, symbol: &str) -> Vec<MonomialRow> {
        let mut rows = self.grouping();
        for row in &mut rows {
            row.codes.retain(|kept| kept != code);
        }
        match to.and_then(|at| rows.get_mut(at)) {
            Some(row) => row.codes.push(code.to_owned()),
            None => rows.push(MonomialRow { symbol: symbol.to_owned(), codes: vec![code.to_owned()] }),
        }
        rows.retain(|row| !row.codes.is_empty());
        rows
    }

    /// The grouping with the monomial at `at` called `symbol`.
    pub fn renamed(&self, at: usize, symbol: &str) -> Vec<MonomialRow> {
        let mut rows = self.grouping();
        if let Some(row) = rows.get_mut(at) {
            row.symbol = symbol.to_owned();
        }
        rows
    }

    /// A symbol no monomial uses, for an index taken apart.
    pub fn free_symbol(&self, code: &str, data: &FormulaData) -> String {
        let taken: Vec<String> = self.monomials.iter().map(|monomial| monomial.symbol.clone()).collect();
        symbol_for(code, data, &taken)
    }

    /// The formula as it is written: `K = 0.384 × Jr/Jo + 0.120 × Mr/Mo + …`, then one line per
    /// monomial that groups several indices, with each index's share of it.
    pub fn lines(&self) -> Vec<String> {
        if self.monomials.is_empty() {
            return Vec::new();
        }
        let terms: Vec<String> = self.monomials.iter().map(|monomial| format!("{:.3} × {s}r/{s}o", monomial.coefficient, s = monomial.symbol)).collect();
        let mut lines = vec![format!("K = {}", terms.join(" + "))];
        for monomial in self.monomials.iter().filter(|monomial| monomial.terms.len() > 1) {
            let parts: Vec<String> = monomial.terms.iter().map(|term| format!("{:.3} × I{c}r/I{c}o", term.weight, c = term.code)).collect();
            lines.push(format!("{s}r/{s}o = {}", parts.join(" + "), s = monomial.symbol));
        }
        lines
    }

    /// K for indices `current` against `base` (by code), with three decimals; the codes that
    /// lack a value when one is missing.
    pub fn k(&self, base: &FxHashMap<String, f64>, current: &FxHashMap<String, f64>) -> Result<f64, Vec<String>> {
        let mut missing = Vec::new();
        let mut k = 0.;
        for monomial in &self.monomials {
            let mut ratio = 0.;
            for term in &monomial.terms {
                match (base.get(&term.code), current.get(&term.code)) {
                    (Some(&io), Some(&ir)) if io > 0. => ratio += term.weight * ir / io,
                    _ => missing.push(term.code.clone()),
                }
            }
            k += monomial.coefficient * ratio;
        }
        if !missing.is_empty() {
            missing.sort();
            missing.dedup();
            return Err(missing);
        }
        Ok(rounded(k, DECIMALS))
    }

    /// `k` with the values as they are read (`FormulaData::base`, `index_values`).
    pub fn k_of(&self, base: &[IndexValue], current: &[IndexValue]) -> Result<f64, Vec<String>> {
        let by_code = |values: &[IndexValue]| -> FxHashMap<String, f64> { values.iter().map(|value| (value.code.clone(), value.value.get())).collect() };
        self.k(&by_code(base), &by_code(current))
    }
}

/// The grouping BIX proposes: each index weighing at least `MIN_COEFFICIENT` alone; the light
/// ones together, up to `MAX_GROUPED` per monomial, until they weigh enough; what is still
/// light joins the lightest monomial with room; then the lightest pairs join until there are
/// `MAX_MONOMIALS` at most. Heaviest first.
fn propose(elements: &[Element], total: f64, data: &FormulaData) -> Vec<MonomialRow> {
    if total <= 0. {
        return Vec::new();
    }
    let share = |codes: &[String]| -> f64 { codes.iter().filter_map(|code| elements.iter().find(|element| element.code == *code)).map(|element| element.amount).sum::<f64>() / total };
    let mut groups: Vec<Vec<String>> = Vec::new();
    let mut bundle: Vec<String> = Vec::new();
    let mut light: Vec<String> = Vec::new();
    for element in elements {
        if element.amount / total >= MIN_COEFFICIENT {
            groups.push(vec![element.code.clone()]);
            continue;
        }
        bundle.push(element.code.clone());
        if share(&bundle) >= MIN_COEFFICIENT || bundle.len() == MAX_GROUPED {
            if share(&bundle) >= MIN_COEFFICIENT {
                groups.push(std::mem::take(&mut bundle));
            } else {
                light.append(&mut bundle);
            }
        }
    }
    light.append(&mut bundle);
    for code in light {
        let lightest = (0..groups.len()).filter(|&at| groups[at].len() < MAX_GROUPED).min_by(|&a, &b| share(&groups[a]).total_cmp(&share(&groups[b])));
        match lightest {
            Some(at) => groups[at].push(code),
            None => groups.push(vec![code]),
        }
    }
    while groups.len() > MAX_MONOMIALS {
        let mut order: Vec<usize> = (0..groups.len()).collect();
        order.sort_by(|&a, &b| share(&groups[a]).total_cmp(&share(&groups[b])));
        // The two lightest that fit together, else the two lightest.
        let pair =
            order.iter().enumerate().flat_map(|(i, &a)| order[i + 1..].iter().map(move |&b| (a, b))).find(|&(a, b)| groups[a].len() + groups[b].len() <= MAX_GROUPED).unwrap_or((order[0], order[1]));
        let (keep, gone) = (pair.0.min(pair.1), pair.0.max(pair.1));
        let moved = groups.remove(gone);
        groups[keep].extend(moved);
    }
    groups.sort_by(|a, b| share(b).total_cmp(&share(a)));
    let mut taken: Vec<String> = Vec::new();
    groups
        .into_iter()
        .map(|codes| {
            let symbol = symbol_for(&codes[0], data, &taken);
            taken.push(symbol.clone());
            MonomialRow { symbol, codes }
        })
        .collect()
}

/// The saved grouping, kept to the indices the budget uses: one it no longer uses leaves its
/// monomial (an empty monomial goes), and one it did not have yet gets a monomial of its own.
fn follow(saved: &[MonomialRow], elements: &[Element], data: &FormulaData) -> Vec<MonomialRow> {
    let used = |code: &String| elements.iter().any(|element| element.code == *code);
    let mut rows: Vec<MonomialRow> =
        saved.iter().map(|row| MonomialRow { symbol: row.symbol.clone(), codes: row.codes.iter().filter(|code| used(code)).cloned().collect() }).filter(|row| !row.codes.is_empty()).collect();
    for element in elements {
        if !rows.iter().any(|row| row.codes.contains(&element.code)) {
            let taken: Vec<String> = rows.iter().map(|row| row.symbol.clone()).collect();
            rows.push(MonomialRow { symbol: symbol_for(&element.code, data, &taken), codes: vec![element.code.clone()] });
        }
    }
    rows
}

/// Each group's coefficient and each index's share of its monomial, with three decimals that
/// add up to 1.000.
fn weigh(groups: Vec<MonomialRow>, elements: &[Element]) -> Vec<Monomial> {
    let amount = |code: &String| elements.iter().find(|element| element.code == *code).map_or(0., |element| element.amount);
    let totals: Vec<f64> = groups.iter().map(|row| row.codes.iter().map(amount).sum()).collect();
    let coefficients = shares(&totals);
    groups
        .into_iter()
        .zip(totals)
        .zip(coefficients)
        .map(|((row, total), coefficient)| {
            let amounts: Vec<f64> = row.codes.iter().map(amount).collect();
            let weights = shares(&amounts);
            let terms = row.codes.into_iter().zip(amounts).zip(weights).map(|((code, amount), weight)| Term { code, amount, weight }).collect();
            Monomial { symbol: row.symbol, amount: total, coefficient, terms }
        })
        .collect()
}

/// Shares of `amounts` in their sum with `DECIMALS` decimals, adding up to exactly 1: what the
/// rounding leaves over goes to the largest.
fn shares(amounts: &[f64]) -> Vec<f64> {
    let sum: f64 = amounts.iter().sum();
    if sum <= 0. {
        return vec![0.; amounts.len()];
    }
    let mut shares: Vec<f64> = amounts.iter().map(|amount| rounded(amount / sum, DECIMALS)).collect();
    let rest = rounded(1. - shares.iter().sum::<f64>(), DECIMALS);
    if rest != 0. {
        // The first of the largest (`max_by` keeps the last of equals: walk backwards).
        if let Some(largest) = (0..amounts.len()).rev().max_by(|&a, &b| amounts[a].total_cmp(&amounts[b])) {
            shares[largest] = rounded(shares[largest] + rest, DECIMALS);
        }
    }
    shares
}

/// The usual symbol for a monomial led by `code`: J for labor, GU for the consumer price index
/// (gastos generales and utilidad), else the first letter of the index's name; a number after
/// it when taken (M, M2…).
fn symbol_for(code: &str, data: &FormulaData, taken: &[String]) -> String {
    let name = fold(data.index_name(code).unwrap_or_default());
    let base = if name.contains("mano de obra") {
        "J".to_owned()
    } else if name.contains("consumidor") {
        "GU".to_owned()
    } else {
        name.chars().find(|c| c.is_alphabetic()).map_or("I".to_owned(), |c| c.to_uppercase().collect())
    };
    let mut symbol = base.clone();
    let mut next = 2;
    while taken.contains(&symbol) {
        symbol = format!("{base}{next}");
        next += 1;
    }
    symbol
}

#[cfg(test)]
mod tests {
    use super::*;

    fn elements(pairs: &[(&str, f64)]) -> Vec<Element> {
        pairs.iter().map(|(code, amount)| Element { code: (*code).into(), amount: *amount }).collect()
    }

    fn data() -> FormulaData {
        let indices = [("47", "Mano de obra inc. leyes sociales"), ("21", "Cemento Portland tipo I"), ("39", "Índice general de precios al consumidor")]
            .into_iter()
            .map(|(code, name)| UnifiedIndex { code: code.into(), name: name.into() })
            .collect();
        FormulaData { indices, ..FormulaData::default() }
    }

    #[test]
    fn codes_and_symbols_are_stored_one_way() {
        assert_eq!(index_code("7").as_deref(), Some("07"));
        assert_eq!(index_code(" 47 ").as_deref(), Some("47"));
        assert_eq!(index_code("47-1").as_deref(), Some("47-1"), "an index the INEI splits");
        let list =
            [("21", "Cemento Portland e hidráulico"), ("43", "Madera nacional para encofrado"), ("47", "Mano de obra")].map(|(code, name)| UnifiedIndex { code: code.into(), name: name.into() });
        let codes = |typed: &str| search_indices(&list, typed, 6).iter().map(|index| index.code.as_str()).collect::<Vec<_>>();
        assert_eq!(codes("cemento"), ["21"]);
        assert_eq!(codes("hidraulico"), ["21"], "accents aside");
        assert_eq!(codes("ma"), ["43", "47"], "both start with it: by code");
        assert_eq!(codes("obra"), ["47"], "a word inside a name");
        assert_eq!(codes("4"), ["43", "47"]);
        assert!(codes("").is_empty());
        for bad in ["", "0", "00", "100", "4a", "-1", "4.7", "47-0", "47-12", "47-"] {
            assert_eq!(index_code(bad), None, "{bad}");
        }
        for (cell, code) in [("21 Cemento", Some("21")), ("IU 47", Some("47")), ("47-1 Mano de obra", Some("47-1")), ("21-Cemento", Some("21")), ("-", None)] {
            assert_eq!(leading_index_code(cell).as_deref(), code, "{cell}");
        }
        assert_eq!(normalize_symbol(" gu ").as_deref(), Some("GU"));
        assert_eq!(normalize_symbol("M2").as_deref(), Some("M2"));
        for bad in ["", "2M", "MUY_LARGO", "J r"] {
            assert_eq!(normalize_symbol(bad), None, "{bad}");
        }
    }

    #[test]
    fn coefficients_have_three_decimals_and_add_up_to_one() {
        let shares = shares(&[1., 1., 1.]);
        assert_eq!(shares, [0.334, 0.333, 0.333]);
        assert_eq!(super::shares(&[0., 0.]), [0., 0.]);
        let monomials = weigh(vec![MonomialRow { symbol: "M".into(), codes: vec!["21".into(), "03".into()] }], &elements(&[("21", 2.), ("03", 1.)]));
        assert_eq!(monomials[0].coefficient, 1.);
        assert_eq!(monomials[0].terms.iter().map(|term| term.weight).collect::<Vec<_>>(), [0.667, 0.333]);
    }

    #[test]
    fn the_proposal_follows_the_rules() {
        // Labor 40 %, cement 20 %, GU 15 %, and eleven light indices (25 % in all).
        let mut pairs = vec![("47", 40.), ("21", 20.), ("39", 15.)];
        let light: Vec<String> = (1..=11).map(|code| format!("{code:02}")).collect();
        let weights = [6., 4., 3., 3., 2., 2., 1.5, 1.5, 1., 0.5, 0.5];
        pairs.extend(light.iter().map(String::as_str).zip(weights));
        let elements = elements(&pairs);
        let total: f64 = elements.iter().map(|element| element.amount).sum();
        let groups = propose(&elements, total, &data());
        assert!(groups.len() <= MAX_MONOMIALS, "{groups:?}");
        let mut codes: Vec<&String> = groups.iter().flat_map(|row| &row.codes).collect();
        codes.sort();
        assert_eq!(codes.len(), 14, "every index is in one monomial");
        codes.dedup();
        assert_eq!(codes.len(), 14, "and only one");
        let monomials = weigh(groups, &elements);
        assert_eq!(monomials[0].symbol, "J");
        assert_eq!(monomials[0].terms.len(), 1, "labor stays alone");
        assert!(monomials.iter().any(|monomial| monomial.symbol == "GU"));
        for monomial in &monomials {
            assert!(monomial.terms.len() <= MAX_GROUPED, "{monomial:?}");
            assert!(monomial.coefficient >= MIN_COEFFICIENT, "{monomial:?}");
        }
        let sum: f64 = monomials.iter().map(|monomial| monomial.coefficient).sum();
        assert!((sum - 1.).abs() < 1e-9, "{sum}");
        let mut symbols: Vec<&String> = monomials.iter().map(|monomial| &monomial.symbol).collect();
        symbols.sort();
        symbols.dedup();
        assert_eq!(symbols.len(), monomials.len(), "symbols do not repeat");
    }

    #[test]
    fn a_saved_grouping_keeps_to_the_indices_in_use() {
        let saved = vec![
            MonomialRow { symbol: "J".into(), codes: vec!["47".into()] },
            MonomialRow { symbol: "X".into(), codes: vec!["99".into()] },
            MonomialRow { symbol: "M".into(), codes: vec!["21".into(), "98".into()] },
        ];
        let rows = follow(&saved, &elements(&[("47", 5.), ("21", 3.), ("39", 2.)]), &data());
        assert_eq!(
            rows,
            [MonomialRow { symbol: "J".into(), codes: vec!["47".into()] }, MonomialRow { symbol: "M".into(), codes: vec!["21".into()] }, MonomialRow { symbol: "GU".into(), codes: vec!["39".into()] },]
        );
    }

    #[test]
    fn the_formula_is_written_and_gives_k() {
        let elements = elements(&[("47", 50.), ("21", 30.), ("03", 20.)]);
        let groups = vec![MonomialRow { symbol: "J".into(), codes: vec!["47".into()] }, MonomialRow { symbol: "M".into(), codes: vec!["21".into(), "03".into()] }];
        let formula = Polynomial { total: 100., monomials: weigh(groups, &elements), elements, ..Polynomial::default() };
        assert_eq!(formula.lines(), ["K = 0.500 × Jr/Jo + 0.500 × Mr/Mo", "Mr/Mo = 0.600 × I21r/I21o + 0.400 × I03r/I03o"]);
        let values = |pairs: &[(&str, f64)]| pairs.iter().map(|(code, value)| ((*code).to_owned(), *value)).collect::<FxHashMap<_, _>>();
        let base = values(&[("47", 100.), ("21", 200.), ("03", 50.)]);
        // 0.5 × 110/100 + 0.5 × (0.6 × 220/200 + 0.4 × 50/50) = 0.55 + 0.53.
        assert_eq!(formula.k(&base, &values(&[("47", 110.), ("21", 220.), ("03", 50.)])), Ok(1.08));
        assert_eq!(formula.k(&base, &values(&[("47", 110.)])), Err(vec!["03".to_owned(), "21".to_owned()]));
        let moved = formula.moved("03", None, "A");
        assert_eq!(moved[1].codes, ["21"]);
        assert_eq!(moved[2], MonomialRow { symbol: "A".into(), codes: vec!["03".into()] });
        assert_eq!(formula.moved("47", Some(1), "")[0].symbol, "M", "the emptied monomial goes");
        assert_eq!(formula.renamed(1, "MT")[1].symbol, "MT");
    }
}
