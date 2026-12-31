//! «Verificar» del cronograma: what must be right before it is printed (errors) and what is
//! only worth a look (advertencias), read from the plan in one pass. Errors stop printing;
//! advertencias never do. Each `Finding` is data the view words, and names the partida, the
//! input or the day to open.

use metra_comun::RecordId;

use super::modelo::ScheduleData;
use super::plazo::{matches_term, span};
use super::recursos::Resources;
use super::ruta_critica::Plan;
use super::tareas::Source;
use metra_datos::IndexedSnapshot;

/// What can be found, in the order the view lists it: errors first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Check {
    /// The project has no start date.
    NoStart,
    /// The project has no plazo.
    NoTerm,
    /// The works take other days than the project's plazo: they must be the same.
    TermMismatch,
    /// Links in a cycle (left out of the plan).
    Cycle,
    /// No partida on the ruta crítica: the works would end before their plazo.
    NoCritical,
    /// A partida without metrado or rendimiento and no days typed: its one day is a guess.
    NoYield,
    /// A day with more workers than the limit.
    OverWorkers,
    /// A day with more machines than the limit.
    OverMachines,
    /// A day with fewer workers than the least.
    UnderWorkers,
    /// A day with more of one input than its limit.
    OverInput,
    /// A day with less of one input than its least.
    UnderInput,
    /// A partida that waits for none (but the first).
    NoLinks,
}

impl Check {
    pub const ALL: [Self; 12] = [
        Self::NoStart,
        Self::NoTerm,
        Self::TermMismatch,
        Self::Cycle,
        Self::NoCritical,
        Self::NoYield,
        Self::OverWorkers,
        Self::OverMachines,
        Self::UnderWorkers,
        Self::OverInput,
        Self::UnderInput,
        Self::NoLinks,
    ];

    /// Whether it stops printing.
    pub fn blocks(self) -> bool {
        matches!(self, Self::NoStart | Self::NoTerm | Self::TermMismatch | Self::Cycle | Self::NoCritical | Self::NoYield)
    }

    /// Its key: what its texts are named after.
    pub fn key(self) -> &'static str {
        match self {
            Self::NoStart => "no_start",
            Self::NoTerm => "no_term",
            Self::TermMismatch => "term_mismatch",
            Self::Cycle => "cycle",
            Self::NoCritical => "no_critical",
            Self::NoYield => "no_yield",
            Self::OverWorkers => "over_workers",
            Self::OverMachines => "over_machines",
            Self::UnderWorkers => "under_workers",
            Self::OverInput => "over_input",
            Self::UnderInput => "under_input",
            Self::NoLinks => "no_links",
        }
    }
}

/// One thing found: what, and where to look (a partida, an input, a working day), with the
/// count found and the one expected (days of the works and plazo; workers and limit).
#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    pub check: Check,
    pub item: Option<RecordId>,
    pub input: Option<RecordId>,
    pub day: Option<u32>,
    pub found: f64,
    pub expected: f64,
}

impl Finding {
    fn new(check: Check) -> Self {
        Self { check, item: None, input: None, day: None, found: 0., expected: 0. }
    }
}

/// Everything found in the schedule, grouped by check in `Check::ALL`'s order.
pub fn verify(snapshot: &IndexedSnapshot, data: &ScheduleData, plan: &Plan, resources: &Resources) -> Vec<Finding> {
    let mut found = Vec::new();
    if data.start.is_none() {
        found.push(Finding::new(Check::NoStart));
    }
    match (data.term, data.start) {
        (None, _) => found.push(Finding::new(Check::NoTerm)),
        (Some(term), Some(start)) => {
            if !matches_term(&data.calendar, start, term, plan) {
                let days = span(plan, start);
                found.push(Finding { found: f64::from(days), expected: f64::from(term), ..Finding::new(Check::TermMismatch) });
            }
        }
        (Some(_), None) => {}
    }
    if plan.cycle.is_some() {
        found.push(Finding::new(Check::Cycle));
    }
    let mut has_partidas = false;
    let mut first_id: Option<&RecordId> = None;
    let mut no_links_ids: Vec<RecordId> = Vec::new();
    for (item, task) in snapshot.items.iter().zip(&plan.tasks) {
        let Some(task) = task.as_ref().filter(|task| !task.title) else { continue };
        has_partidas = true;
        if first_id.is_none() {
            first_id = Some(&item.id);
        } else if data.tasks.get(&item.id).map_or(0, |settings| settings.links.len()) == 0 {
            no_links_ids.push(item.id.clone());
        }
        if task.source == Source::Missing {
            found.push(Finding { item: Some(item.id.clone()), ..Finding::new(Check::NoYield) });
        }
    }
    if has_partidas && plan.critical_count == 0 {
        found.push(Finding::new(Check::NoCritical));
    }
    let days = |check: Check, daily: &[f64], limit: Option<f64>, over: bool, input: Option<&RecordId>, found: &mut Vec<Finding>| {
        let Some(limit) = limit else { return };
        let picked: Vec<u32> = if over { Resources::over(daily, limit).collect() } else { Resources::under(daily, limit).collect() };
        found.extend(picked.into_iter().map(|day| Finding { input: input.cloned(), day: Some(day), found: daily[day as usize], expected: limit, ..Finding::new(check) }));
    };
    days(Check::OverWorkers, &resources.workers, data.limits.workers, true, None, &mut found);
    days(Check::OverMachines, &resources.machines, data.limits.machines, true, None, &mut found);
    days(Check::UnderWorkers, &resources.workers, data.limits.least, false, None, &mut found);
    if !data.resource_limits.is_empty() {
        let res_index: rustc_hash::FxHashMap<&RecordId, usize> = resources.resources.iter().enumerate().map(|(i, r)| (&r.input, i)).collect();
        for over in [true, false] {
            let check = if over { Check::OverInput } else { Check::UnderInput };
            for limit in &data.resource_limits {
                let Some(&at) = res_index.get(&limit.input) else { continue };
                days(check, resources.row(at), if over { limit.most } else { limit.least }, over, Some(&limit.input), &mut found);
            }
        }
    }
    for id in no_links_ids {
        found.push(Finding { item: Some(id), ..Finding::new(Check::NoLinks) });
    }
    found
}

/// The fingerprint of everything the schedule prints: the budget it lays out and what the
/// schedule stores (see `comun::verificado`).
pub fn fingerprint(snapshot: &IndexedSnapshot, data: &ScheduleData) -> String {
    let mut tasks: Vec<_> = data.tasks.iter().collect();
    tasks.sort_by(|a, b| a.0.cmp(b.0));
    let sheet = &snapshot.sheet;
    metra_comun::verificado::fingerprint(&[&sheet.items, &sheet.inputs, &sheet.acus, &data.start, &data.term, &data.calendar, &data.limits, &data.resource_limits, &tasks])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendario::{Calendar, Date};
    use crate::recursos::resources;
    use crate::ruta_critica::schedule;
    use crate::tareas::tests::item;
    use metra_datos::{BudgetSnapshot, Sheet};
    use std::sync::Arc;

    fn snapshot(items: Vec<metra_datos::BudgetItem>) -> IndexedSnapshot {
        IndexedSnapshot::new(BudgetSnapshot {
            project: RecordId::new("projects", "p"),
            sheet: Arc::new(Sheet { items, ..Default::default() }),
            overhead: Default::default(),
            footer: Default::default(),
            footer_templates: Default::default(),
            overhead_templates: Default::default(),
            steel_bars: Default::default(),
        })
    }

    #[test]
    fn the_plazo_must_match_and_a_guessed_day_is_an_error() {
        let snapshot = snapshot(vec![item("01", 100., 25.), item("02", 0., 25.)]);
        let calendar = Calendar::new(0b111_1111, Vec::new()).unwrap();
        let start = Date::parse("2026-01-01").unwrap();
        let mut data = ScheduleData { start: Some(start), term: Some(4), calendar: calendar.clone(), ..Default::default() };
        let plan = schedule(&snapshot.items, &data.tasks, &calendar, start);
        let found = |data: &ScheduleData| verify(&snapshot, data, &plan, &resources(&snapshot, &plan, &data.tasks)).into_iter().map(|finding| finding.check).collect::<Vec<_>>();
        // 4 days of work every day of the week: the plazo fits; 02 has no metrado and waits for none.
        assert_eq!(found(&data), [Check::NoYield, Check::NoLinks]);
        data.term = Some(10);
        assert_eq!(found(&data), [Check::TermMismatch, Check::NoYield, Check::NoLinks]);
        assert!(found(&data).iter().any(|check| check.blocks()));
        assert!(!Check::NoLinks.blocks() && !Check::OverWorkers.blocks());
        data.start = None;
        data.term = None;
        assert_eq!(found(&data)[..2], [Check::NoStart, Check::NoTerm]);
    }

    #[test]
    fn the_fingerprint_follows_the_data() {
        let snapshot = snapshot(vec![item("01", 100., 25.)]);
        let data = ScheduleData::default();
        let before = fingerprint(&snapshot, &data);
        assert_eq!(before, fingerprint(&snapshot, &data));
        let changed = ScheduleData { term: Some(3), ..data };
        assert_ne!(before, fingerprint(&snapshot, &changed));
    }

    #[test]
    fn non_working_sunday_end_date_matches_term_only_when_sunday_is_off() {
        let snapshot = snapshot(vec![item("01", 60., 10.)]); // 6 working days
        let start = Date::parse("2026-01-05").unwrap(); // Monday
        // Mon-Sat (Sunday off): 7 calendar days ends on Sunday Jan 11 -> effective end Sat Jan 10 (6 workdays).
        let mon_sat = Calendar::new(crate::DEFAULT_WEEK, Vec::new()).unwrap();
        let data_off = ScheduleData { start: Some(start), term: Some(7), calendar: mon_sat.clone(), ..Default::default() };
        let plan_off = schedule(&snapshot.items, &data_off.tasks, &mon_sat, start);
        let checks_off: Vec<Check> = verify(&snapshot, &data_off, &plan_off, &resources(&snapshot, &plan_off, &data_off.tasks)).into_iter().map(|f| f.check).collect();
        assert!(!checks_off.contains(&Check::TermMismatch), "6 workdays Mon-Sat matches 7-calendar-day term ending Sunday: {checks_off:?}");

        // 7-day week (Sunday worked): 6 days ends Saturday, so 7-day term DOES mismatch!
        let all_week = Calendar::new(0b111_1111, Vec::new()).unwrap();
        let data_on = ScheduleData { start: Some(start), term: Some(7), calendar: all_week.clone(), ..Default::default() };
        let plan_on = schedule(&snapshot.items, &data_on.tasks, &all_week, start);
        let checks_on: Vec<Check> = verify(&snapshot, &data_on, &plan_on, &resources(&snapshot, &plan_on, &data_on.tasks)).into_iter().map(|f| f.check).collect();
        assert!(checks_on.contains(&Check::TermMismatch), "with Sunday worked, 6 days must mismatch 7-day term: {checks_on:?}");
    }
}
