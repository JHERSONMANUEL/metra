//! "Fórmula polinómica": each monomial with its coefficient and the indices it groups (their
//! share of it and base value), then the formula as it is written.

use bix_reports::{Align, Block, Column, Document, Row, RowStyle, Table};

use super::{PageSetup, ReportHeader, Words, document, format};
use crate::presupuesto::formula::{FormulaData, Polynomial};

pub fn formula(header: &ReportHeader, setup: &PageSetup, words: Words, formula: &Polynomial, data: &FormulaData) -> Document {
    let mut table = Table::new(vec![
        Column::new(&words("report.monomial"), Some(9.), Align::Center),
        Column::new(&words("report.coefficient"), Some(11.), Align::Right),
        Column::new("IU", Some(7.), Align::Center),
        Column::new(&words("report.unified_index"), None, Align::Left),
        Column::new(&words("report.weight"), Some(10.), Align::Right),
        Column::new("Io", Some(11.), Align::Right),
    ]);
    for monomial in &formula.monomials {
        for (at, term) in monomial.terms.iter().enumerate() {
            let (symbol, coefficient) = if at == 0 { (monomial.symbol.clone(), format!("{:.3}", monomial.coefficient)) } else { (String::new(), String::new()) };
            table.rows.push(Row::new(
                RowStyle::Plain,
                [
                    symbol,
                    coefficient,
                    term.code.clone(),
                    data.index_name(&term.code).unwrap_or_default().to_owned(),
                    format!("{:.3}", term.weight),
                    data.base_value(&term.code).map(|value| format::money(value, 2)).unwrap_or_default(),
                ],
            ));
        }
    }
    // What the printed coefficients add up to (1.000 when the formula is whole), never a fixed 1.
    if !formula.monomials.is_empty() {
        let sum: f64 = formula.monomials.iter().map(|monomial| format::rounded(monomial.coefficient, 3)).sum();
        table.rows.push(Row::new(RowStyle::Total, [String::new(), format!("{sum:.3}"), String::new(), String::new(), String::new(), String::new()]));
    }
    let mut extra = Vec::new();
    if let Some(area) = data.settings.area {
        extra.push(("report.area", area.to_string()));
    }
    if let Some(month) = &data.settings.month {
        extra.push(("report.base_month", month.clone()));
    }
    let mut document = document(header, setup, words, "report.formula", extra);
    document.blocks.push(Block::Table(table));
    document.blocks.push(Block::Mono { lines: formula.lines() });
    document
}
