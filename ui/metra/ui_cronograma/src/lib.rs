//! Cronograma de obra of the open budget: a path of its own beside the budget (Home draws it;
//! `Budget` makes it and hands it every snapshot it loads), with its own entity, so its rows,
//! keys and drags stay apart. Its views (Gantt, valorizado, insumos, recursos, calendario) are its
//! espina: the window's trail lists them, as it lists the budget's pages. Nothing is computed
//! here: the plan, the valorizado and the purchases come from `metra_core::cronograma`.
//!
//! - `tabla`: the rows (titles as the budget has them) and the editable cells of each partida.
//! - `gantt`: the bars beside the rows, their timeline, zoom, panning, dragging and what they show.
//! - `flechas`: the arrows of the predecesoras between the bars.
//! - `valorizado`: amounts by period, the curva S and the avance at a date.
//! - `insumos`: the cronograma de adquisición de insumos.
//! - `recursos`: workers and machines by day, with a daily limit.
//! - `calendario`: the working days of the week and the holidays.
//! - `imprimir`: the open tab as a report, through the shared print dialog.
//! - `exportar`: the schedule as a Microsoft Project file, and to and from any AI.
//! - `ajustes`: the period menu, Configurar (limits, durations, plazo) and Verificar.
//! - `ia`: the assistant's panel, which reads every partida and proposes days, crews and
//!   predecesoras to apply.

#[macro_use]
extern crate rust_i18n;

i18n!("../../comun/locales", fallback = "es");

mod ajustes;
mod calendario;
mod exportar;
mod flechas;
mod gantt;
mod ia;
mod imprimir;
mod insumos;
mod limites;
mod recursos;
mod tabla;
mod valorizado;
mod verificar;

use metra_cronograma::ScheduleStore;
use metra_ui::status::Status;
use std::{cell::RefCell, rc::Rc, sync::Arc};

use gpui_kit::{
    assets::IconName,
    base::StyledExt,
    component::{
        ActiveTheme, Disableable, Sizable,
        button::{Button, ButtonVariants},
        menu::{PopupMenu, PopupMenuItem},
    },
    *,
};
use metra_comun::{DbError, RecordId};
use metra_cronograma::{CandidatePath, Date, Period, Plan, Resources, ScheduleData, Supplies, TaskSettings, Valued, candidate_paths, resources, schedule, supplies, valorize};
use metra_datos::IndexedSnapshot;
use rust_i18n::t;

use metra_app::estilo::toolbar::{bar, rule, tool};
use metra_app::on_tokio;
use metra_app::{errores::explain, proyecto::ProjectContext};

/// Events the cronograma emits to its owner (`Home`).
#[derive(Clone, Debug)]
pub enum ScheduleEvent {
    /// The project's dates or plazo changed (`start_date`, `end_date`, `term_days`).
    ProjectDatesChanged { start: Option<Date>, end: Option<Date>, term: Option<u32> },
    /// The user asked to open the project's full data form.
    EditProject,
    /// The user asked to move the schedule between the main window tab and a separate window.
    ToggleWindow,
    /// The user asked to switch back to the project's budget (when embedded in the same window tab).
    OpenBudget,
}

impl EventEmitter<ScheduleEvent> for Schedule {}

/// The views of the cronograma, its espina.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Gantt,
    Valued,
    Supplies,
    Resources,
    Calendar,
}

impl Tab {
    const ALL: [Self; 5] = [Self::Gantt, Self::Valued, Self::Supplies, Self::Resources, Self::Calendar];

    fn label(self) -> String {
        match self {
            Self::Gantt => t!("schedule.tab_gantt"),
            Self::Valued => t!("schedule.tab_valued"),
            Self::Supplies => t!("schedule.tab_supplies"),
            Self::Resources => t!("schedule.tab_resources"),
            Self::Calendar => t!("schedule.tab_calendar"),
        }
        .to_string()
    }

    fn icon(self) -> IconName {
        match self {
            Self::Gantt => IconName::ChartGantt,
            Self::Valued => IconName::ChartLine,
            Self::Supplies => IconName::ShoppingCart,
            Self::Resources => IconName::Users,
            Self::Calendar => IconName::Calendar,
        }
    }
}

pub struct Schedule {
    /// The project's repository, credentials and runtime (`conexion::proyecto`).
    ctx: ProjectContext,
    snapshot: Arc<IndexedSnapshot>,
    project_name: SharedString,
    /// None until the first read arrives.
    data: Option<ScheduleData>,
    /// The budget scheduled with `data`, worked out again when either changes (a few ms for
    /// 10 000 partidas), never per frame.
    plan: Option<Rc<Plan>>,
    today: Date,
    tab: Tab,
    period: Period,
    /// The valorizado with the pie (desembolsos) instead of the costo directo.
    with_pie: bool,
    /// Working days the inputs are bought ahead.
    lead: u32,
    /// Worked out when their tab is first drawn after the plan or their options change.
    valued: RefCell<Option<Rc<Valued>>>,
    supplies: RefCell<Option<Rc<Supplies>>>,
    resources: RefCell<Option<Rc<Resources>>>,
    /// The chains under «Rutas críticas», with the least partidas they were found for.
    candidates: RefCell<Option<(usize, Rc<[CandidatePath]>)>>,
    table: tabla::TableState,
    gantt: gantt::GanttState,
    calendar: calendario::CalendarState,
    supplies_page: insumos::SuppliesState,
    valued_page: valorizado::ValuedState,
    resources_page: recursos::ResourcesState,
    chat: ia::ChatState,
    /// The rows take the keys once clicked.
    focus: FocusHandle,
    /// Busy, the last message and whether it is an error (`metra_ui::status`).
    status: Status,
    /// Invalidates stale background `fit_to_term` runs whenever plan/data/snapshot change.
    fit_epoch: u64,
    /// When embedded in `metra.exe`: `Some(false)` = tab (offers pop-out), `Some(true)` = separate window (offers dock back).
    window_toggle: Option<bool>,
}

impl Schedule {
    pub fn new(ctx: ProjectContext, snapshot: Arc<IndexedSnapshot>, name: SharedString, cx: &mut Context<Self>) -> Self {
        let mut schedule = Self {
            ctx,
            snapshot,
            project_name: name,
            data: None,
            plan: None,
            today: Date::today(),
            tab: Tab::Gantt,
            period: Period::Month,
            with_pie: false,
            lead: 0,
            valued: RefCell::default(),
            supplies: RefCell::default(),
            resources: RefCell::default(),
            candidates: RefCell::default(),
            table: Default::default(),
            gantt: Default::default(),
            calendar: Default::default(),
            supplies_page: Default::default(),
            valued_page: Default::default(),
            resources_page: Default::default(),
            chat: Default::default(),
            focus: cx.focus_handle(),
            status: Status::default(),
            fit_epoch: 0,
            window_toggle: None,
        };
        schedule.load(cx);
        schedule
    }

    pub fn project_name(&self) -> &str {
        &self.project_name
    }

    pub fn is_busy(&self) -> bool {
        self.status.busy
    }

    /// Configures whether the pop-out / dock-back button is shown (`Some(false)` in tab, `Some(true)` in separate window).
    pub fn set_window_mode(&mut self, detached: bool, cx: &mut Context<Self>) {
        self.window_toggle = Some(detached);
        cx.notify();
    }

    /// Clears only window-bound input handles before moving this `Entity<Schedule>` to another
    /// window; `data`, `plan`, caches, zoom, selection and active tab are preserved untouched.
    pub fn reset_window_inputs(&mut self) {
        self.table.reset_window_inputs();
        self.calendar.reset_window_inputs(self.data.as_ref().map(|d| &d.calendar));
        self.supplies_page.reset_window_inputs();
        self.chat.reset_window_inputs();
    }

    /// The open view's name and icon, as the window's trail ends.
    pub fn page(&self) -> (String, IconName) {
        (self.tab.label(), self.tab.icon())
    }

    /// The views as a menu, the open one checked: the window's trail opens it from its last step.
    pub fn page_menu(schedule: &Entity<Schedule>, mut menu: PopupMenu, cx: &App) -> PopupMenu {
        let open = schedule.read(cx).tab;
        menu = menu.label(t!("schedule.views"));
        for tab in Tab::ALL {
            let schedule = schedule.downgrade();
            menu = menu.item(PopupMenuItem::new(tab.label()).icon(tab.icon()).checked(tab == open).on_click(move |_, _, cx| {
                let _ = schedule.update(cx, |this, cx| this.open_tab(tab, cx));
            }));
        }
        menu.min_w(px(220.))
    }

    fn open_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        if self.tab != tab {
            // Release dense f64 matrices of the tab we are leaving so only the active tab stays in RAM.
            match self.tab {
                Tab::Valued => {
                    *self.valued.get_mut() = None;
                    self.valued_page.forget();
                }
                Tab::Supplies => {
                    *self.supplies.get_mut() = None;
                    self.supplies_page.forget();
                }
                Tab::Resources => {
                    *self.resources.get_mut() = None;
                    self.resources_page.forget();
                }
                Tab::Gantt => {
                    self.table.forget_names();
                    self.table.forget_rows();
                    *self.candidates.get_mut() = None;
                }
                Tab::Calendar => {}
            }
            self.tab = tab;
            // Lightweight heap sweep only (no OS working-set trim while still working in this tab).
            metra_ui::files::trim_working_set();
        }
        self.table.editor = None;
        cx.notify();
    }

    /// The budget changed (a partida, a metrado, a price): the plan follows it.
    pub fn set_snapshot(&mut self, snapshot: Arc<IndexedSnapshot>, cx: &mut Context<Self>) {
        self.snapshot = snapshot;
        self.table.editor = None;
        if let Some(held) = &self.gantt.held
            && self.snapshot.item_position(&held.item).is_none()
        {
            self.gantt.held = None;
        }
        self.table.forget_names();
        // What the search shows follows the rows.
        self.filter_rows();
        self.table.marks.retain(|id| self.snapshot.item(id).is_some());
        self.replan();
        cx.notify();
    }

    /// Reads what the schedule stores again (the project's start may have changed).
    pub fn load(&mut self, cx: &mut Context<Self>) {
        let ctx = self.ctx.clone();
        let runtime = ctx.runtime.clone();
        self.status.begin(t!("schedule.loading"));
        cx.spawn(async move |this, cx| {
            let result = on_tokio(&runtime, async move { ctx.renewing(|| ctx.repository.schedule_data()).await }).await;
            let _ = this.update(cx, |this, cx| {
                this.status.busy = false;
                match result {
                    Ok(data) => {
                        this.status.message = SharedString::default();
                        this.set_data(data);
                    }
                    Err(error) => this.fail(&error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn set_data(&mut self, data: ScheduleData) {
        self.calendar.forget(&data.calendar);
        self.data = Some(data);
        self.replan();
    }

    /// Schedules the budget on screen with what is stored; what was built from the last plan
    /// is built again when next drawn.
    fn replan(&mut self) {
        self.fit_epoch = self.fit_epoch.wrapping_add(1);
        let Some(data) = &self.data else { return };
        let start = data.start.unwrap_or(self.today);
        self.plan = Some(Rc::new(schedule(&self.snapshot.items, &data.tasks, &data.calendar, start)));
        // The arrows join the bars of this plan.
        self.table.forget_rows();
        self.forget_results();
    }

    fn forget_results(&mut self) {
        *self.valued.get_mut() = None;
        *self.supplies.get_mut() = None;
        *self.resources.get_mut() = None;
        *self.candidates.get_mut() = None;
        self.supplies_page.forget();
        self.valued_page.forget();
        self.resources_page.forget();
    }

    /// The ruta crítica and the possible ones of at least `least` partidas for the current
    /// plan, worked out on demand once per plan and minimum.
    pub(crate) fn candidates(&self, least: usize) -> Rc<[CandidatePath]> {
        let Some(plan) = &self.plan else {
            return Rc::from([]);
        };
        let mut cached = self.candidates.borrow_mut();
        match &*cached {
            Some((found_for, paths)) if *found_for == least => paths.clone(),
            _ => {
                let paths: Rc<[CandidatePath]> = candidate_paths(plan, gantt::PATHS, least).into();
                *cached = Some((least, paths.clone()));
                paths
            }
        }
    }

    /// The valorizado with the options on screen, built once per plan and options.
    fn valued(&self) -> Option<Rc<Valued>> {
        let plan = self.plan.as_ref()?;
        let factor = match self.with_pie {
            true => {
                let direct = self.snapshot.direct_cost();
                if direct > 0. { self.snapshot.pie().total() / direct } else { 1. }
            }
            false => 1.,
        };
        Some(self.valued.borrow_mut().get_or_insert_with(|| Rc::new(valorize(&self.snapshot.items, plan, self.period, factor))).clone())
    }

    fn supplies(&self) -> Option<Rc<Supplies>> {
        let plan = self.plan.as_ref()?;
        Some(self.supplies.borrow_mut().get_or_insert_with(|| Rc::new(supplies(&self.snapshot, plan, self.period, self.lead))).clone())
    }

    /// Workers and machines by day, built once per plan.
    fn resources(&self) -> Option<Rc<Resources>> {
        let (plan, data) = (self.plan.as_ref()?, self.data.as_ref()?);
        Some(self.resources.borrow_mut().get_or_insert_with(|| Rc::new(resources(&self.snapshot, plan, &data.tasks))).clone())
    }

    fn read_only(&self) -> bool {
        self.ctx.repository.is_read_only()
    }

    fn locked(&self) -> bool {
        self.status.busy || self.read_only() || self.data.is_none()
    }

    fn fail(&mut self, error: &DbError) {
        tracing::warn!("schedule: {error}");
        self.status.say_error(explain(error));
    }

    fn say_error(&mut self, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.status.say_error(message);
        cx.notify();
    }

    /// Saves what is set for one partida and shows the plan it gives.
    fn save_task(&mut self, item: RecordId, settings: TaskSettings, cx: &mut Context<Self>) {
        if self.locked() {
            return;
        }
        if let Err(rule) = settings.check() {
            return self.say_error(metra_app::errores::rule_in_words(&rule), cx);
        }
        let ctx = self.ctx.clone();
        self.write(cx, async move {
            let (item, settings) = (&item, &settings);
            ctx.renewing(|| ctx.repository.save_task(item, settings)).await
        });
    }

    fn save_calendar(&mut self, calendar: metra_cronograma::Calendar, cx: &mut Context<Self>) {
        if self.locked() {
            return;
        }
        let ctx = self.ctx.clone();
        self.write(cx, async move {
            let calendar = &calendar;
            ctx.renewing(|| ctx.repository.save_calendar(calendar)).await
        });
    }

    /// Runs a write that reads the schedule back, and shows what it read.
    fn write(&mut self, cx: &mut Context<Self>, work: impl Future<Output = Result<ScheduleData, DbError>> + Send + 'static) {
        self.write_boxed(t!("schedule.saved").into(), false, cx, Box::pin(work));
    }

    /// Like `write`, saying `done` when it is saved.
    fn write_saying(&mut self, done: SharedString, cx: &mut Context<Self>, work: impl Future<Output = Result<ScheduleData, DbError>> + Send + 'static) {
        self.write_boxed(done, false, cx, Box::pin(work));
    }

    /// Non-generic core for every schedule write (avoids monomorphizing the async GPUI task
    /// state machine at every call site). When `notify_dates` is true, also emits
    /// `ScheduleEvent::ProjectDatesChanged`.
    pub(crate) fn write_boxed(&mut self, done: SharedString, notify_dates: bool, cx: &mut Context<Self>, work: std::pin::Pin<Box<dyn Future<Output = Result<ScheduleData, DbError>> + Send>>) {
        self.status.begin(t!("schedule.saving"));
        cx.notify();
        let runtime = self.ctx.runtime.clone();
        cx.spawn(async move |this, cx| {
            let result = on_tokio(&runtime, work).await;
            let _ = this.update(cx, |this, cx| {
                this.status.busy = false;
                match result {
                    Ok(data) => {
                        let event = notify_dates.then_some(ScheduleEvent::ProjectDatesChanged { start: data.start, end: data.end, term: data.term });
                        this.status.message = done;
                        this.table.editor = None;
                        this.set_data(data);
                        if let Some(event) = event {
                            cx.emit(event);
                        }
                    }
                    Err(error) => this.fail(&error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The works at a glance (start, finish, schedule days vs project term, partidas críticas),
    /// the project data button, the page's state and the tools.
    fn top(&self, status_term: Option<ajustes::TermStatus>, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let (muted, foreground, danger, warning) = (theme.muted_foreground, theme.foreground, theme.danger, theme.warning);
        let stat = |label: String, value: String, color: Hsla| {
            div().flex().flex_none().items_baseline().gap_1p5().child(div().text_xs().text_color(muted).child(label)).child(div().text_sm().font_semibold().text_color(color).child(value))
        };
        let (schedule_color, project_text, project_color) = match status_term {
            Some(ajustes::TermStatus::Matched { term }) => (foreground, t!("schedule.stat_project_days", term = term).to_string(), foreground),
            Some(ajustes::TermStatus::Over { term, extra, .. }) => (danger, t!("schedule.stat_project_diff", term = term, diff = format!("+{extra}")).to_string(), danger),
            Some(ajustes::TermStatus::Under { term, short, .. }) => (warning, t!("schedule.stat_project_diff", term = term, diff = format!("-{short}")).to_string(), warning),
            None => (foreground, t!("schedule.stat_project_none").to_string(), warning),
        };
        let stats = self.plan.as_ref().map(|plan| {
            let schedule_days = self.data.as_ref().and_then(|d| d.start).map_or_else(|| plan.calendar_days(), |start| metra_cronograma::span(plan, start));
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap_5()
                .px_3()
                .overflow_hidden()
                .child(stat(t!("schedule.stat_start").to_string(), plan.start.display(), foreground))
                .child(stat(t!("schedule.stat_finish").to_string(), plan.finish.display(), foreground))
                .child(stat(t!("schedule.stat_schedule").to_string(), t!("schedule.stat_term_value", days = schedule_days, workdays = plan.workdays).to_string(), schedule_color))
                .child(stat(t!("schedule.stat_project").to_string(), project_text, project_color))
                .child(stat(t!("schedule.stat_critical").to_string(), plan.critical_count.to_string(), danger))
        });
        use metra_app::estilo::icons;
        let project_button = tool(Button::new("schedule-project-data"))
            .ghost()
            .small()
            .icon(icons::PROJECT)
            .label("Proyecto")
            .tooltip("Editar datos del proyecto (nombre, cliente, ubicación, fechas y plazo)")
            .disabled(self.locked())
            .on_click(cx.listener(|_, _, _, cx| cx.emit(ScheduleEvent::EditProject)));
        let status = metra_ui::status::status_badge("schedule-status", &self.status, cx);
        let budget_button = (self.window_toggle == Some(false)).then(|| {
            tool(Button::new("schedule-open-budget"))
                .ghost()
                .small()
                .icon(icons::BUDGET)
                .label(t!("nav.budget"))
                .tooltip("Volver al presupuesto del proyecto")
                .on_click(cx.listener(|_, _, _, cx| cx.emit(ScheduleEvent::OpenBudget)))
        });
        let window_button = self.window_toggle.map(|detached| {
            let (icon, label, tip_text) = if detached {
                (icons::DOCK, "Pestaña", "Traer cronograma a la ventana principal")
            } else {
                (icons::POPOUT, "Ventana", "Abrir cronograma en ventana separada")
            };
            tool(Button::new("schedule-toggle-window"))
                .ghost()
                .small()
                .icon(icon)
                .label(label)
                .tooltip(tip_text)
                .on_click(cx.listener(|_, _, _, cx| cx.emit(ScheduleEvent::ToggleWindow)))
        });
        bar(cx)
            .child(stats.unwrap_or_else(|| div().flex_1()))
            .child(div().flex().items_center().px_2().child(status))
            .child(rule(cx))
            .child(self.configure_tools(status_term, cx))
            .child(self.export_tools(cx))
            .child(self.reports_tools(cx))
            .child(project_button)
            .children(budget_button)
            .children(window_button)
            .child(div().flex().items_center().px_2().child(self.chat_button(cx)))
    }

    /// The warnings over every tab: no start date yet, a cycle left out, or term mismatch (over or under).
    fn warnings(&self, status_term: Option<ajustes::TermStatus>, cx: &App) -> Option<Div> {
        let data = self.data.as_ref()?;
        let mut lines = Vec::new();
        if data.start.is_none() {
            lines.push(t!("schedule.no_start", today = self.today.display()).to_string());
        }
        if let Some(code) = self.plan.as_ref().and_then(|plan| plan.cycle.as_deref()) {
            lines.push(t!("schedule.cycle_left_out", code = metra_datos::format::display_code(code)).to_string());
        }
        match status_term {
            Some(ajustes::TermStatus::Over { days, term, extra }) => {
                lines.push(t!("schedule.over_term", days = days, term = term, extra = extra).to_string());
            }
            Some(ajustes::TermStatus::Under { days, term, short }) => {
                lines.push(t!("schedule.under_term", days = days, term = term, short = short).to_string());
            }
            _ => {}
        }
        (!lines.is_empty()).then(|| metra_ui::form::warning_strip(lines, cx))
    }
}

impl metra_app::marks::KeyedOwner for Schedule {
    fn editing(&self) -> bool {
        self.table.editor.is_some()
    }

    fn locked(&self) -> bool {
        Schedule::locked(self)
    }
}

impl Render for Schedule {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.tab == Tab::Gantt {
            self.ensure_search(window, cx);
        }
        if self.tab == Tab::Calendar {
            self.ensure_calendar_fields(window, cx);
        }
        if self.tab == Tab::Supplies {
            self.ensure_lead_field(window, cx);
        }
        self.ensure_chat(window, cx);
        let body = match (&self.plan, self.tab) {
            (None, _) if self.status.busy => metra_ui::form::loading_state(t!("schedule.loading"), cx),
            (None, _) => div()
                .flex_1()
                .min_h_0()
                .flex()
                .items_center()
                .justify_center()
                .p_6()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(self.status.message.clone()),
            (Some(_), Tab::Gantt) => self.gantt_tab(cx),
            (Some(_), Tab::Valued) => self.valued_tab(cx),
            (Some(_), Tab::Supplies) => self.supplies_tab(cx),
            (Some(_), Tab::Resources) => self.resources_tab(cx),
            (Some(_), Tab::Calendar) => self.calendar_tab(cx),
        };
        let term_status = self.term_status();
        metra_app::estilo::table::pane(cx)
            .size_full()
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| this.drag_bar(event, cx)))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, event: &MouseUpEvent, _, cx| this.drop_bar(event, cx)))
            .child(self.top(term_status, cx))
            .children(self.warnings(term_status, cx))
            .child(div().flex().flex_1().min_h_0().child(body.flex_1().min_w_0().h_full()).children(self.chat_panel(cx)))
    }
}
