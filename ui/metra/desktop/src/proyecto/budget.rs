//! How Home opens the budget of the open project, either inside its project tab (`Page::Budget`)
//! or detached into a native GPUI window (`BudgetShell`) with zero DB reload on pop-out / dock-back.
//!
//! Memory ownership:
//! - In tab mode: `Home.budget` (or `ProjectTab.budget` when parked) is the sole strong owner.
//! - In separate-window mode: `BudgetShell` is the sole strong owner; `Home.budget_windows` keeps
//!   only a `WeakEntity<Budget>` + `WindowHandle<Root>`. Closing that window flushes the project
//!   total, drops `Budget` completely, releases the GPU swapchain, and trims the working set.

use gpui_kit::{
    assets::IconName,
    base::StyledExt,
    component::{
        ActiveTheme, Icon, Root, Sizable, TitleBar,
        button::{Button, ButtonVariants},
        menu::DropdownMenu,
    },
    *,
};
use metra_comun::{DbError, scoped_db::DbScope};
use rust_i18n::t;
use ui_cronograma::{Schedule, ScheduleEvent};

use crate::comun::{errores::explain, estilo::title_bar, on_tokio};
use crate::inicio::{Home, Page};
use crate::presupuesto::{Budget, BudgetEvent};

/// Weak handle to one detached native Presupuesto window.
pub(crate) struct DetachedBudget {
    pub(crate) scope: DbScope,
    pub(crate) name: String,
    pub(crate) handle: WindowHandle<Root>,
    pub(crate) budget: WeakEntity<Budget>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DetachedView {
    Budget,
    Schedule,
}

/// Root view of a detached native Project window. Owns the sole strong `Entity<Budget>` (and
/// lazily an `Entity<Schedule>` if the user opens Cronograma inside this same window) so closing
/// the window drops 100% of its state and returns RAM to the OS.
struct BudgetShell {
    scope: DbScope,
    project_name: SharedString,
    budget: Entity<Budget>,
    schedule: Option<Entity<Schedule>>,
    schedule_sub: Option<Subscription>,
    view: DetachedView,
    home: WeakEntity<Home>,
    _sub: Subscription,
}

/// Metadata for a detached native window's shared title bar (`BudgetShell` & `ScheduleShell`).
pub(crate) struct DetachedBarMeta<'a> {
    pub(crate) id: &'static str,
    pub(crate) icon: IconName,
    pub(crate) module: &'static str,
    pub(crate) project: SharedString,
    pub(crate) scope: Option<&'a DbScope>,
    pub(crate) dock_tip: &'static str,
}

/// Shared custom title bar for detached native project windows (`BudgetShell` & `ScheduleShell`):
/// module icon, module label, project name, `namespace/database` scope badge, optional module
/// controls, dock-back «Pestaña» button, and theme switcher — zero duplicated title-bar code.
pub(crate) fn detached_window_bar(
    meta: DetachedBarMeta<'_>,
    extra_left: Option<AnyElement>,
    on_dock: impl Fn(&mut App) + 'static,
    window: &Window,
    cx: &App,
) -> Div {
    let (other_mode, theme_icon, theme_tip) = crate::comun::theme_switch(cx);
    let theme = cx.theme();
    let scope_badge = meta.scope.map(|s| format!("{}/{}", s.namespace(), s.database()));
    let left = div()
        .flex()
        .items_center()
        .gap_2()
        .flex_1()
        .min_w_0()
        .child(Icon::new(meta.icon).size_4().flex_none().text_color(theme.primary))
        .child(div().text_xs().font_semibold().text_color(theme.primary).flex_none().child(meta.module))
        .child(div().text_xs().text_color(theme.muted_foreground).flex_none().child("·"))
        .child(div().text_sm().font_semibold().truncate().max_w(px(420.)).child(meta.project))
        .children(scope_badge.map(|badge| {
            div()
                .px_1p5()
                .py_0p5()
                .rounded_sm()
                .bg(theme.muted)
                .text_color(theme.muted_foreground)
                .text_xs()
                .flex_none()
                .child(badge)
        }))
        .children(extra_left);
    let right = div()
        .occlude()
        .flex()
        .flex_none()
        .items_center()
        .gap_1()
        .px_2()
        .child(
            Button::new((meta.id, 1usize))
                .ghost()
                .small()
                .icon(IconName::Minimize2)
                .label("Pestaña")
                .tooltip(meta.dock_tip)
                .on_click(move |_, _, cx| on_dock(cx)),
        )
        .child(
            Button::new((meta.id, 2usize))
                .ghost()
                .icon(theme_icon)
                .tooltip(theme_tip)
                .on_click(move |_, _, cx| crate::comun::estilo::theme::apply(other_mode, cx)),
        );
    title_bar::bar(div().size_full().flex().items_center().child(left).child(right), window, cx)
}

impl BudgetShell {
    fn new(scope: DbScope, project_name: SharedString, budget: Entity<Budget>, home: WeakEntity<Home>, cx: &mut Context<Self>) -> Self {
        let home_for_events = home.clone();
        let budget_for_schedule = budget.downgrade();
        let sub = cx.subscribe(&budget, move |this, _, event: &BudgetEvent, cx| match event {
            BudgetEvent::ProjectDatesChanged { start, end, term } => {
                let (scope, name) = (this.scope.clone(), this.project_name.clone());
                let _ = home_for_events.update(cx, |home, cx| {
                    if home.is_active_project(&scope, &name) {
                        home.sync_project_dates(*start, *end, *term, cx);
                    }
                });
            }
            BudgetEvent::EditProject => {
                let (scope, name) = (this.scope.clone(), this.project_name.clone());
                let _ = home_for_events.update(cx, |home, cx| {
                    if home.is_active_project(&scope, &name) {
                        home.edit_open_project_from(Page::ProjectHome, cx);
                    }
                });
            }
            BudgetEvent::SnapshotChanged(snapshot) => {
                if let Some(sched) = &this.schedule {
                    sched.update(cx, |s, cx| s.set_snapshot(snapshot.clone(), cx));
                }
                let (scope, name) = (this.scope.clone(), this.project_name.clone());
                let _ = home_for_events.update(cx, |home, cx| {
                    if home.is_active_project(&scope, &name) {
                        home.sync_schedule_snapshot(snapshot.clone(), cx);
                    }
                });
            }
            BudgetEvent::OpenSchedule { separate_window } => {
                if *separate_window {
                    if let Some(budget) = budget_for_schedule.upgrade() {
                        let _ = home_for_events.update(cx, |home, cx| home.open_schedule_for_budget(&budget, true, cx));
                    }
                } else {
                    this.show_schedule_here(cx);
                }
            }
        });
        cx.on_release(|this, cx| {
            metra_app::impresion::stop_preview_server();
            this.budget.read(cx).store_project_total();
            let id = this.budget.entity_id();
            let _ = this.home.update(cx, |home, cx| {
                home.budget_windows.retain(|w| w.budget.entity_id() != id);
                home.reclaim_ram_deferred(cx);
                cx.notify();
            });
        })
        .detach();
        Self { scope, project_name, budget, schedule: None, schedule_sub: None, view: DetachedView::Budget, home, _sub: sub }
    }

    /// Opens or switches to Cronograma directly inside this detached window (lazy, shares
    /// `Arc<IndexedSnapshot>` with zero extra budget queries).
    fn show_schedule_here(&mut self, cx: &mut Context<Self>) {
        if self.schedule.is_none() {
            let (ctx, snapshot) = {
                let b = self.budget.read(cx);
                (b.context(), b.snapshot())
            };
            let title = self.project_name.clone();
            let sched = cx.new(|cx| Schedule::new(ctx, snapshot, title, cx));
            let home = self.home.clone();
            let scope = self.scope.clone();
            let name = self.project_name.clone();
            let sub = cx.subscribe(&sched, move |this, _, event: &ScheduleEvent, cx| match event {
                ScheduleEvent::ProjectDatesChanged { start, end, term } => {
                    let scope = scope.clone();
                    let name = name.clone();
                    let _ = home.update(cx, |home, cx| {
                        if home.is_active_project(&scope, &name) {
                            home.sync_project_dates(*start, *end, *term, cx);
                        }
                    });
                }
                ScheduleEvent::EditProject => {
                    let scope = scope.clone();
                    let name = name.clone();
                    let _ = home.update(cx, |home, cx| {
                        if home.is_active_project(&scope, &name) {
                            home.edit_open_project_from(Page::ProjectHome, cx);
                        }
                    });
                }
                ScheduleEvent::ToggleWindow => {
                    let budget = this.budget.clone();
                    let _ = home.update(cx, |home, cx| home.open_schedule_for_budget(&budget, true, cx));
                }
                ScheduleEvent::OpenBudget => {
                    this.show_budget_here(cx);
                }
            });
            self.schedule = Some(sched);
            self.schedule_sub = Some(sub);
        }
        self.view = DetachedView::Schedule;
        cx.notify();
    }

    /// Switches back to Presupuesto in this detached window and immediately drops the Cronograma
    /// entity + reclaims its RAM so only the visible view occupies memory.
    fn show_budget_here(&mut self, cx: &mut Context<Self>) {
        let had_schedule = self.schedule.take().is_some();
        self.schedule_sub = None;
        self.view = DetachedView::Budget;
        if had_schedule {
            let _ = self.home.update(cx, |home, cx| home.reclaim_ram_deferred(cx));
        }
        cx.notify();
    }

    fn title_bar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity_id = self.budget.entity_id();
        let home = self.home.clone();
        let on_budget = self.view == DetachedView::Budget;
        let (module_label, module_icon) = if on_budget { ("Presupuesto", IconName::Calculator) } else { ("Cronograma", IconName::ChartGantt) };
        let (page_label, page_icon) = if on_budget {
            self.budget.read(cx).page()
        } else if let Some(sched) = &self.schedule {
            sched.read(cx).page()
        } else {
            ("Cronograma".to_owned(), IconName::ChartGantt)
        };
        let shell = cx.entity().downgrade();
        let budget_for_menu = self.budget.clone();
        let sched_for_menu = self.schedule.clone();
        let sep = |cx: &App| Icon::new(IconName::ChevronRight).size_3p5().flex_none().text_color(cx.theme().muted_foreground);
        // Scalable breadcrumb ("espina de pescado"): Module dropdown › Sub-page dropdown.
        // Never crowds the bar even as future modules (Valorizaciones, etc.) are added.
        let breadcrumb = div()
            .occlude()
            .flex()
            .items_center()
            .gap_1()
            .child(sep(cx))
            .child(
                Button::new("detached-module-menu")
                    .ghost()
                    .xsmall()
                    .icon(module_icon)
                    .label(module_label)
                    .dropdown_caret(true)
                    .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
                        let (to_budget, to_schedule) = (shell.clone(), shell.clone());
                        menu.label("Módulo")
                            .item(gpui_kit::component::menu::PopupMenuItem::new("Presupuesto").icon(IconName::Calculator).checked(on_budget).on_click(move |_, _, cx| {
                                let _ = to_budget.update(cx, |this, cx| this.show_budget_here(cx));
                            }))
                            .item(gpui_kit::component::menu::PopupMenuItem::new("Cronograma").icon(IconName::ChartGantt).checked(!on_budget).on_click(move |_, _, cx| {
                                let _ = to_schedule.update(cx, |this, cx| this.show_schedule_here(cx));
                            }))
                    }),
            )
            .child(sep(cx))
            .child(
                Button::new("detached-subpage-menu")
                    .ghost()
                    .xsmall()
                    .icon(page_icon)
                    .label(page_label)
                    .dropdown_caret(true)
                    .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, cx| {
                        if on_budget {
                            Budget::page_menu(&budget_for_menu, menu, cx)
                        } else if let Some(sched) = &sched_for_menu {
                            Schedule::page_menu(sched, menu, cx)
                        } else {
                            menu
                        }
                    }),
            )
            .into_any_element();
        detached_window_bar(
            DetachedBarMeta {
                id: "budget-win",
                icon: IconName::Building2,
                module: "Proyecto",
                project: self.project_name.clone(),
                scope: Some(&self.scope),
                dock_tip: "Traer proyecto a la ventana principal",
            },
            Some(breadcrumb),
            move |cx| {
                let _ = home.update(cx, |home, cx| home.dock_budget_window(entity_id, cx));
            },
            window,
            cx,
        )
    }
}

impl Render for BudgetShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match self.view {
            DetachedView::Budget => div().flex_1().min_h_0().child(self.budget.clone()),
            DetachedView::Schedule => match &self.schedule {
                Some(sched) => div().flex_1().min_h_0().p_2().child(sched.clone()),
                None => div().flex_1().min_h_0().child(self.budget.clone()),
            },
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(cx.theme().muted)
            .text_color(cx.theme().foreground)
            .child(self.title_bar(window, cx))
            .child(body)
    }
}

impl Home {
    /// Opens the budget of the open project in its tab, or focuses its detached window if popped out.
    pub(crate) fn open_budget(&mut self, cx: &mut Context<Self>) {
        self.open_budget_mode(false, cx);
    }

    /// Opens the budget of the open project directly in a separate native GPUI window.
    pub(crate) fn open_budget_in_window(&mut self, cx: &mut Context<Self>) {
        self.open_budget_mode(true, cx);
    }

    fn open_budget_mode(&mut self, separate_window: bool, cx: &mut Context<Self>) {
        if self.status.busy {
            return;
        }
        let Some(name) = self.open_project_name().map(str::to_owned) else {
            return;
        };
        let Some(session) = self.session.clone() else {
            return;
        };
        let Some(scope) = self.active_scope.clone().or_else(|| session.current_scope()) else {
            return;
        };
        // Already open in a separate window for this (scope, name)?
        if let Some(pos) = self.budget_windows.iter().position(|w| w.scope == scope && w.name == name) {
            if separate_window {
                let _ = self.budget_windows[pos].handle.update(cx, |_, window, _| window.activate_window());
            } else {
                let entity_id = self.budget_windows[pos].budget.entity_id();
                self.dock_budget_window(entity_id, cx);
            }
            return;
        }
        // Already loaded in the active tab?
        if self.budget.as_ref().is_some_and(|budget| budget.read(cx).project_name() == name) {
            if separate_window {
                self.detach_active_budget(cx);
            } else {
                self.page = Page::Budget;
                cx.notify();
            }
            return;
        }
        let runtime = self.runtime.clone();
        let worker = runtime.clone();
        let title = name.clone();
        let load_scope = scope.clone();
        self.begin(t!("home.opening_budget"), cx);
        let from = self.page;
        cx.spawn(async move |this, cx| {
            let result = on_tokio(&worker, async move {
                let (repository, snapshot) = session
                    .renewing(|| async { session.open_and_load_budget_in_tab(load_scope.clone(), &name).await })
                    .await?;
                // Build hash indices, title totals and footer off the UI thread and Tokio's 2 async workers.
                let indexed = tokio::task::spawn_blocking(move || std::sync::Arc::new(metra_datos::IndexedSnapshot::new(snapshot)))
                    .await
                    .map_err(|_| DbError::NoConfig)?;
                Ok::<_, DbError>((repository, indexed, session.credentials()))
            })
            .await;
            let _ = this.update(cx, |state, cx| {
                state.status.busy = false;
                match result {
                    Ok((repository, indexed, credentials)) => {
                        let budget = cx.new(|cx| Budget::new_indexed(repository, credentials, indexed, runtime, title.clone(), cx));
                        if separate_window {
                            state.spawn_budget_window(scope, title, budget, cx);
                            state.retire_active_tab_if_empty(cx);
                            state.status.say("Presupuesto abierto en ventana separada.");
                        } else {
                            state.attach_budget_to_active_tab(budget, from, cx);
                            state.status.say(t!("home.budget_opened"));
                        }
                    }
                    Err(error) => {
                        tracing::warn!("budget not opened: {error}");
                        state.status.say_error(explain(&error));
                        if !separate_window && state.page == Page::Budget && state.budget.is_none() {
                            state.page = Page::ProjectHome;
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn attach_budget_to_active_tab(&mut self, budget: Entity<Budget>, from: Page, cx: &mut Context<Self>) {
        self.budget_sub = Some(cx.subscribe(&budget, |this, _, event: &BudgetEvent, cx| match event {
            BudgetEvent::ProjectDatesChanged { start, end, term } => {
                this.sync_project_dates(*start, *end, *term, cx);
            }
            BudgetEvent::EditProject => {
                this.edit_open_project_from(Page::Budget, cx);
            }
            BudgetEvent::SnapshotChanged(snapshot) => {
                this.sync_schedule_snapshot(snapshot.clone(), cx);
            }
            BudgetEvent::OpenSchedule { separate_window } => {
                this.open_schedule(*separate_window, cx);
            }
        }));
        self.budget = Some(budget);
        if self.page == from {
            self.page = Page::Budget;
        }
    }

    /// Pops the currently active tab's loaded `Budget` out into its own native GPUI window without
    /// reloading from the database.
    pub(crate) fn detach_active_budget(&mut self, cx: &mut Context<Self>) {
        if self.status.busy || self.budget.as_ref().is_some_and(|b| b.read(cx).is_busy()) {
            return;
        }
        let Some(budget) = self.budget.take() else {
            self.open_budget_in_window(cx);
            return;
        };
        let Some(scope) = self.active_scope.clone().or_else(|| self.session.as_ref().and_then(|s| s.current_scope())) else {
            self.budget = Some(budget);
            return;
        };
        self.budget_sub = None;
        budget.update(cx, |b, _| b.reset_window_inputs());
        let name = budget.read(cx).project_name().to_owned();
        self.spawn_budget_window(scope, name, budget, cx);
        self.retire_active_tab_if_empty(cx);
        self.status.say("Presupuesto movido a ventana separada.");
        cx.notify();
    }

    /// Removes the active project tab after popping its budget/schedule out to a separate window
    /// (unless the tab still holds an open in-tab budget or schedule), switching to the next open
    /// tab or back to `Page::Overview`.
    pub(crate) fn retire_active_tab_if_empty(&mut self, cx: &mut Context<Self>) {
        if self.budget.is_some() || self.schedule_tab.is_some() {
            if self.page == Page::Budget && self.budget.is_none() {
                self.page = Page::Schedule;
            } else if self.page == Page::Schedule && self.schedule_tab.is_none() {
                self.page = Page::Budget;
            }
            return;
        }
        let Some(index) = self.active_tab.take() else {
            return;
        };
        self.project_editor = None;
        self.project_editor_dirty = false;
        self.active_scope = None;
        if index < self.tabs.len() {
            self.tabs.remove(index);
        }
        if !self.tabs.is_empty() {
            let next = index.min(self.tabs.len() - 1);
            self.activate_tab(next, cx);
        } else {
            self.page = Page::Overview;
            self.back = None;
        }
    }

    fn spawn_budget_window(&mut self, scope: DbScope, name: String, budget: Entity<Budget>, cx: &mut Context<Self>) {
        let weak = budget.downgrade();
        let home = cx.entity().downgrade();
        let os_title: SharedString = format!("Metra Presupuesto — {name}").into();
        let title_name: SharedString = name.clone().into();
        let win_scope = scope.clone();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(1220.), px(780.)), cx))),
            window_min_size: Some(size(px(900.), px(560.))),
            titlebar: Some(TitlebarOptions { title: Some(os_title), ..TitleBar::title_bar_options() }),
            ..Default::default()
        };
        let open = cx.open_window(options, move |window, cx| {
            let shell = cx.new(|cx| BudgetShell::new(win_scope, title_name, budget, home, cx));
            cx.new(|cx| Root::new(shell, window, cx))
        });
        cx.spawn(async move |this, cx| match open.await {
            Ok(handle) => {
                let _ = this.update(cx, |this, cx| {
                    this.budget_windows.push(DetachedBudget { scope, name, handle, budget: weak });
                    cx.notify();
                });
            }
            Err(error) => {
                tracing::warn!("detached budget window not opened: {error}");
                let _ = this.update(cx, |this, cx| {
                    this.status.say_error(format!("No se pudo abrir ventana separada: {error}"));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Docks a detached native Presupuesto window back into the main window's tab without reloading.
    pub(crate) fn dock_budget_window(&mut self, entity_id: EntityId, cx: &mut Context<Self>) {
        let Some(pos) = self.budget_windows.iter().position(|w| w.budget.entity_id() == entity_id) else {
            return;
        };
        let detached = self.budget_windows.remove(pos);
        let Some(budget) = detached.budget.upgrade() else {
            let handle = detached.handle;
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            });
            return;
        };
        // If a tab for this (scope, name) already exists, activate it without reloading and reattach `budget`.
        if let Some(tab_idx) = self.tabs.iter().position(|t| t.scope == detached.scope && t.name == detached.name) {
            self.activate_tab_mode(tab_idx, false, cx);
            if self.active_tab != Some(tab_idx) {
                // Active tab was busy; re-insert detached window entry and bail safely.
                self.budget_windows.push(detached);
                return;
            }
        } else {
            self.park_active_tab(cx);
            let id = self.next_tab_id;
            self.next_tab_id = self.next_tab_id.wrapping_add(1);
            self.tabs.push(crate::proyecto::tabs::ProjectTab::new_for_budget(id, detached.scope.clone(), detached.name));
            self.active_tab = Some(self.tabs.len() - 1);
            self.active_scope = Some(detached.scope);
        }
        // Defer closing the detached window so it succeeds even when triggered from a click inside
        // that same window (avoiding GPUI's re-entrant window borrow error).
        let handle = detached.handle;
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        });
        budget.update(cx, |b, _| b.reset_window_inputs());
        let from = self.page;
        self.attach_budget_to_active_tab(budget, from, cx);
        self.page = Page::Budget;
        self.status.say("Presupuesto acoplado en pestaña.");
        cx.notify();
    }

    /// Focuses an existing detached budget window for `(scope, name)` if one is open.
    pub(crate) fn focus_detached_budget(&self, scope: &DbScope, name: &str, cx: &mut App) -> bool {
        if let Some(win) = self.budget_windows.iter().find(|w| w.scope == *scope && w.name == name) {
            let _ = win.handle.update(cx, |_, window, _| window.activate_window());
            return true;
        }
        false
    }

    /// Closes detached budget windows matching a deleted namespace/database/project.
    pub(crate) fn close_detached_budgets_matching(&mut self, namespace: Option<&str>, database: Option<&str>, project: Option<&str>, cx: &mut App) {
        let mut i = self.budget_windows.len();
        while i > 0 {
            i -= 1;
            let w = &self.budget_windows[i];
            let ns_ok = namespace.is_none_or(|ns| w.scope.namespace() == ns);
            let db_ok = database.is_none_or(|db| w.scope.database() == db);
            let pr_ok = project.is_none_or(|name| w.name == name);
            if ns_ok && db_ok && pr_ok {
                let removed = self.budget_windows.remove(i);
                let _ = removed.handle.update(cx, |_, window, _| window.remove_window());
            }
        }
    }

    /// The saved project currently open, if any.
    pub(crate) fn current_project(&self) -> Option<&metra_conexion::proyecto::Project> {
        self.project_editor.as_ref()?.saved.as_ref()
    }

    /// Name of the saved project currently open, if any (falls back to the active tab's name when
    /// a detached budget was docked back without rebuilding the project form editor).
    pub(crate) fn open_project_name(&self) -> Option<&str> {
        self.current_project()
            .map(|project| project.name.as_str())
            .or_else(|| self.active_tab.and_then(|idx| self.tabs.get(idx)).map(|tab| tab.name.as_str()))
    }

    /// On the way out of the budget: the footer's TOTAL goes into the project's listing row, so
    /// Proyectos, Inicio and Catálogos show it at once. The row is written in the background and
    /// only when it differs (a reader writes nothing; a failure is retried next time).
    pub(crate) fn sync_project_total(&mut self, cx: &mut Context<Self>) {
        let Some(budget) = self.budget.as_ref() else {
            return;
        };
        let (name, total) = {
            let budget = budget.read(cx);
            (budget.project_name().to_owned(), budget.total())
        };
        let changed = match self.session.as_mut().and_then(|session| session.listed_project_mut(&name)) {
            Some(row) => {
                let changed = row.budget_total != Some(total);
                if changed {
                    row.budget_total = Some(total);
                }
                changed
            }
            // Not on the page the list shows: there is nothing to compare with, so write it.
            None => true,
        };
        if changed {
            budget.read(cx).store_project_total();
        }
    }
}
