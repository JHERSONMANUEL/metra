//! Ruta crítica (CPM): the earliest and latest start of every partida in working days, their
//! holguras and which ones cannot slip. Linear in partidas plus links (Kahn's order, one pass
//! forward, one back), so 10 000 partidas take a few milliseconds. Titles span what they hold.
//!
//! Counts are working days from the start of the works: a task occupies days `[es, ef)`, so
//! `ef = es + days`. A hito (0 days) sits at `es`. A link that would start a partida before
//! day 0 leaves it at day 0. A desfase in calendar days (`+7dc`) becomes, in each pass, the
//! working days it covers from where its predecessor sits.

use metra_comun::RecordId;
use rustc_hash::FxHashMap;

use super::calendario::{Calendar, Date, WorkDays};
use super::tareas::{Source, TaskSettings};
use metra_datos::BudgetItem;

mod caminos;
mod graph;

pub use caminos::{CandidatePath, candidate_paths};
use graph::{CpmEdge, adjacency, bound};
pub(crate) use graph::CpmGraph;

/// One partida or title as scheduled.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Task {
    pub days: u32,
    pub source: Source,
    /// Earliest start and finish, in working days (`[es, ef)`).
    pub es: u32,
    pub ef: u32,
    /// Latest start and finish.
    pub ls: u32,
    pub lf: u32,
    /// Holgura total: how far it may slip without moving the end of the works.
    pub total_float: u32,
    /// Holgura libre: how far it may slip without moving any partida after it.
    pub free_float: u32,
    /// Whether this task lies on a continuous critical path from project start to finish
    /// (`total_float == 0`, connected back to project start along driving edges).
    pub critical: bool,
    /// Whether changing this task's *duration* directly moves the end of the works
    /// (distinguishes `FC`/`FF` duration-driving tasks from `CC`/`CF` start-only critical tasks).
    pub duration_critical: bool,
    /// Its first and last working dates (a hito: both the day it sits on).
    pub start: Date,
    pub finish: Date,
    pub title: bool,
}

impl Task {
    pub fn milestone(&self) -> bool {
        !self.title && self.days == 0
    }
}

/// The works scheduled: one entry per row of the budget (`items`, same order), none for a
/// title that holds no partida.
#[derive(Clone, Debug)]
pub struct Plan {
    pub tasks: Vec<Option<Task>>,
    /// First working day of the works.
    pub start: Date,
    /// Last working day of the works.
    pub finish: Date,
    /// Working-day timeline length from day 0 to the end of the works.
    pub workdays: u32,
    /// Precomputed count of critical leaf partidas (`!title && critical`).
    pub critical_count: usize,
    /// The working days of the works, to turn a count into a date and back.
    pub days: WorkDays,
    /// The code of a partida inside a cycle of links (stored by another session, say): its
    /// links in the cycle were left out.
    pub cycle: Option<String>,
    /// For each row, `tight_from[tight_start[at]..tight_start[at + 1]]`: the partidas whose link
    /// holds it where it is (no slack between them), the ones that drive it.
    tight_start: Vec<u32>,
    tight_from: Vec<u32>,
    /// Beside `tight_from`: whether that link drives the ruta crítica (a driving link has no
    /// slack, so every one is among the tight ones; no set of pairs to build or hash).
    tight_driving: Vec<bool>,
    /// The partidas in scheduled order: what drives one comes before it.
    order: Vec<u32>,
}

impl Plan {
    /// Calendar days from start to finish, both counted.
    pub fn calendar_days(&self) -> i32 {
        self.finish.days() - self.start.days() + 1
    }

    /// Whether the link from `from` to `to` (item indices) is an active driving edge on the
    /// critical path.
    #[inline]
    pub fn is_driving(&self, from: usize, to: usize) -> bool {
        let (Some(&start), Some(&end)) = (self.tight_start.get(to), self.tight_start.get(to + 1)) else { return false };
        (start as usize..end as usize).any(|at| self.tight_driving[at] && self.tight_from[at] as usize == from)
    }
}

/// Schedules `items` (the budget's rows in code order) from `start` with `calendar` and what
/// was set for each partida. Links to rows that are not partidas any more are left out.
pub fn schedule(items: &[BudgetItem], settings: &FxHashMap<RecordId, TaskSettings>, calendar: &Calendar, start: Date) -> Plan {
    let (graph, dur_src, parent_of) = CpmGraph::build(items, settings, calendar, start);
    let n = graph.n;
    let durations: Vec<u32> = dur_src.iter().map(|&(d, _)| d).collect();
    let mut scratch = graph.scratch();
    let end = graph.solve_inplace(&durations, &mut scratch);

    // Holgura libre: the least room before any successor would move (cycle edges already
    // excluded). A link with none drives its successor.
    let mut free = vec![i64::MAX; n];
    let mut tight: Vec<(CpmEdge, bool)> = Vec::new();
    for (idx, edge) in graph.edges.iter().enumerate() {
        let from = edge.from as usize;
        let to = edge.to as usize;
        let slack = scratch.es[to] - bound(edge.kind, scratch.lag[idx], scratch.es[from], i64::from(durations[from]), i64::from(durations[to]));
        if slack < free[from] {
            free[from] = slack;
        }
        if slack == 0 {
            tight.push((*edge, scratch.driving_edges[idx]));
        }
    }
    let (tight_start, tight_at) = adjacency(n, &tight, |(edge, _)| edge.to as usize);
    let (tight_from, tight_driving) = tight_at.into_iter().map(|at| (tight[at as usize].0.from, tight[at as usize].1)).unzip();

    let first = graph.order.iter().map(|&u| scratch.es[u as usize] as u32).min().unwrap_or(0);
    // Keep plan.finish aligned with plan.workdays (end) even when a 0-day trailing milestone sits
    // at es == end, while keeping plan.start <= plan.finish for a lone shifted milestone.
    let last_day = (end - 1).max(i64::from(first)).max(0) as u32;
    let mut days = calendar.work_days(start, (last_day as usize + 1).max(64));
    days.date(last_day);

    let mut tasks: Vec<Option<Task>> = vec![None; n];
    let mut critical_count = 0_usize;
    for &u_u32 in &graph.order {
        let at = u_u32 as usize;
        let total = scratch.lf[at] - scratch.ef[at];
        let free_float = free[at].min(end - scratch.ef[at]).max(0);
        let (start_day, finish_day) = (scratch.es[at] as u32, (scratch.ef[at] - 1).max(scratch.es[at]) as u32);
        let critical = total <= 0 && scratch.reaches_start[at] && (scratch.crit_start[at] || scratch.crit_finish[at]);
        if critical {
            critical_count += 1;
        }
        tasks[at] = Some(Task {
            days: durations[at],
            source: dur_src[at].1,
            es: scratch.es[at] as u32,
            ef: scratch.ef[at] as u32,
            ls: (scratch.lf[at] - i64::from(durations[at])) as u32,
            lf: scratch.lf[at] as u32,
            total_float: total.max(0) as u32,
            free_float: free_float as u32,
            critical,
            duration_critical: scratch.duration_critical[at],
            start: days.date(start_day),
            finish: days.date(finish_day),
            title: false,
        });
    }
    roll_up_titles(n, &parent_of, &mut tasks);
    Plan {
        start: days.date(first),
        finish: days.date(last_day),
        workdays: end.max(0) as u32,
        critical_count,
        tasks,
        days,
        cycle: graph.cycle,
        tight_start,
        tight_from,
        tight_driving,
        order: graph.order,
    }
}

/// Each title spans the partidas below it: earliest start, latest finish, critical if any
/// one is; the latest start and holgura are the least of theirs. Rows come in code order, so
/// walking them backwards reaches every child before its title.
fn roll_up_titles(n: usize, parent_of: &[u32], tasks: &mut [Option<Task>]) {
    for at in (0..n).rev() {
        let parent = parent_of[at];
        if parent == u32::MAX {
            continue;
        }
        let parent = parent as usize;
        let Some(child) = tasks[at] else { continue };
        let merged = match tasks[parent].take() {
            None => Task { title: true, ..child },
            Some(mut title) => {
                if child.es < title.es {
                    (title.es, title.start) = (child.es, child.start);
                }
                if child.ef > title.ef {
                    (title.ef, title.finish) = (child.ef, child.finish);
                }
                title.ls = title.ls.min(child.ls);
                title.lf = title.lf.max(child.lf);
                title.total_float = title.total_float.min(child.total_float);
                title.free_float = title.free_float.min(child.free_float);
                title.critical |= child.critical;
                title.duration_critical |= child.duration_critical;
                title
            }
        };
        let days = merged.ef - merged.es;
        tasks[parent] = Some(Task { days, source: Source::Typed, ..merged });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dependencias::LinkKind;
    use crate::dependencias::Link;
    use crate::tareas::tests::item;

    fn d(text: &str) -> Date {
        Date::parse(text).unwrap()
    }

    fn title(code: &str) -> BudgetItem {
        BudgetItem { kind: "title".into(), ..item(code, 0., 0.) }
    }

    fn under(mut row: BudgetItem, parent: &str) -> BudgetItem {
        row.parent = Some(RecordId::new("project_item", parent));
        row
    }

    fn link(from: &str, kind: LinkKind, lag: i32) -> Link {
        Link { from: RecordId::new("project_item", from), kind, lag, calendar: false }
    }

    fn set(rows: &mut FxHashMap<RecordId, TaskSettings>, code: &str, links: Vec<Link>) {
        rows.entry(RecordId::new("project_item", code)).or_default().links = links;
    }

    /// Monday to Friday from Monday 2026-11-23, no holidays.
    fn week() -> Calendar {
        Calendar::new(0b1_1111, Vec::new()).unwrap()
    }

    #[test]
    fn the_critical_path_and_holguras_follow_the_links() {
        // A (4 d) → B (2 d) → D (1 d); A → C (1 d) → D. C may slip 1 day.
        let items = vec![item("A", 4., 1.), item("B", 2., 1.), item("C", 1., 1.), item("D", 1., 1.)];
        let mut links = FxHashMap::default();
        set(&mut links, "B", vec![link("A", LinkKind::FinishStart, 0)]);
        set(&mut links, "C", vec![link("A", LinkKind::FinishStart, 0)]);
        set(&mut links, "D", vec![link("B", LinkKind::FinishStart, 0), link("C", LinkKind::FinishStart, 0)]);
        let plan = schedule(&items, &links, &week(), d("2026-11-23"));
        let task = |at: usize| plan.tasks[at].unwrap();
        assert_eq!((task(0).es, task(0).ef), (0, 4));
        assert_eq!((task(1).es, task(1).ef), (4, 6));
        assert_eq!((task(3).es, task(3).ef), (6, 7));
        assert_eq!(plan.workdays, 7);
        assert!(task(0).critical && task(1).critical && task(3).critical);
        assert!(!task(2).critical);
        assert_eq!((task(2).total_float, task(2).free_float), (1, 1));
        // Dates skip the weekend: A Mon 23 – Thu 26, B Fri 27 – Mon 30, D Tue 1.
        assert_eq!((task(0).start, task(0).finish), (d("2026-11-23"), d("2026-11-26")));
        assert_eq!((task(1).start, task(1).finish), (d("2026-11-27"), d("2026-11-30")));
        assert_eq!((plan.start, plan.finish), (d("2026-11-23"), d("2026-12-01")));
        assert_eq!(plan.calendar_days(), 9);
        assert!(plan.cycle.is_none());
    }

    #[test]
    fn every_kind_of_link_and_desfase() {
        let items = vec![item("A", 5., 1.), item("B", 3., 1.), item("C", 2., 1.), item("D", 2., 1.), item("E", 2., 1.)];
        let mut links = FxHashMap::default();
        set(&mut links, "B", vec![link("A", LinkKind::StartStart, 2)]);
        set(&mut links, "C", vec![link("A", LinkKind::FinishFinish, 0)]);
        set(&mut links, "D", vec![link("A", LinkKind::StartFinish, 3)]);
        set(&mut links, "E", vec![link("A", LinkKind::FinishStart, -2)]);
        let plan = schedule(&items, &links, &week(), d("2026-11-23"));
        let es = |at: usize| plan.tasks[at].as_ref().unwrap().es;
        assert_eq!(es(1), 2, "CC+2");
        assert_eq!(es(2), 3, "FF: ends with A at 5");
        assert_eq!(es(3), 1, "CF+3: ends at 3");
        assert_eq!(es(4), 3, "FC-2 overlaps");
        // A link that would start before day 0 leaves it at 0.
        set(&mut links, "B", vec![link("A", LinkKind::StartStart, -4)]);
        let plan = schedule(&items, &links, &week(), d("2026-11-23"));
        assert_eq!(plan.tasks[1].as_ref().unwrap().es, 0);
    }

    #[test]
    fn titles_span_their_partidas_and_hitos_take_no_days() {
        let items = vec![title("01"), under(item("01.01", 3., 1.), "01"), under(item("01.02", 2., 1.), "01"), title("02"), item("03", 0., 0.)];
        let mut rows = FxHashMap::default();
        set(&mut rows, "01.02", vec![link("01.01", LinkKind::FinishStart, 0)]);
        rows.entry(RecordId::new("project_item", "03")).or_default().days = Some(0);
        set(&mut rows, "03", vec![link("01.02", LinkKind::FinishStart, 0)]);
        let plan = schedule(&items, &rows, &week(), d("2026-11-23"));
        let title = plan.tasks[0].as_ref().unwrap();
        assert!(title.title && title.critical);
        assert_eq!((title.es, title.ef, title.days), (0, 5, 5));
        assert_eq!((title.start, title.finish), (d("2026-11-23"), d("2026-11-27")));
        assert!(plan.tasks[3].is_none(), "an empty title is not scheduled");
        let hito = plan.tasks[4].as_ref().unwrap();
        assert!(hito.milestone());
        assert_eq!((hito.es, hito.ef), (5, 5));
        assert_eq!(plan.workdays, 5);
        assert_eq!(plan.finish, d("2026-11-27"), "a trailing 0-day hito does not add an extra day to plan.finish");
    }

    #[test]
    fn a_floor_date_pushes_a_partida_and_a_cycle_does_not_hang() {
        let items = vec![item("A", 2., 1.), item("B", 2., 1.), item("C", 1., 1.)];
        let mut rows: FxHashMap<RecordId, crate::tareas::TaskSettings> = FxHashMap::default();
        // B no earlier than Wednesday 25 (day 2), A → C.
        rows.entry(RecordId::new("project_item", "B")).or_default().start = Some(d("2026-11-25"));
        set(&mut rows, "C", vec![link("A", LinkKind::FinishStart, 0)]);
        let plan = schedule(&items, &rows, &week(), d("2026-11-23"));
        assert_eq!(plan.tasks[1].as_ref().unwrap().es, 2);
        assert_eq!(plan.tasks[1].as_ref().unwrap().total_float, 0, "it ends the works");
        assert!(!plan.tasks[1].as_ref().unwrap().critical, "an isolated floor-pinned task has no chain from project start");
        assert_eq!(plan.critical_count, 0);
        assert_eq!(plan.tasks[2].as_ref().unwrap().total_float, 1);

        // Once B is linked from A (which starts at day 0), the continuous chain A -> B is critical.
        set(&mut rows, "B", vec![link("A", LinkKind::FinishStart, 0)]);
        let plan_linked = schedule(&items, &rows, &week(), d("2026-11-23"));
        assert!(plan_linked.tasks[0].as_ref().unwrap().critical && plan_linked.tasks[1].as_ref().unwrap().critical);
        assert!(plan_linked.is_driving(0, 1));
        assert_eq!(plan_linked.critical_count, 2);

        rows.entry(RecordId::new("project_item", "B")).or_default().links.clear();
        set(&mut rows, "A", vec![link("C", LinkKind::FinishStart, 0)]);
        let plan = schedule(&items, &rows, &week(), d("2026-11-23"));
        assert!(plan.cycle.is_some());
        assert!(plan.tasks.iter().all(Option::is_some));
    }

    #[test]
    fn ten_thousand_partidas_in_a_chain_are_quick() {
        let items: Vec<BudgetItem> = (0..10_000).map(|at| item(&format!("{at:05}"), 1., 1.)).collect();
        let mut rows = FxHashMap::default();
        for at in 1..10_000 {
            set(&mut rows, &format!("{at:05}"), vec![link(&format!("{:05}", at - 1), LinkKind::FinishStart, 0)]);
        }
        let started = std::time::Instant::now();
        let plan = schedule(&items, &rows, &Calendar::default(), d("2026-01-05"));
        assert_eq!(plan.workdays, 10_000);
        assert_eq!(plan.critical_count, 10_000);
        assert!(plan.tasks.iter().flatten().all(|task| task.critical && task.duration_critical));
        assert!(started.elapsed().as_millis() < 1_000, "{:?}", started.elapsed());
    }

    #[test]
    fn duration_critical_and_driving_edges_distinguish_link_kinds_and_shortcuts() {
        // A (5) -> B (5) -> C (5) via FC, plus a non-tight shortcut A -> C via FC.
        let items = vec![item("A", 5., 1.), item("B", 5., 1.), item("C", 5., 1.)];
        let mut links = FxHashMap::default();
        set(&mut links, "B", vec![link("A", LinkKind::FinishStart, 0)]);
        set(&mut links, "C", vec![link("B", LinkKind::FinishStart, 0), link("A", LinkKind::FinishStart, 0)]);
        let plan = schedule(&items, &links, &week(), d("2026-11-23"));
        assert_eq!(plan.critical_count, 3);
        assert!(plan.is_driving(0, 1), "A->B is driving");
        assert!(plan.is_driving(1, 2), "B->C is driving");
        assert!(!plan.is_driving(0, 2), "shortcut A->C has 5 days of slack so it is NOT driving");

        // CC link: A (10) -CC+0-> B (50). A's start is critical, NOT A's duration!
        let items = vec![item("A", 10., 1.), item("B", 50., 1.)];
        let mut links = FxHashMap::default();
        set(&mut links, "B", vec![link("A", LinkKind::StartStart, 0)]);
        let plan = schedule(&items, &links, &week(), d("2026-11-23"));
        let a = plan.tasks[0].as_ref().unwrap();
        let b = plan.tasks[1].as_ref().unwrap();
        assert!(a.critical, "delaying A's start delays B");
        assert!(!a.duration_critical, "changing A's duration does NOT change project end");
        assert!(b.critical && b.duration_critical);
        assert!(plan.is_driving(0, 1));

        // FF link: A (50) -FF+0-> B (10). B's duration slides ES_B without moving end.
        let items = vec![item("A", 50., 1.), item("B", 10., 1.)];
        let mut links = FxHashMap::default();
        set(&mut links, "B", vec![link("A", LinkKind::FinishFinish, 0)]);
        let plan = schedule(&items, &links, &week(), d("2026-11-23"));
        let a = plan.tasks[0].as_ref().unwrap();
        let b = plan.tasks[1].as_ref().unwrap();
        assert!(a.duration_critical);
        assert!(!b.duration_critical, "B is only finish-driven by FF, not start-driven");
        assert!(plan.is_driving(0, 1));

        // CF link: A (10) -CF+50-> B (10). Neither A's nor B's duration drives end=50.
        let items = vec![item("A", 10., 1.), item("B", 10., 1.)];
        let mut links = FxHashMap::default();
        set(&mut links, "B", vec![link("A", LinkKind::StartFinish, 50)]);
        let plan = schedule(&items, &links, &week(), d("2026-11-23"));
        assert!(!plan.tasks[0].as_ref().unwrap().duration_critical);
        assert!(!plan.tasks[1].as_ref().unwrap().duration_critical);
        assert!(plan.is_driving(0, 1));
    }

    #[test]
    fn cycle_back_edges_do_not_corrupt_backward_pass_or_free_float() {
        // A (2) -> B (2) -> A (cycle), plus independent C (10) that sets end = 10.
        let items = vec![item("A", 2., 1.), item("B", 2., 1.), item("C", 10., 1.)];
        let mut links = FxHashMap::default();
        set(&mut links, "B", vec![link("A", LinkKind::FinishStart, 0)]);
        set(&mut links, "A", vec![link("B", LinkKind::FinishStart, 0)]);
        let plan = schedule(&items, &links, &week(), d("2026-11-23"));
        assert!(plan.cycle.is_some());
        let a = plan.tasks[0].as_ref().unwrap();
        let b = plan.tasks[1].as_ref().unwrap();
        // With back-edge B->A removed, A=[0,2), B=[2,4), end=10 -> both have total_float=6, B has free_float=6.
        assert_eq!((a.es, a.ef, a.total_float), (0, 2, 6));
        assert_eq!((b.es, b.ef, b.total_float, b.free_float), (2, 4, 6, 6));
    }

    #[test]
    fn shifted_milestone_keeps_start_not_after_finish() {
        let items = vec![item("M", 0., 0.)];
        let mut rows = FxHashMap::default();
        let s = TaskSettings { days: Some(0), start: Some(d("2026-11-27")), ..Default::default() }; // Friday (day 4)
        rows.insert(RecordId::new("project_item", "M"), s);
        let plan = schedule(&items, &rows, &week(), d("2026-11-23"));
        assert!(plan.start <= plan.finish);
        assert_eq!(plan.start, d("2026-11-27"));
        assert_eq!(plan.finish, d("2026-11-27"));
        assert_eq!(plan.calendar_days(), 1);
    }

    #[test]
    fn candidate_paths_find_real_dependency_chains_even_without_global_critical_path() {
        // Chain A(3) -> B(4) -> C(3) spans days 0..10.
        // Isolated D(2) pinned to start on day 12 ends at day 14 (no predecessors, not critical).
        let items = vec![item("A", 3., 1.), item("B", 4., 1.), item("C", 3., 1.), item("D", 2., 1.)];
        let mut rows = FxHashMap::default();
        set(&mut rows, "B", vec![link("A", LinkKind::FinishStart, 0)]);
        set(&mut rows, "C", vec![link("B", LinkKind::FinishStart, 0)]);
        rows.entry(RecordId::new("project_item", "D")).or_default().start = Some(d("2026-12-09")); // day 12
        let plan = schedule(&items, &rows, &week(), d("2026-11-23"));
        assert_eq!(plan.critical_count, 0, "isolated floor-pinned D is not a start-to-finish critical path");
        let found = candidate_paths(&plan, 5, 3);
        assert_eq!(found.len(), 1, "D does not start with the works");
        assert_eq!(found[0].items, vec![0, 1, 2]);
        assert_eq!((found[0].float, found[0].span_days), (4, 10));
        assert!(candidate_paths(&plan, 5, 4).is_empty(), "three partidas are fewer than four");

        // A (4) -> B (2) -> D (1) is critical; A -> C (1) has 1 day; E waits for A to start (CC+1)
        // and has 4.
        let items = vec![item("A", 4., 1.), item("B", 2., 1.), item("C", 1., 1.), item("D", 1., 1.), item("E", 2., 1.)];
        let mut rows = FxHashMap::default();
        set(&mut rows, "B", vec![link("A", LinkKind::FinishStart, 0)]);
        set(&mut rows, "C", vec![link("A", LinkKind::FinishStart, 0)]);
        set(&mut rows, "D", vec![link("B", LinkKind::FinishStart, 0), link("C", LinkKind::FinishStart, 0)]);
        set(&mut rows, "E", vec![link("A", LinkKind::StartStart, 1)]);
        let plan = schedule(&items, &rows, &week(), d("2026-11-23"));
        let found = candidate_paths(&plan, 5, 2);
        assert_eq!(found.iter().map(|path| (path.items.clone(), path.float)).collect::<Vec<_>>(), [(vec![0, 2], 1), (vec![0, 4], 4)], "the ruta crítica A-B-D is not listed");
        assert!(candidate_paths(&plan, 5, 10).is_empty(), "none has ten partidas");
        assert!(candidate_paths(&plan, 0, 2).is_empty());
    }

    #[test]
    fn a_desfase_in_calendar_days_goes_on_through_the_weekend() {
        // A (5 d) Monday 23 to Friday 27; B waits 3 calendar days after it (Saturday, Sunday,
        // Monday): it starts Tuesday 1, where FC+3 working days would start it Thursday 3.
        let items = vec![item("A", 5., 1.), item("B", 2., 1.), item("C", 2., 1.), item("D", 1., 1.)];
        let mut rows = FxHashMap::default();
        let cured = |kind, lag| Link { calendar: true, ..link("A", kind, lag) };
        set(&mut rows, "B", vec![cured(LinkKind::FinishStart, 3)]);
        // C ends 2 calendar days after A (Sunday): Monday 30, its last working day.
        set(&mut rows, "C", vec![cured(LinkKind::FinishFinish, 2)]);
        // D starts 6 calendar days after A starts: Sunday 29, so Monday 30.
        set(&mut rows, "D", vec![cured(LinkKind::StartStart, 6)]);
        let plan = schedule(&items, &rows, &week(), d("2026-11-23"));
        let task = |at: usize| plan.tasks[at].unwrap();
        assert_eq!((task(1).es, task(1).start), (6, d("2026-12-01")));
        assert_eq!((task(2).ef, task(2).finish), (6, d("2026-11-30")));
        assert_eq!((task(3).es, task(3).start), (5, d("2026-11-30")));
        assert!(task(0).critical && task(1).critical, "the curing link drives B");
        assert_eq!(task(3).total_float, 2);
        set(&mut rows, "B", vec![link("A", LinkKind::FinishStart, 3)]);
        assert_eq!(schedule(&items, &rows, &week(), d("2026-11-23")).tasks[1].unwrap().start, d("2026-12-03"));
    }
}
