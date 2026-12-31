//! «Catálogos»: the lists every project of the database shares (inputs, partidas, unified
//! indices, units, steel bars), next to Proyectos once a database is open (`navigate` reads it).
//! Each row says how many projects and partidas use it; the list shows the used rows, the
//! unused or all, and rows are made, edited and deleted here, one or several at once (marked
//! with Ctrl+click, by dragging or Ctrl+A, as in a spreadsheet). Once clicked the list takes the
//! keys of the budget's lists (`marks::keyed`): ↑ ↓ pick, Enter edits, Supr deletes, Ins makes a
//! row. A change reaches every project, so a used row asks first and says how far it goes; the
//! open budget reads itself again afterwards.
//!
//! - `mod.rs`: the state, reading the rows, saving a change, deleting and «Limpiar BD».
//! - `form`: the row being made or edited.
//! - `table`: the page drawn (bar, tabs, search, rows and their menu).
//! - `indices`: the unified indices from a file (guide, template, import, month).

use metra_presupuesto::CatalogStore;
mod form;
mod indices;
mod table;

use gpui_kit::{
    assets::IconName,
    component::{
        WindowExt,
        button::ButtonVariant,
        input::InputState,
        menu::{PopupMenu, PopupMenuItem},
    },
    *,
};
use metra_comun::RecordId;
use metra_presupuesto::formula::indices::IndexFile;
use metra_presupuesto::catalogs::{CatalogChange, CatalogEntry, CatalogList, CleanReport, Usage};
use rust_i18n::t;

use crate::comun::{
    marks::{KeyedOwner, Marks},
    on_tokio,
};
use crate::inicio::{Home, Page};

use form::CatalogForm;

/// What an async read must still match when it answers, so a slow one from another view is dropped.
#[derive(Clone, Copy, PartialEq, Eq)]
struct View {
    list: CatalogList,
    shown: Usage,
    page: usize,
}

/// What the screen keeps: whether a specific catalog is open (or the clean hub overview), the
/// list on screen, what is searched, the rows read, the ones marked and the inline editor.
pub(crate) struct Catalogs {
    /// `false` = clean Catálogos hub (zero DB queries); `true` = active catalog table.
    pub(crate) open: bool,
    pub(crate) list: CatalogList,
    pub(crate) query: Entity<InputState>,
    pub(crate) rows: Vec<CatalogEntry>,
    /// Current 0-based page shown.
    pub(crate) page: usize,
    /// Exact total matching rows in the database for the current filter/search.
    pub(crate) total: usize,
    /// There are more pages after the current one.
    pub(crate) more: bool,
    /// Which rows are shown: the used ones (the default), or all.
    usage: Usage,
    /// Which rows the last read asked for.
    shown: Usage,
    pub(super) marks: Marks,
    form: Option<CatalogForm>,
    /// A file of indices whose values wait for their month, and the field it is typed in.
    month: Option<(IndexFile, Entity<InputState>, Subscription)>,
    /// Monotonic generation counter to drop stale out-of-order async page responses.
    load_gen: u64,
    /// True while a catalog page is being fetched asynchronously (never freezes the rest of the app).
    pub(crate) loading: bool,
    /// The next read keeps the message: it words a change just saved, not how many rows came.
    pub(super) keep_message: bool,
    /// The rows' focus: once clicked they take the keys.
    focus: FocusHandle,
    /// The list's scroll, moved by a drag that reaches its edge.
    scroll: UniformListScrollHandle,
}

impl Catalogs {
    pub(crate) fn new(window: &mut Window, cx: &mut App) -> Self {
        Self {
            open: false,
            list: CatalogList::Inputs,
            query: cx.new(|cx| InputState::new(window, cx).placeholder(t!("catalogs.search_hint"))),
            rows: Vec::new(),
            page: 0,
            total: 0,
            more: false,
            usage: Usage::Used,
            shown: Usage::Used,
            marks: Marks::default(),
            form: None,
            month: None,
            load_gen: 0,
            loading: false,
            keep_message: false,
            focus: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
        }
    }

    /// Lets the rows read go when the page closes or returns to the hub: frees memory immediately.
    pub(crate) fn let_go(&mut self) {
        self.open = false;
        self.loading = false;
        self.load_gen = self.load_gen.wrapping_add(1);
        self.rows = Vec::new();
        self.page = 0;
        self.total = 0;
        self.more = false;
        self.close_panels();
    }

    /// Closes the inline row editor: replacing starts a different panel on the same list.
    pub(super) fn close_form(&mut self) {
        self.form = None;
    }

    /// Unmarks the rows and closes the inline editor and the month asked.
    fn close_panels(&mut self) {
        self.marks = Marks::default();
        self.form = None;
        self.month = None;
    }

    fn view(&self) -> View {
        View { list: self.list, shown: self.shown, page: self.page }
    }
}

/// The icon of a catalog, also used by the trail's pages menu.
pub(crate) fn icon(list: CatalogList) -> IconName {
    match list {
        CatalogList::Inputs => IconName::Layers,
        CatalogList::Items => IconName::FileText,
        CatalogList::Indices => IconName::Calculator,
        CatalogList::Units => IconName::BookOpen,
        CatalogList::Bars => IconName::Building2,
    }
}

/// The catalogue picker in the trail (the budget's own spine): overview + all 5 lists.
pub(crate) fn pages_menu(home: &Entity<Home>, mut menu: PopupMenu, cx: &App) -> PopupMenu {
    let (is_open, current) = {
        let catalogs = &home.read(cx).catalogs;
        (catalogs.open, catalogs.list)
    };
    {
        let home = home.clone();
        menu = menu.item(PopupMenuItem::new(t!("catalogs.hub_crumb")).icon(IconName::BookOpen).checked(!is_open).on_click(move |_, _, cx| {
            home.update(cx, |this, cx| {
                if !this.status.busy && this.catalogs.open {
                    this.catalogs.let_go();
                    metra_ui::files::trim_working_set();
                    cx.notify();
                }
            });
        }));
    }
    menu = menu.separator();
    for list in CatalogList::ALL {
        let home = home.clone();
        menu = menu.item(PopupMenuItem::new(t!(format!("catalogs.{}", list.key()))).icon(icon(list)).checked(is_open && list == current).on_click(move |_, _, cx| {
            home.update(cx, |this, cx| {
                if !this.status.busy && (!this.catalogs.open || this.catalogs.list != list) {
                    this.show_catalog(list, cx);
                }
            });
        }));
    }
    menu.min_w(px(220.))
}

impl Home {
    pub(super) fn show_catalog(&mut self, list: CatalogList, cx: &mut Context<Self>) {
        self.catalogs.open = true;
        self.catalogs.list = list;
        self.catalogs.rows.clear();
        self.catalogs.page = 0;
        self.catalogs.total = 0;
        self.catalogs.more = false;
        self.catalogs.close_panels();
        self.load_catalog(cx);
    }

    /// Reads the list again after a change, keeping `message` (what the change did) over the
    /// count the read would show.
    fn reload_saying(&mut self, message: String, cx: &mut Context<Self>) {
        self.load_catalog_page(self.catalogs.page, cx);
        self.catalogs.keep_message = self.catalogs.loading;
        self.status.say(message);
    }

    /// Moves to `page` (0-based) and loads it asynchronously.
    pub(super) fn go_catalog_page(&mut self, page: usize, cx: &mut Context<Self>) {
        if self.status.busy {
            return;
        }
        self.catalogs.marks.clear();
        self.catalogs.form = None;
        self.catalogs.scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.load_catalog_page(page, cx);
    }

    /// The rows as drawn, for the keys and a drag.
    fn catalog_order(&self) -> Vec<RecordId> {
        self.catalogs.rows.iter().map(|row| row.id.clone()).collect()
    }

    /// A key picked `id`: the list scrolls to it.
    fn reveal_catalog_row(&self, id: &RecordId) {
        if let Some(at) = self.catalogs.rows.iter().position(|row| row.id == *id) {
            let offset = usize::from(self.catalogs.form.as_ref().is_some_and(|f| f.is_new()));
            self.catalogs.scroll.scroll_to_item(at + offset, ScrollStrategy::Nearest);
        }
    }

    /// The user may change the catalogs (not a Viewer, not a project user) and nothing runs.
    pub(super) fn may_edit_catalogs(&self) -> bool {
        !self.status.busy && !self.catalogs.loading && self.session.as_ref().is_some_and(|session| session.may_edit_catalogs())
    }

    /// Reads page 0 of the shown usage of the list on screen for what is typed.
    pub(crate) fn load_catalog(&mut self, cx: &mut Context<Self>) {
        self.load_catalog_page(0, cx);
    }

    /// Reads `page` (0-based) of the shown usage of the list on screen for what is typed; a slower
    /// answer for a view the user already left is dropped. Runs locally without setting global
    /// `status.busy` so navigation, tabs, search and back never freeze.
    fn load_catalog_page(&mut self, page: usize, cx: &mut Context<Self>) {
        let Some(session) = self.session.clone() else {
            return;
        };
        let usage = self.catalogs.usage;
        let (list, typed) = (self.catalogs.list, self.catalogs.query.read(cx).value().to_string());
        self.catalogs.shown = usage;
        self.catalogs.page = page;
        self.catalogs.load_gen = self.catalogs.load_gen.wrapping_add(1);
        let generation = self.catalogs.load_gen;
        let view = self.catalogs.view();
        self.catalogs.loading = true;
        cx.notify();
        let runtime = self.runtime.clone();
        cx.spawn(async move |this, cx| {
            let result = on_tokio(&runtime, async move { session.call(|| session.catalog(list, &typed, usage, page)).await }).await;
            let _ = this.update(cx, |state, cx| {
                if state.catalogs.load_gen != generation {
                    return;
                }
                state.catalogs.loading = false;
                let keep = std::mem::take(&mut state.catalogs.keep_message);
                match result {
                    Ok(_) if state.catalogs.view() != view => {}
                    Ok(loaded) => {
                        if !keep {
                            state.status.say(t!("catalogs.found", count = loaded.total));
                        }
                        let shown: rustc_hash::FxHashSet<&RecordId> = loaded.rows.iter().map(|row| &row.id).collect();
                        state.catalogs.marks.retain(|id| shown.contains(id));
                        state.catalogs.rows = loaded.rows;
                        state.catalogs.total = loaded.total;
                        state.catalogs.page = loaded.page;
                        state.catalogs.more = loaded.more;
                    }
                    Err(error) => {
                        tracing::warn!("catalog not read: {error}");
                        state.status.say_error(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Saves `change` for every project, then reads the list again and, when a budget is open,
    /// the budget too (its names, units or rows may have changed). `done` words the outcome
    /// from how many rows a delete took.
    pub(super) fn change_catalog(&mut self, change: CatalogChange, done: impl FnOnce(usize) -> String + 'static, cx: &mut Context<Self>) {
        if self.status.busy {
            return;
        }
        let Some(session) = self.session.clone() else {
            return;
        };
        // A new row may be one nothing uses yet: the list shows all so it stays in sight.
        let new_row = matches!(
            change,
            CatalogChange::SaveInput { id: None, .. }
                | CatalogChange::SaveItem { id: None, .. }
                | CatalogChange::SaveIndex { id: None, .. }
                | CatalogChange::SaveUnit { id: None, .. }
                | CatalogChange::SaveBar { id: None, .. }
        );
        self.begin(t!("catalogs.saving"), cx);
        let runtime = self.runtime.clone();
        cx.spawn(async move |this, cx| {
            let result = on_tokio(&runtime, async move { session.call(|| session.change_catalog(change.clone())).await }).await;
            let _ = this.update(cx, |state, cx| {
                state.status.busy = false;
                match result {
                    Ok(count) => {
                        state.catalogs.close_panels();
                        if new_row && state.catalogs.usage == Usage::Used {
                            state.catalogs.usage = Usage::All;
                            state.catalogs.page = 0;
                        }
                        if let Some(budget) = &state.budget {
                            budget.update(cx, |budget, cx| budget.reload(cx));
                        }
                        state.invalidate_scope_tabs_and_detached(cx);
                        state.reload_saying(done(count), cx);
                    }
                    Err(error) => {
                        tracing::warn!("catalog not changed: {error}");
                        state.status.say_error(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// How far a change of rows that `uses` uses in `projects` projects goes, in words.
    fn reach(&self, uses: u32, projects: u32) -> String {
        let list = self.catalogs.list.key();
        match self.catalogs.list.per_project() {
            true => t!(format!("catalogs.reach_{list}"), uses = uses, projects = projects).to_string(),
            false => t!(format!("catalogs.reach_{list}"), uses = uses).to_string(),
        }
    }

    /// Deletes the row `id`, or every marked row when it is one of them, behind one dialog that
    /// counts them and says what they take with them.
    fn delete_catalog_rows(&mut self, id: &RecordId, window: &mut Window, cx: &mut Context<Self>) {
        if !self.may_edit_catalogs() {
            return;
        }
        let list = self.catalogs.list;
        let ids = self.catalogs.marks.with(id);
        let rows: Vec<&CatalogEntry> = self.catalogs.rows.iter().filter(|row| ids.contains(&row.id)).collect();
        let used = rows.iter().filter(|row| row.uses > 0).count();
        let uses = rows.iter().map(|row| row.uses).sum::<u32>();
        let projects = rows.iter().map(|row| row.projects).max().unwrap_or(0);
        let count = ids.len();
        let key = list.key();
        let warning = match used {
            0 => t!("catalogs.delete_unused", count = count).to_string(),
            _ => t!(format!("catalogs.delete_{key}"), count = count, used = used, reach = self.reach(uses, projects)).to_string(),
        };
        let change = CatalogChange::Delete { list, ids };
        let weak = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let (weak, change) = (weak.clone(), change.clone());
            dialog.title(t!("catalogs.delete_title", count = count)).description(warning.clone()).confirm().ok_text(t!("catalogs.delete")).ok_variant(ButtonVariant::Danger).on_ok(move |_, _, cx| {
                let change = change.clone();
                let done = move |left: usize| match left < count {
                    true => t!("catalogs.deleted_kept", count = left, kept = count - left).to_string(),
                    false => t!("catalogs.deleted", count = left).to_string(),
                };
                let _ = weak.update(cx, |state, cx| state.change_catalog(change, done, cx));
                true
            })
        });
    }

    /// «Limpiar BD» from Proyectos: one direct, destructive action over every catalog.
    pub(super) fn ask_clean_db(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.may_edit_catalogs() {
            return;
        }
        let weak = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let weak = weak.clone();
            dialog.title(t!("optimize.clean_title")).description(t!("optimize.clean_hint").to_string()).confirm().ok_text(t!("optimize.clean")).ok_variant(ButtonVariant::Danger).on_ok(
                move |_, window, cx| {
                    let _ = weak.update(cx, |state, cx| state.clean_db(window, cx));
                    true
                },
            )
        });
    }

    fn clean_db(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.session.clone() else { return };
        self.begin(t!("optimize.clean_working"), cx);
        let runtime = self.runtime.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = on_tokio(&runtime, async move { session.call(|| session.clean_catalogs()).await }).await;
            let _ = this.update_in(cx, |state, window, cx| {
                state.status.busy = false;
                match result {
                    Ok(report) => {
                        let summary = format_clean_report(report);
                        state.catalogs.close_panels();
                        if let Some(budget) = &state.budget {
                            budget.update(cx, |budget, cx| budget.reload(cx));
                        }
                        state.invalidate_scope_tabs_and_detached(cx);
                        if state.page == Page::Catalogs {
                            state.reload_saying(summary.clone(), cx);
                        } else {
                            state.status.say(summary.clone());
                        }
                        window.open_alert_dialog(cx, move |dialog, _, _| {
                            dialog.title(t!("optimize.clean_done_title")).description(summary.clone())
                        });
                    }
                    Err(error) => {
                        tracing::warn!("catalogs not cleaned: {error}");
                        state.status.say_error(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn invalidate_scope_tabs_and_detached(&mut self, cx: &mut App) {
        let Some(scope) = self.session.as_ref().and_then(|s| s.current_scope()) else {
            return;
        };
        for tab in &mut self.tabs {
            if tab.scope == scope {
                tab.budget = None;
                tab.budget_sub = None;
                tab.schedule_tab = None;
                tab.schedule_tab_sub = None;
            }
        }
        for detached in &self.budget_windows {
            if detached.scope == scope
                && let Some(b) = detached.budget.upgrade()
            {
                b.update(cx, |b, cx| b.reload(cx));
            }
        }
    }
}

/// Formats a clear human-readable breakdown of what «Limpiar BD» removed.
fn format_clean_report(report: CleanReport) -> String {
    let total = report.total();
    if total == 0 {
        return t!("optimize.cleaned_none").to_string();
    }
    let mut parts = Vec::new();
    if report.inputs > 0 {
        parts.push(t!("optimize.cleaned_inputs", count = report.inputs).to_string());
    }
    if report.items > 0 {
        parts.push(t!("optimize.cleaned_items", count = report.items).to_string());
    }
    if report.indices > 0 {
        parts.push(t!("optimize.cleaned_indices", count = report.indices).to_string());
    }
    if report.units > 0 {
        parts.push(t!("optimize.cleaned_units", count = report.units).to_string());
    }
    t!("optimize.cleaned_detail", count = total, detail = parts.join(", ")).to_string()
}

/// The catalog's rows take the keys as the budget's lists (`marks::keyed`).
impl KeyedOwner for Home {
    fn editing(&self) -> bool {
        self.catalogs.form.is_some()
    }

    fn locked(&self) -> bool {
        !self.may_edit_catalogs()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use gpui_kit::TestAppContext;
    use metra_presupuesto::{BudgetChange, ItemKind};
    use metra_conexion::proyecto::Project;
        use metra_presupuesto::{BudgetStore, catalogs::{CatalogList, Usage}};

    use crate::conexion::server::ServerSession;
    use crate::inicio::{
        Page,
        tests::{open, settle},
    };

    /// The catalogs screen: a unit made from the form, the unused ones alone, several marked by
    /// dragging and deleted behind one dialog (the used one stays), and a used partida renamed
    /// after the dialog that says how far it goes.
    #[gpui_kit::test]
    fn the_catalogs_are_made_marked_and_deleted(cx: &mut TestAppContext) {
        let runtime = Arc::new(tokio::runtime::Runtime::new().unwrap());
        let path = crate::comun::test_path("catalogs_crud.server");
        let session = runtime.block_on(async {
            let mut session = ServerSession::local(path, true).await.unwrap();
            session.create_namespace("test".into()).await.unwrap();
            session.create_database("obras".into()).await.unwrap();
            session.save_project(None, Project::new("Colegio").unwrap()).await.unwrap();
            let repo = session.budget("Colegio").await.unwrap();
            repo.apply(BudgetChange::SaveItem { id: None, parent: None, kind: ItemKind::Item, code: None, name: "Muro".into(), unit: "m2".into(), productivity: 8. }).await.unwrap();
            session
        });
        let view = open(cx, runtime);
        view.update(cx, |home, _, cx| {
            home.session = Some(session);
            home.navigate(Page::Catalogs, cx);
        });
        settle(cx, view, |home| !home.status.busy);

        // A new unit from the form.
        view.update(cx, |home, _, cx| home.show_catalog(CatalogList::Units, cx));
        settle(cx, view, |home| !home.status.busy && !home.catalogs.loading);
        view.update(cx, |home, window, cx| {
            home.open_catalog_form(None, window, cx);
            let field = home.catalogs.form.as_ref().unwrap().fields[0].clone();
            field.update(cx, |field, cx| field.set_value("pie2", window, cx));
        });
        view.draw(cx);
        view.update(cx, |home, window, cx| home.save_catalog_form(window, cx));
        settle(cx, view, |home| !home.status.busy && !home.catalogs.loading && home.catalogs.rows.iter().any(|row| row.name == "pie2"));
        view.draw(cx);

        // Only the unused: pie2 alone (m2 is the partida's).
        view.update(cx, |home, _, cx| {
            home.catalogs.usage = Usage::Unused;
            home.load_catalog(cx);
        });
        settle(cx, view, |home| !home.status.busy && !home.catalogs.loading);
        let names = view.home(cx).read_with(cx, |home, _| home.catalogs.rows.iter().map(|row| row.name.clone()).collect::<Vec<_>>());
        assert_eq!(names, ["pie2"]);

        // Both units marked, one dialog: the used one stays.
        view.update(cx, |home, _, cx| {
            home.catalogs.usage = Usage::All;
            home.load_catalog(cx);
        });
        settle(cx, view, |home| !home.status.busy && !home.catalogs.loading);

        // The rows take the keys once focused: Ins opens the form, Ctrl+A marks all, Esc none.
        view.update(cx, |home, window, cx| window.focus(&home.catalogs.focus, cx));
        view.draw(cx);
        cx.simulate_keystrokes(view.any(), "insert");
        assert!(view.home(cx).read_with(cx, |home, _| home.catalogs.form.is_some()), "Ins makes a row");
        view.update(cx, |home, window, cx| {
            home.catalogs.form = None;
            window.focus(&home.catalogs.focus, cx);
        });
        view.draw(cx);
        cx.simulate_keystrokes(view.any(), "ctrl-a");
        assert_eq!(view.home(cx).read_with(cx, |home, _| home.catalogs.marks.rows.len()), 2, "Ctrl+A marks every row");
        cx.simulate_keystrokes(view.any(), "escape");
        assert!(view.home(cx).read_with(cx, |home, _| home.catalogs.marks.rows.is_empty()), "Esc marks none");

        view.update(cx, |home, window, cx| {
            let ids: Vec<_> = home.catalogs.rows.iter().map(|row| row.id.clone()).collect();
            let order = ids.clone();
            home.catalogs.marks.press(&ids[0], false);
            home.catalogs.marks.drag_to(ids.last().unwrap(), || order);
            assert_eq!(home.catalogs.marks.rows.len(), 2, "dragging marks both");
            home.delete_catalog_rows(&ids[0], window, cx);
        });
        view.draw(cx);
        cx.simulate_keystrokes(view.any(), "enter");
        settle(cx, view, |home| !home.status.busy && home.catalogs.rows.len() == 1);
        assert!(view.home(cx).read_with(cx, |home, _| !home.status.error && home.catalogs.rows[0].name == "m2"), "the used unit stays");

        // A used partida: renaming it asks first, then reaches the project.
        view.update(cx, |home, _, cx| home.show_catalog(CatalogList::Items, cx));
        settle(cx, view, |home| !home.status.busy && !home.catalogs.loading);
        view.update(cx, |home, window, cx| {
            let id = home.catalogs.rows[0].id.clone();
            home.edit_catalog_row(&id, window, cx);
            let field = home.catalogs.form.as_ref().unwrap().fields[0].clone();
            field.update(cx, |field, cx| field.set_value("Muro de soga", window, cx));
            home.save_catalog_form(window, cx);
        });
        view.draw(cx);
        cx.simulate_keystrokes(view.any(), "enter");
        settle(cx, view, |home| !home.status.busy && home.catalogs.rows.first().is_some_and(|row| row.name == "Muro de soga"));
        view.draw(cx);
    }
}
