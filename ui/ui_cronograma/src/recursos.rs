//! The recursos tab: how many workers and machines the works need on each working day, from
//! each partida's cuadrilla times its incidencia of the day (full days and a last one with what
//! is left). Two charts share the days, mano de obra over equipos, and one tooltip says both.
//! A row of chips sums it up (peaks, days over or under the limits); the limits themselves are
//! set in their side panel (`limites`). They only warn: nothing is moved or refused. The list
//! gives each input's peak and the partidas at work on the busiest day, with their holgura.

use std::{cell::RefCell, rc::Rc};

use gpui_kit::{
    assets::IconName,
    base::StyledExt,
    component::{
        ActiveTheme, Disableable, Sizable,
        button::{Button, ButtonVariants},
        chart::BarChart,
    },
    prelude::FluentBuilder,
    *,
};
use metra_core::cronograma::{Plan, Resources};
use metra_core::presupuesto::format::{display_code, money};
use rust_i18n::t;

use super::Schedule;
use super::tabla::{CODE, NAME};
use metra_app::estilo::row_number::{gutter, numbered};
use metra_app::estilo::sheet_style::tree_row;
use metra_app::estilo::table::{cell, colors, grid_row, group_row, header_cell, header_row};
use metra_app::estilo::toolbar::{bar, rule, tool};

/// A column of figures.
const FIGURE: f32 = 110.;

#[derive(Default)]
pub(super) struct ResourcesState {
    scroll: UniformListScrollHandle,
    /// Cached summary, chart days and rows for the current plan + limits (cleared on replan).
    view: RefCell<Option<Rc<ResourcesView>>>,
}

impl ResourcesState {
    pub(super) fn forget(&mut self) {
        *self.view.get_mut() = None;
    }
}

struct ResourcesView {
    workers_over: usize,
    machines_over: usize,
    inputs_over: usize,
    little: usize,
    peak_workers: Option<u32>,
    peak_machines: Option<u32>,
    days: Vec<Day>,
    lines: Rc<[Line]>,
}

/// One working day of the charts: what both say, so either tooltip shows it all.
#[derive(Clone)]
struct Day {
    label: SharedString,
    workers: f64,
    machines: f64,
    partidas: u32,
    workers_over: bool,
    workers_under: bool,
    machines_over: bool,
}

/// A row of the list.
enum Line {
    Heading(SharedString),
    Resource(usize),
    /// A partida at work on the busiest day, by its place in the budget.
    Partida(usize),
}

/// A short figure in a pill: a peak, a count of days.
fn chip(text: String, color: Hsla) -> Div {
    div().flex().flex_none().items_center().h_6().px_2p5().rounded_full().bg(color.opacity(0.12)).text_color(color).text_xs().font_semibold().child(text)
}

/// What a day of either chart shows on hover: both counts, the partidas at work, the limits.
fn day_tip(day: &Day, _: &mut Window, cx: &mut App) -> Div {
    let theme = cx.theme();
    let line = |label: String, value: String, color: Hsla| {
        div().flex().items_center().gap_2().child(div().size_2().rounded_full().bg(color)).child(div().flex_1().child(label)).child(div().font_semibold().child(value))
    };
    div()
        .flex()
        .flex_col()
        .gap_1()
        .min_w(px(200.))
        .text_xs()
        .child(div().font_semibold().child(day.label.clone()))
        .child(line(t!("schedule.labor").to_string(), t!("schedule.workers_count", count = money(day.workers, 1)).to_string(), if day.workers_over { theme.danger } else { theme.primary }))
        .child(line(t!("schedule.equipment").to_string(), t!("schedule.machines_count", count = money(day.machines, 1)).to_string(), if day.machines_over { theme.danger } else { theme.chart_2 }))
        .child(div().text_color(theme.muted_foreground).child(t!("schedule.partidas_at_work", count = day.partidas).to_string()))
        .when(day.workers_over || day.machines_over, |tip| tip.child(div().text_color(theme.danger).child(t!("schedule.over_limit_tip").to_string())))
        .when(day.workers_under, |tip| tip.child(div().text_color(theme.warning).child(t!("schedule.under_limit_tip").to_string())))
}

impl Schedule {
    fn resources_view(&self, found: &Resources, plan: &Plan) -> Rc<ResourcesView> {
        self.resources_page
            .view
            .borrow_mut()
            .get_or_insert_with(|| {
                let limits = self.limits();
                let (workers_over, machines_over) = (over(&found.workers, limits.workers), over(&found.machines, limits.machines));
                let little = limits.least.map_or(0, |least| Resources::under(&found.workers, least).count());
                let inputs_over = self.data.as_ref().map_or(0, |data| {
                    data.resource_limits
                        .iter()
                        .filter(|limit| {
                            let at = found.resources.iter().position(|resource| resource.input == limit.input);
                            at.is_some_and(|at| limit.most.is_some_and(|most| Resources::over(found.row(at), most).next().is_some()))
                        })
                        .count()
                });
                let peak_workers = peak(&found.workers);
                let peak_machines = peak(&found.machines);
                let busiest = workers_over.first().or(machines_over.first()).copied().or(peak_workers).filter(|_| found.days > 0);
                let days = self.days(found, plan);
                let lines: Rc<[Line]> = self.resource_lines(found, busiest, plan).into();
                Rc::new(ResourcesView { workers_over: workers_over.len(), machines_over: machines_over.len(), inputs_over, little, peak_workers, peak_machines, days, lines })
            })
            .clone()
    }

    pub(super) fn resources_tab(&self, cx: &mut Context<Self>) -> Div {
        let (Some(found), Some(plan)) = (self.resources(), self.plan.as_ref()) else { return div() };
        let colors = colors(cx);
        let limits = self.limits();
        let view = self.resources_view(&found, plan);
        let date = |day: u32| plan.days.known(day).display();
        let mut chips = Vec::new();
        if let Some(day) = view.peak_workers {
            chips.push(chip(t!("schedule.chip_peak_workers", count = money(found.workers[day as usize], 1), date = date(day)).to_string(), colors.primary));
        }
        if let Some(day) = view.peak_machines {
            chips.push(chip(t!("schedule.chip_peak_machines", count = money(found.machines[day as usize], 1), date = date(day)).to_string(), colors.foreground));
        }
        for (count, key, color) in [
            (view.workers_over, "schedule.chip_workers_over", colors.danger),
            (view.machines_over, "schedule.chip_machines_over", colors.danger),
            (view.inputs_over, "schedule.chip_inputs_over", colors.danger),
            (view.little, "schedule.chip_little", colors.warning),
        ] {
            if count > 0 {
                chips.push(chip(t!(key, count = count).to_string(), color));
            }
        }
        let no_limits = limits.workers.is_none() && limits.machines.is_none() && limits.least.is_none() && self.data.as_ref().is_none_or(|data| data.resource_limits.is_empty());
        let note = if found.resources.is_empty() {
            Some(t!("schedule.no_crews"))
        } else if no_limits {
            Some(t!("schedule.no_limits_hint"))
        } else {
            None
        };
        let tools = bar(cx)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .overflow_hidden()
                    .children(chips)
                    .children(note.map(|note| div().truncate().text_xs().text_color(colors.muted_foreground).child(note))),
            )
            .child(rule(cx))
            .child(
                tool(Button::new("schedule-limits"))
                    .ghost()
                    .small()
                    .icon(IconName::Settings)
                    .label(t!("schedule.limits_button"))
                    .tooltip(t!("schedule.limits_tip"))
                    .disabled(self.data.is_none())
                    .on_click(cx.listener(|this, _, window, cx| this.open_limits(window, cx))),
            );
        let days = view.days.clone();
        let (labor, equipment, alarm, low) = (colors.primary, cx.theme().chart_2, colors.danger, colors.warning);
        let caption = |text: std::borrow::Cow<'static, str>, color: Hsla| {
            div().flex().items_center().gap_1p5().text_xs().text_color(colors.muted_foreground).child(div().size_2().rounded_full().bg(color)).child(text)
        };
        let charts = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap_1()
            .px_4()
            .py_2()
            .border_b_1()
            .border_color(colors.border)
            .child(caption(t!("schedule.chart_labor"), labor))
            .child(
                div().h(px(140.)).child(
                    BarChart::new(days.clone())
                        .id("schedule-workers")
                        .band(|day: &Day| day.label.clone())
                        .value(|day: &Day| day.workers)
                        .fill(move |day: &Day, _, _, _| {
                            if day.workers_over {
                                alarm
                            } else if day.workers_under {
                                low
                            } else {
                                labor
                            }
                        })
                        .value_axis(true)
                        .label_axis(false)
                        .band_tick_count(10)
                        .padding_inner(0.15)
                        .tooltip_content(day_tip),
                ),
            )
            .child(caption(t!("schedule.chart_equipment"), equipment))
            .child(
                div().h(px(90.)).child(
                    BarChart::new(days)
                        .id("schedule-machines")
                        .band(|day: &Day| day.label.clone())
                        .value(|day: &Day| day.machines)
                        .fill(move |day: &Day, _, _, _| if day.machines_over { alarm } else { equipment })
                        .value_axis(true)
                        .band_tick_count(10)
                        .padding_inner(0.15)
                        .tooltip_content(day_tip),
                ),
            );
        let lines = view.lines.clone();
        let count = lines.len();
        let heading = header_row(cx)
            .child(gutter(None, count, cx))
            .child(header_cell(Some(px(CODE + NAME)), t!("schedule.col_resource"), cx))
            .child(header_cell(Some(px(FIGURE)), t!("schedule.col_unit"), cx))
            .child(header_cell(Some(px(FIGURE)), t!("schedule.col_peak"), cx))
            .child(header_cell(Some(px(FIGURE)), t!("schedule.col_peak_date"), cx))
            .child(header_cell(Some(px(FIGURE)), t!("schedule.col_resource_days"), cx));
        let (source, dates) = (found, plan.clone());
        let list = uniform_list(
            "schedule-resource-rows",
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                let this: &Schedule = this;
                range
                    .map(|index| {
                        let figure = |text: String, cx: &mut Context<Schedule>| cell(Some(px(FIGURE)), cx).justify_end().text_sm().child(text);
                        let row = match &lines[index] {
                            Line::Heading(name) => group_row(name.clone(), cx),
                            Line::Resource(at) => {
                                let resource = &source.resources[*at];
                                grid_row(cx)
                                    .child(cell(Some(px(CODE + NAME)), cx).text_sm().child(div().truncate().child(SharedString::from(&resource.name))))
                                    .child(cell(Some(px(FIGURE)), cx).justify_center().text_sm().child(SharedString::from(&resource.unit)))
                                    .child(figure(money(resource.peak, 2), cx))
                                    .child(cell(Some(px(FIGURE)), cx).justify_center().text_sm().child(dates.days.known(resource.peak_day).display()))
                                    .child(figure(money(resource.total, 2), cx))
                            }
                            Line::Partida(at) => {
                                let item = &this.snapshot.items[*at];
                                let (workers, machines) = source.by_item.get(*at).copied().unwrap_or_default();
                                let float = dates.tasks.get(*at).and_then(Option::as_ref).map(|task| (task.total_float, task.critical)).unwrap_or_default();
                                tree_row(grid_row(cx), false, item.depth(), false, cx)
                                    .child(cell(Some(px(CODE)), cx).text_sm().child(display_code(&item.code)))
                                    .child(cell(Some(px(NAME)), cx).text_sm().child(div().truncate().child(SharedString::from(&item.item))))
                                    .child(figure(money(workers, 2), cx))
                                    .child(figure(money(machines, 2), cx))
                                    .child(cell(Some(px(FIGURE)), cx).justify_end().text_sm().when(float.1, |cell| cell.text_color(cx.theme().danger)).child(float.0.to_string()))
                            }
                        };
                        numbered(index + 1, count, row, cx)
                    })
                    .collect::<Vec<_>>()
            }),
        );
        let list = metra_app::estilo::scroll::scrolled(div().w_full().flex_1().min_h_0(), list, &self.resources_page.scroll);
        div().size_full().flex().flex_col().child(tools).child(charts).child(heading).child(list)
    }

    /// The charts' days: workers, machines and partidas at work, and how each stands with the
    /// limits.
    fn days(&self, found: &Resources, plan: &Plan) -> Vec<Day> {
        let limits = self.limits();
        let width = found.days as usize;
        // Partidas at work by day: + where each starts, - where it ends, added up once.
        let mut steps = vec![0i64; width + 1];
        for (item, task) in self.snapshot.items.iter().zip(&plan.tasks) {
            let Some(task) = task.as_ref().filter(|task| !item.is_title() && task.ef > task.es) else { continue };
            steps[(task.es as usize).min(width)] += 1;
            steps[(task.ef as usize).min(width)] -= 1;
        }
        let mut running = 0i64;
        (0..width)
            .map(|day| {
                running += steps[day];
                let (workers, machines) = (found.workers[day], found.machines[day]);
                Day {
                    label: plan.days.known(day as u32).display().into(),
                    workers,
                    machines,
                    partidas: u32::try_from(running.max(0)).unwrap_or(0),
                    workers_over: limits.workers.is_some_and(|limit| workers > limit + 1e-6),
                    workers_under: limits.least.is_some_and(|least| workers < least - 1e-6),
                    machines_over: limits.machines.is_some_and(|limit| machines > limit + 1e-6),
                }
            })
            .collect()
    }

    /// Mano de obra, then equipos, then the partidas at work on `busiest` (with a heading that
    /// says the day and what the holgura means).
    fn resource_lines(&self, found: &Resources, busiest: Option<u32>, plan: &Plan) -> Vec<Line> {
        let mut lines = Vec::with_capacity(found.resources.len() + 8);
        let mut labor = None;
        for (at, resource) in found.resources.iter().enumerate() {
            if labor != Some(resource.labor) {
                labor = Some(resource.labor);
                lines.push(Line::Heading(t!(if resource.labor { "schedule.group_labor" } else { "schedule.group_equipment" }).into()));
            }
            lines.push(Line::Resource(at));
        }
        if let Some(day) = busiest {
            lines.push(Line::Heading(t!("schedule.at_work_on", date = plan.days.known(day).display()).into()));
            for (at, item) in self.snapshot.items.iter().enumerate() {
                let at_work = plan.tasks.get(at).and_then(Option::as_ref).is_some_and(|task| !item.is_title() && task.es <= day && day < task.ef);
                if at_work && found.by_item.get(at).is_some_and(|(workers, machines)| *workers > 0. || *machines > 0.) {
                    lines.push(Line::Partida(at));
                }
            }
        }
        lines
    }
}

/// The days over a limit (none without one).
fn over(daily: &[f64], limit: Option<f64>) -> Vec<u32> {
    limit.map(|limit| Resources::over(daily, limit).collect()).unwrap_or_default()
}

/// The first day with the most.
fn peak(daily: &[f64]) -> Option<u32> {
    daily
        .iter()
        .enumerate()
        .fold(None, |best: Option<(usize, f64)>, (day, count)| match best {
            Some((_, most)) if *count <= most => best,
            _ if *count > 0. => Some((day, *count)),
            _ => best,
        })
        .map(|(day, _)| day as u32)
}
