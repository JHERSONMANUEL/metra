//! The printed reports of a budget, as `metra_documento` documents (data: titles, tables, the role
//! of each row): `metra_documento` gives them as PDF, Excel or to a printer. One file per report:
//! `budget` (presupuesto de obra with its pie and the total in words), `acus` (one analysis
//! per partida), `inputs`, `overheads` (gastos generales) and `formula` (fórmula polinómica).
//! Titles are coloured by level as in S10; amounts are rounded as shown on screen.

mod acus;
mod budget;
mod formula;
mod inputs;
mod overheads;
mod takeoff;

pub(crate) mod import;
pub mod sheet;
pub mod table;
#[cfg(test)]
mod tests;

pub use acus::acus;
pub use budget::budget;
pub use formula::formula;
pub use inputs::{input_totals, inputs};
pub use metra_datos::report::{Document, PageSetup, ReportHeader, Words, document};
pub use overheads::overheads;
pub use takeoff::{takeoff, takeoff_general, takeoff_sheets, takeoff_steel, takeoff_summary};

use crate::{Amount, BudgetSnapshot, format};

/// Money as shown: two decimals with thousands separators.
fn money(value: f64) -> String {
    format::money(value, 2)
}

/// A stored number as shown, with `decimals` decimals.
fn amount(value: Amount, decimals: usize) -> String {
    format::money(value.get(), decimals)
}

/// The width of the Item column, in % of the page: room for the longest code (a % holds about
/// one character of the body text), never narrower than 11 % nor wider than 20 %.
fn code_width(snapshot: &BudgetSnapshot) -> f32 {
    let longest = snapshot.items.iter().map(|item| item.code.len()).max().unwrap_or(0);
    (longest as f32 + 1.5).clamp(11., 20.)
}
