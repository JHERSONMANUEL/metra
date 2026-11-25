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
use super::dependencias::LinkKind;
use super::tareas::{Source, TaskSettings, duration};
use metra_presupuesto::BudgetItem;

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

/// A possible ruta crítica: a chain of partidas from the start of the works, each held where it
/// is by the one before (no slack between them), so a change in one moves the ones after it,
/// that does not end the works with no holgura (the ruta crítica itself is `Task::critical`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CandidatePath {
    /// Item indices in execution order, the first one starting with the works.
    pub items: Vec<usize>,
    /// Holgura of the chain: how far its last partida may slip before it moves the end of the
    /// works (0: it sets it).
    pub float: u32,
    /// Working days from the first partida's start to the last one's finish.
    pub span_days: u32,
}

/// Up to `max` possible rutas críticas of at least `least` partidas, the least holgura first (the
/// ruta crítica itself is left out: it has its own check). Each is the
/// longest chain of drivers from the start to a partida that drives no other, read off `plan`
/// without scheduling again: linear in partidas plus links, and a sort of the ends.
pub fn candidate_paths(plan: &Plan, max: usize, least: usize) -> Vec<CandidatePath> {
    let n = plan.tasks.len();
    if max == 0 || plan.tight_start.len() != n + 1 {
        return Vec::new();
    }
    let leaf = |at: usize| plan.tasks[at].filter(|task| !task.title);
    let drivers = |at: usize| &plan.tight_from[plan.tight_start[at] as usize..plan.tight_start[at + 1] as usize];
    let Some(first) = plan.order.iter().filter_map(|&at| leaf(at as usize)).map(|task| task.es).min() else { return Vec::new() };
    // In scheduled order (drivers before what they drive): the longest chain from the start that
    // reaches each partida (0: none does), and the partida before it in that chain.
    let mut length = vec![0_u32; n];
    let mut previous = vec![u32::MAX; n];
    let mut drives = vec![false; n];
    for &at in &plan.order {
        let at = at as usize;
        let Some(task) = leaf(at) else { continue };
        if task.es == first {
            length[at] = 1;
        }
        for &from in drivers(at) {
            let from_at = from as usize;
            if length[from_at] == 0 {
                continue;
            }
            drives[from_at] = true;
            let float = |row: u32| leaf(row as usize).map_or(u32::MAX, |task| task.total_float);
            let better = (length[from_at] + 1, std::cmp::Reverse(float(from))) > (length[at], std::cmp::Reverse(if previous[at] == u32::MAX { u32::MAX } else { float(previous[at]) }));
            if better {
                length[at] = length[from_at] + 1;
                previous[at] = from;
            }
        }
    }
    let mut ends: Vec<(u32, std::cmp::Reverse<u32>, usize)> = Vec::new();
    for at in (0..n).filter(|&at| length[at] > 0 && !drives[at]) {
        let Some(task) = leaf(at) else { continue };
        let mut chain_critical = task.total_float == 0 && task.ef == plan.workdays;
        let mut row = at;
        while chain_critical {
            chain_critical = leaf(row).is_some_and(|task| task.critical);
            match previous[row] {
                u32::MAX => break,
                before => row = before as usize,
            }
        }
        if !chain_critical && length[at] as usize >= least.max(2) {
            ends.push((task.total_float, std::cmp::Reverse(length[at]), at));
        }
    }
    ends.sort_unstable();
    ends.truncate(max);
    ends.into_iter()
        .filter_map(|(float, _, end)| {
            let mut items = vec![end];
            while let Some(&before) = items.last().map(|&row| &previous[row]).filter(|before| **before != u32::MAX) {
                items.push(before as usize);
            }
            items.reverse();
            let (first, last) = (leaf(items[0])?, leaf(end)?);
            Some(CandidatePath { span_days: last.ef.saturating_sub(first.es), float, items })
        })
        .collect()
}

/// A compact directed link between two positions of `items` in the acyclic CPM graph.
#[derive(Clone, Copy, Debug)]
pub(super) struct CpmEdge {
    pub(super) from: u32,
    pub(super) to: u32,
    pub(super) lag: i32,
    pub(super) kind: LinkKind,
    /// `lag` counts calendar days.
    pub(super) calendar: bool,
}

/// Precompiled acyclic CPM graph in CSR layout: built once and solved repeatedly in-place
/// with zero allocations per pass.
pub(super) struct CpmGraph {
    pub(super) n: usize,
    pub(super) order: Vec<u32>,
    pub(super) edges: Vec<CpmEdge>,
    out_start: Vec<u32>,
    out_edges: Vec<u32>,
    in_start: Vec<u32>,
    in_edges: Vec<u32>,
    floor: Vec<i64>,
    /// The calendar and the first working day, kept only when a link counts calendar days.
    dates: Option<(Calendar, Date)>,
    pub(super) cycle: Option<String>,
}

/// Reusable scratch buffers for `CpmGraph::solve_inplace` (zero allocations per pass).
pub(super) struct CpmScratch {
    pub(super) es: Vec<i64>,
    pub(super) ef: Vec<i64>,
    pub(super) lf: Vec<i64>,
    crit_start: Vec<bool>,
    crit_finish: Vec<bool>,
    reaches_start: Vec<bool>,
    has_start_driver: Vec<bool>,
    pub(super) duration_critical: Vec<bool>,
    pub(super) driving_edges: Vec<bool>,
    /// Each link's desfase in working days (a calendar one, as the forward pass left it).
    lag: Vec<i64>,
}

impl CpmGraph {
    /// Compiles `items` and their `settings` into a cycle-free CSR graph with topological order.
    pub(super) fn build(items: &[BudgetItem], settings: &FxHashMap<RecordId, TaskSettings>, calendar: &Calendar, start: Date) -> (Self, Vec<(u32, Source)>, Vec<u32>) {
        let n = items.len();
        let mut position: FxHashMap<&RecordId, usize> = FxHashMap::with_capacity_and_hasher(n, Default::default());
        let mut is_leaf = Vec::with_capacity(n);
        let mut durations = Vec::with_capacity(n);
        let mut parent_of = vec![u32::MAX; n];
        for (at, item) in items.iter().enumerate() {
            position.insert(&item.id, at);
            let leaf = !item.is_title();
            is_leaf.push(leaf);
            durations.push(if leaf { duration(item, settings.get(&item.id)) } else { (0, Source::Typed) });
        }
        for (at, item) in items.iter().enumerate() {
            if let Some(parent) = item.parent.as_ref().and_then(|p| position.get(p).copied()) {
                parent_of[at] = parent as u32;
            }
        }
        let mut edges: Vec<CpmEdge> = Vec::new();
        for (to, item) in items.iter().enumerate() {
            if !is_leaf[to] {
                continue;
            }
            let Some(task) = settings.get(&item.id) else { continue };
            for link in &task.links {
                if let Some(&from) = position.get(&link.from)
                    && from != to
                    && is_leaf[from]
                {
                    edges.push(CpmEdge { from: from as u32, to: to as u32, lag: link.lag, kind: link.kind, calendar: link.calendar });
                }
            }
        }
        let (mut out_start, mut out_edges) = adjacency(n, &edges, |edge| edge.from as usize);
        let (mut in_start, mut in_edges) = adjacency(n, &edges, |edge| edge.to as usize);

        // Kahn's topological order over leaf partidas.
        let mut pending: Vec<u32> = (0..n).map(|at| in_start[at + 1] - in_start[at]).collect();
        let mut order: Vec<u32> = Vec::with_capacity(n);
        for at in 0..n {
            if is_leaf[at] && pending[at] == 0 {
                order.push(at as u32);
            }
        }
        let mut head = 0;
        while head < order.len() {
            let at = order[head] as usize;
            head += 1;
            for &edge in &out_edges[out_start[at] as usize..out_start[at + 1] as usize] {
                let to = edges[edge as usize].to as usize;
                pending[to] -= 1;
                if pending[to] == 0 {
                    order.push(to as u32);
                }
            }
        }
        let ordered = order.len();
        let mut rank = vec![u32::MAX; n];
        for (r, &at) in order.iter().enumerate() {
            rank[at as usize] = r as u32;
        }
        let mut cycle = None;
        for at in 0..n {
            if is_leaf[at] && rank[at] == u32::MAX {
                if cycle.is_none() {
                    cycle = Some(items[at].code.clone());
                }
                rank[at] = order.len() as u32;
                order.push(at as u32);
            }
        }
        // If a cycle was present, filter out back-edges so forward, backward, free_float and
        // driving_edges all operate on a true DAG with zero branches in hot loops.
        if ordered < order.len() {
            edges.retain(|e| rank[e.from as usize] < rank[e.to as usize]);
            (out_start, out_edges) = adjacency(n, &edges, |edge| edge.from as usize);
            (in_start, in_edges) = adjacency(n, &edges, |edge| edge.to as usize);
        }

        let first_workday = calendar.first_workday_on_or_after(start);
        let floor: Vec<i64> = items
            .iter()
            .map(|item| {
                settings
                    .get(&item.id)
                    .and_then(|task| task.start)
                    .map_or(0, |date| if date <= first_workday { 0 } else { i64::from(calendar.workdays_between(first_workday, date.add_days(-1)).unwrap_or(0)) })
            })
            .collect();

        let dates = edges.iter().any(|edge| edge.calendar).then(|| (calendar.clone(), first_workday));
        let graph = Self { n, order, edges, out_start, out_edges, in_start, in_edges, floor, dates, cycle };
        (graph, durations, parent_of)
    }

    /// Allocates reusable scratch buffers for `solve_inplace`.
    pub(super) fn scratch(&self) -> CpmScratch {
        CpmScratch {
            es: vec![0; self.n],
            ef: vec![0; self.n],
            lf: vec![0; self.n],
            crit_start: vec![false; self.n],
            crit_finish: vec![false; self.n],
            reaches_start: vec![false; self.n],
            has_start_driver: vec![false; self.n],
            duration_critical: vec![false; self.n],
            driving_edges: vec![false; self.edges.len()],
            lag: self.edges.iter().map(|edge| i64::from(edge.lag)).collect(),
        }
    }

    /// Runs forward pass, backward pass, `duration_critical`, and `driving_edges` in-place
    /// without allocating. Returns the project end in working days.
    pub(super) fn solve_inplace(&self, durations: &[u32], scratch: &mut CpmScratch) -> i64 {
        let mut end = 0_i64;
        // Forward pass.
        for &u_u32 in &self.order {
            let u = u_u32 as usize;
            let d = i64::from(durations[u]);
            let floor_u = self.floor[u].max(0);
            let mut earliest = floor_u;
            let mut best_start_edge = i64::MIN;
            let in_slice = &self.in_edges[self.in_start[u] as usize..self.in_start[u + 1] as usize];
            for &e_idx in in_slice {
                let e = self.edges[e_idx as usize];
                let from = e.from as usize;
                let d_from = i64::from(durations[from]);
                if e.calendar
                    && let Some((calendar, first)) = &self.dates
                {
                    scratch.lag[e_idx as usize] = working_lag(calendar, *first, e, scratch.es[from], d_from);
                }
                let b = bound(e.kind, scratch.lag[e_idx as usize], scratch.es[from], d_from, d);
                if matches!(e.kind, LinkKind::FinishStart | LinkKind::StartStart) && b > best_start_edge {
                    best_start_edge = b;
                }
                if b > earliest {
                    earliest = b;
                }
            }
            scratch.es[u] = earliest;
            scratch.ef[u] = earliest + d;
            scratch.has_start_driver[u] = earliest == floor_u || earliest == best_start_edge;
            if scratch.ef[u] > end {
                end = scratch.ef[u];
            }
        }

        // Backward pass + exact driving edges + duration_critical.
        scratch.crit_start.fill(false);
        scratch.crit_finish.fill(false);
        scratch.duration_critical.fill(false);
        scratch.driving_edges.fill(false);

        for &u_u32 in self.order.iter().rev() {
            let u = u_u32 as usize;
            let d = i64::from(durations[u]);
            let mut latest = end;
            let mut cf = scratch.ef[u] == end;
            let mut cs = false;
            let out_slice = &self.out_edges[self.out_start[u] as usize..self.out_start[u + 1] as usize];
            for &e_idx in out_slice {
                let e = self.edges[e_idx as usize];
                let to = e.to as usize;
                let d_to = i64::from(durations[to]);
                let lf_to = scratch.lf[to];
                let ls_to = lf_to - d_to;
                let lag = scratch.lag[e_idx as usize];
                let lim = match e.kind {
                    LinkKind::FinishStart => ls_to - lag,
                    LinkKind::StartStart => ls_to - lag + d,
                    LinkKind::FinishFinish => lf_to - lag,
                    LinkKind::StartFinish => lf_to - lag + d,
                };
                if lim < latest {
                    latest = lim;
                }
                let b = bound(e.kind, lag, scratch.es[u], d, d_to);
                if b == scratch.es[to] {
                    let drives = match e.kind {
                        LinkKind::FinishStart | LinkKind::StartStart => scratch.crit_start[to],
                        LinkKind::FinishFinish | LinkKind::StartFinish => scratch.crit_finish[to],
                    };
                    if drives {
                        scratch.driving_edges[e_idx as usize] = true;
                        match e.kind {
                            LinkKind::FinishStart | LinkKind::FinishFinish => cf = true,
                            LinkKind::StartStart | LinkKind::StartFinish => cs = true,
                        }
                    }
                }
            }
            scratch.lf[u] = latest.max(scratch.ef[u]);
            if cf && (scratch.has_start_driver[u] || d == 0) {
                cs = true;
                if d > 0 {
                    scratch.duration_critical[u] = true;
                }
            }
            scratch.crit_finish[u] = cf;
            scratch.crit_start[u] = cs;
        }

        // Forward reachability from project start (`first`) along driving edges: a true critical
        // path must form a continuous chain from the start of the works to its end. An isolated
        // task pinned near the end by a manual start date without driving predecessors is NOT on
        // the critical path.
        let first = self.order.iter().map(|&u| scratch.es[u as usize]).min().unwrap_or(0);
        scratch.reaches_start.fill(false);
        for &u_u32 in &self.order {
            let u = u_u32 as usize;
            if scratch.es[u] == first && (scratch.crit_start[u] || scratch.crit_finish[u]) {
                scratch.reaches_start[u] = true;
            }
            if !scratch.reaches_start[u] {
                continue;
            }
            let out_slice = &self.out_edges[self.out_start[u] as usize..self.out_start[u + 1] as usize];
            for &e_idx in out_slice {
                if scratch.driving_edges[e_idx as usize] {
                    let to = self.edges[e_idx as usize].to as usize;
                    scratch.reaches_start[to] = true;
                }
            }
        }
        // Only driving edges belonging to a start-to-finish critical path stay active.
        for (idx, edge) in self.edges.iter().enumerate() {
            if scratch.driving_edges[idx] && !scratch.reaches_start[edge.from as usize] {
                scratch.driving_edges[idx] = false;
            }
        }
        end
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

/// The earliest start a link of `kind` and `lag` working days allows its successor (`d`: the
/// successor's days).
#[inline]
fn bound(kind: LinkKind, lag: i64, es_from: i64, d_from: i64, d: i64) -> i64 {
    match kind {
        LinkKind::FinishStart => es_from + d_from + lag,
        LinkKind::StartStart => es_from + lag,
        LinkKind::FinishFinish => es_from + d_from + lag - d,
        LinkKind::StartFinish => es_from + lag - d,
    }
}

/// The working days a desfase in calendar days comes to where its predecessor sits (`es_from`,
/// `d_from` days): the days count from the calendar day after its last one (from its first one
/// for CC and CF, and for a hito), and the successor starts on, or ends by, the first working day
/// that reaches.
fn working_lag(calendar: &Calendar, first: Date, edge: CpmEdge, es_from: i64, d_from: i64) -> i64 {
    let date = |index: i64| calendar.nth_workday(first, u32::try_from(index.max(0)).unwrap_or(u32::MAX));
    let index_on_or_after = |date: Date| if date <= first { 0 } else { i64::from(calendar.workdays_between(first, date.add_days(-1)).unwrap_or(0)) };
    let (point, from) = match edge.kind {
        LinkKind::FinishStart | LinkKind::FinishFinish if d_from > 0 => (es_from + d_from, date(es_from + d_from - 1).add_days(1)),
        _ => (es_from, date(es_from)),
    };
    let reached = from.add_days(edge.lag);
    match edge.kind {
        LinkKind::FinishStart | LinkKind::StartStart => index_on_or_after(reached) - point,
        LinkKind::FinishFinish | LinkKind::StartFinish => index_on_or_after(reached.add_days(-1)) + 1 - point,
    }
}

/// Compressed adjacency: `starts[row]..starts[row + 1]` are the positions in `list` of the
/// edges whose `end` is `row`.
fn adjacency<T>(n: usize, edges: &[T], end: impl Fn(&T) -> usize) -> (Vec<u32>, Vec<u32>) {
    let mut starts = vec![0_u32; n + 1];
    for edge in edges {
        starts[end(edge) + 1] += 1;
    }
    for at in 0..n {
        starts[at + 1] += starts[at];
    }
    let mut next = starts.clone();
    let mut list = vec![0_u32; edges.len()];
    for (index, edge) in edges.iter().enumerate() {
        let row = end(edge);
        list[next[row] as usize] = index as u32;
        next[row] += 1;
    }
    (starts, list)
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
