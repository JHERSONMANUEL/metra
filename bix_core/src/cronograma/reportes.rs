//! The schedule's reports, in the user's language (`Words`) like the budget's (best on landscape
//! sheets): the programación
//! (each row's days, dates, predecesoras and holgura beside its Gantt bar: critical ones darker,
//! titles thin, the avance along the bar), the cronograma
//! valorizado (partida by partida: metrado, parcial and amounts by period with the accumulated,
//! its share and the curva S) and the cronograma de adquisición de insumos (by type, with each
//! input's metrado, share and parcial by period). Periods go a few to a table, so a long works
//! still fits the page's width.

use crate::comun::RecordId;
use bix_reports::{Align, Bar, Block, Column, Curve, Document, Row, RowStyle, Table, Tick, Timeline};
use rustc_hash::FxHashMap;

use super::calendario::Date;
use super::dependencias::write_links;
use super::insumos::{Supplies, Supply, type_rank};
use super::ruta_critica::Plan;
use super::tareas::TaskSettings;
use super::valorizado::{Period, Span, Valued};
use crate::presupuesto::BudgetItem;
use crate::presupuesto::format::{display_code, money};
use crate::presupuesto::reportes::{PageSetup, ReportHeader, Words, document};

/// Periods in one table across the page: the valorizado's (one column each) and the
/// adquisiciones' (metrado and parcial each), more in the tables after the first (they carry
/// no metrado, price or parcial).
const VALUED_PERIODS: usize = 4;
const VALUED_PERIODS_AFTER: usize = 8;
const SUPPLY_PERIODS: usize = 3;
const SUPPLY_PERIODS_AFTER: usize = 5;

/// How many times an A4 across (at the text size chosen) the sheet's printable width is, never
/// under 1: the widths above are shares of that A4, so a larger sheet divides them by this.
fn across(setup: &PageSetup) -> f32 {
    const A4_ACROSS: f32 = 273.;
    let [_, right, _, left] = setup.margins.mm();
    let printable = setup.size_mm().0 - f32::from(right) - f32::from(left);
    (printable / (A4_ACROSS * setup.text_size() / 9.)).max(1.)
}

/// Periods in a table: those an A4 across has room for (`on_a4`), plus as many columns of
/// `share` (a period's share of that A4) as a sheet `fit` times wider adds. The texts keep
/// their size; the extra width goes to more periods.
fn periods(on_a4: usize, share: f32, fit: f32) -> usize {
    on_a4 + ((fit - 1.) * 100. / share).floor() as usize
}

/// The groups of the adquisiciones (keys of `Words`), as `type_rank` orders the input types.
const TYPE_NAMES: [&str; 4] = ["report.type_labor", "report.type_materials", "report.type_equipment", "report.type_other"];

/// The months' short names (keys of `Words`), January first.
const MONTHS: [&str; 12] = [
    "report.month_1",
    "report.month_2",
    "report.month_3",
    "report.month_4",
    "report.month_5",
    "report.month_6",
    "report.month_7",
    "report.month_8",
    "report.month_9",
    "report.month_10",
    "report.month_11",
    "report.month_12",
];

fn month_name(words: Words, number: u32) -> std::borrow::Cow<'static, str> {
    words(MONTHS[(number as usize).clamp(1, 12) - 1])
}

/// Each row of the budget with its days, dates, predecesoras and holgura, and its bar on the
/// Gantt (from the start of the works to their end).
pub fn programming(header: &ReportHeader, setup: &PageSetup, words: Words, items: &[BudgetItem], plan: &Plan, settings: &FxHashMap<RecordId, TaskSettings>) -> Document {
    let codes: FxHashMap<&RecordId, &str> = items.iter().map(|item| (&item.id, item.code.as_str())).collect();
    let mut table = Table::new(vec![
        Column::new(&words("report.item"), Some(7.), Align::Left),
        Column::new(&words("report.description"), None, Align::Left),
        Column::new(&words("report.days"), Some(4.), Align::Right),
        Column::new(&words("report.start"), Some(7.), Align::Center),
        Column::new(&words("report.finish"), Some(7.), Align::Center),
        Column::new(&words("report.predecessors"), Some(9.), Align::Left),
        Column::new(&words("report.float"), Some(5.), Align::Right),
    ]);
    // The timeline: from the first day of the works to the day after the last.
    let span = f64::from(plan.calendar_days().max(1));
    let share = |date: Date| (f64::from(date.days() - plan.start.days()) / span).clamp(0., 1.);
    table.timeline = Some(Timeline { width: 40., ticks: month_ticks(words, plan.start, plan.finish, share) });
    for (item, task) in items.iter().zip(&plan.tasks) {
        let Some(task) = task else { continue };
        let style = if item.is_title() { RowStyle::level(item.depth()) } else { RowStyle::Plain };
        let task_settings = settings.get(&item.id);
        let links = task_settings.map(|settings| write_links(&settings.links, |id| codes.get(id).copied())).unwrap_or_default();
        let float = if item.is_title() { String::new() } else { format!("{}{}", task.total_float, if task.critical { " C" } else { "" }) };
        let mut row = Row::new(style, [display_code(&item.code), item.item.clone(), task.days.to_string(), task.start.display(), task.finish.display(), links, float]);
        row.bar = Some(Bar {
            from: share(task.start),
            to: share(task.finish.add_days(1)),
            critical: task.critical && !item.is_title(),
            summary: item.is_title(),
            progress: task_settings.map_or(0., |settings| settings.progress),
        });
        table.rows.push(row);
    }
    let term = format!("{} {} ({} {})", plan.calendar_days(), words("report.calendar_days"), plan.workdays, words("report.workdays"));
    let extra = vec![("report.start_upper", plan.start.display()), ("report.finish_upper", plan.finish.display()), ("report.term", term)];
    let mut document = document(header, setup, words, "report.programming", extra);
    document.blocks.push(Block::Table(table));
    document
}

/// The cronograma valorizado, partida by partida: its unit, metrado (expediente técnico), unit
/// price and parcial, then what falls in each period (the period's share of the works in its
/// heading), then the totals, the accumulated and its share, and the curva S under them. The
/// periods go on in tables below that carry only the ítem and the partida: the metrado, price
/// and parcial are printed once. `with_pie`: the amounts are desembolsos with the pie, not the
/// costo directo.
pub fn valued(header: &ReportHeader, setup: &PageSetup, words: Words, items: &[BudgetItem], valued: &Valued, period: Period, with_pie: bool) -> Document {
    let title = if with_pie { "report.disbursements" } else { "report.valued" };
    let mut document = document(header, setup, words, title, vec![("report.total_upper", money(valued.total, 2))]);
    let headings: Vec<String> = valued.periods.iter().map(|span| heading(words, *span, period)).collect();
    // Each row's parcial: what it spreads over every period (the pie in it when there is one).
    let parcial = |at: usize| valued.row(at).iter().sum::<f64>();
    let count = valued.periods.len();
    let fit = across(setup);
    let width = |share: f32| Some(share / fit);
    let mut first = 0;
    // The first table has room for fewer periods: it carries the unit, metrado, price and parcial.
    while first < count || (first == 0 && count == 0) {
        let whole_table = first == 0;
        let room = periods(if whole_table { VALUED_PERIODS } else { VALUED_PERIODS_AFTER }, 9., fit);
        let take = room.min(count - first);
        // A short last table keeps the widths: the partida does not stretch over the page.
        let empty = room - take;
        let range = first..first + take;
        let mut columns = vec![Column::new(&words("report.item"), width(7.), Align::Left), Column::new(&words("report.item_label"), None, Align::Left)];
        if whole_table {
            columns.extend([
                Column::new(&words("report.unit"), width(4.), Align::Center),
                Column::new(&words("report.takeoff_column"), width(7.), Align::Right),
                Column::new(&words("report.unit_price_short"), width(7.), Align::Right),
                Column::new(&words("report.partial"), width(9.), Align::Right),
            ]);
        }
        let fixed = columns.len();
        columns.extend(range.clone().map(|at| Column::new(&format!("{}\n{:.2} %", headings[at], valued.share(at)), width(9.), Align::Right)));
        columns.extend((0..empty).map(|_| Column::new("", width(9.), Align::Right)));
        let mut table = Table::new(columns);
        for (at, item) in items.iter().enumerate() {
            let row = valued.row(at);
            // A row with nothing to spread is not printed (a title without partidas, one at 0).
            if row.iter().all(|amount| *amount == 0.) {
                continue;
            }
            let mut cells = vec![display_code(&item.code), item.item.clone()];
            if whole_table {
                if item.is_title() {
                    cells.extend([String::new(), String::new(), String::new()]);
                } else {
                    let metrado = item.total_quantity.get();
                    let unit_price = if metrado == 0. { 0. } else { parcial(at) / metrado };
                    cells.extend([item.unit.clone(), money(metrado, 2), money(unit_price, 2)]);
                }
                cells.push(money(parcial(at), 2));
            }
            cells.extend(row[range.clone()].iter().map(|amount| shown(*amount)).chain(std::iter::repeat_n(String::new(), empty)));
            let style = if item.is_title() { RowStyle::level(item.depth()) } else { RowStyle::Plain };
            table.rows.push(Row::new(style, cells));
        }
        // The totals under the label (over the ítem and partida, the parcial apart in the first).
        let span = if whole_table { fixed - 1 } else { fixed };
        let line = |label: &str, total: Option<String>, values: Vec<String>| {
            Row::spanning(RowStyle::Total, label.to_owned(), span, total.filter(|_| whole_table).into_iter().chain(values).chain(std::iter::repeat_n(String::new(), empty)))
        };
        table.rows.push(line(words("report.period_total").as_ref(), Some(money(valued.total, 2)), valued.totals[range.clone()].iter().map(|amount| money(*amount, 2)).collect()));
        table.rows.push(line(words("report.accumulated").as_ref(), Some(String::new()), valued.accumulated[range.clone()].iter().map(|amount| money(*amount, 2)).collect()));
        table.rows.push(line(words("report.period_share").as_ref(), Some("100.00 %".into()), range.clone().map(|period| format!("{:.2} %", valued.share(period))).collect()));
        table.rows.push(line(words("report.accumulated_share").as_ref(), Some(String::new()), range.map(|period| format!("{:.2} %", valued.accumulated_share(period))).collect()));
        document.blocks.push(Block::Table(table));
        if count == 0 {
            break;
        }
        first += take;
    }
    if !valued.periods.is_empty() {
        document.blocks.push(Block::Curve(Curve {
            title: words("report.s_curve").into_owned(),
            labels: headings,
            bars: (0..valued.periods.len()).map(|at| valued.share(at)).collect(),
            line: (0..valued.periods.len()).map(|at| valued.accumulated_share(at)).collect(),
        }));
    }
    document
}

/// The cronograma de adquisición de insumos, by type (mano de obra, materiales, equipos, the
/// rest) with each type's subtotal: each input's unit, metrado, price and parcial (expediente
/// técnico), then per period the metrado bought and what it costs, bought `lead` working days
/// ahead. The periods go on in tables below: those carry only the input and its unit, so the
/// metrado, price and parcial are printed once.
pub fn supplies(header: &ReportHeader, setup: &PageSetup, words: Words, supplies: &Supplies, period: Period, lead: u32) -> Document {
    let mut document = document(header, setup, words, "report.supplies", vec![("report.lead", format!("{lead} {}", words("report.workdays")))]);
    let (metrado, parcial) = (words("report.takeoff_column"), words("report.partial"));
    let parcial_below = format!("\n{parcial}");
    let subtotal_word = words("report.subtotal");
    let whole: f64 = supplies.inputs.iter().map(|supply| supply.total).sum();
    let quantity = |supply: &Supply, amount: f64| supply.quantity(amount).filter(|quantity| quantity.abs() >= 0.005).map_or_else(String::new, |quantity| money(quantity, 2));
    let count = supplies.periods.len();
    let fit = across(setup);
    let width = |share: f32| Some(share / fit);
    let mut first = 0;
    // The first table has room for fewer periods: it carries the metrado, price and parcial.
    while first < count || (first == 0 && count == 0) {
        let whole_table = first == 0;
        let take = periods(if whole_table { SUPPLY_PERIODS } else { SUPPLY_PERIODS_AFTER }, 15., fit).min(count - first);
        let range = first..first + take;
        let spans = &supplies.periods[range.clone()];
        let mut columns = vec![Column::new(&words("report.input"), None, Align::Left), Column::new(&words("report.unit"), width(4.), Align::Center)];
        if whole_table {
            columns.extend([Column::new(&metrado, width(7.), Align::Right), Column::new(&words("report.price"), width(6.), Align::Right), Column::new(&parcial, width(8.), Align::Right)]);
        }
        let fixed = columns.len();
        for span in spans {
            columns.push(Column::new(&format!("{}\n{metrado}", heading(words, *span, period)), width(7.), Align::Right));
            columns.push(Column::new(&parcial_below, width(8.), Align::Right));
        }
        let mut table = Table::new(columns);
        let mut at = 0;
        while at < supplies.inputs.len() {
            let rank = type_rank(&supplies.inputs[at].type_id);
            let end = supplies.inputs[at..].iter().position(|supply| type_rank(&supply.type_id) != rank).map_or(supplies.inputs.len(), |end| at + end);
            let name = words(TYPE_NAMES[usize::from(rank).min(TYPE_NAMES.len() - 1)]);
            table.rows.push(Row::spanning(RowStyle::Group, name.to_string(), fixed + 2 * take, []));
            let mut subtotal = vec![0.; take];
            for row in at..end {
                let supply = &supplies.inputs[row];
                let amounts = supplies.row(row).get(range.clone()).unwrap_or_default();
                let mut cells = vec![supply.name.to_uppercase(), supply.unit.clone()];
                if whole_table {
                    cells.extend([quantity(supply, supply.total), money(supply.price, 2), money(supply.total, 2)]);
                }
                for (sum, amount) in subtotal.iter_mut().zip(amounts) {
                    *sum += amount;
                    cells.extend([quantity(supply, *amount), shown(*amount)]);
                }
                table.rows.push(Row::new(RowStyle::Plain, cells));
            }
            let total: f64 = supplies.inputs[at..end].iter().map(|supply| supply.total).sum();
            table.rows.push(totals(RowStyle::Group, format!("{subtotal_word} {name}"), whole_table.then_some(total), &subtotal));
            at = end;
        }
        let period_totals = supplies.totals.get(range).unwrap_or_default();
        table.rows.push(totals(RowStyle::Total, words("report.period_total").into_owned(), whole_table.then_some(whole), period_totals));
        document.blocks.push(Block::Table(table));
        if count == 0 {
            break;
        }
        first += take;
    }
    document
}

/// A subtotal or total row of the adquisiciones: its label over the fixed columns (the parcial
/// in the first table) and each period's amount.
fn totals(style: RowStyle, label: String, parcial: Option<f64>, amounts: &[f64]) -> Row {
    let span = if parcial.is_some() { 4 } else { 2 };
    let cells = parcial.map(|parcial| money(parcial, 2)).into_iter().chain(amounts.iter().flat_map(|amount| [String::new(), money(*amount, 2)]));
    Row::spanning(style, label, span, cells)
}

/// The months along a timeline from `start` to `finish`: a line where each begins, labelled
/// `Mar-26` (fewer labels when many months crowd: one in two, three, six…).
fn month_ticks(words: Words, start: Date, finish: Date, share: impl Fn(Date) -> f64) -> Vec<Tick> {
    let mut months = vec![start];
    let mut next = start.next_month();
    while next <= finish {
        months.push(next);
        next = next.next_month();
    }
    let every = match months.len() {
        0..=14 => 1,
        15..=28 => 2,
        29..=42 => 3,
        _ => 6,
    };
    months
        .iter()
        .enumerate()
        .map(|(at, month)| {
            let (year, number, _) = month.ymd();
            let label = if at % every == 0 { format!("{}-{:02}", month_name(words, number), year.rem_euclid(100)) } else { String::new() };
            Tick { at: share(*month), label }
        })
        .collect()
}

/// A period's heading: `Mar-2026` for a month, its Monday for a week.
fn heading(words: Words, span: Span, period: Period) -> String {
    match period {
        Period::Month => {
            let (year, month, _) = span.start.ymd();
            format!("{}-{year}", month_name(words, month))
        }
        Period::Week | Period::Day => span.label(period),
    }
}

/// An amount, blank when nothing falls in the period.
fn shown(amount: f64) -> String {
    if amount.abs() < 0.005 { String::new() } else { money(amount, 2) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cronograma::calendario::{Calendar, Date};
    use crate::cronograma::ruta_critica::schedule;
    use crate::cronograma::tareas::tests::item;
    use crate::cronograma::valorizado::valorize;
    use crate::presupuesto::Amount;

    #[test]
    fn a_wider_sheet_fits_more_periods_not_wider_texts() {
        let a4 = PageSetup { landscape: true, ..PageSetup::default() };
        assert!((across(&a4) - 1.).abs() < 0.01 && across(&PageSetup::default()) == 1., "an A4, across or not, is the measure");
        let a3 = PageSetup { paper: bix_reports::Paper::A3, landscape: true, ..PageSetup::default() };
        assert_eq!(periods(VALUED_PERIODS, 9., across(&a3)), 9, "an A3 across: 4 periods and 5 more");
        assert_eq!(periods(VALUED_PERIODS, 9., across(&PageSetup { text_pt: 14, ..a3 })), 4, "larger text: the A4's");
    }

    #[test]
    fn reports_list_the_rows_and_part_the_periods() {
        let calendar = Calendar::new(0b1_1111, Vec::new()).unwrap();
        let mut a = item("01", 200., 1.);
        a.total_cost = Amount::new(1_000.);
        let items = vec![a];
        let plan = schedule(&items, &FxHashMap::default(), &calendar, Date::parse("2026-01-05").unwrap());
        let header = ReportHeader::default();
        let program = programming(&header, &PageSetup::default(), crate::comun::keys, &items, &plan, &FxHashMap::default());
        let table = program.tables().next().unwrap();
        assert_eq!(table.rows[0].texts()[2..5], ["200", "05/01/2026", "09/10/2026"]);
        assert_eq!(table.rows[0].texts()[6], "0 C", "no holgura: crítica");
        let bar = table.rows[0].bar.unwrap();
        assert!(bar.critical && !bar.summary && bar.from == 0. && (bar.to - 1.).abs() < 1e-9, "{bar:?}");
        // January to October: ten months marked, «Ene-26» first.
        let ticks = &table.timeline.as_ref().unwrap().ticks;
        assert_eq!((ticks.len(), ticks[0].label.as_str(), ticks[1].at > 0.), (10, "report.month_1-26", true));
        // 200 working days from January: ten months, 4 in the first table and 6 in the next,
        // which carries only the ítem and the partida (and 2 empty columns).
        let valued = valorize(&items, &plan, Period::Month, 1.);
        let report = super::valued(&header, &PageSetup::default(), crate::comun::keys, &items, &valued, Period::Month, false);
        let widths: Vec<usize> = report.tables().map(|table| table.columns.len()).collect();
        assert_eq!(widths, [10, 10]);
        let first = report.tables().next().unwrap();
        assert!(first.columns[6].label.starts_with("report.month_1-2026\n"), "{}", first.columns[6].label);
        assert_eq!(first.rows[0].texts()[3..6], ["200.00", "5.00", "1,000.00"]);
        let second = report.tables().nth(1).unwrap();
        assert_eq!(second.columns[2].label.split('\n').next(), Some("report.month_5-2026"), "the next table goes on with the periods, no metrado, price or parcial");
        assert_eq!(second.columns[9].label, "", "the last table keeps the widths: empty columns");
        // The totals take every column: the label over the fixed ones.
        for (table, width) in [(first, 10), (second, 10)] {
            assert!(table.rows.iter().all(|row| row.cells.iter().map(|cell| cell.span).sum::<usize>() == width));
        }
        assert!(report.blocks.iter().any(|block| matches!(block, Block::Curve(curve) if curve.line.len() == 10)));
    }
}
