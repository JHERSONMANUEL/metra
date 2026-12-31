//! The sheet of partidas, the left pane (the right one is the selected row's detail:
//! `detalle`, with `acus`, `metrados` and `especificaciones`). Titles fold, totals roll up,
//! rows are edited in place and a right click inserts around them.
//!
//! This file holds the sheet's state: its tree (folds and search, shared with the cronograma:
//! `metra_app::arbol`) and the rows shown; `view` draws it.

mod view;

use std::{cell::RefCell, rc::Rc};

use gpui_kit::{
    assets::IconName,
    base::StyledExt,
    component::{
        ActiveTheme, Disableable, Sizable,
        button::{Button, ButtonVariants},
        input::{Input, InputEvent, InputState},
        menu::ContextMenuExt,
    },
    prelude::FluentBuilder,
    *,
};
use metra_comun::RecordId;
use metra_presupuesto::{
    BudgetItem, ItemKind,
    search::{self, Query},
};
use rust_i18n::t;

use crate::{Budget, Edit, hoja::actions::Move, ia::Scope, widgets::*};
use metra_app::arbol::{SearchIn, Tree};
use metra_app::estilo::medidas::{CELL_PADDING, DIGIT, DOT, FOLD};
use metra_app::estilo::row_number::{gutter, numbered};
use metra_app::estilo::sheet_style::{Level, tree_row};
use metra_app::estilo::toolbar::{flow, flow_tool, rule};

/// A row of the virtual sheet: an item (its position in the snapshot) or the one being created.
#[derive(Clone, Copy)]
enum SheetRow {
    Item(usize),
    New,
}

/// What the sheet of partidas keeps between frames.
pub(crate) struct SheetState {
    /// The partida or title selected; the detail pane shows it.
    pub(crate) selected: Option<RecordId>,
    /// The rows marked with Ctrl+click or by dragging, the selected one among them; empty while one row
    /// alone is selected. What the menu and the toolbar delete goes for all of them.
    pub(crate) marked: rustc_hash::FxHashSet<RecordId>,
    /// While the left button is held on the rows (`marks`).
    pub(crate) drag: metra_app::marks::Drag,
    /// Titles folded and what the search shows: changed through `fold`, `unfold`,
    /// `toggle_fold` and `filter_sheet`, which drop `rows`.
    tree: Tree,
    /// Keeps the row chosen with the keyboard in view.
    pub(crate) scroll: UniformListScrollHandle,
    /// A row's editor just closed (saved, Escape, Cancel): the next frame gives the keys back to
    /// the sheet. Its field may still hold the focus once gone, so "nothing focused" misses it.
    pub(crate) refocus: bool,
    /// A CSV read and waiting for how its metrado goes (replace only, or also add new partidas).
    pub(crate) pending_import: Option<Vec<metra_presupuesto::reportes::sheet::SheetRow>>,
    /// Codes the file repeats: the first row of each was kept, and the import says so.
    pub(crate) pending_repeat: Vec<String>,
    /// The search field of the toolbar, built on render (it needs a window).
    pub(crate) search: Option<(Entity<InputState>, Subscription)>,
    /// What is typed in it, in lower case; empty shows the whole sheet.
    pub(crate) query: String,
    /// Where the search looks, chosen at the left of its field.
    pub(crate) search_in: SearchIn,
    /// The rows on the sheet, worked out when the first frame needs them and kept until the
    /// snapshot, the folds, the search or the row being created changes.
    rows: RefCell<Option<Rows>>,
    /// Resizable column widths (`[Ítem, Und., Metrado, CU, Parcial]`).
    pub(crate) cols: ColWidths<5>,
    /// Row right-clicked for the single hoisted sheet context menu (`(id, is_title)`).
    pub(crate) menu_target: Option<(RecordId, bool)>,
}

/// The sheet's rows and what they were worked out for.
struct Rows {
    /// The new row's title and place (`Edit::Item` without id) they leave room for.
    new_row: Option<(Option<RecordId>, Option<String>)>,
    /// The code the new row takes.
    pending: Option<String>,
    list: Rc<[SheetRow]>,
}

impl SheetState {
    pub(crate) fn is_folded(&self, id: &RecordId) -> bool {
        self.tree.is_folded(id)
    }

    pub(crate) fn unfold(&mut self, id: &RecordId) {
        if self.tree.unfold(id) {
            *self.rows.get_mut() = None;
        }
    }

    pub(crate) fn toggle_fold(&mut self, id: RecordId) {
        self.tree.toggle(id);
        *self.rows.get_mut() = None;
    }

    pub(crate) fn forget_rows(&mut self) {
        *self.rows.get_mut() = None;
        self.menu_target = None;
    }
}

impl Default for SheetState {
    fn default() -> Self {
        Self {
            selected: None,
            marked: Default::default(),
            drag: None,
            tree: Tree::default(),
            scroll: UniformListScrollHandle::new(),
            refocus: false,
            pending_import: None,
            pending_repeat: Vec::new(),
            search: None,
            query: String::new(),
            search_in: SearchIn::Name,
            rows: RefCell::new(None),
            cols: ColWidths::new([72., 48., 76., 68., 94.], [48., 36., 54., 50., 68.], [180., 110., 160., 140., 180.]),
            menu_target: None,
        }
    }
}

impl Budget {
    /// Sum of the items below a title, from the totals of the loaded snapshot.
    pub(crate) fn title_total(&self, title: &BudgetItem) -> f64 {
        self.snapshot.title_total(&title.code)
    }

    /// How many rows a title holds: rows come in code order, so its subtree is one range.
    pub(crate) fn rows_below(&self, title: &BudgetItem) -> usize {
        let items = &self.snapshot.items;
        let start = items.partition_point(|other| other.code <= title.code);
        items[start..].partition_point(|other| title.contains(other))
    }

    pub(crate) fn direct_cost(&self) -> f64 {
        self.snapshot.direct_cost()
    }

    /// The title and place of the row being created, if any: the rows make room for it.
    fn new_row_place(&self) -> Option<(Option<&RecordId>, Option<&String>)> {
        match &self.editor.as_ref()?.kind {
            Edit::Item { id: None, parent, code, .. } => Some((parent.as_ref(), code.as_ref())),
            _ => None,
        }
    }

    /// The sheet's rows, worked out again only when what decides them changed (`SheetState::rows`).
    fn rows(&self) -> std::cell::Ref<'_, Rows> {
        let place = self.new_row_place();
        let fresh = self.sheet.rows.borrow().as_ref().is_some_and(|rows| rows.new_row.as_ref().map(|(parent, code)| (parent.as_ref(), code.as_ref())) == place);
        if !fresh {
            let pending = self.new_row_code();
            let list = self.sheet_rows(pending.clone()).into();
            let new_row = place.map(|(parent, code)| (parent.cloned(), code.cloned()));
            *self.sheet.rows.borrow_mut() = Some(Rows { new_row, pending, list });
        }
        std::cell::Ref::map(self.sheet.rows.borrow(), |rows| rows.as_ref().expect("worked out above"))
    }

    /// The sheet's rows in order: the items not folded away, and the row being created where
    /// its code (`pending`) puts it.
    fn sheet_rows(&self, mut pending: Option<String>) -> Vec<SheetRow> {
        let items = &self.snapshot.items;
        let mut rows = Vec::with_capacity(items.len() + 1);
        for at in self.sheet.tree.rows(items) {
            let item = &items[at];
            if pending.as_ref().is_some_and(|code| item.code >= *code) {
                pending = None;
                rows.push(SheetRow::New);
            }
            rows.push(SheetRow::Item(at));
        }
        if pending.is_some() {
            rows.push(SheetRow::New);
        }
        rows
    }

    /// The items on the sheet (not folded away), each with its row in the list: the keys walk
    /// these and scroll to that row, which the row being created may push down.
    pub(crate) fn visible_rows(&self) -> Vec<(usize, &BudgetItem)> {
        let rows = self.rows().list.clone();
        rows.iter()
            .enumerate()
            .filter_map(|(row, kind)| match *kind {
                SheetRow::Item(at) => Some((row, &self.snapshot.items[at])),
                SheetRow::New => None,
            })
            .collect()
    }

    /// Builds the toolbar's search field once a window is at hand.
    pub(crate) fn ensure_sheet_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sheet.search.is_some() {
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(t!("budget.search_sheet")));
        let typed = cx.subscribe_in(&input, window, |this, state, event: &InputEvent, window, cx| match event {
            InputEvent::Change => {
                this.sheet.query = state.read(cx).value().trim().to_lowercase();
                this.filter_sheet();
                cx.notify();
            }
            // Enter goes to the sheet, on the first partida found: the arrows walk the rest.
            InputEvent::PressEnter { .. } => {
                let rows = this.visible_rows();
                let first = rows.iter().map(|(_, item)| *item).find(|item| !item.is_title()).or(rows.first().map(|(_, item)| *item)).map(|item| item.id.clone());
                this.list_keys = None;
                window.focus(&this.focus, cx);
                if let Some(id) = first {
                    this.select(id, cx);
                }
            }
            _ => {}
        });
        self.sheet.search = Some((input, typed));
    }

    /// Works out what the search shows: the rows whose code starts with the text or whose name
    /// has it (without case or accents), all that a title found holds, and the titles above
    /// each of them. Two passes over the rows, when the text or the budget changes.
    pub(crate) fn filter_sheet(&mut self) {
        let names = if self.sheet.query.is_empty() { None } else { Some(self.folded_names()) };
        let items = names.as_ref().map_or(&[][..], |names| names.items.as_slice());
        self.sheet.tree.search(&self.snapshot.items, items, &self.sheet.query, self.sheet.search_in);
        *self.sheet.rows.get_mut() = None;
    }

    /// Looks in `within` from now on, and shows what that finds for the text already typed.
    pub(crate) fn search_in(&mut self, within: SearchIn, cx: &mut Context<Self>) {
        self.sheet.search_in = within;
        self.filter_sheet();
        cx.notify();
    }

    /// Folds (or opens) every title: inside `title` and itself, or the whole sheet.
    pub(crate) fn fold_all(&mut self, title: Option<&RecordId>, fold: bool, cx: &mut Context<Self>) {
        let snapshot = self.snapshot.clone();
        let within = title.and_then(|id| snapshot.item(id));
        if title.is_some() && within.is_none() {
            return;
        }
        self.sheet.tree.fold_all(&snapshot.items, within, fold);
        *self.sheet.rows.get_mut() = None;
        cx.notify();
    }

    fn editing_item(&self, id: &RecordId) -> bool {
        matches!(&self.editor, Some(editor) if matches!(&editor.kind, Edit::Item { id: Some(edited), .. } if edited == id))
    }
}
