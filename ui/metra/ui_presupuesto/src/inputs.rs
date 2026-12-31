//! Inputs submodule: this project's inputs by type, edited in place (name, unit, price, index
//! and type: every ACU row that uses the input follows). One name, one price: two inputs that are
//! the same can be joined here. An input lives while an ACU uses it: the ones made here and
//! never used are taken out with one button. A right click puts an input into other partidas.

use gpui_kit::{
    assets::IconName,
    base::StyledExt,
    component::{
        ActiveTheme, Disableable, Selectable, Sizable,
        button::{Button, ButtonVariants},
        input::{Input, InputEvent, InputState},
        menu::ContextMenuExt,
    },
    *,
};
use metra_app::estilo::toolbar::{bar, tool};
use metra_comun::RecordId;
use metra_presupuesto::{
    BudgetChange, InputMerge, InputType, ProjectInput,
    format::{MONEY, rounded},
    is_percent_of_labor,
    reportes::input_totals,
    search::fold,
};
use rust_i18n::t;

use crate::{
    Budget, Edit,
    ia::Scope,
    widgets::money,
    widgets::{ColEdge, ColWidths, ListActions, cell, entry, grid_row, header_cell, header_cell_resizable, header_row, input_cell, keyed, number_cell, pane, record_id, resizable_pane, text},
};
use metra_app::estilo::row_number::{gutter, numbered};
use metra_app::marks::{Marks, markable};

/// Column used to sort the inputs list within each input-type group.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum InputSortCol {
    Name,
    Unit,
    Quantity,
    Price,
    Partial,
    Index,
}

type CachedInputRows = (std::rc::Rc<[InputRow]>, f64, usize);

/// What the inputs page keeps: its search and the inputs picked.
pub(crate) struct InputsState {
    /// The inputs picked (`marks`): deleting one of several deletes them all.
    pub(crate) marks: Marks,
    /// The search field, built when the page is first shown (it needs a window).
    search: Option<(Entity<InputState>, Subscription)>,
    /// What is typed in it, folded; empty lists every input.
    query: String,
    /// Active sort column and direction (`true` = ascending, `false` = descending).
    sort: Option<(InputSortCol, bool)>,
    /// The list's scroll, which its scrollbar follows.
    scroll: UniformListScrollHandle,
    /// The rows as drawn plus precomputed `(total_shown, count_shown)`, worked out again only
    /// when the snapshot, search or sort change (not on every frame, click or hover).
    rows: std::cell::RefCell<Option<CachedInputRows>>,
    /// Cached formatted duplicate-inputs notice (recomputed only when snapshot changes).
    duplicates_notice: std::cell::RefCell<Option<Option<SharedString>>>,
    /// Resizable column widths (`[Unid., Cantidad, Precio, Parcial, IU]`).
    pub(crate) cols: ColWidths<5>,
    /// Input row right-clicked for the single hoisted context menu.
    menu_target: Option<RecordId>,
}

impl Default for InputsState {
    fn default() -> Self {
        Self {
            marks: Marks::default(),
            search: None,
            query: String::new(),
            sort: None,
            scroll: UniformListScrollHandle::new(),
            rows: std::cell::RefCell::new(None),
            duplicates_notice: std::cell::RefCell::new(None),
            cols: ColWidths::new([54., 92., 84., 104., 48.], [38., 64., 58., 72., 36.], [110., 180., 160., 200., 96.]),
            menu_target: None,
        }
    }
}

impl InputsState {
    pub(super) fn reset_window_inputs(&mut self) {
        self.search = None;
        if !self.query.is_empty() {
            self.query.clear();
            self.forget_rows();
        }
    }

    /// The snapshot changed: the rows are worked out again when next drawn.
    pub(crate) fn forget_rows(&mut self) {
        *self.rows.get_mut() = None;
        *self.duplicates_notice.get_mut() = None;
        self.menu_target = None;
    }
}

/// A row of the virtual inputs list: a type heading with its subtotal, or an input with its
/// precomputed quantity and partial cost (matching the exported Relación de Insumos).
enum InputRow {
    Group { name: SharedString, subtotal: f64 },
    Input { at: usize, quantity: Option<f64>, partial: f64 },
}

const EDIT_ACTIONS: f32 = 60.;
const VIEW_ACTIONS: f32 = 40.;

impl Budget {
    /// Builds the page's search field the first time the page is on screen.
    pub(crate) fn ensure_inputs_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.module != crate::Module::Inputs || self.inputs_page.search.is_some() {
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(t!("budget.search_inputs")));
        let typed = cx.subscribe(&input, |this, state, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.inputs_page.query = fold(state.read(cx).value().trim());
                this.inputs_page.forget_rows();
                // Only what is in sight stays picked.
                this.inputs_page.marks.clear();
                cx.notify();
            }
        });
        self.inputs_page.search = Some((input, typed));
    }

    pub(crate) fn inputs(&self, cx: &mut Context<Self>) -> Div {
        let disabled = self.locked();
        // New first, cleaning last of its group; then what the page is about, the search and the
        // assistant at the end.
        let top = bar(cx)
            .child(
                tool(Button::new("create-input"))
                    .primary()
                    .icon(IconName::Plus)
                    .label(t!("budget.new_input"))
                    .disabled(disabled || self.editor.is_some())
                    .on_click(cx.listener(|this, _, window, cx| this.edit(Edit::NewInput, window, cx))),
            )
            .child(
                tool(Button::new("clean-inputs"))
                    .ghost()
                    .icon(IconName::BrushCleaning)
                    .label(t!("budget.clean_inputs"))
                    .tooltip(t!("budget.clean_inputs_hint"))
                    .disabled(disabled || self.editor.is_some())
                    .on_click(cx.listener(|this, _, window, cx| this.confirm(BudgetChange::DeleteUnusedInputs, "budget.clean_inputs", "budget.clean_inputs_warning", window, cx))),
            )
            .child(div().flex_1().min_w_0().flex().items_center().px_3().child(text(t!("budget.shared_price")).truncate().text_xs().text_color(cx.theme().muted_foreground)))
            .children(self.inputs_page.search.as_ref().map(|(search, _)| div().w_64().flex().items_center().child(Input::new(search).cleanable(true))))
            .child(div().flex().items_center().px_2().child(self.assistant_button(Scope::Inputs, cx)));
        let mut pane = pane(cx).child(top);
        let duplicate_notice = self
            .inputs_page
            .duplicates_notice
            .borrow_mut()
            .get_or_insert_with(|| {
                let duplicates = self.snapshot.duplicate_inputs();
                if duplicates.is_empty() {
                    return None;
                }
                use std::fmt::Write;
                let mut notice = String::with_capacity(duplicates.len() * 32 + 32);
                let _ = write!(notice, "{} ", t!("budget.duplicates"));
                for (at, group) in duplicates.iter().enumerate() {
                    let _ = write!(notice, "{}{} (", if at == 0 { "" } else { ", " }, group[0].name);
                    for (n, input) in group.iter().enumerate() {
                        let _ = write!(notice, "{}{}", if n == 0 { "" } else { " / " }, money(input.price.get(), 2));
                    }
                    notice.push(')');
                }
                Some(SharedString::from(notice))
            })
            .clone();
        if let Some(notice) = duplicate_notice {
            pane = pane.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .p_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .bg(metra_app::estilo::theme::notice(cx))
                    .child(text(notice).flex_1())
                    .child(Button::new("merge-inputs").outline().small().label(t!("budget.merge")).disabled(disabled).on_click(cx.listener(|this, _, _, cx| this.merge_duplicates(cx)))),
            );
        }
        // Only the rows on screen are built (a virtual list), however many inputs there are.
        let (rows, total_shown, count_shown) = self.input_rows_with_totals();
        let cols = [
            self.inputs_page.cols.px(0),
            self.inputs_page.cols.px(1),
            self.inputs_page.cols.px(2),
            self.inputs_page.cols.px(3),
            self.inputs_page.cols.px(4),
        ];
        let editing_any = matches!(self.editor.as_ref().map(|e| &e.kind), Some(Edit::Input(_) | Edit::NewInput));
        let actions_w = px(if editing_any { EDIT_ACTIONS } else { VIEW_ACTIONS });
        let sort_label = |label: &str, col: InputSortCol| -> SharedString {
            match self.inputs_page.sort {
                Some((active, true)) if active == col => format!("{label} ▲").into(),
                Some((active, false)) if active == col => format!("{label} ▼").into(),
                _ => label.to_owned().into(),
            }
        };
        let hover_bg = cx.theme().accent.opacity(0.6);
        let active_fg = cx.theme().primary;
        let is_active = |col: InputSortCol| self.inputs_page.sort.is_some_and(|(active, _)| active == col);
        let name_hdr = header_cell(None, sort_label(&t!("budget.resource"), InputSortCol::Name), cx)
            .id("inp-sort-name")
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg))
            .tooltip(metra_app::tip("Ordenar por nombre (ascendente / descendente)"))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_input_sort(InputSortCol::Name, cx)));
        let name_hdr = if is_active(InputSortCol::Name) { name_hdr.text_color(active_fg) } else { name_hdr };
        let unit_hdr = header_cell_resizable("inp-col-unit", cols[0], sort_label(&t!("budget.unit"), InputSortCol::Unit), 0, ColEdge::Left, |this| &mut this.inputs_page.cols, cx)
            .id("inp-sort-unit")
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg))
            .tooltip(metra_app::tip("Ordenar por unidad (ascendente / descendente)"))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_input_sort(InputSortCol::Unit, cx)));
        let unit_hdr = if is_active(InputSortCol::Unit) { unit_hdr.text_color(active_fg) } else { unit_hdr };
        let qty_hdr = header_cell_resizable("inp-col-qty", cols[1], sort_label(&t!("budget.quantity"), InputSortCol::Quantity), 1, ColEdge::Left, |this| &mut this.inputs_page.cols, cx)
            .id("inp-sort-qty")
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg))
            .tooltip(metra_app::tip("Ordenar por cantidad (menor a mayor / mayor a menor)"))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_input_sort(InputSortCol::Quantity, cx)));
        let qty_hdr = if is_active(InputSortCol::Quantity) { qty_hdr.text_color(active_fg) } else { qty_hdr };
        let price_hdr = header_cell_resizable("inp-col-price", cols[2], sort_label(&t!("budget.price"), InputSortCol::Price), 2, ColEdge::Left, |this| &mut this.inputs_page.cols, cx)
            .id("inp-sort-price")
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg))
            .tooltip(metra_app::tip("Ordenar por precio (menor a mayor / mayor a menor)"))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_input_sort(InputSortCol::Price, cx)));
        let price_hdr = if is_active(InputSortCol::Price) { price_hdr.text_color(active_fg) } else { price_hdr };
        let partial_hdr = header_cell_resizable("inp-col-partial", cols[3], sort_label(&t!("budget.partial"), InputSortCol::Partial), 3, ColEdge::Left, |this| &mut this.inputs_page.cols, cx)
            .id("inp-sort-partial")
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg))
            .tooltip(metra_app::tip("Ordenar por parcial (menor a mayor / mayor a menor)"))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_input_sort(InputSortCol::Partial, cx)));
        let partial_hdr = if is_active(InputSortCol::Partial) { partial_hdr.text_color(active_fg) } else { partial_hdr };
        let iu_hdr = header_cell_resizable("inp-col-iu", cols[4], sort_label("IU", InputSortCol::Index), 4, ColEdge::Left, |this| &mut this.inputs_page.cols, cx)
            .id("inp-sort-iu")
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg))
            .tooltip(metra_app::tip("Ordenar por índice unificado (ascendente / descendente)"))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_input_sort(InputSortCol::Index, cx)));
        let iu_hdr = if is_active(InputSortCol::Index) { iu_hdr.text_color(active_fg) } else { iu_hdr };
        let header = header_row(cx)
            .child(gutter(None, rows.len(), cx))
            .child(name_hdr)
            .child(unit_hdr)
            .child(qty_hdr)
            .child(price_hdr)
            .child(partial_hdr)
            .child(iu_hdr)
            .child(cell(Some(actions_w), cx));
        let mut body = div().flex().flex_none().flex_col();
        // The type of the input being made or edited: changing it moves every ACU row using it.
        if let Some(editor) = self.editor.as_ref().filter(|e| matches!(e.kind, Edit::NewInput | Edit::Input(_))) {
            let adding = matches!(editor.kind, Edit::NewInput);
            let mut types = div().flex().flex_wrap().items_center().gap_1().p_1();
            for input_type in self.snapshot.input_types.iter().filter(|kind| !InputType::is_subitem(&kind.id)) {
                let id = input_type.id.clone();
                types = types.child(
                    Button::new(record_id("new-input-type", &input_type.id)).outline().small().label(input_type.name.clone()).selected(editor.input_type.as_ref() == Some(&input_type.id)).on_click(
                        cx.listener(move |this, _, _, cx| {
                            if let Some(editor) = &mut this.editor {
                                editor.input_type = Some(id.clone());
                            }
                            cx.notify();
                        }),
                    ),
                );
            }
            if !adding {
                types = types.child(text(t!("budget.input_edit_all")).text_xs().text_color(cx.theme().muted_foreground));
            }
            body = body.child(types);
            if adding {
                body = body.child(self.input_editor_row("input:new".into(), cols, actions_w, cx));
            }
        }
        // The IU field's suggestions: type the name, pick it, its code goes in the field. Above
        // the list, whose rows all keep one height.
        if matches!(self.editor.as_ref().map(|editor| &editor.kind), Some(Edit::Input(_) | Edit::NewInput)) {
            body = body.children(self.index_suggestions(cx));
        }
        if self.snapshot.inputs.is_empty() {
            body = body.child(text(t!("budget.empty_inputs")).p_4());
        }
        let delete_tip: SharedString = crate::widgets::tip_keys("budget.delete", "keys.delete").into();
        let list = uniform_list(
            "input-sheet",
            rows.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                let this: &Budget = this;
                range
                    .map(|index| {
                        let row = match &rows[index] {
                            InputRow::Group { name, subtotal } => metra_app::estilo::row::summary(grid_row(cx), cx)
                                .child(cell(None, cx).text_sm().child(div().truncate().child(name.clone())))
                                .child(cell(Some(cols[0] + cols[1] + cols[2]), cx))
                                .child(number_cell(cols[3], money(*subtotal, 2), cx))
                                .child(cell(Some(cols[4] + actions_w), cx))
                                .into_any_element(),
                            InputRow::Input { at, quantity, partial } => this.input_row(&this.snapshot.inputs[*at], *quantity, *partial, cols, actions_w, disabled, &delete_tip, cx),
                        };
                        numbered(index + 1, rows.len(), row, cx)
                    })
                    .collect::<Vec<_>>()
            }),
        );
        let list = metra_app::estilo::scroll::scrolled(div().w_full().flex_1().min_h_0(), list, &self.inputs_page.scroll);
        let list = keyed(
            self,
            list,
            |this| &this.page_focus,
            ListActions::<Self, _> {
                marks: |this| &mut this.inputs_page.marks,
                order: Self::input_order,
                edit: |this, id, window, cx| this.edit(Edit::Input(id.clone()), window, cx),
                delete: |this, id, window, cx| this.delete_inputs(id, window, cx),
                add: |this, window, cx| this.edit(Edit::NewInput, window, cx),
                reveal: Some(Self::reveal_input),
            },
            cx,
        );
        let list = if disabled || self.editor.is_some() {
            list.into_any_element()
        } else {
            let budget = cx.entity().downgrade();
            list.capture_any_mouse_down(cx.listener(|this, event: &MouseDownEvent, _, _| {
                if event.button == MouseButton::Right {
                    this.inputs_page.menu_target = None;
                }
            }))
            .context_menu(move |menu, _, cx| {
                use crate::pick_items::Pick;
                let Some(b) = budget.upgrade() else {
                    return menu;
                };
                let state = b.read(cx);
                let Some(menu_id) = state.inputs_page.menu_target.clone() else {
                    return menu;
                };
                if state.snapshot.input(&menu_id).is_none() {
                    return menu;
                }
                let together = state.inputs_page.marks.count_with(&menu_id);
                if together > 1 {
                    let id = menu_id;
                    return menu.item(entry(t!("budget.delete_inputs", count = together), &budget, move |this, window, cx| this.delete_inputs(&id, window, cx)));
                }
                let (edit, insert, remove) = (menu_id.clone(), menu_id.clone(), menu_id);
                menu.item(entry(t!("budget.edit_input"), &budget, move |this, window, cx| this.edit(Edit::Input(edit.clone()), window, cx)))
                    .separator()
                    .item(entry(t!("pick.insert_menu"), &budget, move |this, window, cx| this.open_pick(Pick::Insert(insert.clone()), None, window, cx)))
                    .item(entry(t!("pick.remove_menu"), &budget, move |this, window, cx| this.open_pick(Pick::Remove(remove.clone()), None, window, cx)))
            })
            .into_any_element()
        };
        let footer = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .px_3()
            .py_1p5()
            .border_t_1()
            .border_color(cx.theme().border)
            .text_xs()
            .child(div().text_color(cx.theme().muted_foreground).child(format!("{count_shown} insumos")))
            .child(div().flex().items_center().gap_2().font_semibold().text_sm().child("TOTAL").child(money(total_shown, 2)));
        resizable_pane(pane.child(header).child(body).child(list).child(footer), |this| &mut this.inputs_page.cols, cx)
    }

    /// Each input type with its inputs below it, in the order of the fixed types (a handful:
    /// one pass over the inputs per type, nothing gathered).
    fn input_rows(&self) -> std::rc::Rc<[InputRow]> {
        self.input_rows_with_totals().0
    }

    fn input_rows_with_totals(&self) -> (std::rc::Rc<[InputRow]>, f64, usize) {
        self.inputs_page
            .rows
            .borrow_mut()
            .get_or_insert_with(|| {
                let list: std::rc::Rc<[InputRow]> = self.gather_input_rows().into();
                let mut total = 0.0;
                let mut count = 0usize;
                for row in list.iter() {
                    match row {
                        InputRow::Group { subtotal, .. } => total += *subtotal,
                        InputRow::Input { .. } => count += 1,
                    }
                }
                (list, total, count)
            })
            .clone()
    }

    fn toggle_input_sort(&mut self, col: InputSortCol, cx: &mut Context<Self>) {
        self.inputs_page.sort = match self.inputs_page.sort {
            Some((active, true)) if active == col => Some((col, false)),
            Some((active, false)) if active == col => None,
            _ => Some((col, true)),
        };
        self.inputs_page.forget_rows();
        cx.notify();
    }

    fn gather_input_rows(&self) -> Vec<InputRow> {
        let inputs = &self.snapshot.inputs;
        let costs = input_totals(&self.snapshot);
        // The search keeps the inputs whose name has what is typed, under their types.
        // The names come folded from the budget's index: nothing is folded per frame.
        let query = self.inputs_page.query.as_str();
        let hits: Option<Vec<bool>> = (!query.is_empty()).then(|| (0..inputs.len()).map(|at| self.snapshot.input_key(at).contains(query)).collect());
        let found = |at: usize| hits.as_ref().is_none_or(|hits| hits[at]);
        let mut rows = Vec::with_capacity(inputs.len() + self.snapshot.input_types.len());
        let mut group_entries: Vec<(usize, Option<f64>, f64)> = Vec::new();
        for input_type in self.snapshot.input_types.iter() {
            group_entries.clear();
            let mut subtotal = 0.0_f64;
            for (at, input) in inputs.iter().enumerate() {
                if input.type_id == input_type.id && found(at) {
                    let partial = costs.get(&input.id).copied().unwrap_or(0.);
                    let price = rounded(input.price.get(), MONEY);
                    let quantity = (price > 0. && !is_percent_of_labor(&input.unit_name)).then_some(partial / price);
                    subtotal += partial;
                    group_entries.push((at, quantity, partial));
                }
            }
            if !group_entries.is_empty() {
                if let Some((col, asc)) = self.inputs_page.sort {
                    group_entries.sort_by(|&(a, qty_a, part_a), &(b, qty_b, part_b)| {
                        let ord = match col {
                            InputSortCol::Name => self.snapshot.input_key(a).cmp(self.snapshot.input_key(b)),
                            InputSortCol::Unit => inputs[a]
                                .unit_name
                                .bytes()
                                .map(|b| b.to_ascii_lowercase())
                                .cmp(inputs[b].unit_name.bytes().map(|b| b.to_ascii_lowercase()))
                                .then_with(|| self.snapshot.input_key(a).cmp(self.snapshot.input_key(b))),
                            InputSortCol::Quantity => qty_a.unwrap_or(0.).total_cmp(&qty_b.unwrap_or(0.)).then_with(|| self.snapshot.input_key(a).cmp(self.snapshot.input_key(b))),
                            InputSortCol::Price => inputs[a].price.get().total_cmp(&inputs[b].price.get()).then_with(|| self.snapshot.input_key(a).cmp(self.snapshot.input_key(b))),
                            InputSortCol::Partial => part_a.total_cmp(&part_b).then_with(|| self.snapshot.input_key(a).cmp(self.snapshot.input_key(b))),
                            InputSortCol::Index => inputs[a]
                                .index
                                .as_deref()
                                .unwrap_or("")
                                .cmp(inputs[b].index.as_deref().unwrap_or(""))
                                .then_with(|| self.snapshot.input_key(a).cmp(self.snapshot.input_key(b))),
                        };
                        if asc { ord } else { ord.reverse() }
                    });
                }
                rows.push(InputRow::Group { name: input_type.name.to_uppercase().into(), subtotal });
                rows.extend(group_entries.iter().map(|&(at, quantity, partial)| InputRow::Input { at, quantity, partial }));
            }
        }
        rows
    }

    #[allow(clippy::too_many_arguments)]
    fn input_row(&self, input: &ProjectInput, quantity: Option<f64>, partial: f64, cols: [Pixels; 5], actions_w: Pixels, disabled: bool, delete_tip: &SharedString, cx: &mut Context<Self>) -> AnyElement {
        let id = record_id("input", &input.id);
        if matches!(&self.editor, Some(editor) if matches!(&editor.kind, Edit::Input(edited) if *edited == input.id)) {
            return self.input_editor_row(id, cols, actions_w, cx);
        }
        let delete = input.id.clone();
        let menu_id = delete.clone();
        let row = markable(
            grid_row(cx).id(id).debug_selector(|| format!("input-{}", input.name)),
            &input.id,
            &self.inputs_page.marks,
            |this| &mut this.inputs_page.marks,
            Self::input_order,
            |this, id, window, cx| this.edit(Edit::Input(id.clone()), window, cx),
            cx,
        )
        .child(cell(None, cx).pl_4().text_sm().child(div().truncate().child(SharedString::from(&input.name))))
        .child(cell(Some(cols[0]), cx).justify_center().text_sm().child(div().truncate().child(SharedString::from(&input.unit_name))))
        .child(number_cell(cols[1], quantity.map(|q| money(q, 2)).unwrap_or_default(), cx))
        .child(number_cell(cols[2], money(input.price.get(), 2), cx))
        .child(number_cell(cols[3], money(partial, 2), cx).font_medium())
        .child(cell(Some(cols[4]), cx).justify_center().text_sm().child(input.index.clone().unwrap_or_default()))
        .child(cell(Some(actions_w), cx).justify_center().child(crate::widgets::keyed_delete_button_with_tip(
            record_id("remove-input", &delete),
            delete_tip.clone(),
            disabled,
            cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.delete_inputs(&delete, window, cx)
            }),
            cx,
        )));
        // The row's menu is hoisted to the list container; record this row on right-click.
        if disabled || self.editor.is_some() {
            return row.into_any_element();
        }
        row.on_mouse_down(MouseButton::Right, cx.listener(move |this, _, _, _| {
            this.inputs_page.menu_target = Some(menu_id.clone());
        }))
        .into_any_element()
    }

    /// A key picked `id`: the list scrolls to its row (the type headings count as rows).
    fn reveal_input(&self, id: &RecordId) {
        let inputs = &self.snapshot.inputs;
        if let Some(at) = self.input_rows().iter().position(|row| matches!(row, InputRow::Input { at, .. } if inputs[*at].id == *id)) {
            self.inputs_page.scroll.scroll_to_item(at, ScrollStrategy::Nearest);
        }
    }

    /// The inputs as drawn, for a drag that marks from one to another.
    fn input_order(&self) -> Vec<RecordId> {
        let rows = self.input_rows();
        rows.iter()
            .filter_map(|row| match row {
                InputRow::Input { at, .. } => Some(self.snapshot.inputs[*at].id.clone()),
                InputRow::Group { .. } => None,
            })
            .collect()
    }

    /// Deletes the input, refused while an ACU uses it. When it is one of several picked, all of
    /// them leave behind one dialog that counts them and the ACU rows that use them, in one
    /// change: all of it or nothing.
    pub(crate) fn delete_inputs(&mut self, id: &RecordId, window: &mut Window, cx: &mut Context<Self>) {
        let picked = self.inputs_page.marks.with(id);
        if picked.len() < 2 {
            return self.delete(BudgetChange::DeleteInput(id.clone()), window, cx);
        }
        let inputs: rustc_hash::FxHashSet<&RecordId> = picked.iter().collect();
        let rows = self.snapshot.acus.iter().filter(|row| inputs.contains(&row.input_id)).count();
        let warning = t!("budget.delete_inputs_warning", inputs = picked.len(), rows = rows).to_string();
        self.confirm_all(vec![BudgetChange::DeleteInputs(picked)], "budget.delete_title", warning, |_| {}, window, cx);
    }

    fn input_editor_row(&self, id: ElementId, cols: [Pixels; 5], actions_w: Pixels, cx: &mut Context<Self>) -> AnyElement {
        let Some(editor) = &self.editor else {
            return div().into_any_element();
        };
        let (Some(name), Some(unit), Some(price), Some(index)) = (editor.field("budget.resource"), editor.field("budget.unit"), editor.field("budget.price"), editor.field("formula.index")) else {
            return div().into_any_element();
        };
        // The height of every row: the list is virtual and lays them out by the first one.
        let row = grid_row(cx)
            .id(id)
            .bg(cx.theme().accent)
            .child(input_cell(None, name, self.status.busy, cx))
            .child(input_cell(Some(cols[0]), unit, self.status.busy, cx))
            .child(cell(Some(cols[1]), cx))
            .child(input_cell(Some(cols[2]), price, self.status.busy, cx))
            .child(cell(Some(cols[3]), cx))
            .child(input_cell(Some(cols[4]), index, self.status.busy, cx))
            .child(cell(Some(actions_w), cx).px_0().justify_center().child(self.save_cancel("input-edit", cx)));
        self.escape_cancels(row, cx).into_any_element()
    }
}

impl Budget {
    pub(crate) fn merge_duplicates(&mut self, cx: &mut Context<Self>) {
        let merges: Vec<InputMerge> = self.snapshot.duplicate_inputs().iter().flat_map(|group| group[1..].iter().map(|drop| InputMerge { keep: group[0].id.clone(), drop: drop.id.clone() })).collect();
        if !merges.is_empty() {
            self.submit(Ok(BudgetChange::MergeInputs(merges)), cx);
        }
    }
}

/// An input's row in the editor (`editor.rs`).
impl Budget {
    pub(crate) fn input_fields(&self, id: &RecordId) -> Option<crate::editor::Start> {
        let row = self.snapshot.input(id)?;
        Some(crate::editor::Start {
            fields: vec![
                ("budget.resource", row.name.clone()),
                ("budget.unit", row.unit_name.clone()),
                ("budget.price", row.price.get().to_string()),
                ("formula.index", row.index.clone().unwrap_or_default()),
            ],
            input_type: Some(row.type_id.clone()),
            ..Default::default()
        })
    }

    /// A new input of the type chosen in the ACU, or the first one.
    pub(crate) fn new_input_fields(&self) -> crate::editor::Start {
        crate::editor::Start {
            fields: vec![("budget.resource", String::new()), ("budget.unit", String::new()), ("budget.price", String::new()), ("formula.index", String::new())],
            input_type: self.acu.input_type.clone().or_else(|| self.snapshot.input_types.first().map(|kind| kind.id.clone())),
            ..Default::default()
        }
    }

    /// What changed, and only that: an input's index is its catalog entry's, so changing only
    /// it leaves the input alone. None when the row is as it was, or gone.
    pub(crate) fn input_changes(&self, typed: &crate::editor::Typed, id: &RecordId) -> Result<Vec<BudgetChange>, String> {
        let Some(row) = self.snapshot.input(id) else {
            return Ok(Vec::new());
        };
        let (name, unit, price) = (typed.text("budget.resource"), typed.text("budget.unit"), typed.required("budget.price")?);
        let index = self.typed_index(typed)?;
        let mut changes = Vec::new();
        if name != row.name || unit != row.unit_name || price != row.price.get() {
            changes.push(BudgetChange::SaveInput { id: id.clone(), name, unit, price });
        }
        if let Some(kind) = typed.editor.input_type.as_ref().filter(|kind| **kind != row.type_id) {
            changes.push(BudgetChange::SetInputType { id: id.clone(), kind: kind.clone() });
        }
        if index != row.index {
            changes.push(BudgetChange::SetInputIndices(vec![metra_presupuesto::formula::InputIndex { input: id.clone(), index }]));
        }
        Ok(changes)
    }

    pub(crate) fn new_input_change(&self, typed: &crate::editor::Typed) -> Result<BudgetChange, String> {
        Ok(BudgetChange::CreateInput {
            name: typed.text("budget.resource"),
            unit: typed.text("budget.unit"),
            kind: typed.editor.input_type.clone().ok_or_else(|| t!("sheet.pick_input_type").to_string())?,
            price: typed.required("budget.price")?,
            index: self.typed_index(typed)?,
        })
    }
}
