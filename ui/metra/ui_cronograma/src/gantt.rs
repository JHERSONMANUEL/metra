//! The Gantt chart beside the rows: one rounded bar per partida (red when critical, its avance
//! real shaded inside, its holgura total as a thin line after it), a summary bar per title, a
//! diamond per hito, the arrows of the predecesoras (`flechas`), the months and the line of
//! today behind. What it shows is chosen with the checks over it (`Show`, the ruta crítica in
//! red among them); «Rutas posibles» lists the chains from the start that could become it, and
//! the one picked is painted amber while the rest dims. Calendar days
//! across, so weekends and holidays show as the gaps they are. Zoom by day, week or month;
//! Shift+wheel or dragging the timeline pans it. Dragging a bar moves its «no comenzar antes
//! de»; dragging its right end changes its days. Drawn inside the rows' virtual list, so 10 000
//! partidas cost the rows in sight.

use std::rc::Rc;

use gpui_kit::{
    assets::IconName,
    base::StyledExt,
    component::{
        ActiveTheme, Sizable,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        menu::{DropdownMenu, PopupMenuItem},
        tab::TabBar,
    },
    prelude::FluentBuilder,
    *,
};
use metra_cronograma::{CandidatePath, Date, Task, TaskSettings};
use rust_i18n::t;
use rustc_hash::FxHashSet;

use super::{Schedule, flechas};
use metra_app::estilo::table::record_id;
use metra_app::estilo::toolbar::{bar, rule, tool};

/// The widest a timeline is drawn: covers ultrawide viewports while cutting per-frame elements ~45%.
const SPAN: f32 = 2_200.;
/// Days shown before the start of the works.
const LEAD_IN: i32 = 7;
/// The chains listed under «Rutas críticas».
pub(super) const PATHS: usize = 8;
/// The least partidas of a possible ruta crítica, to choose from; 10 at first.
const LEAST: [usize; 5] = [5, 10, 15, 20, 30];
const LEAST_DEFAULT: usize = 10;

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
pub(super) struct Held {
    /// The partida being dragged (resolved on each frame so snapshot edits never shift indices).
    pub(super) item: metra_comun::RecordId,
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
    pub(super) held: Option<Held>,
    /// The timeline dragged: where the pointer went down and the offset then.
    panning: Option<(f32, f32)>,
    /// The chain picked under «Rutas críticas» (its place in the list, the ruta crítica first).
    path: Option<usize>,
    /// The least partidas of a possible ruta crítica, when one was chosen.
    least: Option<usize>,
}

impl GanttState {
    fn least(&self) -> usize {
        self.least.unwrap_or(LEAST_DEFAULT)
    }
}

/// What every row draws its bar with, worked out once per frame.
pub(super) struct Frame {
    origin: Date,
    pub(super) day_px: f32,
    offset: f32,
    /// Where each month (each week by day) begins, in sight (shared across all visible rows).
    lines: std::rc::Rc<[f32]>,
    today: f32,
    /// The bar held: its row, whether by its end, and how far it moved in pixels.
    held: Option<(usize, bool, f32)>,
    locked: bool,
    pub(super) show: Show,
    /// The partidas of the chain picked: they keep their colour (amber when not critical) and
    /// the rest dims.
    path: Option<FxHashSet<usize>>,
}

impl Frame {
    pub(super) fn x(&self, date: Date) -> f32 {
        (date.days() - self.origin.days()) as f32 * self.day_px - self.offset
    }
}

impl Schedule {
    fn frame(&self, path: Option<&CandidatePath>) -> Frame {
        let origin = self.plan.as_ref().map_or(self.today, |plan| plan.start.add_days(-LEAD_IN));
        let zoom = self.gantt.zoom;
        let day_px = zoom.day_px();
        let offset = self.gantt.offset;
        let first = origin.add_days((offset / day_px) as i32);
        let last = first.add_days((SPAN / day_px) as i32);
        let path = path.map(|path| path.items.iter().copied().collect());
        let mut lines = Vec::new();
        let mut at = first.month_start();
        while at <= last {
            lines.push((at.days() - origin.days()) as f32 * day_px - offset);
            at = match zoom {
                Zoom::Day => at.add_days(7 - at.weekday() as i32),
                _ => at.next_month(),
            };
        }
        let mut frame = Frame { origin, day_px, offset, lines: lines.into(), today: 0., held: None, locked: self.locked(), show: self.gantt.show, path };
        frame.today = frame.x(self.today);
        frame.held = self.gantt.held.as_ref().and_then(|held| self.snapshot.item_position(&held.item).map(|at| (at, held.resize, held.days as f32 * day_px)));
        frame
    }

    /// The Gantt tab: its tools over the rows with their bars.
    pub(super) fn gantt_tab(&self, cx: &mut Context<Self>) -> Div {
        let paths = self.gantt.path.map(|_| self.candidates(self.gantt.least()));
        let chosen = self.gantt.path.zip(paths.as_ref()).and_then(|(at, paths)| paths.get(at).map(|path| (at, path)));
        let frame = Rc::new(self.frame(chosen.map(|(_, path)| path)));
        let zoom = Zoom::ALL.iter().position(|zoom| *zoom == self.gantt.zoom).unwrap_or(1);
        let colors = metra_app::estilo::table::colors(cx);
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
            .child(tool(Button::new("schedule-to-start")).ghost().small().icon(IconName::ArrowLeft).label(t!("schedule.go_start")).on_click(cx.listener(|this, _, _, cx| {
                this.gantt.offset = 0.;
                cx.notify();
            })))
            .child(tool(Button::new("schedule-to-today")).ghost().small().icon(IconName::Calendar).label(t!("schedule.go_today")).on_click(cx.listener(|this, _, _, cx| {
                let frame = this.frame(None);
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
            .child(div().flex().flex_none().items_center().px_2().child(self.paths_menu(cx)))
            .child(rule(cx))
            .child(div().flex_1().min_w_0().flex().items_center().px_3().text_xs().text_color(colors.muted_foreground).child(div().truncate().child(t!("schedule.edit_hint"))))
            .children(self.search_field(cx).map(|field| div().flex().flex_none().items_center().px_2().child(field)));
        // The chain picked, partida by partida, over the rows.
        let path_strip = self.gantt.path.map(|_| {
            let mut strip = div().flex_none().flex().items_center().gap_2().px_3().py_1().border_b_1().border_color(cx.theme().border).text_xs();
            match chosen {
                None => strip = strip.flex_1().text_color(colors.muted_foreground).child(t!("schedule.paths_none", count = self.gantt.least())),
                Some((at, path)) => {
                    let accent = colors.warning;
                    strip = strip
                        .bg(accent.opacity(0.08))
                        .child(div().flex_none().font_semibold().text_color(accent).child(self.path_label(at, path)))
                        .child(div().flex_1().min_w_0().truncate().text_color(colors.foreground).child(self.path_chain(path)));
                }
            }
            strip.child(tool(Button::new("schedule-path-close")).ghost().xsmall().icon(IconName::Close).tooltip(t!("schedule.paths_close")).on_click(cx.listener(|this, _, _, cx| {
                this.gantt.path = None;
                cx.notify();
            })))
        });
        let body = if self.snapshot.items.is_empty() {
            div().p_4().text_sm().text_color(colors.muted_foreground).child(t!("schedule.empty"))
        } else {
            metra_app::estilo::table::resizable_pane(
                div().flex_1().min_h_0().flex().flex_col().child(self.table_header(&frame, cx)).child(self.table_body(frame, cx)),
                |this| &mut this.table.cols,
                cx,
            )
        };
        div().size_full().flex().flex_col().child(tools).children(path_strip).child(body.flex_1().min_h_0()).on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
            let Some(across) = super::valorizado::across(event) else { return };
            let next = (this.gantt.offset - across).max(0.);
            cx.stop_propagation();
            if next != this.gantt.offset {
                this.gantt.offset = next;
                cx.notify();
            }
        }))
    }

    /// «Rutas posibles»: the chains from the start that could become the ruta crítica, worked out
    /// only when the menu opens (once per plan and minimum); picking one paints it, picking it
    /// again stops. Below, the least partidas one must have.
    fn paths_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity().downgrade();
        let (picked, least) = (self.gantt.path, self.gantt.least());
        tool(Button::new("schedule-paths")).ghost().small().icon(IconName::ChevronDown).label(t!("schedule.paths")).tooltip(t!("schedule.paths_tip")).dropdown_menu(move |mut menu, _, cx| {
            let Some(schedule) = entity.upgrade() else { return menu };
            let paths = schedule.read(cx).candidates(least);
            if paths.is_empty() {
                menu = menu.item(PopupMenuItem::new(t!("schedule.paths_none", count = least)).disabled(true));
            }
            for (at, path) in paths.iter().enumerate() {
                let label = {
                    let this = schedule.read(cx);
                    format!("{} · {}", this.path_label(at, path), t!("schedule.path_size", count = path.items.len(), days = path.span_days))
                };
                let pick = entity.clone();
                menu = menu.item(PopupMenuItem::new(label).checked(picked == Some(at)).on_click(move |_, _, cx| {
                    let _ = pick.update(cx, |this, cx| {
                        this.gantt.path = (this.gantt.path != Some(at)).then_some(at);
                        cx.notify();
                    });
                }));
            }
            menu = menu.separator().label(t!("schedule.paths_least"));
            for count in LEAST {
                let pick = entity.clone();
                menu = menu.item(PopupMenuItem::new(t!("schedule.paths_least_item", count = count)).checked(count == least).on_click(move |_, _, cx| {
                    let _ = pick.update(cx, |this, cx| {
                        // The list changes: what was picked by its place is not the same chain.
                        this.gantt.least = Some(count);
                        this.gantt.path = None;
                        cx.notify();
                    });
                }));
            }
            menu
        })
    }

    /// «Ruta 2 (holgura 3 d)».
    fn path_label(&self, at: usize, path: &CandidatePath) -> String {
        t!("schedule.path_float", number = at + 1, days = path.float).into_owned()
    }

    /// The codes of a chain in order, the middle left out when it is long.
    fn path_chain(&self, path: &CandidatePath) -> String {
        let code = |at: &usize| self.snapshot.items.get(*at).map_or("?", |item| item.code.as_str());
        let mut chain: Vec<&str> = Vec::with_capacity(path.items.len().min(13));
        if path.items.len() <= 12 {
            chain.extend(path.items.iter().map(code));
        } else {
            chain.extend(path.items[..6].iter().map(code));
            chain.push("…");
            chain.extend(path.items[path.items.len() - 6..].iter().map(code));
        }
        format!("{} · {}", chain.join(" → "), t!("schedule.path_size", count = path.items.len(), days = path.span_days))
    }

    /// The timeline over the bars: months (years by month) above, days, weeks or months below.
    pub(super) fn timeline(&self, frame: &Frame, cx: &mut Context<Self>) -> Div {
        let months_raw = t!("schedule.months");
        let mut months = [""; 12];
        for (slot, name) in months.iter_mut().zip(months_raw.split_whitespace()) {
            *slot = name;
        }
        let month_name = |month: u32| months.get((month as usize).saturating_sub(1)).copied().unwrap_or_default();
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
                Zoom::Month => month_name(month).to_owned(),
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
    #[allow(clippy::too_many_arguments)]
    pub(super) fn bar_cell(
        &self,
        at: usize,
        row: u32,
        arrows: &[flechas::Arrow],
        task: Option<&Task>,
        settings: Option<&metra_cronograma::TaskSettings>,
        frame: &Frame,
        colors: metra_app::estilo::table::Colors,
        cx: &mut Context<Self>,
    ) -> Div {
        let lane = div().relative().flex_1().min_w_0().h_full().overflow_hidden();
        let critical = frame.show.critical;
        let normal_arrow = colors.primary.opacity(0.75);
        let (mut lane, segments) = flechas::collect(lane, row, arrows, frame, normal_arrow, if critical { colors.danger } else { normal_arrow });
        // Paint all vertical gridlines, the today marker, and dependency arrow lines in a single
        // canvas quad pass instead of dozens of absolute `div()` layout elements per visible row.
        let grid_lines = std::rc::Rc::clone(&frame.lines);
        let today_x = frame.today;
        let grid_color = colors.border.opacity(0.6);
        let today_color = colors.warning.opacity(0.8);
        lane = lane.child(
            canvas(
                |_, _, _| {},
                move |bounds, (), window, _| {
                    let top = bounds.origin.y;
                    let height = bounds.size.height;
                    let half = height * 0.5;
                    let left = bounds.origin.x;
                    for &x in grid_lines.iter() {
                        window.paint_quad(fill(Bounds::new(point(left + px(x), top), size(px(1.), height)), grid_color));
                    }
                    window.paint_quad(fill(Bounds::new(point(left + px(today_x), top), size(px(2.), height)), today_color));
                    for seg in &segments {
                        match *seg {
                            flechas::Segment::Across { left: x, width, color } => {
                                window.paint_quad(fill(Bounds::new(point(left + px(x), top + half), size(px(width), px(1.))), color));
                            }
                            flechas::Segment::Upright { x, lower, color } => {
                                let (y, h) = match lower {
                                    Some(true) => (top + half, half),
                                    Some(false) => (top, half),
                                    None => (top, height),
                                };
                                window.paint_quad(fill(Bounds::new(point(left + px(x), y), size(px(1.), h)), color));
                            }
                        }
                    }
                },
            )
            .absolute()
            .size_full(),
        );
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
        // The ruta crítica stays red while its check is on; a possible one picked is amber and
        // the rest dims.
        let color = match frame.path.as_ref().map(|path| path.contains(&at)) {
            _ if task.critical && critical => colors.danger,
            Some(true) => colors.warning,
            Some(false) => colors.primary.opacity(0.3),
            None => colors.primary,
        };
        // «No comenzar antes de»: a short post at the date, which may be holding the bar.
        if let Some(floor) = settings.and_then(|s| s.start) {
            lane = lane.child(place(frame.x(floor) - 3., 2.).child(div().w_full().h(px(20.)).rounded(px(1.)).bg(colors.foreground.opacity(0.65))));
        }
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
        let progress = if frame.show.progress { settings.map_or(0., |s| s.progress) } else { 0. };
        let width = right - left;
        let (bar_start, bar_finish, bar_days, bar_float) = (task.start, task.finish, task.days, task.total_float);
        let mut bar = div()
            .id(record_id("schedule-bar", &self.snapshot.items[at].id))
            .relative()
            .w_full()
            .h(px(16.))
            .rounded(px(5.))
            .overflow_hidden()
            .bg(color)
            .when(progress > 0., |bar| bar.child(div().absolute().top_0().bottom_0().left_0().w(px(width * (progress / 100.) as f32)).bg(colors.foreground.opacity(0.3))))
            // Format tooltip text lazily only when the user actually hovers the bar.
            .tooltip(move |window, cx| {
                let text = t!("schedule.bar_tip", start = bar_start.display(), finish = bar_finish.display(), days = bar_days, float = bar_float);
                metra_app::tip(text)(window, cx)
            });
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
        if self.gantt.held.is_none()
            && let Some(item) = self.snapshot.items.get(at).map(|item| item.id.clone())
        {
            self.gantt.held = Some(Held { item, resize, from_x: f32::from(event.position.x), days: 0 });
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
            let next = (offset - (x - from)).max(0.);
            if next != self.gantt.offset {
                self.gantt.offset = next;
                cx.notify();
            }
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
        let Some(at) = self.snapshot.item_position(&held.item) else { return };
        if held.days == 0 {
            self.table.marks.only(held.item);
            cx.notify();
            return;
        }
        let (Some(plan), Some(data)) = (&self.plan, &self.data) else { return };
        let Some(task) = plan.tasks.get(at).and_then(Option::as_ref) else { return };
        let mut settings: TaskSettings = data.tasks.get(&held.item).cloned().unwrap_or_default();
        if held.resize {
            // The days from its start to the working day the end was left on.
            let finish = task.finish.add_days(held.days);
            settings.days = Some(plan.days.index_on_or_after(finish.add_days(1)).saturating_sub(task.es).max(1));
        } else {
            settings.start = Some(task.start.add_days(held.days));
        }
        self.table.marks.only(held.item.clone());
        self.save_task(held.item, settings, cx);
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
