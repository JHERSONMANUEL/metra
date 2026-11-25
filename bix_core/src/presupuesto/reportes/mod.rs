//! The printed reports of a budget, as `bix_reports` documents (data: titles, tables, the role
//! of each row): `bix_reports` gives them as PDF, Excel or to a printer. One file per report:
//! `budget` (presupuesto de obra with its pie and the total in words), `acus` (one analysis
//! per partida), `inputs`, `overheads` (gastos generales) and `formula` (fórmula polinómica).
//! Titles are coloured by level as in S10; amounts are rounded as shown on screen.

mod acus;
mod budget;
mod formula;
mod inputs;
mod overheads;
mod takeoff;

pub(in crate::presupuesto) mod import;
pub mod sheet;
pub mod table;
#[cfg(test)]
mod tests;
pub mod transfer;

pub use acus::acus;
pub use bix_reports::{Document, PageSetup};
pub use budget::budget;
pub use formula::formula;
pub use inputs::inputs;
pub use overheads::overheads;
pub use takeoff::{takeoff, takeoff_sheets};

pub use crate::comun::Words;
use crate::comun::{DbError, Rule};
use surrealdb::types::SurrealValue;

use crate::presupuesto::{Amount, BudgetRepository, BudgetSnapshot, format};

/// What the report's header says about the project.
#[derive(Clone, Debug, Default, SurrealValue)]
pub struct ReportHeader {
    pub name: String,
    pub client: String,
    pub department: String,
    pub province: String,
    pub district: String,
    /// The project's start date as typed, or today's (dd/mm/yyyy).
    pub date: String,
}

impl BudgetRepository {
    pub async fn report_header(&self) -> Result<ReportHeader, DbError> {
        let header: Option<ReportHeader> = self
            .connection
            .query(
                "SELECT name, client ?? '' AS client, department ?? '' AS department,
                 province ?? '' AS province, district ?? '' AS district,
                 start_date ?? time::format(time::now(), '%d/%m/%Y') AS date
                 FROM ONLY $project;",
            )
            .bind(("project", self.project.clone()))
            .await?
            .check()?
            .take(0)?;
        header.ok_or(Rule::Gone(crate::comun::rule::Thing::Project).into())
    }
}

/// Money as shown: two decimals with thousands separators.
fn money(value: f64) -> String {
    format::money(value, 2)
}

/// A stored number as shown, with `decimals` decimals.
fn amount(value: &Amount, decimals: usize) -> String {
    format::money(value.get(), decimals)
}

/// The width of the Item column, in % of the page: room for the longest code (a % holds about
/// one character of the body text), never narrower than 11 % nor wider than 20 %.
fn code_width(snapshot: &BudgetSnapshot) -> f32 {
    let longest = snapshot.items.iter().map(|item| item.code.len()).max().unwrap_or(0);
    (longest as f32 + 1.5).clamp(11., 20.)
}

/// A report's document: its title, then the project's lines (owner, place, date) and `extra`.
/// `title` and the labels are keys of `words`.
pub(crate) fn document(header: &ReportHeader, setup: &PageSetup, words: Words, title: &'static str, extra: Vec<(&'static str, String)>) -> Document {
    let mut place = String::new();
    for (label, value) in [("report.department", &header.department), ("report.province", &header.province), ("report.district", &header.district)] {
        if value.is_empty() {
            continue;
        }
        if !place.is_empty() {
            place.push_str("   ");
        }
        place.push_str(&words(label));
        place.push_str(": ");
        place.push_str(value);
    }
    let mut document = Document::new(&words(title), &header.name, setup);
    let word = |key| words(key).into_owned();
    document.labels = bix_reports::Labels {
        lang: word("report.lang"),
        page: word("report.page"),
        of: word("report.page_of"),
        curve: [word("report.curve_period"), word("report.curve_share"), word("report.curve_accumulated")],
        sheet: word("report.sheet"),
    };
    document.head = [("report.project", header.name.clone()), ("report.owner", header.client.clone()), ("report.place", place), ("report.date", header.date.clone())]
        .into_iter()
        .chain(extra)
        .map(|(label, value)| (words(label).into_owned(), value))
        .collect();
    document
}
