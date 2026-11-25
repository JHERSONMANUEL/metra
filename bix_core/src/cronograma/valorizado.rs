//! Cronograma valorizado: what each partida costs spread over its working days, added up by
//! period (month or week): the monthly amounts, the accumulated and its share (the curva S),
//! and the avance programado against the avance real at a date. A title adds up what it holds.
//!
//! Amounts are the partidas' parciales (costo directo) times `factor`: 1 for the costo
//! directo, total ÷ costo directo for the desembolsos with the pie (gastos generales,
//! utilidad, IGV).

use crate::comun::RecordId;
use rustc_hash::FxHashMap;

use super::calendario::Date;
use super::ruta_critica::Plan;
use super::tareas::TaskSettings;
use crate::presupuesto::BudgetItem;
use crate::presupuesto::format::{MONEY, rounded};

/// How long a period of the valorizado is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Period {
    #[default]
    Month,
    /// Monday to Sunday.
    Week,
    /// Each working day.
    Day,
}

/// One period: its first and last calendar days.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: Date,
    pub end: Date,
}

impl Span {
    /// Its heading: `01/2026` for a month, its Monday `26/01/26` for a week, the day for a day.
    pub fn label(self, period: Period) -> String {
        let (year, month, day) = self.start.ymd();
        match period {
            Period::Month => format!("{month:02}/{year}"),
            Period::Week | Period::Day => format!("{day:02}/{month:02}/{:02}", year.rem_euclid(100)),
        }
    }
}

/// The periods from the one the works start in to the one they end in, as whole calendar months
/// (or weeks from Monday): works starting on the 15th have their first month from the 15th to
/// the month's end, the next ones whole, and the last one up to the day they end. By day: each
/// working day of the works.
pub fn periods(plan: &Plan, period: Period) -> Vec<Span> {
    let mut spans = Vec::new();
    let mut start = match period {
        Period::Month => plan.start.month_start(),
        Period::Week => plan.start.week_start(),
        Period::Day => return (0..plan.workdays).map(|day| plan.days.known(day)).map(|date| Span { start: date, end: date }).collect(),
    };
    while start <= plan.finish {
        let next = match period {
            Period::Month => start.next_month(),
            Period::Week | Period::Day => start.add_days(7),
        };
        spans.push(Span { start: start.max(plan.start), end: next.add_days(-1).min(plan.finish) });
        start = next;
    }
    spans
}

/// Spreads cost over periods: where each period begins, as a working-day count, so a task's
/// days `[es, ef)` find their periods without looking at each day.
pub(super) struct Spreader {
    /// First working day of each period, plus one past the last: `starts[p]..starts[p + 1]`.
    starts: Vec<u32>,
}

impl Spreader {
    pub(super) fn new(plan: &Plan, spans: &[Span]) -> Self {
        let mut starts: Vec<u32> = spans.iter().map(|span| plan.days.index_on_or_after(span.start)).collect();
        // Past the last period: no working day reaches it.
        starts.push(u32::MAX);
        Self { starts }
    }

    fn period_of(&self, day: u32) -> usize {
        self.starts.partition_point(|start| *start <= day).saturating_sub(1).min(self.starts.len().saturating_sub(2))
    }

    /// Adds `amount`, spread evenly over the working days `[es, ef)`, into `out` (one per
    /// period). A hito (`es == ef`) puts it all in its period.
    pub(super) fn spread(&self, es: u32, ef: u32, amount: f64, out: &mut [f64]) {
        if out.is_empty() || amount == 0. {
            return;
        }
        if ef <= es {
            out[self.period_of(es)] += amount;
            return;
        }
        let per_day = amount / f64::from(ef - es);
        let mut period = self.period_of(es);
        while period < out.len() {
            let (from, to) = (self.starts[period].max(es), self.starts[period + 1].min(ef));
            if from >= ef {
                break;
            }
            if to > from {
                out[period] += per_day * f64::from(to - from);
            }
            period += 1;
        }
    }
}

/// A row's amounts by period in cents, adding up to its own total rounded, as the rest of the
/// budget is computed with what is shown: each period takes the running sum rounded less what
/// the periods before took, so a cent the cut drops in one period goes to the next
/// (100 over three months: 33.33, 33.34, 33.33, not three 33.33 that print 99.99).
pub(super) fn to_cents(row: &mut [f64]) {
    let (mut raw, mut shown) = (0., 0.);
    for cell in row {
        raw += *cell;
        let upto = rounded(raw, MONEY);
        *cell = rounded(upto - shown, MONEY);
        shown = upto;
    }
}

/// The valorizado of every row of the budget by period.
#[derive(Clone, Debug, Default)]
pub struct Valued {
    pub periods: Vec<Span>,
    /// `rows × periods`, row by row (titles add up what they hold).
    amounts: Vec<f64>,
    /// Each period's amount (partidas only).
    pub totals: Vec<f64>,
    pub accumulated: Vec<f64>,
    pub total: f64,
}

impl Valued {
    /// The amounts of row `at` by period.
    pub fn row(&self, at: usize) -> &[f64] {
        let width = self.periods.len();
        self.amounts.get(at * width..(at + 1) * width).unwrap_or(&[])
    }

    /// A period's share of the whole, in %.
    pub fn share(&self, period: usize) -> f64 {
        percent(self.totals.get(period).copied().unwrap_or(0.), self.total)
    }

    /// The share accumulated to the end of a period, in %: the curva S.
    pub fn accumulated_share(&self, period: usize) -> f64 {
        percent(self.accumulated.get(period).copied().unwrap_or(0.), self.total)
    }
}

fn percent(part: f64, whole: f64) -> f64 {
    if whole == 0. { 0. } else { part / whole * 100. }
}

/// Spreads each partida's parcial × `factor` over its days and adds them up by period.
pub fn valorize(items: &[BudgetItem], plan: &Plan, period: Period, factor: f64) -> Valued {
    let spans = periods(plan, period);
    let width = spans.len();
    let spreader = Spreader::new(plan, &spans);
    let mut amounts = vec![0.; items.len() * width];
    for (at, item) in items.iter().enumerate().filter(|(_, item)| !item.is_title()) {
        let Some(task) = &plan.tasks[at] else { continue };
        let row = &mut amounts[at * width..(at + 1) * width];
        spreader.spread(task.es, task.ef, item.total_cost.get() * factor, row);
        to_cents(row);
    }
    let mut totals = vec![0.; width];
    for (at, _) in items.iter().enumerate().filter(|(_, item)| !item.is_title()) {
        for (total, amount) in totals.iter_mut().zip(&amounts[at * width..(at + 1) * width]) {
            *total += amount;
        }
    }
    // Sums of cents: rounding only drops the float noise.
    for total in &mut totals {
        *total = rounded(*total, MONEY);
    }
    add_up_titles(items, &mut amounts, width);
    let accumulated: Vec<f64> = totals
        .iter()
        .scan(0., |sum, amount| {
            *sum = rounded(*sum + amount, MONEY);
            Some(*sum)
        })
        .collect();
    Valued { total: accumulated.last().copied().unwrap_or(0.), periods: spans, amounts, totals, accumulated }
}

/// Each title's amounts become the sum of its rows', deepest first (rows in code order).
pub(super) fn add_up_titles(items: &[BudgetItem], amounts: &mut [f64], width: usize) {
    if width == 0 {
        return;
    }
    let position: FxHashMap<&RecordId, usize> = items.iter().enumerate().map(|(at, item)| (&item.id, at)).collect();
    for at in (0..items.len()).rev() {
        let Some(&parent) = items[at].parent.as_ref().and_then(|parent| position.get(parent)) else { continue };
        if parent == at {
            continue;
        }
        let (low, high) = (parent.min(at), parent.max(at));
        let (head, tail) = amounts.split_at_mut(high * width);
        let (parent_row, child_row) = if parent < at { (&mut head[low * width..(low + 1) * width], &tail[..width]) } else { (&mut tail[..width], &head[low * width..(low + 1) * width]) };
        for (sum, amount) in parent_row.iter_mut().zip(child_row.iter()) {
            *sum += amount;
        }
    }
}

/// The works' progress at a date: what should be done by then and what is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Progress {
    /// Costo directo of the work planned to the end of `date`.
    pub programmed: f64,
    /// Costo directo of the work done (each partida's parcial × its avance real).
    pub earned: f64,
    pub total: f64,
}

impl Progress {
    pub fn programmed_share(&self) -> f64 {
        percent(self.programmed, self.total)
    }

    pub fn earned_share(&self) -> f64 {
        percent(self.earned, self.total)
    }
}

/// The avance programado to the end of `date` and the avance real typed for each partida.
pub fn progress_at(items: &[BudgetItem], plan: &Plan, settings: &FxHashMap<RecordId, TaskSettings>, date: Date) -> Progress {
    // Working days done by the end of `date`: those before the next day.
    let done = plan.days.index_on_or_after(date.add_days(1));
    let mut progress = Progress::default();
    for (at, item) in items.iter().enumerate().filter(|(_, item)| !item.is_title()) {
        let Some(task) = &plan.tasks[at] else { continue };
        let cost = item.total_cost.get();
        progress.total += cost;
        let share = match task.ef.saturating_sub(task.es) {
            0 => f64::from(u8::from(done > task.es)),
            span => f64::from(done.clamp(task.es, task.ef) - task.es) / f64::from(span),
        };
        progress.programmed += cost * share;
        progress.earned += cost * settings.get(&item.id).map_or(0., |task| task.progress) / 100.;
    }
    progress
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cronograma::calendario::Calendar;
    use crate::cronograma::ruta_critica::schedule;
    use crate::cronograma::tareas::tests::item;
    use crate::presupuesto::Amount;

    /// What is printed adds up: the cent a period's cut drops goes to the next one.
    #[test]
    fn periods_add_up_to_the_cent() {
        let mut row = [100. / 3.; 3];
        to_cents(&mut row);
        assert_eq!(row, [33.33, 33.34, 33.33]);
        let mut row = [0.004, 0.004, 0.004];
        to_cents(&mut row);
        assert_eq!(row, [0., 0.01, 0.], "a cent appears where the running sum reaches it");
    }

    fn d(text: &str) -> Date {
        Date::parse(text).unwrap()
    }

    fn costing(mut row: BudgetItem, cost: f64) -> BudgetItem {
        row.total_cost = Amount::new(cost);
        row
    }

    #[test]
    fn costs_spread_over_the_days_and_add_up_by_month() {
        // Monday to Friday. A: 10 days from Monday 2026-01-26: 5 in January, 5 in February.
        let calendar = Calendar::new(0b1_1111, Vec::new()).unwrap();
        let title = BudgetItem { kind: "title".into(), ..item("01", 0., 0.) };
        let mut a = costing(item("01.01", 10., 1.), 1_000.);
        a.parent = Some(title.id.clone());
        let b = costing(item("02", 3., 1.), 300.);
        let items = vec![title, a, b];
        let plan = schedule(&items, &FxHashMap::default(), &calendar, d("2026-01-26"));
        let valued = valorize(&items, &plan, Period::Month, 1.);
        assert_eq!(valued.periods, [Span { start: d("2026-01-26"), end: d("2026-01-31") }, Span { start: d("2026-02-01"), end: d("2026-02-06") }], "from the start to the end of the works");
        assert_eq!(valued.row(1), [500., 500.]);
        assert_eq!(valued.row(2), [300., 0.], "B: three days in January");
        assert_eq!(valued.row(0), [500., 500.], "the title adds up what it holds");
        assert_eq!(valued.totals, [800., 500.]);
        assert_eq!(valued.accumulated, [800., 1_300.]);
        assert_eq!(valued.total, 1_300.);
        assert!((valued.accumulated_share(1) - 100.).abs() < 1e-9);
        assert!((valued.share(0) - 800. / 13.).abs() < 1e-9);
        // With the pie: the same profile, larger.
        assert_eq!(valorize(&items, &plan, Period::Month, 1.5).totals, [1_200., 750.]);
        // By week: Monday 26 January to Friday 6 February is two weeks.
        let weekly = valorize(&items, &plan, Period::Week, 1.);
        assert_eq!(weekly.periods.len(), 2);
        assert_eq!(weekly.totals, [800., 500.]);
        // By day: each working day, Monday 26 January to Friday 6 February.
        let daily = valorize(&items, &plan, Period::Day, 1.);
        assert_eq!(daily.periods.len() as u32, plan.workdays);
        assert_eq!(daily.totals.iter().sum::<f64>(), 1_300.);
    }

    #[test]
    fn progress_compares_planned_and_done() {
        let calendar = Calendar::new(0b1_1111, Vec::new()).unwrap();
        let items = vec![costing(item("A", 4., 1.), 400.), costing(item("B", 2., 1.), 200.)];
        let mut settings: FxHashMap<RecordId, TaskSettings> = FxHashMap::default();
        settings.entry(items[1].id.clone()).or_default().links = vec![crate::cronograma::dependencias::Link { from: items[0].id.clone(), kind: Default::default(), lag: 0 }];
        settings.entry(items[0].id.clone()).or_default().progress = 50.;
        let plan = schedule(&items, &settings, &calendar, d("2026-11-23"));
        // By the end of Tuesday 24: two of A's four days.
        let progress = progress_at(&items, &plan, &settings, d("2026-11-24"));
        assert_eq!((progress.programmed, progress.earned, progress.total), (200., 200., 600.));
        assert!((progress.programmed_share() - 100. / 3.).abs() < 1e-9);
        let before = progress_at(&items, &plan, &settings, d("2026-11-01"));
        assert_eq!(before.programmed, 0.);
        let after = progress_at(&items, &plan, &settings, d("2027-01-01"));
        assert_eq!(after.programmed, 600.);
    }
}
