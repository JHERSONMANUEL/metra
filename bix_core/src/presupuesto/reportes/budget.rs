//! "Presupuesto de obra": every title (with its total) and partida (quantity, unit price,
//! total), the direct cost, the pie de presupuesto and the total in words.

use bix_reports::{Align, Block, Column, Document, Row, RowStyle, Table};

use super::{PageSetup, ReportHeader, Words, code_width, document, money};
use crate::presupuesto::{IndexedSnapshot, in_words};

/// Title totals, the direct cost and the pie as the snapshot already holds them.
pub fn budget(header: &ReportHeader, setup: &PageSetup, words: Words, snapshot: &IndexedSnapshot) -> Document {
    let mut table = Table::new(vec![
        Column::new(&words("report.item"), Some(code_width(snapshot)), Align::Left),
        Column::new(&words("report.description"), None, Align::Left),
        Column::new(&words("report.unit"), Some(7.), Align::Center),
        Column::new(&words("report.quantity_short"), Some(10.), Align::Right),
        Column::new(&words("report.price"), Some(11.), Align::Right),
        Column::new(&words("report.total"), Some(13.), Align::Right),
    ]);
    table.rows.reserve(snapshot.items.len() + 2 + snapshot.footer.len());
    for item in &snapshot.items {
        let row = if item.is_title() {
            let total = snapshot.title_total(&item.code);
            Row::new(RowStyle::level(item.depth()), [crate::presupuesto::format::display_code(&item.code), item.item.clone(), String::new(), String::new(), String::new(), money(total)])
        } else {
            Row::new(
                RowStyle::Item,
                [
                    crate::presupuesto::format::display_code(&item.code),
                    item.item.clone(),
                    item.unit.clone(),
                    money(item.total_quantity.get()),
                    money(item.unit_cost.get()),
                    money(item.total_cost.get()),
                ],
            )
        };
        table.rows.push(row);
    }
    let direct = snapshot.direct_cost();
    let direct_cost = words("report.direct_cost").into_owned();
    table.rows.push(Row::new(RowStyle::Total, [String::new(), direct_cost.clone(), String::new(), String::new(), String::new(), money(direct)]));
    let mut document = document(header, setup, words, "report.budget", Vec::new());
    document.blocks.push(Block::Table(table));
    // The pie de presupuesto, a table of its own: each line with its variable, what it is
    // computed with, its amount and its incidence on the direct cost; highlighted ones as totals.
    let footer = snapshot.pie();
    if !footer.lines.is_empty() {
        let mut pie = Table::new(vec![
            Column::new(&words("report.description"), None, Align::Left),
            Column::new(&words("report.variable"), Some(10.), Align::Center),
            Column::new(&words("report.formula_column"), Some(24.), Align::Left),
            Column::new(&words("report.amount"), Some(13.), Align::Right),
            Column::new(&words("report.incidence"), Some(10.), Align::Right),
        ]);
        let incidence = |amount: f64| format!("{:.4}", footer.share(amount));
        pie.rows.push(Row::new(RowStyle::Total, [direct_cost, "CD".into(), String::new(), money(direct), incidence(direct)]));
        for line in &footer.lines {
            let style = if line.row.highlight { RowStyle::Total } else { RowStyle::Pie };
            pie.rows.push(Row::new(style, [line.row.name.to_uppercase(), line.row.alias.clone(), line.row.computed_with(), money(line.amount), incidence(line.amount)]));
        }
        document.blocks.push(Block::Table(pie));
    }
    document.blocks.push(Block::Words { text: in_words(footer.total()) });
    document
}
