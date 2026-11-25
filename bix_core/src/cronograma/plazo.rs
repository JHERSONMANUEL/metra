//! Ajustar al plazo: adjusts the partidas whose duration drives the ruta crítica
//! (`duration_critical`) — shortening them when the works run over the project's plazo or
//! extending them when they fall short — until the works match the project's plazo exactly
//! (respecting calendar days vs non-working end dates). Uses a precompiled `CpmGraph` and
//! `solve_inplace` with zero allocations per pass. Hitos, titles and non-duration-critical
//! partidas keep their days.

use crate::comun::RecordId;
use rustc_hash::FxHashMap;

use super::calendario::{Calendar, Date};
use super::ruta_critica::{CpmGraph, Plan};
use super::tareas::{MAX_DAYS, TaskSettings};
use crate::presupuesto::BudgetItem;

/// The longest term accepted: a hundred years of calendar days.
pub const MAX_TERM_DAYS: u32 = 36_500;

/// The calendar days from `start` to `end`, both included; none when `end` comes first.
pub fn term_days(start: Date, end: Date) -> Option<u32> {
    u32::try_from(end.days() - start.days() + 1).ok().filter(|days| *days > 0)
}

/// Safety cap on solver passes (in practice proportional + batch fine-tuning finishes in 1–5 passes).
const MAX_PASSES: usize = 2_000;

/// What fitting the works to a plazo gives.
#[derive(Clone, Debug, PartialEq)]
pub struct Fit {
    /// The partidas adjusted (shortened or extended), with what is set for them (their days typed).
    pub tasks: Vec<(RecordId, TaskSettings)>,
    /// Calendar days the works take, from `start` to their last day, once adjusted.
    pub days: i32,
    /// Whether they reached the project's plazo (accounting for non-working end dates).
    pub reached: bool,
}

/// Calendar days from `start` to the last day of the works, both counted: as the project's plazo
/// counts them.
pub fn span(plan: &Plan, start: Date) -> i32 {
    plan.finish.days() - start.days() + 1
}

/// For a project starting on `start` with a calendar-day plazo of `term`, returns:
/// `(effective_end, effective_calendar_days, target_workdays)`:
/// - `effective_end`: the last working day inside `[start, start + term - 1]`,
/// - `effective_calendar_days`: `effective_end - start + 1` (equals `term` if the end date is
///   worked, or the previous working day if it falls on a non-working Sunday/holiday),
/// - `target_workdays`: exact working days in `[start, start + term - 1]`.
///
/// Returns `None` if `term == 0` or `[start, start + term - 1]` contains no working day.
pub fn term_target(calendar: &Calendar, start: Date, term: u32) -> Option<(Date, i32, u32)> {
    if term == 0 {
        return None;
    }
    let term_i32 = i32::try_from(term).unwrap_or(i32::MAX / 2);
    let target_end = start.add_days(term_i32 - 1);
    let target_workdays = calendar.workdays_between(start, target_end)?;
    if target_workdays == 0 {
        return None;
    }
    let effective_end = calendar.last_workday_on_or_before(target_end);
    let effective_span = effective_end.days() - start.days() + 1;
    Some((effective_end, effective_span, target_workdays))
}

/// Whether `plan` matches the project's `term` (in calendar days from `start`), taking into
/// account that `plan.finish` can only land on a working day of `calendar`.
pub fn matches_term(calendar: &Calendar, start: Date, term: u32, plan: &Plan) -> bool {
    match term_target(calendar, start, term) {
        Some((effective_end, _, _)) => plan.finish == effective_end,
        None => span(plan, start) == i32::try_from(term).unwrap_or(i32::MAX),
    }
}

/// Shortens or extends the duration-critical partidas of `items` until the works, from `start`,
/// match `term` calendar days (or the last working day inside `term` when the target end date
/// is non-working).
pub fn fit_to_term(items: &[BudgetItem], settings: &FxHashMap<RecordId, TaskSettings>, calendar: &Calendar, start: Date, term: u32) -> Fit {
    let (graph, dur_src, _) = CpmGraph::build(items, settings, calendar, start);
    let initial_durations: Vec<u32> = dur_src.iter().map(|&(d, _)| d).collect();
    let mut durations = initial_durations.clone();
    let mut scratch = graph.scratch();
    let mut end = graph.solve_inplace(&durations, &mut scratch);

    let finish_days = |end_days: i64, scratch_es: &[i64]| -> i32 {
        let first = graph.order.iter().map(|&u| scratch_es[u as usize]).min().unwrap_or(0).max(0);
        let last_day = (end_days - 1).max(first).max(0) as u32;
        let finish = calendar.nth_workday(start, last_day);
        finish.days() - start.days() + 1
    };

    let Some((_, _, target_w)) = term_target(calendar, start, term) else {
        return Fit { tasks: Vec::new(), days: finish_days(end, &scratch.es), reached: false };
    };
    let target = i64::from(target_w);
    if end == target {
        return Fit { tasks: Vec::new(), days: finish_days(end, &scratch.es), reached: true };
    }

    let mut adjustable: Vec<usize> = Vec::with_capacity(graph.order.len());
    let mut backup: Vec<u32> = Vec::new();
    let mut passes = 0;

    // 1. Compress when over target.
    while end > target && passes < MAX_PASSES {
        passes += 1;
        adjustable.clear();
        for &u_u32 in &graph.order {
            let u = u_u32 as usize;
            if scratch.duration_critical[u] && durations[u] > 1 {
                adjustable.push(u);
            }
        }
        if adjustable.is_empty() {
            break;
        }
        // Stage 1: proportional shrink with ceil (never overshoots a non-negative-lag chain).
        let ratio = (target as f64) / (end as f64);
        let mut changed = false;
        backup.clear();
        backup.extend_from_slice(&durations);
        for &u in &adjustable {
            let d = durations[u];
            let next = ((f64::from(d) * ratio).ceil() as u32).clamp(1, d);
            if next < d {
                durations[u] = next;
                changed = true;
            }
        }
        if changed {
            let next_end = graph.solve_inplace(&durations, &mut scratch);
            if next_end < target {
                // Negative lags caused an overshoot; revert and fall through to Stage 2.
                durations.copy_from_slice(&backup);
                end = graph.solve_inplace(&durations, &mut scratch);
                changed = false;
            } else {
                end = next_end;
            }
        }
        if !changed {
            // Stage 2: exact batch fine-tuning. Decrementing m <= excess tasks by 1
            // can reduce `end` by at most `m`, so it can never overshoot `target`.
            let excess = (end - target) as usize;
            let m = excess.min(adjustable.len());
            adjustable.sort_unstable_by(|&a, &b| durations[b].cmp(&durations[a]).then_with(|| a.cmp(&b)));
            for &u in &adjustable[..m] {
                durations[u] -= 1;
            }
            end = graph.solve_inplace(&durations, &mut scratch);
        }
    }

    // 2. Extend when under target (or if negative lags caused a slight undershoot above).
    while end < target && passes < MAX_PASSES {
        passes += 1;
        adjustable.clear();
        for &u_u32 in &graph.order {
            let u = u_u32 as usize;
            if scratch.duration_critical[u] && durations[u] < MAX_DAYS {
                adjustable.push(u);
            }
        }
        if adjustable.is_empty() {
            break;
        }
        // Stage 1: proportional extension with floor (never overshoots a duration chain).
        let mut changed = false;
        if end > 0 {
            let ratio = (target as f64) / (end as f64);
            backup.clear();
            backup.extend_from_slice(&durations);
            for &u in &adjustable {
                let d = durations[u];
                let next = ((f64::from(d) * ratio).floor() as u32).clamp(d, MAX_DAYS);
                if next > d {
                    durations[u] = next;
                    changed = true;
                }
            }
            if changed {
                let next_end = graph.solve_inplace(&durations, &mut scratch);
                if next_end > target {
                    // Negative lags caused an overshoot; revert and fall through to Stage 2.
                    durations.copy_from_slice(&backup);
                    end = graph.solve_inplace(&durations, &mut scratch);
                    changed = false;
                } else {
                    end = next_end;
                }
            }
        }
        if !changed {
            // Stage 2: exact batch fine-tuning. Incrementing m <= deficit tasks by 1
            // can increase `end` by at most `m`, so it can never overshoot `target`.
            let deficit = (target - end) as usize;
            let m = deficit.min(adjustable.len());
            adjustable.sort_unstable_by(|&a, &b| durations[b].cmp(&durations[a]).then_with(|| a.cmp(&b)));
            for &u in &adjustable[..m] {
                durations[u] += 1;
            }
            end = graph.solve_inplace(&durations, &mut scratch);
        }
    }

    // Build changed tasks in budget order, preserving all other settings (links, crews, start, progress).
    let mut tasks = Vec::new();
    for (at, item) in items.iter().enumerate() {
        if durations[at] != initial_durations[at] {
            let mut next = settings.get(&item.id).cloned().unwrap_or_default();
            next.days = Some(durations[at]);
            tasks.push((item.id.clone(), next));
        }
    }
    Fit { tasks, days: finish_days(end, &scratch.es), reached: end == target }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cronograma::calendario::{DEFAULT_WEEK, peru_holidays};
    use crate::cronograma::dependencias::{Link, LinkKind};
    use crate::cronograma::ruta_critica::schedule;
    use crate::cronograma::tareas::tests::item;

    fn d(text: &str) -> Date {
        Date::parse(text).unwrap()
    }

    fn apply(settings: &FxHashMap<RecordId, TaskSettings>, fit: &Fit) -> FxHashMap<RecordId, TaskSettings> {
        let mut next = settings.clone();
        for (id, task) in &fit.tasks {
            next.insert(id.clone(), task.clone());
        }
        next
    }

    #[test]
    fn only_the_ruta_critica_shrinks_until_the_works_fit() {
        // Every day works. A (20 days) then B (20 days) after it; C (5 days) beside them.
        let (a, b, c) = (item("01", 200., 10.), item("02", 200., 10.), item("03", 50., 10.));
        let mut settings = FxHashMap::default();
        settings.insert(b.id.clone(), TaskSettings { links: vec![Link { from: a.id.clone(), kind: LinkKind::FinishStart, lag: 0 }], ..Default::default() });
        let calendar = Calendar::new(0b111_1111, Vec::new()).unwrap();
        let items = [a.clone(), b.clone(), c];
        assert_eq!(span(&schedule(&items, &settings, &calendar, d("2026-01-01")), d("2026-01-01")), 40);
        let fit = fit_to_term(&items, &settings, &calendar, d("2026-01-01"), 30);
        assert!(fit.reached && fit.days == 30, "{fit:?}");
        assert_eq!(fit.tasks.iter().map(|(id, _)| id).collect::<Vec<_>>(), [&a.id, &b.id], "C was not critical");
        assert!(fit.tasks[1].1.links.len() == 1, "its predecesora is kept");
        let fit = fit_to_term(&items, &settings, &calendar, d("2026-01-01"), 40);
        assert!(fit.reached && fit.tasks.is_empty(), "already in the plazo");
        let fit = fit_to_term(&items, &settings, &calendar, d("2026-01-01"), 1);
        assert!(!fit.reached && fit.days == 2, "a day each at the least: {fit:?}");
    }

    #[test]
    fn compresses_500_days_to_exact_120_days_without_overshoot() {
        // 25 sequential partidas of 20 days each = 500 working days, Mon-Sat + Peru holidays.
        let items: Vec<BudgetItem> = (0..25).map(|i| item(&format!("{:02}", i + 1), 200., 10.)).collect();
        let mut settings = FxHashMap::default();
        for i in 1..25 {
            settings.insert(items[i].id.clone(), TaskSettings { links: vec![Link { from: items[i - 1].id.clone(), kind: LinkKind::FinishStart, lag: 0 }], ..Default::default() });
        }
        let calendar = Calendar::new(DEFAULT_WEEK, peru_holidays(2026)).unwrap();
        let start = d("2026-01-05"); // Monday
        let fit = fit_to_term(&items, &settings, &calendar, start, 120);
        assert!(fit.reached, "should reach 120-day term: {fit:?}");
        let updated = apply(&settings, &fit);
        let plan = schedule(&items, &updated, &calendar, start);
        assert!(matches_term(&calendar, start, 120, &plan), "plan finish {} must match 120-day term", plan.finish);
        assert!(fit.days <= 120);
    }

    #[test]
    fn extends_short_schedule_to_exact_project_term() {
        // A (10) -> B (10) = 20 days, C (5) off critical path. Target = 45 days.
        let (a, b, c) = (item("01", 100., 10.), item("02", 100., 10.), item("03", 50., 10.));
        let mut settings = FxHashMap::default();
        settings.insert(b.id.clone(), TaskSettings { links: vec![Link { from: a.id.clone(), kind: LinkKind::FinishStart, lag: 0 }], ..Default::default() });
        let calendar = Calendar::new(0b111_1111, Vec::new()).unwrap();
        let items = [a.clone(), b.clone(), c];
        let start = d("2026-01-01");
        let fit = fit_to_term(&items, &settings, &calendar, start, 45);
        assert!(fit.reached && fit.days == 45, "{fit:?}");
        assert_eq!(fit.tasks.iter().map(|(id, _)| id).collect::<Vec<_>>(), [&a.id, &b.id], "only critical path extended");
        let plan = schedule(&items, &apply(&settings, &fit), &calendar, start);
        assert_eq!(span(&plan, start), 45);
    }

    #[test]
    fn respects_non_working_sunday_and_holidays_end_date_rule() {
        let a = item("01", 100., 10.); // 10 working days
        let items = [a];
        let settings = FxHashMap::default();
        let start = d("2026-01-05"); // Monday

        // Default Mon-Sat calendar: 7 calendar days ends on Sunday Jan 11 (off) -> effective 6 days (Sat Jan 10).
        let mon_sat = Calendar::new(DEFAULT_WEEK, Vec::new()).unwrap();
        let fit = fit_to_term(&items, &settings, &mon_sat, start, 7);
        assert!(fit.reached, "{fit:?}");
        assert_eq!(fit.days, 6, "Sunday is off so schedule ends Saturday (6 calendar days)");
        let plan = schedule(&items, &apply(&settings, &fit), &mon_sat, start);
        assert_eq!(plan.finish, d("2026-01-10"));
        assert!(matches_term(&mon_sat, start, 7, &plan));

        // 7-day calendar (Sunday worked): 7 calendar days ends on Sunday Jan 11 -> 7 days exact.
        let all_week = Calendar::new(0b111_1111, Vec::new()).unwrap();
        let fit = fit_to_term(&items, &settings, &all_week, start, 7);
        assert!(fit.reached && fit.days == 7, "{fit:?}");
        let plan = schedule(&items, &apply(&settings, &fit), &all_week, start);
        assert_eq!(plan.finish, d("2026-01-11"));
        assert!(matches_term(&all_week, start, 7, &plan));
    }

    #[test]
    fn cc_and_cf_links_do_not_adjust_non_duration_critical_tasks() {
        // A (10) -CC+0-> B (50). Only B's duration affects project end.
        let (a, b) = (item("01", 100., 10.), item("02", 500., 10.));
        let mut settings = FxHashMap::default();
        settings.insert(b.id.clone(), TaskSettings { links: vec![Link { from: a.id.clone(), kind: LinkKind::StartStart, lag: 0 }], ..Default::default() });
        let calendar = Calendar::new(0b111_1111, Vec::new()).unwrap();
        let items = [a.clone(), b.clone()];
        let start = d("2026-01-01");

        // Shorten 50 -> 30: A must remain untouched!
        let fit = fit_to_term(&items, &settings, &calendar, start, 30);
        assert!(fit.reached && fit.days == 30, "{fit:?}");
        assert_eq!(fit.tasks.len(), 1);
        assert_eq!(fit.tasks[0].0, b.id, "only B should be shortened, not A");

        // Extend 50 -> 70: A must remain untouched!
        let fit = fit_to_term(&items, &settings, &calendar, start, 70);
        assert!(fit.reached && fit.days == 70, "{fit:?}");
        assert_eq!(fit.tasks.len(), 1);
        assert_eq!(fit.tasks[0].0, b.id, "only B should be extended, not A");
    }

    #[test]
    fn handles_parallel_critical_paths_cycles_and_large_scale() {
        // Two parallel chains of 10+10 = 20 days -> compress to 13 exact.
        let (a1, a2, b1, b2) = (item("01", 100., 10.), item("02", 100., 10.), item("03", 100., 10.), item("04", 100., 10.));
        let mut settings = FxHashMap::default();
        settings.insert(a2.id.clone(), TaskSettings { links: vec![Link { from: a1.id.clone(), kind: LinkKind::FinishStart, lag: 0 }], ..Default::default() });
        settings.insert(b2.id.clone(), TaskSettings { links: vec![Link { from: b1.id.clone(), kind: LinkKind::FinishStart, lag: 0 }], ..Default::default() });
        let calendar = Calendar::new(0b111_1111, Vec::new()).unwrap();
        let fit = fit_to_term(&[a1, a2, b1, b2], &settings, &calendar, d("2026-01-01"), 13);
        assert!(fit.reached && fit.days == 13, "{fit:?}");

        // Scale: 1,000 sequential tasks of 2 days (2,000 days) -> compress to 1,234 days quickly.
        let items: Vec<BudgetItem> = (0..1_000).map(|i| item(&format!("{i:04}"), 20., 10.)).collect();
        let mut big_settings = FxHashMap::default();
        for i in 1..1_000 {
            big_settings.insert(items[i].id.clone(), TaskSettings { links: vec![Link { from: items[i - 1].id.clone(), kind: LinkKind::FinishStart, lag: 0 }], ..Default::default() });
        }
        let t0 = std::time::Instant::now();
        let fit = fit_to_term(&items, &big_settings, &calendar, d("2026-01-01"), 1_234);
        assert!(fit.reached && fit.days == 1_234, "{fit:?}");
        assert!(t0.elapsed().as_millis() < 500, "scale fit too slow: {:?}", t0.elapsed());

        // Cycle in input does not hang and still compresses cleanly.
        let (x, y) = (item("01", 200., 10.), item("02", 200., 10.));
        let mut cyc = FxHashMap::default();
        cyc.insert(x.id.clone(), TaskSettings { links: vec![Link { from: y.id.clone(), kind: LinkKind::FinishStart, lag: 0 }], ..Default::default() });
        cyc.insert(y.id.clone(), TaskSettings { links: vec![Link { from: x.id.clone(), kind: LinkKind::FinishStart, lag: 0 }], ..Default::default() });
        let fit = fit_to_term(&[x, y], &cyc, &calendar, d("2026-01-01"), 20);
        assert!(fit.reached && fit.days == 20, "{fit:?}");

        // Holiday falling on target end date: Mon Jan 5 + 5 calendar days = Fri Jan 9 (holiday) -> Thu Jan 8 (4 days).
        let holiday_cal = Calendar::new(DEFAULT_WEEK, vec![d("2026-01-09")]).unwrap();
        let single = [item("01", 100., 10.)];
        let fit = fit_to_term(&single, &FxHashMap::default(), &holiday_cal, d("2026-01-05"), 5);
        assert!(fit.reached && fit.days == 4, "Friday holiday -> ends Thursday (4 calendar days): {fit:?}");

        // Negative lag compression: A (20) -FC-10-> B (20) = 30 days -> 25 exact without overshooting.
        let (n1, n2) = (item("01", 200., 10.), item("02", 200., 10.));
        let mut neg = FxHashMap::default();
        neg.insert(n2.id.clone(), TaskSettings { links: vec![Link { from: n1.id.clone(), kind: LinkKind::FinishStart, lag: -10 }], ..Default::default() });
        let fit = fit_to_term(&[n1.clone(), n2.clone()], &neg, &calendar, d("2026-01-01"), 25);
        assert!(fit.reached && fit.days == 25, "negative lag compression should hit 25 exact: {fit:?}");
        let neg_plan = schedule(&[n1, n2], &apply(&neg, &fit), &calendar, d("2026-01-01"));
        assert!(matches_term(&calendar, d("2026-01-01"), 25, &neg_plan));

        // Trailing 0-day milestone stays consistent between fit_to_term and matches_term.
        let (work, milestone) = (item("01", 200., 10.), item("02", 0., 0.));
        let mut ms = FxHashMap::default();
        ms.insert(milestone.id.clone(), TaskSettings { days: Some(0), links: vec![Link { from: work.id.clone(), kind: LinkKind::FinishStart, lag: 0 }], ..Default::default() });
        let fit = fit_to_term(&[work.clone(), milestone.clone()], &ms, &calendar, d("2026-01-01"), 10);
        assert!(fit.reached && fit.days == 10, "trailing milestone must match 10-day term: {fit:?}");
        let ms_plan = schedule(&[work, milestone], &apply(&ms, &fit), &calendar, d("2026-01-01"));
        assert!(matches_term(&calendar, d("2026-01-01"), 10, &ms_plan));
    }
}
