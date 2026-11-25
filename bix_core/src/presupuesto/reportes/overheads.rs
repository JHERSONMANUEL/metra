//! "Gastos generales", apart from the budget: each section with its titles, subtitles and rows
//! (quantity, months, share, price, partial), their totals and their share of the direct cost.

use bix_reports::{Align, Block, Column, Document, Row, RowStyle, Table};

use super::{PageSetup, ReportHeader, Words, document, format, money};
use crate::presupuesto::{IndexedSnapshot, OverheadKind, OverheadSection};

/// The gastos generales and the direct cost as the snapshot already holds them.
pub fn overheads(header: &ReportHeader, setup: &PageSetup, words: Words, snapshot: &IndexedSnapshot) -> Document {
    let sheet = snapshot.overhead_sheet();
    let direct = snapshot.direct_cost();
    let blank = || std::iter::repeat_n(String::new(), 5);
    let mut table = Table::new(vec![
        Column::new(&words("report.item"), Some(9.), Align::Left),
        Column::new(&words("report.description"), None, Align::Left),
        Column::new(&words("report.unit"), Some(6.), Align::Center),
        Column::new(&words("report.quantity_short"), Some(7.), Align::Right),
        Column::new(&words("report.months_column"), Some(7.), Align::Right),
        Column::new(&words("report.share"), Some(7.), Align::Right),
        Column::new(&words("report.price"), Some(11.), Align::Right),
        Column::new(&words("report.partial"), Some(12.), Align::Right),
    ]);
    // Code, name, five empty cells and an amount: sections, headings and totals.
    let line = |style, code: String, name: String, amount: String| Row::new(style, [code, name].into_iter().chain(blank()).chain([amount]));
    for part in &sheet.parts {
        let (code, name) = match part.section {
            OverheadSection::Fixed => ("1", "report.overheads_fixed"),
            OverheadSection::Variable => ("2", "report.overheads_variable"),
        };
        table.rows.push(line(RowStyle::Level1, code.into(), words(name).into_owned(), money(part.total)));
        for entry in &part.lines {
            let row = &entry.row;
            if row.kind().is_heading() {
                let style = if row.kind() == OverheadKind::Title { RowStyle::Level2 } else { RowStyle::Level3 };
                table.rows.push(line(style, entry.code.clone(), row.name.clone(), money(entry.amount)));
            } else {
                // A line of its own, the last level: as the partidas.
                table.rows.push(Row::new(
                    RowStyle::Item,
                    [
                        entry.code.clone(),
                        row.name.clone(),
                        row.unit.clone(),
                        money(row.quantity()),
                        entry.months.map(money).unwrap_or_default(),
                        money(row.share()),
                        money(row.price()),
                        money(entry.amount),
                    ],
                ));
            }
        }
    }
    table.rows.push(line(RowStyle::Total, String::new(), words("report.overheads_total").into_owned(), money(sheet.total)));
    table.rows.push(line(RowStyle::Pie, String::new(), words("report.direct_cost").into_owned(), money(direct)));
    table.rows.push(line(RowStyle::Pie, String::new(), words("report.overheads_share").into_owned(), format!("{} %", money(sheet.share_of(direct)))));
    let term = match (snapshot.overhead.term_days, snapshot.overhead.term_months()) {
        (Some(days), Some(months)) => format!("{days} {} ({} {})", words("report.calendar_days"), format::money(months, 2), words("report.months")),
        _ => words("report.no_term").into_owned(),
    };
    let mut document = document(header, setup, words, "report.overheads", vec![("report.term", term)]);
    document.blocks.push(Block::Table(table));
    document
}
