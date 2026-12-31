//! Precompiled acyclic CPM graph in CSR layout and reusable scratch buffers for zero-allocation
//! repeated passes (used by `schedule` and `plazo::fit_to_term`).

use metra_comun::RecordId;
use rustc_hash::FxHashMap;

use crate::calendario::{Calendar, Date};
use crate::dependencias::LinkKind;
use crate::tareas::{Source, TaskSettings, duration};
use metra_datos::BudgetItem;

#[derive(Clone, Copy, Debug)]
pub(crate) struct CpmEdge {
    pub(super) from: u32,
    pub(super) to: u32,
    pub(super) lag: i32,
    pub(super) kind: LinkKind,
    /// `lag` counts calendar days.
    pub(super) calendar: bool,
}

/// Precompiled acyclic CPM graph in CSR layout: built once and solved repeatedly in-place
/// with zero allocations per pass.
pub(crate) struct CpmGraph {
    pub(crate) n: usize,
    pub(crate) order: Vec<u32>,
    pub(crate) edges: Vec<CpmEdge>,
    out_start: Vec<u32>,
    out_edges: Vec<u32>,
    in_start: Vec<u32>,
    in_edges: Vec<u32>,
    floor: Vec<i64>,
    /// The calendar and the first working day, kept only when a link counts calendar days.
    dates: Option<(Calendar, Date)>,
    pub(crate) cycle: Option<String>,
}

/// Reusable scratch buffers for `CpmGraph::solve_inplace` (zero allocations per pass).
pub(crate) struct CpmScratch {
    pub(crate) es: Vec<i64>,
    pub(crate) ef: Vec<i64>,
    pub(crate) lf: Vec<i64>,
    pub(crate) crit_start: Vec<bool>,
    pub(crate) crit_finish: Vec<bool>,
    pub(crate) reaches_start: Vec<bool>,
    has_start_driver: Vec<bool>,
    pub(crate) duration_critical: Vec<bool>,
    pub(crate) driving_edges: Vec<bool>,
    /// Each link's desfase in working days (a calendar one, as the forward pass left it).
    pub(crate) lag: Vec<i64>,
}

impl CpmGraph {
    /// Compiles `items` and their `settings` into a cycle-free CSR graph with topological order.
    pub(crate) fn build(items: &[BudgetItem], settings: &FxHashMap<RecordId, TaskSettings>, calendar: &Calendar, start: Date) -> (Self, Vec<(u32, Source)>, Vec<u32>) {
        let n = items.len();
        let hash_id = |id: &RecordId| -> u64 {
            use std::hash::BuildHasher;
            rustc_hash::FxBuildHasher.hash_one(id)
        };
        let mut pos_table = hashbrown::HashTable::with_capacity(n);
        let mut is_leaf = Vec::with_capacity(n);
        let mut durations = Vec::with_capacity(n);
        let mut parent_of = vec![u32::MAX; n];
        for (at, item) in items.iter().enumerate() {
            pos_table.insert_unique(hash_id(&item.id), at, |&other| hash_id(&items[other].id));
            let leaf = !item.is_title();
            is_leaf.push(leaf);
            durations.push(if leaf { duration(item, settings.get(&item.id)) } else { (0, Source::Typed) });
        }
        for (at, item) in items.iter().enumerate() {
            if let Some(parent) = item.parent.as_ref().and_then(|p| pos_table.find(hash_id(p), |&other| items[other].id == *p).copied()) {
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
                if let Some(&from) = pos_table.find(hash_id(&link.from), |&other| items[other].id == link.from)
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
    pub(crate) fn scratch(&self) -> CpmScratch {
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
    pub(crate) fn solve_inplace(&self, durations: &[u32], scratch: &mut CpmScratch) -> i64 {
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

#[inline]
pub(super) fn bound(kind: LinkKind, lag: i64, es_from: i64, d_from: i64, d: i64) -> i64 {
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
pub(super) fn adjacency<T>(n: usize, edges: &[T], end: impl Fn(&T) -> usize) -> (Vec<u32>, Vec<u32>) {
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
