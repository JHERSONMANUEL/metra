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

mod form;
mod indices;
mod table;

use bix_core::comun::RecordId;
use bix_core::menu_proyecto::{CatalogChange, CatalogEntry, CatalogList, Usage};
use bix_core::presupuesto::formula::indices::IndexFile;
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
use rust_i18n::t;

use crate::comun::{
    marks::{KeyedOwner, Marks},
    on_tokio,
};
use crate::conexion::error::SessionError;
use crate::inicio::{Home, Page};

use super::catalog_replace::Replacing;
use form::CatalogForm;

/// What an async read must still match when it answers, so a slow one from another view is dropped.
#[derive(Clone, Copy, PartialEq, Eq)]
struct View {
    list: CatalogList,
    shown: Usage,
    similar: bool,
}

/// What the screen keeps: the list on screen, what is searched, the rows read, the ones
/// marked and the row being made or edited.
pub(crate) struct Catalogs {
    pub(crate) list: CatalogList,
    pub(crate) query: Entity<InputState>,
    pub(crate) rows: Vec<CatalogEntry>,
    /// There are more rows than the page read: the search narrows them.
    pub(crate) more: bool,
    /// Which rows are shown: the used ones (the default), or all.
    usage: Usage,
    /// Which rows the last read asked for.
    shown: Usage,
    /// The «Similares» option: groups loaded into `Home::optimize` and drawn by its panel.
    pub(super) similar: bool,
    /// The rows that leave and the search for the one that stays.
    pub(crate) replace: Option<Replacing>,
    pub(super) marks: Marks,
    form: Option<CatalogForm>,
    /// A file of indices whose values wait for their month, and the field it is typed in.
    month: Option<(IndexFile, Entity<InputState>, Subscription)>,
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
            list: CatalogList::Inputs,
            query: cx.new(|cx| InputState::new(window, cx).placeholder(t!("catalogs.search_hint"))),
            rows: Vec::new(),
            more: false,
            usage: Usage::Used,
            shown: Usage::Used,
            similar: false,
            replace: None,
            marks: Marks::default(),
            form: None,
            month: None,
            keep_message: false,
            focus: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
        }
    }

    /// Lets the rows read go when the page closes: they are read again when it opens.
    pub(crate) fn let_go(&mut self) {
        self.rows = Vec::new();
        self.similar = false;
        self.close_panels();
    }

    /// Closes the row form: replacing starts a different panel on the same list.
    pub(super) fn close_form(&mut self) {
        self.form = None;
    }

    /// Unmarks the rows and closes the form, the replacing and the month asked: the list changed.
    fn close_panels(&mut self) {
        self.marks.clear();
        self.form = None;
        self.replace = None;
        self.month = None;
    }

    fn view(&self) -> View {
        View { list: self.list, shown: self.shown, similar: self.similar }
    }
}

/// The icon of a catalog, also used by the trail's pages menu.
pub(crate) fn icon(list: CatalogList) -> IconName {
    match list {
        CatalogList::Inputs => IconName::Layers,
        CatalogList::Items => IconName::FileText,
        CatalogList::Indices => IconName::Calculator,
        CatalogList::Units => IconName::BookOpen,
        CatalogList::Bars => IconName::Building,
    }
}

/// The catalogue picker in the trail (the budget's own spine): the open list is checked.
pub(crate) fn pages_menu(home: &Entity<Home>, mut menu: PopupMenu, cx: &App) -> PopupMenu {
    let open = home.read(cx).catalogs.list;
    for list in CatalogList::ALL {
        let home = home.clone();
        menu = menu.item(PopupMenuItem::new(t!(format!("catalogs.{}", list.key()))).icon(icon(list)).checked(list == open).on_click(move |_, _, cx| {
            home.update(cx, |this, cx| {
                if !this.busy && this.catalogs.list != list {
                    this.show_catalog(list, cx);
                }
            });
        }));
    }
    menu.min_w(px(220.))
}

impl Home {
    fn show_catalog(&mut self, list: CatalogList, cx: &mut Context<Self>) {
        self.catalogs.list = list;
        self.catalogs.rows.clear();
        self.catalogs.close_panels();
        self.catalogs.similar &= list.replaceable();
        self.reload(cx);
    }

    /// Reads the list again after a change, keeping `message` (what the change did) over the
    /// count the read would show.
    fn reload_saying(&mut self, message: String, cx: &mut Context<Self>) {
        self.reload(cx);
        self.catalogs.keep_message = self.busy;
        self.error = false;
        self.message = message.into();
    }

    /// Reads the groups when «Similares» is on, the rows otherwise.
    fn reload(&mut self, cx: &mut Context<Self>) {
        if self.catalogs.similar {
            self.load_similar(cx);
        } else {
            self.load_catalog(cx);
        }
    }

    /// The «Parecidos» tab reuses the groups and panel of `optimize.rs`: one source for the task.
    fn load_similar(&mut self, cx: &mut Context<Self>) {
        self.optimize.list = self.catalogs.list;
        self.optimize.let_go();
        self.load_similar_catalog(cx);
    }

    /// The rows as drawn, for the keys and a drag.
    fn catalog_order(&self) -> Vec<RecordId> {
        self.catalogs.rows.iter().map(|row| row.id.clone()).collect()
    }

    /// A key picked `id`: the list scrolls to it.
    fn reveal_catalog_row(&self, id: &RecordId) {
        if let Some(at) = self.catalogs.rows.iter().position(|row| row.id == *id) {
            self.catalogs.scroll.scroll_to_item(at, ScrollStrategy::Nearest);
        }
    }

    /// The user may change the catalogs (not a Viewer, not a project user) and nothing runs.
    fn may_edit_catalogs(&self) -> bool {
        !self.busy && self.session.as_ref().is_some_and(|session| session.may_edit_catalogs())
    }

    /// Reads the shown usage of the list on screen for what is typed; a slower answer for a
    /// view the user already left is dropped.
    pub(crate) fn load_catalog(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.session.clone() else {
            return;
        };
        let usage = self.catalogs.usage;
        let (list, typed) = (self.catalogs.list, self.catalogs.query.read(cx).value().to_string());
        self.catalogs.shown = usage;
        let view = self.catalogs.view();
        self.begin(t!("catalogs.loading"), cx);
        let runtime = self.runtime.clone();
        cx.spawn(async move |this, cx| {
            let result = on_tokio(&runtime, async move { session.renewing(|| async { session.catalog(list, &typed, usage).await.map_err(SessionError::from) }).await }).await;
            let _ = this.update(cx, |state, cx| {
                state.busy = false;
                let keep = std::mem::take(&mut state.catalogs.keep_message);
                match result {
                    Ok(_) if state.catalogs.view() != view => {}
                    Ok((rows, more)) => {
                        if !keep {
                            state.error = false;
                            state.message = t!("catalogs.found", count = rows.len()).into();
                        }
                        let shown: rustc_hash::FxHashSet<&RecordId> = rows.iter().map(|row| &row.id).collect();
                        state.catalogs.marks.rows.retain(|id| shown.contains(id));
                        state.catalogs.rows = rows;
                        state.catalogs.more = more;
                    }
                    Err(error) => {
                        tracing::warn!("catalog not read: {error}");
                        state.error = true;
                        state.message = error.into();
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
        if self.busy {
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
            let result = on_tokio(&runtime, async move { session.renewing(|| async { session.change_catalog(change.clone()).await.map_err(SessionError::from) }).await }).await;
            let _ = this.update(cx, |state, cx| {
                state.busy = false;
                match result {
                    Ok(count) => {
                        state.catalogs.close_panels();
                        if new_row && !state.catalogs.similar && state.catalogs.usage == Usage::Used {
                            state.catalogs.usage = Usage::All;
                        }
                        if let Some(budget) = &state.budget {
                            budget.update(cx, |budget, cx| budget.reload(cx));
                        }
                        state.reload_saying(done(count), cx);
                    }
                    Err(error) => {
                        tracing::warn!("catalog not changed: {error}");
                        state.error = true;
                        state.message = error.into();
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
                move |_, _, cx| {
                    let _ = weak.update(cx, |state, cx| state.clean_db(cx));
                    true
                },
            )
        });
    }

    fn clean_db(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.session.clone() else { return };
        self.begin(t!("optimize.clean_working"), cx);
        let runtime = self.runtime.clone();
        cx.spawn(async move |this, cx| {
            let result = on_tokio(&runtime, async move { session.renewing(|| async { session.clean_catalogs().await.map_err(SessionError::from) }).await }).await;
            let _ = this.update(cx, |state, cx| {
                state.busy = false;
                match result {
                    Ok(count) => {
                        let cleaned = t!("optimize.cleaned", count = count).to_string();
                        state.catalogs.close_panels();
                        state.optimize.let_go();
                        if let Some(budget) = &state.budget {
                            budget.update(cx, |budget, cx| budget.reload(cx));
                        }
                        if state.page == Page::Catalogs {
                            state.reload_saying(cleaned, cx);
                        } else {
                            state.error = false;
                            state.message = cleaned.into();
                        }
                    }
                    Err(error) => {
                        tracing::warn!("catalogs not cleaned: {error}");
                        state.error = true;
                        state.message = error.into();
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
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

    use bix_core::menu_proyecto::{CatalogList, Project, Usage};
    use bix_core::presupuesto::{BudgetChange, ItemKind};
    use gpui_kit::TestAppContext;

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
        settle(cx, view, |home| !home.busy);

        // A new unit from the form.
        view.update(cx, |home, _, cx| home.show_catalog(CatalogList::Units, cx));
        settle(cx, view, |home| !home.busy);
        view.update(cx, |home, window, cx| {
            home.open_catalog_form(None, window, cx);
            let field = home.catalogs.form.as_ref().unwrap().fields[0].clone();
            field.update(cx, |field, cx| field.set_value("pie2", window, cx));
        });
        view.draw(cx);
        view.update(cx, |home, window, cx| home.save_catalog_form(window, cx));
        settle(cx, view, |home| !home.busy && home.catalogs.rows.iter().any(|row| row.name == "pie2"));
        view.draw(cx);

        // Only the unused: pie2 alone (m2 is the partida's).
        view.update(cx, |home, _, cx| {
            home.catalogs.usage = Usage::Unused;
            home.load_catalog(cx);
        });
        settle(cx, view, |home| !home.busy);
        let names = view.home(cx).read_with(cx, |home, _| home.catalogs.rows.iter().map(|row| row.name.clone()).collect::<Vec<_>>());
        assert_eq!(names, ["pie2"]);

        // Both units marked, one dialog: the used one stays.
        view.update(cx, |home, _, cx| {
            home.catalogs.usage = Usage::All;
            home.load_catalog(cx);
        });
        settle(cx, view, |home| !home.busy);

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
        settle(cx, view, |home| !home.busy && home.catalogs.rows.len() == 1);
        assert!(view.home(cx).read_with(cx, |home, _| !home.error && home.catalogs.rows[0].name == "m2"), "the used unit stays");

        // A used partida: renaming it asks first, then reaches the project.
        view.update(cx, |home, _, cx| home.show_catalog(CatalogList::Items, cx));
        settle(cx, view, |home| !home.busy);
        view.update(cx, |home, window, cx| {
            let id = home.catalogs.rows[0].id.clone();
            home.edit_catalog_row(&id, window, cx);
            let field = home.catalogs.form.as_ref().unwrap().fields[0].clone();
            field.update(cx, |field, cx| field.set_value("Muro de soga", window, cx));
            home.save_catalog_form(window, cx);
        });
        view.draw(cx);
        cx.simulate_keystrokes(view.any(), "enter");
        settle(cx, view, |home| !home.busy && home.catalogs.rows.first().is_some_and(|row| row.name == "Muro de soga"));
        view.draw(cx);
    }
}
