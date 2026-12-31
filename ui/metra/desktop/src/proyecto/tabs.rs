//! AutoCAD-style multi-project tabs: each open project lives in its own `ProjectTab` pinned to
//! its `(namespace, database)` `DbScope`, while the leftmost non-closable «Inicio» tab lets the
//! user switch namespaces/databases and open additional projects without closing existing ones.

use gpui_kit::{
    assets::IconName,
    base::StyledExt,
    component::{
        ActiveTheme, Icon, Sizable,
        button::{Button, ButtonVariants},
    },
    prelude::FluentBuilder,
    *,
};
use metra_comun::scoped_db::DbScope;
use rust_i18n::t;

use crate::comun::tip;
use crate::inicio::{Home, Page};
use crate::proyecto::projects::ProjectEditor;

/// One open project tab. Keeps its loaded `Budget` / `Schedule` entities warm in RAM while the
/// tab stays open so switching between «Proyectos» and open tabs is instantaneous (0 ms, zero
/// remote DB round-trips, scroll/selection preserved). Closing the tab (`×`) drops everything
/// immediately and returns the freed RAM to Windows.
pub(crate) struct ProjectTab {
    pub(crate) id: u64,
    pub(crate) scope: DbScope,
    pub(crate) name: String,
    pub(crate) page: Page,
    pub(crate) budget: Option<Entity<crate::presupuesto::Budget>>,
    pub(crate) budget_sub: Option<Subscription>,
    pub(crate) schedule_tab: Option<Entity<ui_cronograma::Schedule>>,
    pub(crate) schedule_tab_sub: Option<Subscription>,
    pub(crate) project_editor: Option<ProjectEditor>,
    pub(crate) project_editor_dirty: bool,
    pub(crate) schedule_window: Option<crate::proyecto::schedule::ScheduleWindow>,
}

impl ProjectTab {
    pub(crate) fn new_for_budget(id: u64, scope: DbScope, name: String) -> Self {
        Self::new(id, scope, name, Page::Budget)
    }

    fn new(id: u64, scope: DbScope, name: String, page: Page) -> Self {
        Self {
            id,
            scope,
            name,
            page,
            budget: None,
            budget_sub: None,
            schedule_tab: None,
            schedule_tab_sub: None,
            project_editor: None,
            project_editor_dirty: false,
            schedule_window: None,
        }
    }
}

impl Home {
    /// Parks the currently active project tab (if any) back into `self.tabs[i]`, keeping its
    /// loaded `Budget` and `Schedule` entities warm in RAM so returning to it is instant with
    /// zero database/network reloads.
    pub(crate) fn park_active_tab(&mut self, cx: &mut Context<Self>) {
        let Some(index) = self.active_tab.take() else {
            return;
        };
        if self.budget.is_some() {
            self.sync_project_total(cx);
        }
        if let Some(tab) = self.tabs.get_mut(index) {
            if matches!(self.page, Page::Budget | Page::Schedule | Page::ProjectHome | Page::Project) {
                tab.page = self.page;
            }
            if let Some(name) = self.project_editor.as_ref().and_then(|e| e.saved.as_ref()).map(|p| p.name.clone()) {
                tab.name = name;
            }
            tab.budget = self.budget.take();
            tab.budget_sub = self.budget_sub.take();
            tab.schedule_tab = self.schedule_tab.take();
            tab.schedule_tab_sub = self.schedule_tab_sub.take();
            tab.project_editor = self.project_editor.take();
            tab.project_editor_dirty = std::mem::replace(&mut self.project_editor_dirty, false);
            tab.schedule_window = self.schedule_window.take();
        } else {
            self.budget = None;
            self.budget_sub = None;
            self.schedule_tab = None;
            self.schedule_tab_sub = None;
            self.project_editor = None;
            self.project_editor_dirty = false;
        }
        self.active_scope = None;
    }

    /// Switches to an already-open project tab, dropping the previous tab's RAM and loading the
    /// target tab's active module (`Budget` / `Schedule`) on demand.
    pub(crate) fn activate_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        self.activate_tab_mode(index, true, cx);
    }

    /// Like [`activate_tab`], optionally skipping automatic module load (used when docking a
    /// live detached `Budget` entity directly into the tab).
    pub(crate) fn activate_tab_mode(&mut self, index: usize, load_module: bool, cx: &mut Context<Self>) {
        if self.status.busy || self.budget.as_ref().is_some_and(|b| b.read(cx).is_busy()) || self.schedule_is_busy(cx) {
            return;
        }
        if index >= self.tabs.len() {
            return;
        }
        if self.active_tab == Some(index) {
            if !matches!(self.page, Page::Budget | Page::Schedule | Page::ProjectHome | Page::Project) {
                self.page = self.tabs[index].page;
                self.back = None;
                cx.notify();
            }
            return;
        }
        let leaving = self.page;
        self.park_active_tab(cx);
        self.release_page_caches(leaving, cx);
        let tab = &mut self.tabs[index];
        self.budget = tab.budget.take();
        self.budget_sub = tab.budget_sub.take();
        self.schedule_tab = tab.schedule_tab.take();
        self.schedule_tab_sub = tab.schedule_tab_sub.take();
        self.project_editor = tab.project_editor.take();
        self.project_editor_dirty = std::mem::replace(&mut tab.project_editor_dirty, false);
        self.schedule_window = tab.schedule_window.take();
        self.active_scope = Some(tab.scope.clone());
        self.active_tab = Some(index);
        let target_page = tab.page;
        self.page = target_page;
        self.back = None;
        self.form = None;
        if load_module {
            match target_page {
                Page::Budget if self.budget.is_none() => {
                    self.open_budget(cx);
                    return;
                }
                Page::Schedule if self.schedule_tab.is_none() => {
                    self.open_schedule(false, cx);
                    return;
                }
                _ => {}
            }
        }
        cx.notify();
    }

    /// Switches to the Start («Inicio / Proyectos») tab while keeping all project tabs open
    /// (with zero heavy RAM retained for parked tabs).
    pub(crate) fn switch_to_start_tab(&mut self, page: Page, cx: &mut Context<Self>) {
        if self.status.busy || self.budget.as_ref().is_some_and(|b| b.read(cx).is_busy()) || self.schedule_is_busy(cx) {
            return;
        }
        let leaving = self.page;
        self.park_active_tab(cx);
        if leaving != page {
            self.release_page_caches(leaving, cx);
        }
        self.page = page;
        self.back = None;
        self.form = None;
        cx.notify();
    }

    /// Opens `name` inside `scope` as a tab, or activates its existing tab if already open.
    pub(crate) fn open_or_activate_project_tab(&mut self, scope: DbScope, name: String, editor: ProjectEditor, target_page: Page, cx: &mut Context<Self>) {
        if let Some(existing) = self.tabs.iter().position(|tab| tab.scope == scope && tab.name == name) {
            let prev_page = self.tabs[existing].page;
            self.activate_tab(existing, cx);
            if self.active_tab != Some(existing) {
                return;
            }
            let mut editor = editor;
            if target_page == Page::Project && matches!(prev_page, Page::Budget | Page::Schedule | Page::ProjectHome) {
                editor.return_to = Some(prev_page);
            } else if let Some(tab) = self.tabs.get_mut(existing) {
                tab.page = target_page;
            }
            self.project_editor = Some(editor);
            self.page = target_page;
            cx.notify();
            return;
        }
        let leaving = self.page;
        self.park_active_tab(cx);
        self.release_page_caches(leaving, cx);
        let id = self.next_tab_id;
        self.next_tab_id = self.next_tab_id.wrapping_add(1);
        self.tabs.push(ProjectTab::new(id, scope.clone(), name, target_page));
        let index = self.tabs.len() - 1;
        self.active_tab = Some(index);
        self.active_scope = Some(scope);
        self.project_editor = Some(editor);
        self.project_editor_dirty = false;
        self.budget = None;
        self.budget_sub = None;
        self.schedule_tab = None;
        self.schedule_tab_sub = None;
        self.schedule_window = None;
        self.page = target_page;
        self.back = None;
        cx.notify();
    }

    /// True when the active project tab in the main window matches `(scope, name)`.
    pub(crate) fn is_active_project(&self, scope: &DbScope, name: &str) -> bool {
        self.active_tab
            .and_then(|i| self.tabs.get(i))
            .is_some_and(|tab| &tab.scope == scope && tab.name == name)
    }

    /// Evicts any open Turso database handles no longer needed by the active session, open tabs,
    /// or detached budget windows so closed databases immediately release page cache RAM.
    pub(crate) fn evict_idle_databases(&self) {
        let Some(session) = &self.session else {
            return;
        };
        let mut keep = Vec::with_capacity(self.tabs.len() + self.budget_windows.len() + 2);
        if let Some(scope) = session.current_scope() {
            keep.push(scope);
        }
        if let Some(scope) = &self.active_scope
            && !keep.contains(scope)
        {
            keep.push(scope.clone());
        }
        for tab in &self.tabs {
            if !keep.contains(&tab.scope) {
                keep.push(tab.scope.clone());
            }
        }
        for detached in &self.budget_windows {
            if !keep.contains(&detached.scope) {
                keep.push(detached.scope.clone());
            }
        }
        let shared = session.shared_scope().clone();
        self.runtime.spawn(async move {
            shared.evict_except(&keep).await;
        });
    }

    /// Closes tab `index` and releases its budget/schedule RAM immediately.
    pub(crate) fn close_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        self.close_tab_inner(index, true, cx);
    }

    fn close_tab_inner(&mut self, index: usize, persist_total: bool, cx: &mut Context<Self>) {
        if self.status.busy || index >= self.tabs.len() {
            return;
        }
        if self.active_tab == Some(index) {
            if self.budget.as_ref().is_some_and(|b| b.read(cx).is_busy()) || self.schedule_is_busy(cx) {
                return;
            }
            if persist_total {
                self.sync_project_total(cx);
            }
            metra_app::impresion::stop_preview_server();
            self.budget = None;
            self.budget_sub = None;
            self.project_editor = None;
            self.project_editor_dirty = false;
            self.close_schedule(cx);
            self.tabs.remove(index);
            self.active_tab = None;
            self.active_scope = None;
            if !self.tabs.is_empty() {
                let next = index.min(self.tabs.len() - 1);
                self.activate_tab(next, cx);
            } else {
                self.page = Page::Overview;
                self.back = None;
                cx.notify();
            }
            self.evict_idle_databases();
            self.reclaim_ram_deferred(cx);
            return;
        }
        // Parked tab: persist total (unless deleted), close detached schedule window and drop all RAM.
        if let Some(budget) = self.tabs[index].budget.take()
            && persist_total
        {
            budget.read(cx).store_project_total();
        }
        if let Some(window) = self.tabs[index].schedule_window.take() {
            let _ = window.handle.update(cx, |_, win, _| win.remove_window());
        }
        self.tabs.remove(index);
        if let Some(active) = self.active_tab.as_mut()
            && *active > index
        {
            *active -= 1;
        }
        self.evict_idle_databases();
        self.reclaim_ram_deferred(cx);
        cx.notify();
    }

    /// Reclaims freed RAM back to Windows *after* GPUI finishes its entity drop pass, purging both
    /// the UI thread's mimalloc heap and the Tokio worker threads' delayed-free heaps (where
    /// the database deserialized the `BudgetSnapshot`).
    pub(crate) fn reclaim_ram_deferred(&self, cx: &mut App) {
        metra_app::reclaim_ram_deferred(&self.runtime, cx);
    }

    /// Drops every open project tab and detached budget window (on disconnect/quit) and returns
    /// total-saving futures so `close_session` can flush them before shutting down the database.
    pub(crate) fn drain_all_tabs(&mut self, cx: &mut App) -> Vec<std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>> {
        let mut savers: Vec<std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>> = Vec::new();
        if let Some(budget) = self.budget.take() {
            savers.push(Box::pin(budget.read(cx).project_total_saver()));
        }
        for detached in self.budget_windows.drain(..) {
            if let Some(budget) = detached.budget.upgrade() {
                savers.push(Box::pin(budget.read(cx).project_total_saver()));
            }
            let _ = detached.handle.update(cx, |_, window, _| window.remove_window());
        }
        self.budget_sub = None;
        self.project_editor = None;
        self.project_editor_dirty = false;
        self.schedule_tab = None;
        self.schedule_tab_sub = None;
        if let Some(win) = self.schedule_window.take() {
            let _ = win.handle.update(cx, |_, window, _| window.remove_window());
        }
        self.active_tab = None;
        self.active_scope = None;
        for mut tab in self.tabs.drain(..) {
            if let Some(budget) = tab.budget.take() {
                savers.push(Box::pin(budget.read(cx).project_total_saver()));
            }
            if let Some(win) = tab.schedule_window.take() {
                let _ = win.handle.update(cx, |_, window, _| window.remove_window());
            }
        }
        savers
    }

    /// Closes any tabs belonging to a deleted namespace, database, or project in one pass
    /// without activating intermediate tabs or aborting mid-loop when `status.busy` toggles.
    pub(crate) fn close_tabs_matching(&mut self, namespace: Option<&str>, database: Option<&str>, project: Option<&str>, cx: &mut Context<Self>) {
        let matches = |tab: &ProjectTab| {
            let ns_ok = namespace.is_none_or(|ns| tab.scope.namespace() == ns);
            let db_ok = database.is_none_or(|db| tab.scope.database() == db);
            let pr_ok = project.is_none_or(|name| tab.name == name);
            ns_ok && db_ok && pr_ok
        };
        self.close_detached_budgets_matching(namespace, database, project, cx);
        let mut closed_active = false;
        let mut removed_any = false;
        let mut i = self.tabs.len();
        while i > 0 {
            i -= 1;
            if !matches(&self.tabs[i]) {
                continue;
            }
            removed_any = true;
            if self.active_tab == Some(i) {
                closed_active = true;
                metra_app::impresion::stop_preview_server();
                self.budget = None;
                self.budget_sub = None;
                self.project_editor = None;
                self.project_editor_dirty = false;
                self.close_schedule(cx);
                self.active_tab = None;
                self.active_scope = None;
            } else if let Some(active) = self.active_tab
                && i < active
            {
                self.active_tab = Some(active - 1);
            }
            let mut tab = self.tabs.remove(i);
            if let Some(win) = tab.schedule_window.take() {
                let _ = win.handle.update(cx, |_, window, _| window.remove_window());
            }
        }
        if !removed_any {
            return;
        }
        if closed_active {
            if !self.tabs.is_empty() {
                let next = self.tabs.len() - 1;
                self.activate_tab(next, cx);
            } else {
                self.page = Page::Overview;
                self.back = None;
                cx.notify();
            }
        } else {
            cx.notify();
        }
        self.evict_idle_databases();
        self.reclaim_ram_deferred(cx);
    }

    /// AutoCAD-style project tab bar rendered directly under the window title bar when connected
    /// and at least one project tab is open.
    pub(crate) fn project_tabs_bar(&self, cx: &mut Context<Self>) -> Option<Div> {
        if self.session.is_none() || self.tabs.is_empty() {
            return None;
        }
        let theme = cx.theme();
        let (bar_bg, active_bg, border, fg, muted, accent, hover_bg) = (
            theme.tab_bar,
            theme.background,
            theme.border,
            theme.foreground,
            theme.muted_foreground,
            theme.primary,
            theme.muted,
        );
        let start_active = self.active_tab.is_none();
        let multi_scope = self.tabs.len() > 1 && self.tabs.iter().any(|t| t.scope != self.tabs[0].scope);

        let start_tab = div()
            .id("project-tab-start")
            .flex()
            .items_center()
            .gap_1p5()
            .h_full()
            .px_3()
            .border_r_1()
            .border_color(border)
            .text_xs()
            .cursor_pointer()
            .map(|el| {
                if start_active {
                    el.bg(active_bg).text_color(fg).font_semibold().border_t_2().border_color(accent)
                } else {
                    el.text_color(muted).hover(move |s| s.bg(hover_bg).text_color(fg))
                }
            })
            .child(Icon::new(IconName::House).size_3p5().flex_none())
            .child(t!("nav.projects").to_string())
            .tooltip(tip("Inicio / Explorador de namespaces, bases y proyectos"))
            .on_click(cx.listener(|this, _, _, cx| this.switch_to_start_tab(Page::Overview, cx)));

        let mut strip = div()
            .id("project-tabs-strip")
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .overflow_x_scroll()
            .child(start_tab);

        for (index, tab) in self.tabs.iter().enumerate() {
            let active = self.active_tab == Some(index);
            let tab_page = if active { self.page } else { tab.page };
            let icon = match tab_page {
                Page::Budget => IconName::Calculator,
                Page::Schedule => IconName::ChartGantt,
                _ => IconName::Building2,
            };
            let title = if active {
                self.open_project_name().unwrap_or(&tab.name).to_owned()
            } else {
                tab.name.clone()
            };
            let scope_badge = format!("{}/{}", tab.scope.namespace(), tab.scope.database());
            let hint = format!("{title}\n{scope_badge}");
            let tab_el = div()
                .id(("project-tab", tab.id))
                .flex()
                .items_center()
                .gap_1p5()
                .h_full()
                .max_w(px(260.))
                .pl_3()
                .pr_1p5()
                .border_r_1()
                .border_color(border)
                .text_xs()
                .cursor_pointer()
                .map(|el| {
                    if active {
                        el.bg(active_bg).text_color(fg).font_semibold().border_t_2().border_color(accent)
                    } else {
                        el.text_color(muted).hover(move |s| s.bg(hover_bg).text_color(fg))
                    }
                })
                .tooltip(tip(hint))
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |this, _, _, cx| {
                        this.close_tab(index, cx);
                    }),
                )
                .on_click(cx.listener(move |this, _, _, cx| this.activate_tab(index, cx)))
                .child(Icon::new(icon).size_3p5().flex_none())
                .child(div().truncate().min_w_0().child(title))
                .when(multi_scope || !active, |el| {
                    el.child(
                        div()
                            .px_1p5()
                            .py_0p5()
                            .rounded_sm()
                            .bg(hover_bg)
                            .text_color(muted)
                            .text_xs()
                            .flex_none()
                            .child(scope_badge),
                    )
                })
                .when(active && tab_page == Page::Budget, |el| {
                    el.child(
                        Button::new(("project-tab-popout", tab.id))
                            .ghost()
                            .xsmall()
                            .icon(metra_ui::estilo::icons::POPOUT)
                            .tooltip("Abrir presupuesto en ventana separada")
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.detach_active_budget(cx);
                            })),
                    )
                })
                .child(
                    Button::new(("project-tab-close", tab.id))
                        .ghost()
                        .xsmall()
                        .icon(IconName::Close)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.close_tab(index, cx);
                        })),
                );
            strip = strip.child(tab_el);
        }

        let add_btn = Button::new("project-tab-add")
            .ghost()
            .xsmall()
            .icon(IconName::Plus)
            .tooltip("Abrir otro proyecto (elegir namespace / base de datos)")
            .on_click(cx.listener(|this, _, _, cx| this.switch_to_start_tab(Page::Overview, cx)));

        Some(
            div()
                .w_full()
                .h(px(32.))
                .flex()
                .items_center()
                .bg(bar_bg)
                .border_b_1()
                .border_color(border)
                .child(strip)
                .child(div().px_1p5().flex_none().child(add_btn)),
        )
    }
}
