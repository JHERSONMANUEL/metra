//! The arrows of the predecesoras between the bars: out of the point the link names (the end of
//! the predecesora for fin-, its start for comienzo-), down or up at an elbow just before the
//! bar it holds back, and into it with a head. Worked out once per plan and search (`arrows`),
//! for the rows on screen; each row draws only the pieces that cross it, and only the arrows
//! crossing the rows in sight reach the rows, so 10 000 partidas cost what is seen.

use std::ops::Range;
use std::rc::Rc;

use gpui_kit::*;
use metra_core::comun::RecordId;
use metra_core::cronograma::{Date, LinkKind};
use rustc_hash::FxHashMap;

use super::Schedule;
use super::gantt::Frame;

/// Pixels the elbow sits before (or after, into an end) the point it leads into.
const ELBOW: f32 = 8.;

/// One link between two rows on screen.
#[derive(Clone, Copy)]
pub(super) struct Arrow {
    /// The rows (in the order on screen) of the predecesora and of the partida it holds back.
    from: u32,
    to: u32,
    /// Where it leaves the predecesora: a date, by its end (fin-) or its start (comienzo-).
    out: Date,
    out_end: bool,
    /// Where it enters the partida.
    into: Date,
    into_end: bool,
    /// Both ends connected by a real driving critical edge (`plan.is_driving`).
    critical: bool,
}

impl Arrow {
    #[inline]
    pub(super) fn top(&self) -> u32 {
        self.from.min(self.to)
    }

    #[inline]
    pub(super) fn bottom(&self) -> u32 {
        self.from.max(self.to)
    }

    /// It crosses one of `rows` (rows on screen).
    pub(super) fn crosses(&self, rows: &Range<usize>) -> bool {
        let (top, bottom) = (self.top() as usize, self.bottom() as usize);
        top < rows.end && bottom >= rows.start
    }
}

/// Arrows sorted by `top` with a prefix-max of `bottom`, so querying the arrows crossing the
/// visible viewport runs in O(log E + K) instead of scanning all E arrows every frame.
pub(super) struct ArrowIndex {
    arrows: Vec<Arrow>,
    max_bottom: Vec<u32>,
}

impl ArrowIndex {
    fn build(mut arrows: Vec<Arrow>) -> Self {
        arrows.sort_unstable_by_key(|a| (a.top(), a.bottom()));
        let mut max_bottom = Vec::with_capacity(arrows.len());
        let mut running = 0_u32;
        for arrow in &arrows {
            running = running.max(arrow.bottom());
            max_bottom.push(running);
        }
        Self { arrows, max_bottom }
    }

    /// Returns only the arrows that cross `rows`, in O(log E + K).
    pub(super) fn visible(&self, rows: &Range<usize>) -> Vec<Arrow> {
        if self.arrows.is_empty() || rows.is_empty() {
            return Vec::new();
        }
        let end = self.arrows.partition_point(|a| (a.top() as usize) < rows.end);
        let start = self.max_bottom[..end].partition_point(|&mb| (mb as usize) < rows.start);
        self.arrows[start..end].iter().filter(|a| a.crosses(rows)).copied().collect()
    }
}

impl Schedule {
    /// Every arrow between rows on screen, indexed once per plan and search.
    pub(super) fn arrows(&self) -> Rc<ArrowIndex> {
        if let Some(arrows) = self.table.arrows.borrow().as_ref() {
            return arrows.clone();
        }
        let arrows = Rc::new(ArrowIndex::build(self.work_out_arrows()));
        *self.table.arrows.borrow_mut() = Some(arrows.clone());
        arrows
    }

    fn work_out_arrows(&self) -> Vec<Arrow> {
        let (Some(plan), Some(data)) = (&self.plan, &self.data) else { return Vec::new() };
        let rows = self.rows();
        let row_of: FxHashMap<&RecordId, (u32, usize)> = rows.iter().enumerate().map(|(row, &at)| (&self.snapshot.items[at].id, (row as u32, at))).collect();
        let mut arrows = Vec::new();
        for (row, &at) in rows.iter().enumerate() {
            let Some(settings) = data.tasks.get(&self.snapshot.items[at].id) else { continue };
            let Some(task) = plan.tasks.get(at).and_then(Option::as_ref) else { continue };
            for link in &settings.links {
                // A predecesora the search hides is not on screen: no arrow.
                let Some(&(from, before_idx)) = row_of.get(&link.from) else { continue };
                let Some(before) = plan.tasks.get(before_idx).and_then(Option::as_ref) else { continue };
                let (out_end, into_end) = match link.kind {
                    LinkKind::FinishStart => (true, false),
                    LinkKind::StartStart => (false, false),
                    LinkKind::FinishFinish => (true, true),
                    LinkKind::StartFinish => (false, true),
                };
                arrows.push(Arrow {
                    from,
                    to: row as u32,
                    out: if out_end { before.finish } else { before.start },
                    out_end,
                    into: if into_end { task.finish } else { task.start },
                    into_end,
                    critical: plan.is_driving(before_idx, at),
                });
            }
        }
        arrows
    }
}

/// The pieces of `arrows` that cross row `row`, added to its lane (under its bar).
pub(super) fn draw(mut lane: Div, row: u32, arrows: &[Arrow], frame: &Frame, normal: Hsla, critical: Hsla) -> Div {
    let edge = |date: Date, end: bool| frame.x(date) + if end { frame.day_px } else { 0. };
    for arrow in arrows {
        if row < arrow.from.min(arrow.to) || row > arrow.from.max(arrow.to) {
            continue;
        }
        let color = if arrow.critical { critical } else { normal };
        let into = edge(arrow.into, arrow.into_end);
        let elbow = if arrow.into_end { into + ELBOW } else { into - ELBOW };
        let down = arrow.to > arrow.from;
        lane = if row == arrow.from {
            lane.child(across(edge(arrow.out, arrow.out_end), elbow, color)).child(upright(elbow, Some(down), color))
        } else if row == arrow.to {
            lane.child(upright(elbow, Some(!down), color)).child(across(elbow, into, color)).child(head(into, arrow.into_end, color))
        } else {
            lane.child(upright(elbow, None, color))
        };
    }
    lane
}

/// A line along the middle of the row, between two points.
fn across(a: f32, b: f32, color: Hsla) -> Div {
    div().absolute().top(relative(0.5)).left(px(a.min(b))).w(px((b - a).abs().max(1.))).h_px().bg(color)
}

/// A line up the row at `x`: its lower half (`Some(true)`), its upper half or all of it.
fn upright(x: f32, lower: Option<bool>, color: Hsla) -> Div {
    let line = div().absolute().left(px(x)).w_px().bg(color);
    match lower {
        Some(true) => line.top(relative(0.5)).bottom_0(),
        Some(false) => line.top_0().bottom(relative(0.5)),
        None => line.top_0().bottom_0(),
    }
}

/// The head where it enters: pointing right into a start, left into an end.
fn head(x: f32, into_end: bool, color: Hsla) -> Div {
    let left = if into_end { x } else { x - 6. };
    div().absolute().top_0().bottom_0().left(px(left)).w(px(6.)).flex().items_center().justify_center().text_size(px(8.)).line_height(px(8.)).text_color(color).child(if into_end {
        "◀"
    } else {
        "▶"
    })
}
