//! Subpartidas page, its own step of the trail: the analyses this project keeps only to use
//! inside other partidas. A subpartida is a partida without metrado (no row in the sheet): its
//! ACU holds quantities and yield, its prices are this project's inputs. Each one shows the code
//! it is printed with (`IndexedSnapshot::subitems_by_code`: under the first partida using it,
//! 10.1.1 → 10.1.1.1) and how many partidas use it.
//!
//! A new one starts one of three ways, from the «Agregar subpartida» menu: empty, a copy of a
//! partida or subpartida of this project, or a copy of a partida of any project (the database). A copy is the
//! subpartida's own from then on: changing it changes nothing else, in this project or another.
//! The right side is the selected one's detail, the same ACU as a partida's. Any partida of the
//! sheet can also be used as it is, from «Agregar subpartida» in an ACU.

use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Disableable, Icon, Selectable, Sizable,
        button::{Button, ButtonVariants},
        input::Input,
        menu::{ContextMenuExt, DropdownMenu},
    },
    prelude::FluentBuilder,
    *,
};
use metra_presupuesto::{
    BudgetChange, ItemKind,
    format::display_code,
    search::{self, Query},
};
use rust_i18n::t;

use crate::{
    Budget, Edit, Module,
    widgets::{
        ColWidths, MARK, ColEdge, SUBITEM_COLOR, SUGGESTIONS, UNIT, cell, entry, grid_row, header_cell, header_cell_resizable, header_row, marker, money, number_cell, pane, record_id,
        resizable_pane, suggestion, suggestion_list, text, upper,
    },
};
use metra_app::estilo::toolbar::{bar, tool};
use metra_comun::RecordId;

/// How a new subpartida starts.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Start {
    /// A copy of a partida or subpartida of this project.
    Project,
    /// A copy of a partida of any project, through the shared catalog.
    Database,
    /// Empty: its ACU is made afterwards.
    Empty,
}

/// What the subpartidas page keeps: its list's scroll, and how the one being made starts.
pub(super) struct SubitemsState {
    scroll: UniformListScrollHandle,
    start: Option<Start>,
    /// What the new one copies, with the name it was picked with (for the hint): the name and
    /// unit may be changed after; another start from the menu drops it.
    source: Option<(RecordId, String)>,
    /// Resizable column widths (`[Ítem, Und., Usos, CU]`).
    pub(super) cols: ColWidths<4>,
}

impl Default for SubitemsState {
    fn default() -> Self {
        Self {
            scroll: UniformListScrollHandle::new(),
            start: None,
            source: None,
            cols: ColWidths::new([76., 48., 48., 72.], [48., 34., 36., 52.], [160., 100., 96., 140.]),
        }
    }
}

impl Budget {
    /// The list of subpartidas and the selected one's detail, side by side as on the sheet: the
    /// list top to bottom at the left, the budget's `budget_bar` over the detail at the right.
    pub(super) fn subitems_page(&self, budget_bar: Div, cx: &mut Context<Self>) -> Div {
        // Another row being edited blocks them; the new subpartida's row only changes its start.
        let blocked = self.locked() || (self.editor.is_some() && !self.creating_subitem());
        let open = self.creating_subitem().then_some(self.subitems.start).flatten();
        // One action, as on the sheet: its menu says how the new one starts (the open row's
        // start is checked; another keeps what was typed).
        let budget = cx.entity().downgrade();
        let add =
            tool(Button::new("new-subitem")).ghost().icon(IconName::Plus).label(t!("budget.new_subitem")).selected(open.is_some()).disabled(blocked).dropdown_caret(true).dropdown_menu_with_anchor(
                Anchor::TopLeft,
                move |mut menu, _, _| {
                    for (label, start) in [("budget.sub_create", Start::Empty), ("budget.sub_from_project", Start::Project), ("budget.sub_from_database", Start::Database)] {
                        menu = menu.item(entry(t!(label), &budget, move |this, window, cx| this.new_subitem(start, None, window, cx)).checked(open == Some(start)));
                    }
                    menu
                },
            );
        let top = bar(cx).child(add);
        let cols = [self.subitems.cols.px(0), self.subitems.cols.px(1), self.subitems.cols.px(2), self.subitems.cols.px(3)];
        let header = header_row(cx)
            .child(cell(Some(px(MARK)), cx))
            .child(header_cell_resizable("sub-col-code", cols[0], t!("budget.item_column"), 0, ColEdge::Right, |this| &mut this.subitems.cols, cx))
            .child(header_cell(None, t!("budget.description"), cx))
            .child(header_cell_resizable("sub-col-unit", cols[1], t!("budget.unit"), 1, ColEdge::Left, |this| &mut this.subitems.cols, cx))
            .child(header_cell_resizable("sub-col-uses", cols[2], t!("budget.uses_short"), 2, ColEdge::Left, |this| &mut this.subitems.cols, cx))
            .child(header_cell_resizable("sub-col-cu", cols[3], t!("budget.unit_cost_short"), 3, ColEdge::Left, |this| &mut this.subitems.cols, cx));
        let mut list = pane(cx).child(top).child(header);
        match self.new_subitem_block(cx) {
            Some(block) => {
                list = list.child(block);
            }
            _ => {
                if self.snapshot.subitems.is_empty() {
                    list = list.child(text(t!("budget.empty_subitems")).p_4().text_color(cx.theme().muted_foreground));
                }
            }
        }
        // A virtual list: only the rows on screen are built, each from figures already computed.
        let rows = uniform_list(
            "subitem-list",
            self.snapshot.subitems.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                let this: &Budget = this;
                range.map(|at| this.subitem_row(at, cols, cx)).collect::<Vec<_>>()
            }),
        );
        let list = resizable_pane(list.child(metra_app::estilo::scroll::scrolled(div().w_full().flex_1().min_h_0(), rows, &self.subitems.scroll)), |this| &mut this.subitems.cols, cx);
        // The detail shows a subpartida only: a partida picked on the sheet stays there.
        let detail = if self.current_item().is_some_and(|item| item.is_subitem()) {
            self.details(cx)
        } else {
            pane(cx).child(metra_ui::form::empty_state_hint(IconName::Copy, t!("budget.select_subitem"), cx))
        };
        div().flex().gap_2().size_full().child(list.flex_1()).child(div().flex_1().min_w_0().flex().flex_col().gap_2().child(budget_bar).child(detail.flex_1().min_h_0()))
    }

    /// The subpartida at `at` of the code order: its code, name, unit, uses and unit cost. Its
    /// menu keeps only the id; names are read when an entry is picked.
    fn subitem_row(&self, at: usize, cols: [Pixels; 4], cx: &mut Context<Self>) -> AnyElement {
        let Some((sub, code)) = self.snapshot.subitem_by_code(at) else {
            return div().into_any_element();
        };
        let uses = self.snapshot.sub_callers(&sub.id).count();
        let (id, budget) = (sub.id.clone(), cx.entity().downgrade());
        let open = id.clone();
        let deletable = uses == 0 && !self.locked();
        let muted = cx.theme().muted_foreground;
        let code: SharedString = if code.is_empty() { t!("budget.sub_no_code").into() } else { SharedString::from(code.to_owned()) };
        let selected = self.sheet.selected.as_ref() == Some(&sub.id);
        let sub_name: SharedString = match upper(&sub.item) {
            std::borrow::Cow::Borrowed(s) => SharedString::new(s),
            std::borrow::Cow::Owned(s) => SharedString::from(s),
        };
        metra_app::estilo::row::hoverable(grid_row(cx).id(record_id("subitem", &sub.id)), selected, cx)
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.open_sub(open.clone(), cx)))
            .child(cell(Some(px(MARK)), cx).justify_center().child(marker(SUBITEM_COLOR)))
            .child(cell(Some(cols[0]), cx).text_sm().when(uses == 0, |cell| cell.text_color(muted)).child(div().truncate().child(code)))
            .child(cell(None, cx).child(div().truncate().text_sm().child(sub_name)))
            .child(cell(Some(cols[1]), cx).justify_center().text_sm().child(div().truncate().child(sub.unit.clone())))
            .child(number_cell(cols[2], uses.to_string(), cx).when(uses == 0, |cell| cell.text_color(muted)))
            .child(number_cell(cols[3], money(sub.unit_cost.get(), 2), cx))
            .context_menu(move |menu, _, _| {
                let (copy, rename, remove) = (id.clone(), id.clone(), id.clone());
                let menu = menu.item(entry(t!("budget.sub_duplicate"), &budget, move |this, window, cx| this.new_subitem(Start::Project, Some(copy.clone()), window, cx))).item(entry(
                    t!("budget.edit"),
                    &budget,
                    move |this, window, cx| {
                        this.open_sub(rename.clone(), cx);
                        this.edit_subitem(rename.clone(), window, cx)
                    },
                ));
                if !deletable {
                    return menu;
                }
                menu.separator().item(entry(t!("budget.delete_subitem"), &budget, move |this, window, cx| this.delete(BudgetChange::DeleteItem(remove.clone()), window, cx)))
            })
            .into_any_element()
    }

    /// Selects the subpartida `id` with its row in sight (a finding of the review).
    pub(super) fn show_subitem(&mut self, id: RecordId, cx: &mut Context<Self>) {
        if let Some(row) = self.snapshot.subitems_by_code().position(|(sub, _)| sub.id == id) {
            self.subitems.scroll.scroll_to_item(row, ScrollStrategy::Center);
        }
        self.select(id, cx);
    }

    /// Whether the row of a new subpartida is open.
    fn creating_subitem(&self) -> bool {
        self.editor.as_ref().is_some_and(|editor| matches!(editor.kind, Edit::Item { id: None, kind: ItemKind::Subitem, .. }))
    }

    /// The row of the subpartida being made, what it will be, and the list its start is picked
    /// from (this project's, or the database's; none for an empty one).
    fn new_subitem_block(&self, cx: &mut Context<Self>) -> Option<Div> {
        if !self.creating_subitem() {
            return None;
        }
        let editor = self.editor.as_ref()?;
        let start = self.subitems.start.unwrap_or(Start::Empty);
        let (name, unit) = (editor.field("budget.description")?, editor.field("budget.item_unit")?);
        let row = grid_row(cx)
            .id("subitem-new")
            .h_9()
            .bg(cx.theme().accent)
            .child(cell(Some(px(MARK)), cx).justify_center().child(marker(SUBITEM_COLOR)))
            .child(div().flex_1().min_w_0().child(Input::new(name).small().disabled(self.status.busy)))
            .child(div().w(px(UNIT)).child(Input::new(unit).small().disabled(self.status.busy)))
            .child(self.save_cancel("subitem-new-edit", cx));
        let typed = name.read(cx).value().to_string();
        let source = self.subitem_source();
        let hint = match (source, start) {
            (Some(source), _) => t!("budget.sub_copy_of", name = self.source_name(source).as_str()).to_string(),
            (None, Start::Project) => t!("budget.sub_project_hint").to_string(),
            (None, Start::Database) => t!("budget.sub_database_hint").to_string(),
            (None, Start::Empty) => t!("budget.sub_new_hint").to_string(),
        };
        let muted = cx.theme().muted_foreground;
        let block = div().flex().flex_col().border_b_1().border_color(cx.theme().border).child(self.escape_cancels(row, cx)).child(div().px_2().py_1().text_xs().text_color(muted).child(hint));
        // The list only while a start is being looked for: once picked, it has done its job.
        let query = match (source, start) {
            (None, Start::Project) => Query::new(&typed),
            (None, Start::Database) if search::asks_catalog(&typed) => Query::new(&typed),
            _ => None,
        };
        let Some(query) = query else {
            return Some(block);
        };
        let mut list = suggestion_list(cx);
        if start == Start::Project {
            // Its subpartidas, then the sheet's partidas: ranked once per text and snapshot.
            for item in self.suggest_items(&typed).into_iter().take(SUGGESTIONS) {
                let id = item.id.clone();
                let place = if item.is_subitem() { self.snapshot.subitem_code(&item.id).to_owned() } else { display_code(&item.code) };
                list = list.child(
                    suggestion(record_id("subitem-from", &item.id), cx)
                        .on_click(cx.listener(move |this, _, window, cx| this.pick_subitem_source(id.clone(), window, cx)))
                        .child(Icon::new(if item.is_subitem() { IconName::Copy } else { IconName::FileText }).size_4().flex_none())
                        .child(div().flex_1().min_w_0().truncate().text_sm().child(item.item.to_uppercase()))
                        .child(div().text_xs().text_color(muted).child(place))
                        .child(div().w_12().text_sm().child(item.unit.clone()))
                        .child(div().w_20().flex().justify_end().text_sm().child(money(item.unit_cost.get(), 2))),
                );
            }
        } else {
            // Every project's partidas by name (this one's too: the copy is a new subpartida).
            for known in self.catalog.search_items(&query, SUGGESTIONS) {
                let (id, known_name, known_unit) = (known.id.clone(), known.name.clone(), known.unit.clone());
                list = list.child(
                    suggestion(record_id("subitem-catalog", &known.id), cx)
                        .on_click(cx.listener(move |this, _, window, cx| this.pick_catalog_source(id.clone(), &known_name, &known_unit, window, cx)))
                        .child(Icon::new(IconName::Database).size_4().flex_none())
                        .child(div().flex_1().min_w_0().truncate().text_sm().child(known.name.to_uppercase()))
                        .child(div().w_12().text_sm().child(known.unit.clone())),
                );
            }
        }
        Some(block.child(list))
    }

    /// Whether the new subpartida is looking for its start among the database's partidas.
    pub(super) fn subitems_from_database(&self) -> bool {
        self.subitems.start == Some(Start::Database) && self.subitems.source.is_none()
    }

    /// The start picked for the new subpartida.
    fn subitem_source(&self) -> Option<&RecordId> {
        self.subitems.source.as_ref().map(|(id, _)| id)
    }

    /// What a picked start is called: this project's partida or subpartida by name, else the
    /// catalog name it was picked with.
    fn source_name(&self, source: &RecordId) -> String {
        match self.snapshot.item(source) {
            Some(item) => item.item.clone(),
            None => self.subitems.source.as_ref().map(|(_, name)| name.clone()).unwrap_or_default(),
        }
    }

    /// A partida or subpartida of this project as the start: a partida's copy keeps its name, a
    /// subpartida's is named as a copy (two subpartidas never share name and unit).
    fn pick_subitem_source(&mut self, source: RecordId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.snapshot.item(&source) else {
            return;
        };
        let name = if item.is_subitem() { t!("budget.sub_copy_name", name = item.item.as_str()).to_string() } else { item.item.clone() };
        let unit = item.unit.clone();
        self.subitems.source = Some((source, name.clone()));
        self.pick_item_name(&name, &unit, window, cx);
    }

    /// A partida of the database as the start: its largest analysis is copied when saved.
    fn pick_catalog_source(&mut self, source: RecordId, name: &str, unit: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.subitems.source = Some((source, name.to_owned()));
        self.pick_item_name(name, unit, window, cx);
    }

    /// Opens the row of a new subpartida that starts as `start` says; `copy` (a subpartida of
    /// the list's menu) is picked already. With the row open, another start keeps what was typed.
    fn new_subitem(&mut self, start: Start, copy: Option<RecordId>, window: &mut Window, cx: &mut Context<Self>) {
        if self.creating_subitem() && copy.is_none() {
            self.subitems.start = Some(start);
            self.subitems.source = None;
            cx.notify();
            return;
        }
        if self.locked() {
            return;
        }
        self.subitems.source = None;
        self.subitems.start = Some(start);
        self.edit(Edit::Item { id: None, kind: ItemKind::Subitem, parent: None, code: None, recode: false }, window, cx);
        // Another row being saved may have kept this one from opening: nothing is picked then.
        if let Some(copy) = copy.filter(|_| self.creating_subitem()) {
            self.pick_subitem_source(copy, window, cx);
        }
    }

    /// «Crear subpartida…» of an ACU: this page, with a new empty subpartida named as typed
    /// there (the menu turns it into a copy). The ACU's add row closes.
    pub(super) fn create_subitem_from_acu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.locked() || !self.keep_typed(cx) || self.locked() {
            return;
        }
        let typed = self.acu.form.as_ref().map(|form| form.name.read(cx).value().to_string()).unwrap_or_default();
        self.close_acu_add(cx);
        self.open_module(Module::Subitems, cx);
        self.new_subitem(Start::Empty, None, window, cx);
        if let Some(field) = self.editor.as_ref().and_then(|editor| editor.field("budget.description")) {
            field.update(cx, |state, cx| {
                state.set_value(typed, window, cx);
                state.focus(window, cx);
            });
        }
    }

    /// The change that makes the subpartida typed. A copy needs its start picked from the list
    /// (and the name it was picked for); an empty one only its name.
    pub(super) fn create_sub_change(&self, name: String, unit: String) -> Result<BudgetChange, String> {
        let source = self.subitem_source().cloned();
        if source.is_none() && self.subitems.start.is_some_and(|start| start != Start::Empty) {
            return Err(t!("budget.sub_pick_source").to_string());
        }
        Ok(BudgetChange::CreateSub { name, unit, source })
    }
}
