//! Embedded Cronograma de obra: opens by default as a tab (`Page::Schedule`) inside `metra.exe`,
//! and can be popped out to a native second GPUI window (`ScheduleShell`) or docked back without
//! reloading from the database or recalculating the plan.
//!
//! Memory ownership:
//! - In tab mode: `Home.schedule_tab` is the sole strong owner of `Entity<Schedule>`.
//! - In separate-window mode: `ScheduleShell` is the sole strong owner; `Home.schedule_window`
//!   holds only a `WeakEntity<Schedule>` + `WindowHandle<Root>`. Closing that window drops
//!   `Schedule` completely, releases the window's GPU surface, and trims the working set.

use std::sync::Arc;

use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Root, Sizable, TitleBar,
        button::{Button, ButtonVariants},
        menu::DropdownMenu,
    },
    *,
};
use metra_app::proyecto::ProjectContext;
use metra_comun::{DbError, scoped_db::DbScope};
use metra_datos::IndexedSnapshot;
use rust_i18n::t;
use ui_cronograma::{Schedule, ScheduleEvent};

use crate::comun::{errores::explain, on_tokio};
use crate::inicio::{Home, Page};

/// Weak handle to the detached native Cronograma window.
pub(crate) struct ScheduleWindow {
    pub(crate) handle: WindowHandle<Root>,
    pub(crate) schedule: WeakEntity<Schedule>,
    pub(crate) scope: Option<DbScope>,
    pub(crate) project: String,
}

/// Root view of the detached native Cronograma window. Owns the sole strong `Entity<Schedule>`
/// while detached so closing the window drops 100% of its state.
struct ScheduleShell {
    scope: Option<DbScope>,
    project_name: SharedString,
    schedule: Entity<Schedule>,
    home: WeakEntity<Home>,
    _sub: Subscription,
}

impl ScheduleShell {
    fn new(scope: Option<DbScope>, project_name: SharedString, schedule: Entity<Schedule>, home: WeakEntity<Home>, cx: &mut Context<Self>) -> Self {
        let home_for_events = home.clone();
        let schedule_id = schedule.entity_id();
        let sub = cx.subscribe(&schedule, move |this, _, event: &ScheduleEvent, cx| match event {
            ScheduleEvent::ProjectDatesChanged { start, end, term } => {
                let (scope, name) = (this.scope.clone(), this.project_name.clone());
                let _ = home_for_events.update(cx, |home, cx| {
                    if scope.as_ref().is_none_or(|s| home.is_active_project(s, &name)) {
                        home.sync_project_dates(*start, *end, *term, cx);
                    }
                });
            }
            ScheduleEvent::EditProject => {
                let (scope, name) = (this.scope.clone(), this.project_name.clone());
                let _ = home_for_events.update(cx, |home, cx| {
                    if scope.as_ref().is_none_or(|s| home.is_active_project(s, &name)) {
                        home.edit_open_project_from(Page::ProjectHome, cx);
                    }
                });
            }
            ScheduleEvent::ToggleWindow => {
                let _ = home_for_events.update(cx, |home, cx| home.dock_schedule_window(Some(schedule_id), cx));
            }
            ScheduleEvent::OpenBudget => {
                let (scope, name) = (this.scope.clone(), this.project_name.clone());
                let _ = home_for_events.update(cx, |home, cx| {
                    if scope.as_ref().is_none_or(|s| home.is_active_project(s, &name)) {
                        home.open_budget(cx);
                    }
                });
            }
        });
        cx.on_release(|this, cx| {
            metra_app::impresion::stop_preview_server();
            let id = this.schedule.entity_id();
            let _ = this.home.update(cx, |home, cx| {
                if home.schedule_window.as_ref().is_some_and(|w| w.schedule.entity_id() == id) {
                    home.schedule_window = None;
                    cx.notify();
                } else if let Some(tab) = home.tabs.iter_mut().find(|t| t.schedule_window.as_ref().is_some_and(|w| w.schedule.entity_id() == id)) {
                    tab.schedule_window = None;
                    cx.notify();
                }
                home.reclaim_ram_deferred(cx);
            });
        })
        .detach();
        Self { scope, project_name, schedule, home, _sub: sub }
    }

    fn title_bar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (page_label, page_icon) = self.schedule.read(cx).page();
        let sched = self.schedule.clone();
        let home = self.home.clone();
        let sched_id = self.schedule.entity_id();
        let views_menu = div()
            .occlude()
            .child(
                Button::new("schedule-win-views")
                    .ghost()
                    .small()
                    .icon(page_icon)
                    .label(page_label)
                    .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, cx| Schedule::page_menu(&sched, menu, cx)),
            )
            .into_any_element();
        crate::proyecto::budget::detached_window_bar(
            crate::proyecto::budget::DetachedBarMeta {
                id: "schedule-win",
                icon: IconName::ChartGantt,
                module: "Cronograma",
                project: self.project_name.clone(),
                scope: self.scope.as_ref(),
                dock_tip: "Traer cronograma a la ventana principal",
            },
            Some(views_menu),
            move |cx| {
                let _ = home.update(cx, |home, cx| home.dock_schedule_window(Some(sched_id), cx));
            },
            window,
            cx,
        )
    }
}

impl Render for ScheduleShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(cx.theme().muted)
            .text_color(cx.theme().foreground)
            .child(self.title_bar(window, cx))
            .child(div().flex_1().min_h_0().p_2().child(self.schedule.clone()))
    }
}

impl Home {
    /// Opens Cronograma directly from an already-loaded `Entity<Budget>` (used by detached
    /// `BudgetShell` windows so Cronograma works even when that project is no longer a main tab).
    pub(crate) fn open_schedule_for_budget(&mut self, budget: &Entity<crate::presupuesto::Budget>, separate_window: bool, cx: &mut Context<Self>) {
        if self.status.busy {
            return;
        }
        let (name, ctx, snapshot) = {
            let b = budget.read(cx);
            (b.project_name().to_owned(), b.context(), b.snapshot())
        };
        if self.schedule_window.as_ref().is_some_and(|w| w.project == name) {
            if separate_window {
                if let Some(w) = &self.schedule_window {
                    let _ = w.handle.update(cx, |_, window, _| window.activate_window());
                }
            } else {
                self.dock_schedule_window(None, cx);
            }
            return;
        }
        if self.schedule_tab.as_ref().is_some_and(|s| s.read(cx).project_name() == name) {
            if separate_window {
                self.detach_schedule_tab(cx);
            } else {
                self.page = Page::Schedule;
                cx.notify();
            }
            return;
        }
        self.close_schedule(cx);
        let title: SharedString = name.clone().into();
        let schedule = cx.new(|cx| Schedule::new(ctx, snapshot, title, cx));
        if separate_window {
            self.mount_schedule_window(name, schedule, cx);
        } else {
            self.mount_schedule_tab(schedule, cx);
            self.page = Page::Schedule;
        }
        cx.notify();
    }

    /// Opens Cronograma for the open project, either in the main window tab (`separate_window == false`)
    /// or in a native second window (`separate_window == true`).
    pub(crate) fn open_schedule(&mut self, separate_window: bool, cx: &mut Context<Self>) {
        if self.status.busy {
            return;
        }
        let Some(name) = self.open_project_name().map(str::to_owned) else {
            return;
        };

        // 1. Already open in the separate window for this project?
        if self.schedule_window.as_ref().is_some_and(|w| w.project == name) {
            if separate_window {
                if let Some(w) = &self.schedule_window {
                    let _ = w.handle.update(cx, |_, window, _| window.activate_window());
                }
            } else {
                self.dock_schedule_window(None, cx);
            }
            return;
        }

        // 2. Already loaded in the tab for this project?
        if self.schedule_tab.as_ref().is_some_and(|s| s.read(cx).project_name() == name) {
            if separate_window {
                self.detach_schedule_tab(cx);
            } else {
                self.page = Page::Schedule;
                cx.notify();
            }
            return;
        }

        // Close any stale schedule belonging to a different project.
        self.close_schedule(cx);

        // 3. Fast path: if Budget is already loaded for this project, share its Arc<IndexedSnapshot>
        //    and ProjectContext directly (0 extra budget DB queries, 0 duplicated snapshot bytes).
        if let Some(budget) = self.budget.as_ref().filter(|b| b.read(cx).project_name() == name) {
            let (ctx, snapshot) = {
                let b = budget.read(cx);
                (b.context(), b.snapshot())
            };
            let title: SharedString = name.clone().into();
            let schedule = cx.new(|cx| Schedule::new(ctx, snapshot, title, cx));
            if separate_window {
                self.mount_schedule_window(name, schedule, cx);
            } else {
                self.mount_schedule_tab(schedule, cx);
                // Schedule now owns the shared Arc<IndexedSnapshot>; drop Budget UI until user returns.
                self.sync_project_total(cx);
                self.budget = None;
                self.budget_sub = None;
                self.page = Page::Schedule;
                self.reclaim_ram_deferred(cx);
            }
            cx.notify();
            return;
        }

        // 4. Cold path: load the budget snapshot once from the database, then open Schedule.
        let Some(session) = self.session.clone() else {
            return;
        };
        let Some(scope) = self.active_scope.clone().or_else(|| session.current_scope()) else {
            return;
        };
        let runtime = self.runtime.clone();
        let worker = runtime.clone();
        let project = name.clone();
        self.begin(t!("schedule.loading"), cx);
        let from = self.page;
        cx.spawn(async move |this, cx| {
            let result = on_tokio(&worker, async move {
                let (repository, snapshot) = session
                    .renewing(|| async { session.open_and_load_budget_in_tab(scope.clone(), &project).await })
                    .await?;
                let indexed = tokio::task::spawn_blocking(move || Arc::new(IndexedSnapshot::new(snapshot)))
                    .await
                    .map_err(|_| DbError::NoConfig)?;
                Ok::<_, DbError>((repository, indexed, session.credentials()))
            })
            .await;
            let _ = this.update(cx, |state, cx| {
                state.status.busy = false;
                match result {
                    Ok((repository, snapshot, credentials)) => {
                        let ctx = ProjectContext::new(Arc::new(repository), credentials, runtime);
                        let title: SharedString = name.clone().into();
                        let schedule = cx.new(|cx| Schedule::new(ctx, snapshot, title, cx));
                        if separate_window {
                            state.mount_schedule_window(name, schedule, cx);
                        } else {
                            state.mount_schedule_tab(schedule, cx);
                            if state.page == from {
                                state.page = Page::Schedule;
                            }
                        }
                    }
                    Err(error) => {
                        tracing::warn!("schedule not opened: {error}");
                        state.status.say_error(explain(&error));
                        if !separate_window && state.page == Page::Schedule && state.schedule_tab.is_none() {
                            state.page = Page::ProjectHome;
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Installs `schedule` as the main-window tab and subscribes to its events.
    fn mount_schedule_tab(&mut self, schedule: Entity<Schedule>, cx: &mut Context<Self>) {
        schedule.update(cx, |s, cx| s.set_window_mode(false, cx));
        let sub = cx.subscribe(&schedule, |this, _, event: &ScheduleEvent, cx| match event {
            ScheduleEvent::ProjectDatesChanged { start, end, term } => {
                this.sync_project_dates(*start, *end, *term, cx);
            }
            ScheduleEvent::EditProject => {
                this.edit_open_project_from(Page::Schedule, cx);
            }
            ScheduleEvent::ToggleWindow => {
                this.detach_schedule_tab(cx);
            }
            ScheduleEvent::OpenBudget => {
                this.open_budget(cx);
            }
        });
        self.schedule_tab = Some(schedule);
        self.schedule_tab_sub = Some(sub);
    }

    /// Moves the existing `Entity<Schedule>` from the tab to a native second window (0 DB queries,
    /// 0 plan recalculation, 0 duplicated state).
    pub(crate) fn detach_schedule_tab(&mut self, cx: &mut Context<Self>) {
        let Some(schedule) = self.schedule_tab.take() else {
            return;
        };
        self.schedule_tab_sub = None;
        let project = schedule.read(cx).project_name().to_owned();
        schedule.update(cx, |s, _| s.reset_window_inputs());
        if self.page == Page::Schedule {
            self.page = if self.budget.as_ref().is_some_and(|b| b.read(cx).project_name() == project) { Page::Budget } else { Page::ProjectHome };
        }
        self.mount_schedule_window(project, schedule, cx);
        cx.notify();
    }

    /// Opens the native second window and transfers sole strong ownership of `schedule` to it.
    fn mount_schedule_window(&mut self, project: String, schedule: Entity<Schedule>, cx: &mut Context<Self>) {
        schedule.update(cx, |s, cx| s.set_window_mode(true, cx));
        let weak_schedule = schedule.downgrade();
        let weak_home = cx.entity().downgrade();
        let title: SharedString = format!("Metra Cronograma — {project}").into();
        let project_label: SharedString = project.clone().into();
        let scope = self.active_scope.clone().or_else(|| self.session.as_ref().and_then(|s| s.current_scope()));
        let options = WindowOptions {
            titlebar: Some(TitlebarOptions { title: Some(title), ..TitleBar::title_bar_options() }),
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(1360.), px(860.)), cx))),
            window_min_size: Some(size(px(960.), px(640.))),
            ..TitleBar::window_options()
        };
        let scope_for_win = scope.clone();
        let open = cx.open_window(options, move |window, cx| {
            let shell = cx.new(|cx| ScheduleShell::new(scope, project_label, schedule, weak_home, cx));
            cx.new(|cx| Root::new(shell, window, cx))
        });
        cx.spawn(async move |this, cx| match open.await {
            Ok(handle) => {
                let _ = this.update(cx, |this, cx| {
                    this.schedule_window = Some(ScheduleWindow { handle, schedule: weak_schedule, scope: scope_for_win, project });
                    cx.notify();
                });
            }
            Err(error) => {
                tracing::error!("schedule window failed: {error}");
                let _ = this.update(cx, |this, cx| {
                    this.status.say_error("No se pudo abrir la ventana de Cronograma.");
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Moves the existing `Entity<Schedule>` from the separate window back into its tab and
    /// closes the separate window (releasing its GPU surface + trimming working set).
    pub(crate) fn dock_schedule_window(&mut self, target: Option<EntityId>, cx: &mut Context<Self>) {
        // If the detached schedule belongs to a parked tab, activate that tab first.
        if let Some(id) = target
            && !self.schedule_window.as_ref().is_some_and(|w| w.schedule.entity_id() == id)
            && let Some(tab_idx) = self.tabs.iter().position(|t| t.schedule_window.as_ref().is_some_and(|w| w.schedule.entity_id() == id))
        {
            self.activate_tab(tab_idx, cx);
            if self.active_tab != Some(tab_idx) {
                return;
            }
        }
        let Some(win) = self.schedule_window.take() else {
            return;
        };
        if let Some(schedule) = win.schedule.upgrade() {
            if let Some(scope) = win.scope.clone() {
                if let Some(tab_idx) = self.tabs.iter().position(|t| t.scope == scope && t.name == win.project) {
                    self.activate_tab_mode(tab_idx, false, cx);
                    if self.active_tab != Some(tab_idx) {
                        self.schedule_window = Some(win);
                        return;
                    }
                } else {
                    self.park_active_tab(cx);
                    let id = self.next_tab_id;
                    self.next_tab_id = self.next_tab_id.wrapping_add(1);
                    self.tabs.push(crate::proyecto::tabs::ProjectTab::new_for_budget(id, scope.clone(), win.project));
                    self.active_tab = Some(self.tabs.len() - 1);
                    self.active_scope = Some(scope);
                }
            }
            schedule.update(cx, |s, _| s.reset_window_inputs());
            self.mount_schedule_tab(schedule, cx);
            self.page = Page::Schedule;
        }
        let handle = win.handle;
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        });
        cx.notify();
    }

    /// Live-pushes a fresh budget snapshot to Cronograma (whether in tab or separate window).
    pub(crate) fn sync_schedule_snapshot(&mut self, snapshot: Arc<IndexedSnapshot>, cx: &mut Context<Self>) {
        if let Some(schedule) = &self.schedule_tab {
            schedule.update(cx, |s, cx| s.set_snapshot(snapshot.clone(), cx));
        }
        if let Some(win) = &self.schedule_window {
            let _ = win.schedule.update(cx, |s, cx| s.set_snapshot(snapshot, cx));
        }
    }

    /// Drops the tab schedule and closes any detached schedule window, reclaiming memory.
    pub(crate) fn close_schedule(&mut self, cx: &mut App) {
        let had_any = self.schedule_tab.is_some() || self.schedule_window.is_some();
        self.schedule_tab = None;
        self.schedule_tab_sub = None;
        if let Some(win) = self.schedule_window.take() {
            let _ = win.handle.update(cx, |_, window, _| window.remove_window());
        }
        if had_any {
            self.reclaim_ram_deferred(cx);
        }
    }

    /// True if an active Cronograma (tab or detached window) is currently saving.
    pub(crate) fn schedule_is_busy(&self, cx: &App) -> bool {
        self.schedule_tab.as_ref().is_some_and(|s| s.read(cx).is_busy())
            || self.schedule_window.as_ref().and_then(|w| w.schedule.upgrade()).is_some_and(|s| s.read(cx).is_busy())
    }
}
