//! Fórmula polinómica: the reajuste formula K = Σ coefficient × Ir / Io of a budget
//! (DS 011-79-VC). Each input points to a unified price index (IU: a two-digit code of the
//! INEI list, `input.iu`, shared by every project that uses the input), and so may a pie line
//! (gastos generales and utilidad, usually 39). An index weighs what its inputs cost in the
//! whole budget (metrado × partial of every ACU row, through subpartidas at any depth) plus
//! its pie lines. Monomials group indices: at most eight, each weighing at least 0.05 and
//! holding at most three indices. Coefficients have three decimals and add up to 1.000.
//!
//! Only the grouping (`project_monomial`) and the indices (imported, `indices.rs`) are
//! stored: every number here is computed from the budget when it is shown. None of it is read
//! with the budget: the formula's page reads `FormulaData` when it opens
//! (`BudgetRepository::formula`), so opening or editing a budget never waits for it.
//!
//! Components: this file holds the stored data's types, the limits and the index codes;
//! `polynomial` computes the formula from the budget; `store` reads and writes its data;
//! `indices` reads the INEI indices from a file.

pub mod indices;
mod polynomial;
pub(in crate::presupuesto) mod store;

pub use polynomial::*;

use crate::comun::RecordId;
use rustc_hash::FxHashMap;
use surrealdb::types::SurrealValue;

use crate::presupuesto::Amount;
use crate::presupuesto::IndexedSnapshot;
use crate::presupuesto::format::{QUANTITY, rounded};
use crate::presupuesto::search::fold;

/// Most monomials a formula may have.
pub const MAX_MONOMIALS: usize = 8;
/// Least a monomial may weigh.
pub const MIN_COEFFICIENT: f64 = 0.05;
/// Most indices one monomial may group.
pub const MAX_GROUPED: usize = 3;
/// The INEI's geographic areas, 1 to 6.
pub const AREAS: i64 = 6;
/// Decimals of coefficients, of the weights inside a monomial and of K.
pub const DECIMALS: usize = 3;

/// An index of the INEI list: its two-digit code and its name.
#[derive(Clone, Debug, PartialEq, SurrealValue)]
pub struct UnifiedIndex {
    pub code: String,
    pub name: String,
}

/// An index's value in one month and area.
#[derive(Clone, Debug, SurrealValue)]
pub struct IndexValue {
    pub code: String,
    pub value: Amount,
}

/// A stored monomial: its symbol and the codes it groups, in order.
#[derive(Clone, Debug, PartialEq, SurrealValue)]
pub struct MonomialRow {
    pub symbol: String,
    pub codes: Vec<String>,
}

/// The area and base month the formula reads its indices for; the project keeps them.
#[derive(Clone, Debug, Default, PartialEq, SurrealValue)]
pub struct FormulaSettings {
    pub area: Option<i64>,
    pub month: Option<String>,
}

/// An input's unified index; `None` takes it away.
#[derive(Clone, Debug, SurrealValue)]
pub struct InputIndex {
    pub input: RecordId,
    pub index: Option<String>,
}

/// What the formula reads besides the sheet: the project's settings and grouping, the indices
/// imported into the database and their values in the base month and area.
#[derive(Clone, Debug, Default)]
pub struct FormulaData {
    pub settings: FormulaSettings,
    /// The INEI list, by code.
    pub indices: Vec<UnifiedIndex>,
    /// Months with values, newest first (`2025-03`).
    pub months: Vec<String>,
    /// The saved grouping, in order; empty: the one BIX proposes.
    pub monomials: Vec<MonomialRow>,
    /// Values in the base month and area (Io).
    pub base: Vec<IndexValue>,
}

impl FormulaData {
    pub fn index_name(&self, code: &str) -> Option<&str> {
        self.indices.iter().find(|index| index.code == code).map(|index| index.name.as_str())
    }

    pub fn base_value(&self, code: &str) -> Option<f64> {
        self.base.iter().find(|value| value.code == code).map(|value| value.value.get())
    }

    /// Whether area and month are chosen, so the base values can be read.
    pub fn has_base(&self) -> bool {
        self.settings.area.is_some() && self.settings.month.is_some()
    }
}

/// A code as stored: `7` or `07` → `07`, two digits from 01 to 99; an index the INEI splits
/// keeps its part after a dash (`47-1`, mano de obra de alta especialización).
pub fn index_code(text: &str) -> Option<String> {
    let text = text.trim();
    let (main, part) = match text.split_once('-') {
        Some((main, part)) => (main.trim(), Some(part.trim())),
        None => (text, None),
    };
    if main.is_empty() || main.len() > 2 || !main.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let number: u8 = main.parse().ok()?;
    if !(1..=99).contains(&number) {
        return None;
    }
    match part {
        None => Some(format!("{number:02}")),
        Some(part) if part.len() == 1 && matches!(part.as_bytes()[0], b'1'..=b'9') => Some(format!("{number:02}-{part}")),
        Some(_) => None,
    }
}

/// The code at the start of a cell: `21`, `21 Cemento Portland tipo I`, `IU 47`, `47-1 Mano de
/// obra…`; `None` when there is none.
pub fn leading_index_code(text: &str) -> Option<String> {
    let rest = text.trim().trim_start_matches(|c: char| c.is_alphabetic() || c.is_whitespace() || matches!(c, '-' | '.' | ':'));
    let main: String = rest.chars().take_while(char::is_ascii_digit).collect();
    let part = rest[main.len()..].strip_prefix('-').map(|after| after.chars().take_while(char::is_ascii_digit).collect::<String>()).filter(|part| !part.is_empty());
    index_code(&match part {
        Some(part) => format!("{main}-{part}"),
        None => main,
    })
}

/// Indices for what is typed in an IU field: by code when it starts with a digit, else every
/// word typed found in the name (accents and case aside), names that start with it first.
pub fn search_indices<'a>(indices: &'a [UnifiedIndex], typed: &str, limit: usize) -> Vec<&'a UnifiedIndex> {
    let typed = crate::presupuesto::search::fold(typed.trim());
    if typed.is_empty() {
        return Vec::new();
    }
    if typed.starts_with(|c: char| c.is_ascii_digit()) {
        // The digits typed are a prefix of the code (`4` finds 43 and 47); a single digit also
        // finds its padded code (`7` finds 07).
        let padded = (typed.len() == 1).then(|| format!("0{typed}"));
        return indices.iter().filter(|index| index.code.starts_with(&typed) || padded.as_deref().is_some_and(|code| index.code.starts_with(code))).take(limit).collect();
    }
    let words: Vec<&str> = typed.split_whitespace().collect();
    let mut found: Vec<(bool, &UnifiedIndex)> = indices
        .iter()
        .filter_map(|index| {
            let name = crate::presupuesto::search::fold(&index.name);
            words.iter().all(|word| name.contains(word)).then(|| (!name.starts_with(&typed), index))
        })
        .collect();
    found.sort_by_key(|(later, index)| (*later, index.code.clone()));
    found.into_iter().take(limit).map(|(_, index)| index).collect()
}

/// A monomial's symbol as stored: `j` → `J`. One to six letters or digits, starting with a letter.
pub fn normalize_symbol(text: &str) -> Option<String> {
    let symbol = text.trim().to_uppercase();
    let valid = symbol.chars().next().is_some_and(|c| c.is_alphabetic()) && symbol.chars().count() <= 6 && symbol.chars().all(char::is_alphanumeric);
    valid.then_some(symbol)
}
