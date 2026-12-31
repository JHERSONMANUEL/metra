//! Candidate near-critical paths (`candidate_paths`): chains from the start that could become
//! critical if they slip.

use super::Plan;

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
    // Whether every task on the best chain reaching `at` is critical: O(1) check per end below
    // instead of walking `previous` all the way back to the start.
    let mut all_critical = vec![false; n];
    for &at in &plan.order {
        let at = at as usize;
        let Some(task) = leaf(at) else { continue };
        if task.es == first {
            length[at] = 1;
            all_critical[at] = task.critical;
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
                all_critical[at] = task.critical && all_critical[from_at];
            }
        }
    }
    let mut ends: Vec<(u32, std::cmp::Reverse<u32>, usize)> = Vec::new();
    for at in (0..n).filter(|&at| length[at] > 0 && !drives[at]) {
        let Some(task) = leaf(at) else { continue };
        let chain_critical = task.total_float == 0 && task.ef == plan.workdays && all_critical[at];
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
