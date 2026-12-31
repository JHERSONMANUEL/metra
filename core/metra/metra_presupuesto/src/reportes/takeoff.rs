//! The metrados of a budget as one report, in three parts: the summary (item, partida, unit and
//! metrado of each partida), the supporting sheet of the metrados measured by rows, and the one of
//! the metrados measured as steel (each bar's kilos). The PDF prints the three in that order; Excel
//! gets one tab per part (`takeoff_sheets`). A partida is measured one way, so it appears in the
//! supporting sheet of its own kind only.

use metra_documento::{Align, Block, Cell, Column, Document, Row, RowStyle, Table};

use std::borrow::Cow;

use super::{PageSetup, ReportHeader, Words, code_width, document};
use crate::{BudgetItem, BudgetSnapshot, Measurement, SteelRow, format::money, kilos, rows_total};

/// Section names (keys of `Words`), as the PDF prints them.
const SUMMARY: &str = "report.takeoff_summary";
const GENERAL: &str = "report.takeoff_general";
const STEEL: &str = "report.takeoff_steel";
/// The two factors every row starts with, named alike in both supporting sheets and on screen.
const TIMES: &str = "report.times";
const COUNT: &str = "report.quantity_short";

/// Part 1: each title and partida with its unit and metrado, the metrado being the rows' sum
/// or the steel's kilos, whichever way the partida is measured.
fn summary_table(snapshot: &BudgetSnapshot, words: Words) -> Table {
    let mut table = Table::new(vec![
        Column::new(&words("report.item"), Some(code_width(snapshot)), Align::Left),
        Column::new(&words("report.item_label"), None, Align::Left),
        Column::new(&words("report.unit"), Some(9.), Align::Center),
        Column::new(&words("report.takeoff_column"), Some(16.), Align::Right),
    ]);
    for item in &snapshot.items {
        let row = if item.is_title() {
            Row::new(RowStyle::level(item.depth()), [crate::format::display_code(&item.code), item.item.clone(), String::new(), String::new()])
        } else {
            Row::new(RowStyle::Item, [crate::format::display_code(&item.code), item.item.clone(), item.unit.clone(), money(item.total_quantity.get(), 2)])
        };
        table.rows.push(row);
    }
    table
}

/// Puts each partida `measured` picks with `partida`, after the titles above it not printed yet,
/// coloured by level as in the budget: a title shows only when it holds one of them.
fn under_titles<'a>(table: &mut Table, snapshot: &'a BudgetSnapshot, measured: impl Fn(&BudgetItem) -> bool, mut partida: impl FnMut(&mut Table, &'a BudgetItem)) {
    let columns = table.columns.len();
    // The titles the current row sits under, outermost first, and whether each is printed.
    let mut open: Vec<(&BudgetItem, bool)> = Vec::new();
    for item in &snapshot.items {
        while open.last().is_some_and(|(title, _)| !title.contains(item)) {
            open.pop();
        }
        if item.is_title() {
            open.push((item, false));
        } else if measured(item) {
            for (title, printed) in &mut open {
                if !*printed {
                    table.rows.push(Row::spanning(RowStyle::level(title.depth()), format!("{} {}", crate::format::display_code(&title.code), title.item), columns, []));
                    *printed = true;
                }
            }
            partida(table, item);
        }
    }
}

/// Part 2: the partidas measured by rows, each with its heading and its rows as measured.
/// One measured row under its partida: from the Item column on, in lower case and softer than
/// the heading. A formula takes the room of Largo, Ancho and Alto, as its support.
fn measured_row(row: &Measurement) -> Row {
    let dimension = |value: Option<crate::Amount>| value.map_or(String::new(), |number| crate::format::dimension(number.get()));
    let cells = match &row.formula {
        Some(formula) => vec![
            Cell { text: row.description.to_lowercase(), span: 2 },
            Cell { text: money(row.times.get(), 2), span: 1 },
            Cell { text: money(row.count.get(), 2), span: 1 },
            Cell { text: formula.clone(), span: 3 },
            Cell { text: money(row.total(), 2), span: 1 },
            Cell { text: String::new(), span: 1 },
        ],
        None => {
            return Row::spanning(
                RowStyle::Detail,
                row.description.to_lowercase(),
                2,
                [money(row.times.get(), 2), money(row.count.get(), 2), dimension(row.length), dimension(row.width), dimension(row.height), money(row.total(), 2), String::new()],
            );
        }
    };
    Row { style: RowStyle::Detail, cells, bar: None }
}

fn general_table(snapshot: &BudgetSnapshot, words: Words) -> Table {
    let mut table = Table::new(vec![
        Column::new(&words("report.item"), Some(11.), Align::Left),
        Column::new(&words("report.description"), None, Align::Left),
        Column::new(&words(TIMES), Some(11.), Align::Right),
        Column::new(&words(COUNT), Some(9.), Align::Right),
        Column::new(&words("report.length"), Some(9.), Align::Right),
        Column::new(&words("report.width"), Some(9.), Align::Right),
        Column::new(&words("report.height"), Some(9.), Align::Right),
        Column::new(&words("report.partial"), Some(13.), Align::Right),
        Column::new(&words("report.total"), Some(13.), Align::Right),
    ]);
    // No total of the whole sheet: partidas are measured in different units.
    under_titles(
        &mut table,
        snapshot,
        |item| !item.quantities.is_empty(),
        |table, item| {
            // The partida's total sits on its heading line, in the last column.
            let subtotal = rows_total(&item.quantities);
            table.rows.push(Row::spanning(RowStyle::Item, format!("{} {} ({})", crate::format::display_code(&item.code), item.item, item.unit), 8, [money(subtotal, 2)]));
            for row in &item.quantities {
                table.rows.push(measured_row(row));
            }
        },
    );
    table
}

/// Part 3: the partidas measured as steel, each bar group with its weight in kilos.
fn steel_table(snapshot: &BudgetSnapshot, words: Words) -> Table {
    let mut table = Table::new(vec![
        Column::new(&words("report.item"), Some(11.), Align::Left),
        Column::new(&words("report.description"), None, Align::Left),
        Column::new(&words(TIMES), Some(11.), Align::Right),
        Column::new(&words(COUNT), Some(9.), Align::Right),
        Column::new(&words("report.steel"), Some(11.), Align::Center),
        Column::new("kg/m", Some(8.), Align::Right),
        Column::new(&words("report.bar_length"), Some(10.), Align::Right),
        Column::new(&words("report.hooks"), Some(10.), Align::Right),
        Column::new(&words("report.splices"), Some(10.), Align::Right),
        Column::new(&words("report.partial_length"), Some(10.), Align::Right),
        Column::new(&words("report.weight_kg"), Some(12.), Align::Right),
    ]);
    let mut total = 0.;
    let subtotal_word = words("report.subtotal");
    under_titles(
        &mut table,
        snapshot,
        |item| !item.steel.is_empty(),
        |table, item| {
            table.rows.push(Row::spanning(RowStyle::Item, format!("{} {}", crate::format::display_code(&item.code), item.item), 11, []));
            for row in &item.steel {
                table.rows.push(steel_row(row));
            }
            let subtotal = kilos(&item.steel);
            total += subtotal;
            table.rows.push(Row::new(
                RowStyle::Total,
                [
                    String::new(),
                    format!("{subtotal_word} {}", item.code),
                    String::new(),
                    String::new(),
                    String::new(),
                    String::new(),
                    String::new(),
                    String::new(),
                    String::new(),
                    String::new(),
                    money(subtotal, 2),
                ],
            ));
        },
    );
    table.rows.push(Row::new(
        RowStyle::Total,
        [String::new(), words("report.total_kg").into_owned(), String::new(), String::new(), String::new(), String::new(), String::new(), String::new(), String::new(), String::new(), money(total, 2)],
    ));
    table
}

/// One bar group as its sheet shows it: a hook or splice shows its count and length when it counts.
fn steel_row(row: &SteelRow) -> Row {
    let extra = |on: bool, count: f64, length: f64| if on { format!("{} × {}", money(count, 0), money(length, 2)) } else { "—".to_owned() };
    // As a measured line: from the Item column on, in lower case.
    Row::spanning(
        RowStyle::Detail,
        row.description.to_lowercase(),
        2,
        [
            money(row.similar.get(), 0),
            money(row.count.get(), 0),
            row.bar.clone(),
            money(row.weight.get(), 3),
            money(row.length.get(), 2),
            extra(row.hooks, row.hook_count.get(), row.hook_length.get()),
            extra(row.splices, row.splice_count.get(), row.splice_length.get()),
            money(row.partial(), 2),
            money(row.kilos(), 2),
        ],
    )
}

/// Part 1 alone: summary of metrados (A4 vertical).
pub fn takeoff_summary(header: &ReportHeader, setup: &PageSetup, words: Words, snapshot: &BudgetSnapshot) -> Document {
    let mut doc = document(header, setup, words, SUMMARY, Vec::new());
    doc.blocks.push(Block::Table(summary_table(snapshot, words)));
    doc
}

/// Part 2 alone: general supporting sheet of metrados (A4 vertical).
pub fn takeoff_general(header: &ReportHeader, setup: &PageSetup, words: Words, snapshot: &BudgetSnapshot) -> Document {
    let mut doc = document(header, setup, words, GENERAL, Vec::new());
    doc.blocks.push(Block::Table(general_table(snapshot, words)));
    doc
}

/// Part 3 alone: steel supporting sheet of metrados (wide, A4 horizontal by default).
pub fn takeoff_steel(header: &ReportHeader, setup: &PageSetup, words: Words, snapshot: &BudgetSnapshot) -> Document {
    let mut doc = document(header, setup, words, STEEL, Vec::new());
    doc.blocks.push(Block::Table(steel_table(snapshot, words)));
    doc
}

/// The three parts, one tab each: the summary, the rows' supporting sheet and the steel one.
/// Each is a document of its own, titled as the whole report, for Excel.
pub fn takeoff_sheets(header: &ReportHeader, setup: &PageSetup, words: Words, snapshot: &BudgetSnapshot) -> Vec<(Cow<'static, str>, Document)> {
    let part = |tab: &'static str, section: &'static str, table: Table| {
        let mut document = document(header, setup, words, "report.takeoff", Vec::new());
        document.blocks.push(Block::Words { text: words(section).into_owned() });
        document.blocks.push(Block::Table(table));
        (words(tab), document)
    };
    vec![
        part("report.tab_summary", SUMMARY, summary_table(snapshot, words)),
        part("report.tab_general", GENERAL, general_table(snapshot, words)),
        part("report.tab_steel", STEEL, steel_table(snapshot, words)),
    ]
}

/// The whole report for the PDF and the printer: the three parts in order, in one document.
pub fn takeoff(header: &ReportHeader, setup: &PageSetup, words: Words, snapshot: &BudgetSnapshot) -> Document {
    let mut report = document(header, setup, words, "report.takeoff", Vec::new());
    report.blocks.push(Block::Words { text: words(SUMMARY).into_owned() });
    report.blocks.push(Block::Table(summary_table(snapshot, words)));
    // Each part starts on a page of its own, as if it were a report apart.
    report.new_page(setup);
    report.blocks.push(Block::Words { text: words(GENERAL).into_owned() });
    report.blocks.push(Block::Table(general_table(snapshot, words)));
    // The steel part is wide (eleven columns): its pages print landscape.
    report.new_page(&PageSetup { landscape: true, ..*setup });
    report.blocks.push(Block::Words { text: words(STEEL).into_owned() });
    report.blocks.push(Block::Table(steel_table(snapshot, words)));
    report
}

#[cfg(test)]
mod tests {
    use metra_comun::RecordId;

    use super::*;
    use crate::{Amount, BudgetItem, Measurement, Sheet};

    fn item(code: &str, name: &str, unit: &str, quantities: Vec<Measurement>, steel: Vec<SteelRow>, total: f64) -> BudgetItem {
        BudgetItem {
            id: RecordId::new("project_item", code),
            item: name.into(),
            code: code.into(),
            kind: if unit.is_empty() { "title" } else { "item" }.into(),
            parent: None,
            unit: unit.into(),
            specs: String::new(),
            productivity: Amount::new(1.),
            hours_per_day: Amount::new(8.),
            total_quantity: Amount::new(total),
            unit_cost: Amount::new(0.),
            total_cost: Amount::new(0.),
            quantities,
            steel,
        }
    }

    fn bars(kg_per_m: f64, length: f64) -> SteelRow {
        SteelRow {
            description: "Viga".into(),
            similar: Amount::new(1.),
            count: Amount::new(2.),
            bar: "1/2\"".into(),
            weight: Amount::new(kg_per_m),
            length: Amount::new(length),
            hooks: false,
            hook_count: Amount::new(0.),
            hook_length: Amount::new(0.),
            splices: false,
            splice_count: Amount::new(0.),
            splice_length: Amount::new(0.),
        }
    }

    fn snapshot() -> BudgetSnapshot {
        let rows = vec![Measurement { description: "Muro".into(), times: Amount::new(2.), count: Amount::new(2.), length: Some(Amount::new(3.)), width: None, height: None, formula: None }];
        BudgetSnapshot {
            project: RecordId::new("projects", "p"),
            sheet: std::sync::Arc::new(Sheet {
                items: vec![
                    item("01", "OBRAS", "", Vec::new(), Vec::new(), 0.),
                    item("01.01", "Muro", "m2", rows, Vec::new(), 12.),
                    item("01.02", "Acero", "kg", Vec::new(), vec![bars(0.994, 10.)], 19.88),
                ],
                ..Default::default()
            }),
            overhead: Default::default(),
            footer: Default::default(),
            footer_templates: Default::default(),
            overhead_templates: Default::default(),
            steel_bars: Default::default(),
        }
    }

    #[test]
    fn the_report_prints_the_three_parts_in_order() {
        let report = takeoff(&ReportHeader::default(), &PageSetup::default(), metra_comun::keys, &snapshot());
        assert_eq!(report.title, "report.takeoff");
        let sections: Vec<&str> = report
            .blocks
            .iter()
            .filter_map(|block| match block {
                Block::Words { text } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(sections, [SUMMARY, GENERAL, STEEL]);
        assert_eq!(report.blocks.iter().filter(|block| matches!(block, Block::Page { .. })).count(), 2, "each part starts its own page");
        assert!(report.has_row(&["1.1", "Muro", "m2", "12.00"]));
        assert!(report.has_row(&["muro", "2.00", "2.00", "3.00", "", "", "12.00", ""]), "rows by dimensions, from the Item column, in lower case");
        assert!(report.has_row(&["1.1 Muro (m2)", "12.00"]), "the partida's total on its heading line");
        // Coloured as the budget: each title by its level, the partida in the text's colour.
        let styles = |table: &Table| table.rows.iter().map(|row| (row.texts().first().map(|text| text.to_string()).unwrap_or_default(), row.style)).collect::<Vec<_>>();
        let tables: Vec<&Table> = report.tables().collect();
        assert_eq!(&styles(tables[1])[..2], [("1 OBRAS".to_owned(), RowStyle::Level1), ("1.1 Muro (m2)".to_owned(), RowStyle::Item)]);
        assert_eq!(&styles(tables[2])[..2], [("1 OBRAS".to_owned(), RowStyle::Level1), ("1.2 Acero".to_owned(), RowStyle::Item)]);
        assert_eq!(styles(tables[1]).iter().filter(|(_, style)| *style == RowStyle::Level1).count(), 1, "a title once, over all it holds");
        assert_eq!(styles(tables[1])[2].1, RowStyle::Detail, "a measured line, softer than its partida");
        assert_eq!(styles(tables[2])[2].1, RowStyle::Detail, "a group of bars too");
        assert!(!report.tables().take(2).flat_map(|table| &table.rows).any(|row| row.texts().contains(&"report.total")), "no total across units");
        assert!(report.has_row(&["", "report.total_kg", "", "", "", "", "", "", "", "", "19.88"]), "the steel total: one unit, kilos");
        assert!(report.has_row(&["viga", "1", "2", "1/2\"", "0.994", "10.00", "—", "—", "10.00", "19.88"]), "each bar lines up under its column");
    }

    #[test]
    fn excel_gets_one_tab_per_part() {
        let tabs = takeoff_sheets(&ReportHeader::default(), &PageSetup::default(), metra_comun::keys, &snapshot());
        assert_eq!(tabs.iter().map(|(name, _)| name.as_ref()).collect::<Vec<_>>(), ["report.tab_summary", "report.tab_general", "report.tab_steel"]);
        assert!(tabs[2].1.has_row(&["", "report.total_kg", "", "", "", "", "", "", "", "", "19.88"]), "the steel tab adds up its kilos");
        assert!(tabs[0].1.has_row(&["1.2", "Acero", "kg", "19.88"]), "the summary tab lists the steel partida");
    }
}
