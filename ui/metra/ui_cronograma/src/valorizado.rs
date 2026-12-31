//! The cronograma valorizado tab: the curva S (the share accumulated by period) over each row's
//! amounts by month or week (titles
//! add up what they hold) and the totals of each period. Costo directo, or desembolsos with the
//! pie. The periods pan with Shift+wheel; the rows are a virtual list, as on the Gantt.

use std::rc::Rc;

use gpui_kit::{
    base::StyledExt,
    component::{ActiveTheme, Sizable, chart::LineChart, tab::TabBar},
    *,
};
use metra_cronograma::{Period, Valued};
use metra_datos::format::{display_code, money};
use rust_i18n::t;

use super::Schedule;
use super::tabla::{CODE, NAME};
use metra_app::estilo::row::summary;
use metra_app::estilo::row_number::{gutter, numbered};
use metra_app::estilo::sheet_style::tree_row;
use metra_app::estilo::table::{cell, colors, grid_row, header_cell, header_row};
use metra_app::estilo::toolbar::{bar, rule};

/// A period's column, and the total's.
pub(super) const AMOUNT: f32 = 110.;

struct CurveCache {
    periods: usize,
    period: Period,
    total_bits: u64,
    points: Vec<Point>,
    labels: std::rc::Rc<[SharedString]>,
}

#[derive(Default)]
pub(super) struct ValuedState {
    /// Pixels the periods are panned to the right.
    pub(super) offset: f32,
    scroll: UniformListScrollHandle,
    /// Cached S-curve points and period headings for the current `Valued` + `Period` so
    /// horizontal panning and vertical scrolling never re-format labels on every frame.
    curve: std::cell::RefCell<Option<CurveCache>>,
}

impl ValuedState {
    pub(super) fn forget(&mut self) {
        *self.curve.get_mut() = None;
    }
}

/// One point of the curva S.
#[derive(Clone)]
struct Point {
    label: SharedString,
    share: f64,
}

/// An amount, blank when nothing falls in the period.
pub(super) fn shown(amount: f64) -> String {
    if amount.abs() < 0.005 { String::new() } else { money(amount, 2) }
}

/// Maximum period columns rendered horizontally at once (24 × 110px = 2,640px viewport margin).
const VISIBLE_PERIODS: usize = 24;

/// Horizontally virtualized period strip: only builds the columns currently in view for `offset`,
/// cutting per-frame GPUI elements and `money()` allocations by 80–95% on long schedules.
pub(super) fn periods_window(offset: f32, total: usize, mut build: impl FnMut(usize) -> Div) -> Div {
    let first = (offset / AMOUNT).floor().max(0.) as usize;
    let first = first.min(total);
    let end = (first + VISIBLE_PERIODS).min(total);
    let shift = first as f32 * AMOUNT - offset;
    let mut row = div().absolute().top_0().bottom_0().left(px(shift)).flex();
    for col in first..end {
        row = row.child(build(col));
    }
    div().relative().flex_1().min_w_0().h_full().overflow_hidden().child(row)
}

impl Schedule {
    pub(super) fn valued_tab(&self, cx: &mut Context<Self>) -> Div {
        let Some(valued) = self.valued() else { return div() };
        let colors = colors(cx);
        let basis = TabBar::new("schedule-basis")
            .segmented()
            .small()
            .selected_index(usize::from(self.with_pie))
            .children([t!("schedule.direct_cost").to_string(), t!("schedule.with_pie").to_string()])
            .on_click(cx.listener(|this, index: &usize, _, cx| {
                let next = *index == 1;
                if this.with_pie != next {
                    this.with_pie = next;
                    // Only the valorizado depends on `with_pie`; keep supplies, resources & paths cached.
                    *this.valued.get_mut() = None;
                    this.valued_page.forget();
                    cx.notify();
                }
            }));
        let tools = bar(cx)
            .child(div().flex().items_center().px_2().child(self.period_tool("schedule-valued-period", cx)))
            .child(div().flex().items_center().px_2().child(basis))
            .child(rule(cx))
            .child(div().flex_1().min_w_0().flex().items_center().gap_4().px_3().text_xs().truncate().child(div().font_semibold().child(t!("schedule.total", amount = money(valued.total, 2)))));
        let (points, period_labels) = {
            let mut cache = self.valued_page.curve.borrow_mut();
            let total_bits = valued.total.to_bits();
            let valid = cache.as_ref().is_some_and(|cached| cached.periods == valued.periods.len() && cached.period == self.period && cached.total_bits == total_bits);
            if !valid {
                let mut labels = Vec::with_capacity(valued.periods.len());
                let mut pts = Vec::with_capacity(valued.periods.len());
                for at in 0..valued.periods.len() {
                    let lbl: SharedString = valued.periods[at].label(self.period).into();
                    pts.push(Point { label: lbl.clone(), share: valued.accumulated_share(at) });
                    labels.push(lbl);
                }
                *cache = Some(CurveCache { periods: valued.periods.len(), period: self.period, total_bits, points: pts, labels: labels.into() });
            }
            let cached = cache.as_ref().expect("populated above");
            (cached.points.clone(), cached.labels.clone())
        };
        let curve = div()
            .flex_none()
            .h(px(170.))
            .px_4()
            .py_2()
            .border_b_1()
            .border_color(colors.border)
            .child(LineChart::new(points).id("schedule-curve").x(|point: &Point| point.label.clone()).y(|point: &Point| point.share).stroke(colors.primary).linear().dot().y_domain(0., 100.));
        let rows = self.rows();
        let count = rows.len();
        let offset = self.valued_page.offset;
        let heading = header_row(cx)
            .child(gutter(None, count, cx))
            .child(header_cell(Some(px(CODE)), t!("schedule.col_item"), cx))
            .child(header_cell(Some(px(NAME)), t!("schedule.col_name"), cx))
            .child(header_cell(Some(px(AMOUNT)), t!("schedule.col_amount"), cx))
            .child(periods_window(offset, valued.periods.len(), |col| header_cell(Some(px(AMOUNT)), period_labels[col].clone(), cx)));
        let source = valued.clone();
        let list = uniform_list(
            "schedule-valued-rows",
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                let this: &Schedule = this;
                range
                    .map(|index| {
                        let at = rows[index];
                        let item = &this.snapshot.items[at];
                        let amounts = source.row(at);
                        let total: f64 = amounts.iter().sum();
                        let row = tree_row(grid_row(cx), item.is_title(), item.depth(), false, cx)
                            .child(cell(Some(px(CODE)), cx).child(display_code(&item.code)))
                            .child(cell(Some(px(NAME)), cx).child(div().truncate().child(SharedString::from(&item.item))))
                            .child(cell(Some(px(AMOUNT)), cx).justify_end().child(shown(total)))
                            .child(periods_window(offset, amounts.len(), |col| cell(Some(px(AMOUNT)), cx).justify_end().child(shown(amounts[col]))));
                        numbered(index + 1, count, row, cx)
                    })
                    .collect::<Vec<_>>()
            }),
        );
        let list = metra_app::estilo::scroll::scrolled(div().w_full().flex_1().min_h_0(), list, &self.valued_page.scroll);
        let foot = self.valued_foot(&valued, cx);
        div().size_full().flex().flex_col().child(tools).child(curve).child(heading).child(list).child(foot).on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
            if let Some(across) = across(event) {
                let next = (this.valued_page.offset - across).max(0.);
                cx.stop_propagation();
                if next != this.valued_page.offset {
                    this.valued_page.offset = next;
                    cx.notify();
                }
            }
        }))
    }

    /// The totals under the rows: each period's, the accumulated and their shares.
    fn valued_foot(&self, valued: &Rc<Valued>, cx: &mut Context<Self>) -> Div {
        let offset = self.valued_page.offset;
        let count = self.rows().len();
        let periods = valued.periods.len();
        let line = |label: std::borrow::Cow<'static, str>, total: String, cell_text: &dyn Fn(usize) -> String, cx: &mut Context<Self>| {
            div().flex().w_full().child(gutter(None, count, cx)).child(
                grid_row(cx).child(cell(Some(px(CODE + NAME)), cx).text_sm().child(label)).child(cell(Some(px(AMOUNT)), cx).justify_end().text_sm().child(total)).child(periods_window(
                    offset,
                    periods,
                    |col| cell(Some(px(AMOUNT)), cx).justify_end().text_sm().child(cell_text(col)),
                )),
            )
        };
        summary(div().flex_none().flex().flex_col().border_t_1().border_color(cx.theme().border), cx)
            .child(line(t!("schedule.period_total"), money(valued.total, 2), &|col| money(valued.totals[col], 2), cx))
            .child(line(t!("schedule.accumulated"), String::new(), &|col| money(valued.accumulated[col], 2), cx))
            .child(line(t!("schedule.period_share"), "100.00 %".into(), &|col| format!("{} %", money(valued.share(col), 2)), cx))
            .child(line(t!("schedule.accumulated_share"), String::new(), &|col| format!("{} %", money(valued.accumulated_share(col), 2)), cx))
    }
}

/// How far a wheel turn pans across: Shift+wheel, or a sideways wheel; none for a plain turn.
pub(super) fn across(event: &ScrollEvent) -> Option<f32> {
    let delta = event.delta.pixel_delta(px(20.));
    let (dx, dy) = (f32::from(delta.x), f32::from(delta.y));
    match event.modifiers.shift {
        true => Some(if dx != 0. { dx } else { dy }),
        false => (dx.abs() > dy.abs()).then_some(dx),
    }
}
