//! "Análisis de costos unitarios": one block per partida with an analysis, in code order, kept
//! on one page. Each block: the partida, its productivity and unit cost, its rows by input type
//! (labor, materials, equipment…) with their subtotals, then the subpartidas it uses. After
//! every partida, under a centered «SUBPARTIDAS», each subpartida's block in the order of its
//! code (under the first partida using it: 10.1.1 → 10.1.1.1), so each price a partida takes
//! from one is printed.

use metra_comun::RecordId;
use metra_documento::{Align, Block, Column, Document, Intro, Row, RowStyle, Table};
use rustc_hash::FxHashMap;

use super::{PageSetup, ReportHeader, Words, amount, document, format, money};
use crate::{AcuRow, BudgetItem, IndexedSnapshot, ProjectInput, SubRow, is_percent_of_labor};

/// Each partida's rows, inputs and subpartidas through the snapshot's lookups.
pub fn acus(header: &ReportHeader, setup: &PageSetup, words: Words, snapshot: &IndexedSnapshot) -> Document {
    let order: FxHashMap<&RecordId, usize> = snapshot.input_types.iter().enumerate().map(|(at, kind)| (&kind.id, at)).collect();
    let mut document = document(header, setup, words, "report.acus", Vec::new());
    let block = |item: &BudgetItem, code: String| -> Option<Block> {
        let mut rows: Vec<(&AcuRow, &ProjectInput)> = snapshot.acu_rows(&item.id).filter_map(|row| Some((row, snapshot.input(&row.input_id)?))).collect();
        let subs: Vec<&SubRow> = snapshot.sub_rows(&item.id).collect();
        if rows.is_empty() && subs.is_empty() {
            return None;
        }
        rows.sort_by(|(_, a), (_, b)| {
            order
                .get(&a.type_id)
                .copied()
                .unwrap_or(usize::MAX)
                .cmp(&order.get(&b.type_id).copied().unwrap_or(usize::MAX))
                .then_with(|| a.name.chars().flat_map(char::to_lowercase).cmp(b.name.chars().flat_map(char::to_lowercase)))
        });
        Some(Block::Table(analysis(item, &code, &rows, &subs, snapshot, words)))
    };
    for item in snapshot.items.iter().filter(|item| !item.is_title()) {
        document.blocks.extend(block(item, format::display_code(&item.code)));
    }
    let partidas = document.blocks.len();
    for (sub, code) in snapshot.subitems_by_code() {
        document.blocks.extend(block(sub, code.to_owned()));
    }
    if document.blocks.len() > partidas {
        document.blocks.insert(partidas, Block::Heading { text: words("report.subitems").into_owned() });
    }
    if document.blocks.is_empty() {
        document.blocks.push(Block::Note { text: words("report.no_acus").into_owned() });
    }
    document
}

/// The block of one partida.
fn analysis(item: &BudgetItem, code: &str, rows: &[(&AcuRow, &ProjectInput)], subs: &[&SubRow], snapshot: &IndexedSnapshot, words: Words) -> Table {
    let productivity = item.productivity.get();
    let hours = item.hours_per_day.get();
    let unit = if item.unit.is_empty() { "und".to_owned() } else { item.unit.clone() };
    // The waste column only where some row has waste.
    let waste = rows.iter().any(|(row, _)| row.waste.get() > 0.) || subs.iter().any(|row| row.waste.get() > 0.);
    let mut columns = vec![
        Column::new(&words("report.description"), None, Align::Left),
        Column::new(&words("report.unit"), Some(7.), Align::Center),
        Column::new(&words("report.crew"), Some(9.), Align::Right),
        Column::new(&words("report.quantity"), Some(10.), Align::Right),
    ];
    if waste {
        columns.push(Column::new(&words("report.waste"), Some(8.), Align::Right));
    }
    columns.push(Column::new(&words("report.price"), Some(11.), Align::Right));
    columns.push(Column::new(&words("report.partial"), Some(12.), Align::Right));
    let span = columns.len() - 1;
    let mut table = Table::new(columns);
    table.together = true;
    table.intro = vec![
        // The partida as every partida prints (Aspecto del presupuesto → Partidas).
        // A subpartida prints the code it takes under the partida using it (none if unused).
        Intro { label: words(if item.is_subitem() { "report.subitem" } else { "report.item_label" }).into_owned(), value: code.to_owned(), text: item.item.to_uppercase(), style: RowStyle::Item },
        Intro {
            label: words("report.productivity").into_owned(),
            value: format!("{} {unit}/{}", format::money(productivity, 2), words("report.day")),
            text: format!("{} {} h  ·  {} {unit}: {}", words("report.workday"), format::money(hours, 2), words("report.unit_cost_per"), amount(item.unit_cost, 2)),
            style: RowStyle::Plain,
        },
    ];
    let mut group: Option<&RecordId> = None;
    for (at, (row, input)) in rows.iter().enumerate() {
        if group != Some(&input.type_id) {
            group = Some(&input.type_id);
            let subtotal: f64 = rows[at..].iter().take_while(|(_, other)| other.type_id == input.type_id).map(|(row, _)| row.partial_cost.get()).sum();
            table.rows.push(Row::spanning(RowStyle::Group, input.type_name.to_uppercase(), span, [money(subtotal)]));
        }
        // A share of the labor (%mo) is its typed percent whatever its crew, as `costs.rs` takes it.
        let percent = is_percent_of_labor(&input.unit_name);
        let crew = if percent { 0. } else { row.crew_size.get() };
        // As `costs.rs` computes it: no yield measures nothing, and 4 decimals.
        let quantity = match crew > 0. {
            true if productivity > 0. => format::rounded(crew * hours / productivity, format::QUANTITY),
            true => 0.,
            false => row.quantity.get(),
        };
        let price = if percent { row.labor_base } else { row.applied_price };
        let mut cells = vec![input.name.to_uppercase(), input.unit_name.clone(), if crew > 0. { format::money(crew, 4) } else { String::new() }, format::money(quantity, 4)];
        if waste {
            cells.push(amount(row.waste, 2));
        }
        cells.extend([amount(price, 2), amount(row.partial_cost, 2)]);
        table.rows.push(Row::new(RowStyle::Plain, cells));
    }
    if !subs.is_empty() {
        let subtotal: f64 = subs.iter().map(|row| row.partial_cost.get()).sum();
        table.rows.push(Row::spanning(RowStyle::Group, words("report.subitems").into_owned(), span, [money(subtotal)]));
        for row in subs {
            let (name, unit) = snapshot.item(&row.sub_id).map_or((String::new(), String::new()), |sub| (sub.item.to_uppercase(), sub.unit.clone()));
            let mut cells = vec![name, unit, String::new(), amount(row.quantity, 4)];
            if waste {
                cells.push(amount(row.waste, 2));
            }
            cells.extend([amount(row.applied_price, 2), amount(row.partial_cost, 2)]);
            table.rows.push(Row::new(RowStyle::Plain, cells));
        }
    }
    table.rows.push(Row::spanning(RowStyle::Total, words("report.unit_cost").into_owned(), span, [amount(item.unit_cost, 2)]));
    table
}
