//! The Gantt chart beside the rows: one rounded bar per partida (red when critical, its avance
//! real shaded inside, its holgura total as a thin line after it), a summary bar per title, a
//! diamond per hito, the arrows of the predecesoras (`flechas`), the months and the line of
//! today behind. What it shows is chosen with the checks over it (`Show`). Calendar days
//! across, so weekends and holidays show as the gaps they are. Zoom by day, week or month;
//! Shift+wheel or dragging the timeline pans it. Dragging a bar moves its «no comenzar antes
//! de»; dragging its right end changes its days. Drawn inside the rows' virtual list, so 10 000
//! partidas cost the rows in sight.

use std::rc::Rc;

use bix_core::cronograma::{Date, Task, TaskSettings};
use gpui_kit::{
    component::{
        ActiveTheme, Sizable,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        tab::TabBar,
    },
    prelude::FluentBuilder,
    *,
};
use rust_i18n::t;

use super::{Schedule, flechas};
use crate::comun::estilo::table::record_id;
use crate::comun::estilo::toolbar::{bar, rule, tool};

/// The widest a timeline is drawn: wider screens show blank to the right.
const SPAN: f32 = 4_000.;
/// Days shown before the start of the works.
const LEAD_IN: i32 = 7;

/// How much time a pixel holds.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Zoom {
    Day,
    #[default]
    Week,
    Month,
}

impl Zoom {
    const ALL: [Self; 3] = [Self::Day, Self::Week, Self::Month];

    fn day_px(self) -> f32 {
        match self {
            Self::Day => 26.,
            Self::Week => 9.,
            Self::Month => 3.,
        }
    }

    fn label(self) -> String {
        match self {
            Self::Day => t!("schedule.zoom_day"),
            Self::Week => t!("schedule.zoom_week"),
            Self::Month => t!("schedule.zoom_month"),
        }
        .to_string()
    }
}

/// What the bars show, chosen with the checks over them; all of it at first.
#[derive(Clone, Copy)]
pub(super) struct Show {
    critical: bool,
    float: bool,
    pub(super) links: bool,
    progress: bool,
}

impl Default for Show {
    fn default() -> Self {
        Self { critical: true, float: true, links: true, progress: true }
    }
}

/// A bar held by the pointer.
struct Held {
    /// The partida's position in the budget.
    at: usize,
    /// Its right end: the days change, not the start.
    resize: bool,
    from_x: f32,
    /// Calendar days moved so far.
    days: i32,
}

#[derive(Default)]
pub(super) struct GanttState {
    zoom: Zoom,
    pub(super) show: Show,
    /// Pixels the timeline is panned to the right.
    offset: f32,
    held: Option<Held>,
    /// The timeline dragged: where the pointer went down and the offset then.
    panning: Option<(f32, f32)>,
}

/// What every row draws its bar with, worked out once per frame.
pub(super) struct Frame {
    origin: Date,
    pub(super) day_px: f32,
    offset: f32,
    /// Where each month (each week by day) begins, in sight.
    lines: Vec<f32>,
    today: f32,
    /// The bar held: its row, whether by its end, and how far it moved in pixels.
    held: Option<(usize, bool, f32)>,
    locked: bool,
    pub(super) show: Show,
}

impl Frame {
    pub(super) fn x(&self, date: Date) -> f32 {
        (date.days() - self.origin.days()) as f32 * self.day_px - self.offset
    }
}

impl Schedule {
    fn frame(&self) -> Frame {
        let origin = self.plan.as_ref().map_or(self.today, |plan| plan.start.add_days(-LEAD_IN));
        let zoom = self.gantt.zoom;
        let day_px = zoom.day_px();
        let offset = self.gantt.offset;
        let first = origin.add_days((offset / day_px) as i32);
        let last = first.add_days((SPAN / day_px) as i32);
        let mut frame = Frame { origin, day_px, offset, lines: Vec::new(), today: 0., held: None, locked: self.locked(), show: self.gantt.show };
        let mut at = first.month_start();
        while at <= last {
            frame.lines.push(frame.x(at));
            at = match zoom {
                Zoom::Day => at.add_days(7 - at.weekday() as i32),
                _ => at.next_month(),
            };
        }
        frame.today = frame.x(self.today);
        frame.held = self.gantt.held.as_ref().map(|held| (held.at, held.resize, held.days as f32 * day_px));
        frame
    }

    /// The Gantt tab: its tools over the rows with their bars.
    pub(super) fn gantt_tab(&self, cx: &mut Context<Self>) -> Div {
        let frame = Rc::new(self.frame());
        let zoom = Zoom::ALL.iter().position(|zoom| *zoom == self.gantt.zoom).unwrap_or(1);
        let colors = crate::comun::estilo::table::colors(cx);
        let show = self.gantt.show;
        let tools = bar(cx)
            .child(div().flex().items_center().px_2().child(TabBar::new("schedule-zoom").segmented().small().selected_index(zoom).children(Zoom::ALL.map(Zoom::label)).on_click(cx.listener(
                |this, index: &usize, _, cx| {
                    let zoom = Zoom::ALL[*index];
                    // The date at the left edge stays there.
                    this.gantt.offset = this.gantt.offset / this.gantt.zoom.day_px() * zoom.day_px();
                    this.gantt.zoom = zoom;
                    cx.notify();
                },
            ))))
            .child(tool(Button::new("schedule-to-start")).ghost().small().label(t!("schedule.go_start")).on_click(cx.listener(|this, _, _, cx| {
                this.gantt.offset = 0.;
                cx.notify();
            })))
            .child(tool(Button::new("schedule-to-today")).ghost().small().label(t!("schedule.go_today")).on_click(cx.listener(|this, _, _, cx| {
                let frame = this.frame();
                this.gantt.offset = (this.gantt.offset + frame.today - 200.).max(0.);
                cx.notify();
            })))
            .child(rule(cx))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_4()
                    .px_3()
                    .child(option("schedule-show-critical", "schedule.show_critical", "schedule.show_critical_tip", show.critical, Some(colors.danger), |show| show.critical ^= true, cx))
                    .child(option("schedule-show-float", "schedule.show_float", "schedule.show_float_tip", show.float, Some(colors.muted_foreground), |show| show.float ^= true, cx))
                    .child(option("schedule-show-links", "schedule.show_links", "schedule.show_links_tip", show.links, None, |show| show.links ^= true, cx))
                    .child(option("schedule-show-progress", "schedule.show_progress", "schedule.show_progress_tip", show.progress, None, |show| show.progress ^= true, cx)),
            )
            .child(rule(cx))
            .child(div().flex_1().min_w_0().flex().items_center().px_3().text_xs().text_color(colors.muted_foreground).child(div().truncate().child(t!("schedule.edit_hint"))))
            .children(self.search_field(cx).map(|field| div().flex().flex_none().items_center().px_2().child(field)));
        let body = if self.snapshot.items.is_empty() {
            div().p_4().text_sm().text_color(colors.muted_foreground).child(t!("schedule.empty"))
        } else {
            div().flex_1().min_h_0().flex().flex_col().child(self.table_header(&frame, cx)).child(self.table_body(frame, cx))
        };
        div().size_full().flex().flex_col().child(tools).child(body.flex_1().min_h_0()).on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
            let Some(across) = super::valorizado::across(event) else { return };
            this.gantt.offset = (this.gantt.offset - across).max(0.);
            cx.stop_propagation();
            cx.notify();
        }))
    }

    /// The timeline over the bars: months (years by month) above, days, weeks or months below.
    pub(super) fn timeline(&self, frame: &Frame, cx: &mut Context<Self>) -> Div {
        let months: Vec<String> = t!("schedule.months").split_whitespace().map(str::to_owned).collect();
        let month_name = |month: u32| months.get(month as usize - 1).cloned().unwrap_or_default();
        let zoom = self.gantt.zoom;
        let first = frame.origin.add_days((frame.offset / frame.day_px) as i32);
        let last = first.add_days((SPAN / frame.day_px) as i32);
        let label = |x: f32, width: f32, text: String| {
            div().absolute().left(px(x)).w(px(width.max(1.))).h_full().flex().items_center().px_1().overflow_hidden().border_l_1().border_color(cx.theme().border).child(text)
        };
        let mut top = div().relative().flex_1().w_full().border_b_1().border_color(cx.theme().border);
        let mut bottom = div().relative().flex_1().w_full().font_weight(FontWeight::NORMAL);
        // Above: each month, or each year by month.
        let mut at = if zoom == Zoom::Month { Date::new(first.ymd().0, 1, 1).unwrap_or(first) } else { first.month_start() };
        while at <= last {
            let next = if zoom == Zoom::Month { Date::new(at.ymd().0 + 1, 1, 1).unwrap_or(at.add_days(365)) } else { at.next_month() };
            let (year, month, _) = at.ymd();
            let text = if zoom == Zoom::Month { year.to_string() } else { format!("{} {year}", month_name(month)) };
            top = top.child(label(frame.x(at), (next.days() - at.days()) as f32 * frame.day_px, text));
            at = next;
        }
        // Below: each day, each week (its Monday) or each month.
        let mut at = match zoom {
            Zoom::Day => first,
            Zoom::Week => first.week_start(),
            Zoom::Month => first.month_start(),
        };
        while at <= last {
            let next = match zoom {
                Zoom::Day => at.add_days(1),
                Zoom::Week => at.add_days(7),
                Zoom::Month => at.next_month(),
            };
            let (_, month, day) = at.ymd();
            let text = match zoom {
                Zoom::Month => month_name(month),
                _ => day.to_string(),
            };
            bottom = bottom.child(label(frame.x(at), (next.days() - at.days()) as f32 * frame.day_px, text));
            at = next;
        }
        div().flex_1().min_w_0().h_full().flex().flex_col().overflow_hidden().cursor_pointer().child(top).child(bottom).on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, event: &MouseDownEvent, _, _| {
                this.gantt.panning = Some((f32::from(event.position.x), this.gantt.offset));
            }),
        )
    }

    /// The part of a row under the timeline: the lines behind, the arrows crossing it (`row`:
    /// its place on screen) and the row's bar.
    pub(super) fn bar_cell(&self, at: usize, row: u32, arrows: &[flechas::Arrow], task: Option<&Task>, frame: &Frame, cx: &mut Context<Self>) -> Div {
        let colors = crate::comun::estilo::table::colors(cx);
        let mut lane = div().relative().flex_1().min_w_0().h_full().overflow_hidden();
        for x in &frame.lines {
            lane = lane.child(div().absolute().top_0().bottom_0().left(px(*x)).w_px().bg(colors.border.opacity(0.6)));
        }
        lane = lane.child(div().absolute().top_0().bottom_0().left(px(frame.today)).w(px(2.)).bg(colors.warning.opacity(0.8)));
        let critical = frame.show.critical;
        lane = flechas::draw(lane, row, arrows, frame, |on_path| if on_path && critical { colors.danger } else { colors.primary.opacity(0.75) });
        let Some(task) = task else { return lane };
        let (mut left, mut right) = (frame.x(task.start), frame.x(task.finish) + frame.day_px);
        if let Some((_, resize, moved)) = frame.held.filter(|(held, ..)| *held == at) {
            if resize {
                right = (right + moved).max(left + frame.day_px);
            } else {
                left += moved;
                right += moved;
            }
        }
        let place = |left: f32, width: f32| div().absolute().top_0().bottom_0().left(px(left)).w(px(width)).flex().items_center();
        if task.title {
            // The summary of what the title holds: a dark band, from its first start to its last end.
            let band = div().w_full().h(px(10.)).rounded(px(3.)).bg(colors.muted_foreground).border_1().border_color(colors.foreground.opacity(0.75));
            return lane.child(place(left, right - left).child(band));
        }
        let color = if task.critical && critical { colors.danger } else { colors.primary };
        if task.milestone() {
            return lane.child(place(left - 7., 14.).justify_center().text_color(color).text_sm().child("◆"));
        }
        // The holgura total: how far it may slip, as a thin line after the bar.
        if frame.show.float
            && task.total_float > 0
            && let Some(plan) = &self.plan
        {
            let late = frame.x(plan.days.known(task.lf.saturating_sub(1))) + frame.day_px;
            if late > right {
                lane = lane.child(place(right, late - right).child(div().w_full().h(px(2.)).bg(colors.muted_foreground.opacity(0.6))));
            }
        }
        let progress = self.data.as_ref().filter(|_| frame.show.progress).and_then(|data| data.tasks.get(&self.snapshot.items[at].id)).map_or(0., |settings| settings.progress);
        let width = right - left;
        let mut bar = div()
            .id(record_id("schedule-bar", &self.snapshot.items[at].id))
            .relative()
            .w_full()
            .h(px(16.))
            .rounded(px(5.))
            .overflow_hidden()
            .bg(color)
            .when(progress > 0., |bar| bar.child(div().absolute().top_0().bottom_0().left_0().w(px(width * (progress / 100.) as f32)).bg(colors.foreground.opacity(0.3))))
            .tooltip(crate::comun::tip(t!("schedule.bar_tip", start = task.start.display(), finish = task.finish.display(), days = task.days, float = task.total_float)));
        if !frame.locked {
            bar = bar.cursor_pointer().on_mouse_down(MouseButton::Left, cx.listener(move |this, event: &MouseDownEvent, _, cx| this.hold_bar(at, false, event, cx))).child(
                div()
                    .id(record_id("schedule-bar-end", &self.snapshot.items[at].id))
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right_0()
                    .w(px(6.))
                    .cursor_col_resize()
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, event: &MouseDownEvent, _, cx| this.hold_bar(at, true, event, cx))),
            );
        }
        lane.child(place(left, width).child(bar))
    }

    fn hold_bar(&mut self, at: usize, resize: bool, event: &MouseDownEvent, cx: &mut Context<Self>) {
        cx.stop_propagation();
        if self.gantt.held.is_none() {
            self.gantt.held = Some(Held { at, resize, from_x: f32::from(event.position.x), days: 0 });
        }
    }

    /// The pointer moves over the page: a held bar or the timeline follows it.
    pub(super) fn drag_bar(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let x = f32::from(event.position.x);
        if event.pressed_button != Some(MouseButton::Left) {
            if self.gantt.held.take().is_some() | self.gantt.panning.take().is_some() {
                cx.notify();
            }
            return;
        }
        if let Some((from, offset)) = self.gantt.panning {
            self.gantt.offset = (offset - (x - from)).max(0.);
            cx.notify();
            return;
        }
        let day_px = self.gantt.zoom.day_px();
        if let Some(held) = &mut self.gantt.held {
            let days = ((x - held.from_x) / day_px).round() as i32;
            if days != held.days {
                held.days = days;
                cx.notify();
            }
        }
    }

    /// The button comes up: a bar dropped saves where it was left; one not moved is picked.
    pub(super) fn drop_bar(&mut self, _: &MouseUpEvent, cx: &mut Context<Self>) {
        self.gantt.panning = None;
        let Some(held) = self.gantt.held.take() else { return };
        let Some(item) = self.snapshot.items.get(held.at).map(|item| item.id.clone()) else { return };
        if held.days == 0 {
            self.table.marks.only(item);
            cx.notify();
            return;
        }
        let (Some(plan), Some(data)) = (&self.plan, &self.data) else { return };
        let Some(task) = plan.tasks.get(held.at).and_then(Option::as_ref) else { return };
        let mut settings: TaskSettings = data.tasks.get(&item).cloned().unwrap_or_default();
        if held.resize {
            // The days from its start to the working day the end was left on.
            let finish = task.finish.add_days(held.days);
            settings.days = Some(plan.days.index_on_or_after(finish.add_days(1)).saturating_sub(task.es).max(1));
        } else {
            settings.start = Some(task.start.add_days(held.days));
        }
        self.table.marks.only(item.clone());
        self.save_task(item, settings, cx);
    }
}

/// A check of what the bars show, with the color it paints when it has one: on and off
/// redraw the chart at once.
fn option(id: &'static str, label: &'static str, tip: &'static str, on: bool, swatch: Option<Hsla>, flip: fn(&mut Show), cx: &mut Context<Schedule>) -> Div {
    div().flex().flex_none().items_center().gap_1p5().children(swatch.map(|color| div().size_2p5().rounded_full().bg(color))).child(
        Checkbox::new(id).small().label(SharedString::from(t!(label))).tooltip(t!(tip)).checked(on).on_click(cx.listener(move |this, _: &bool, _, cx| {
            flip(&mut this.gantt.show);
            cx.notify();
        })),
    )
}
