//! The ACU of the row on screen: its rows, subpartida rows, the partidas that use it and the
//! analyses it can copy. The add row and its suggestions are in `add.rs`.

mod actions;
mod add;

use gpui_kit::{
    assets::IconName,
    base::StyledExt,
    component::{
        ActiveTheme, Disableable, Icon, Sizable,
        button::{Button, ButtonVariants},
        input::{Input, InputState},
        menu::ContextMenuExt,
    },
    prelude::FluentBuilder,
    *,
};
use metra_comun::RecordId;
use metra_presupuesto::{
    BudgetChange, BudgetItem, SubRow,
    format::{display_code, money},
    is_percent_of_labor,
};
use rust_i18n::t;

use super::{Budget, Edit, editor::is_type, lookups::CopySources, pick_items::Pick, widgets::*};
use metra_app::marks;

/// The "add resource" row at the bottom of the ACU: input (suggested from this project),
/// unit, crew (labor and equipment) or quantity, waste (materials) and price.
pub(super) struct AcuForm {
    /// Existing project input, picked or typed by its exact name; locks unit and price.
    pub(super) input: Option<RecordId>,
    /// With the subpartida type: the partida or subpartida of this project picked (the only
    /// way to add one: new subpartidas are made on their page).
    pub(super) sub: Option<RecordId>,
    pub(super) name: Entity<InputState>,
    pub(super) unit: Entity<InputState>,
    pub(super) crew: Entity<InputState>,
    pub(super) quantity: Entity<InputState>,
    pub(super) waste: Entity<InputState>,
    pub(super) price: Entity<InputState>,
    pub(super) _changes: Vec<Subscription>,
}

/// Productivity per day and hours per day of the selected item.
pub(super) struct YieldForm {
    pub(super) item: RecordId,
    pub(super) productivity: Entity<InputState>,
    pub(super) hours: Entity<InputState>,
    /// The saved productivity and hours the fields were filled with: when the partida's change
    /// elsewhere (paste, assistant), the fields follow instead of writing the old values back.
    pub(super) saved: (f64, f64),
    pub(super) _changes: Vec<Subscription>,
}

/// An input being replaced through the add row.
#[derive(Clone)]
pub(super) struct Replacing {
    pub(super) row: RecordId,
    /// In the partidas picked afterwards, not only in this one.
    pub(super) several: bool,
}

/// What the ACU tab keeps: its add row and forms.
pub(super) struct AcuState {
    /// The add row of the ACU is open.
    pub(super) adding: bool,
    /// Input type chosen in the add row; kept between rows.
    pub(super) input_type: Option<RecordId>,
    /// Built on render, when a window is at hand; dropped after a row is added.
    pub(super) form: Option<AcuForm>,
    pub(super) yield_form: Option<YieldForm>,
    /// The rows picked (`marks`); a double click edits. The menu of several picked rows deletes
    /// them together.
    pub(super) marks: marks::Marks,
    /// The row whose input the add row is replacing: it leaves when the new one is added.
    pub(super) replacing: Option<Replacing>,
    /// Analyses of other partidas offered to the empty ACU on screen, read for it alone.
    pub(super) copy_sources: Option<CopySources>,
    /// Resizable column widths (`[Und., Cuad., Cant., Desp., P.U., Parcial]`).
    pub(super) cols: ColWidths<6>,
}

impl Default for AcuState {
    fn default() -> Self {
        Self {
            adding: false,
            input_type: None,
            form: None,
            yield_form: None,
            marks: marks::Marks::default(),
            replacing: None,
            copy_sources: None,
            cols: ColWidths::new([46., 60., 70., 48., 68., 76.], [34., 44., 52., 36., 50., 56.], [100., 120., 140., 100., 140., 160.]),
        }
    }
}

impl AcuState {
    pub(super) fn reset_window_inputs(&mut self) {
        self.form = None;
        self.yield_form = None;
    }
}

impl Budget {
    /// Where a partida is used as a subpartida, each one a click away; a subpartida nobody uses
    /// can be deleted from here (it has no row in the sheet).
    pub(super) fn callers(&self, item: &BudgetItem, cx: &mut Context<Self>) -> Option<Div> {
        let callers: Vec<&BudgetItem> = self.snapshot.sub_callers(&item.id).filter_map(|row| self.snapshot.item(&row.item_id)).collect();
        if callers.is_empty() && !item.is_subitem() {
            return None;
        }
        let disabled = self.locked();
        let mut strip = div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap_1()
            .px_3()
            .py_1()
            .border_b_1()
            .border_color(cx.theme().border)
            .text_xs()
            .child(div().text_color(cx.theme().muted_foreground).child(format!("{}:", t!("budget.used_in"))));
        if callers.is_empty() {
            let id = item.id.clone();
            return Some(
                strip.child(div().flex_1().text_color(cx.theme().muted_foreground).child(t!("budget.unused_sub"))).child(
                    Button::new("delete-subitem")
                        .ghost()
                        .xsmall()
                        .icon(IconName::Delete)
                        .label(t!("budget.delete_subitem"))
                        .disabled(disabled)
                        .on_click(cx.listener(move |this, _, window, cx| this.delete(BudgetChange::DeleteItem(id.clone()), window, cx))),
                ),
            );
        }
        for caller in callers {
            let id = caller.id.clone();
            let label = match caller.code.as_str() {
                "" => caller.item.clone(),
                code => format!("{} {}", display_code(code), caller.item),
            };
            strip = strip.child(
                Button::new(record_id("caller", &caller.id))
                    .outline()
                    .xsmall()
                    .label(label)
                    // Going to where it is used only reads.
                    .disabled(self.status.busy || self.stale)
                    .on_click(cx.listener(move |this, _, _, cx| this.open_sub(id.clone(), cx))),
            );
        }
        Some(strip)
    }

    /// For an empty ACU: partidas with the same name and unit, in this or another project, whose
    /// analysis can be copied in one click (read for this partida alone, `lookups`).
    pub(super) fn acu_sources(&self, item: &BudgetItem, cx: &mut Context<Self>) -> Option<Div> {
        let sources = self.copy_sources_of(&item.id);
        if sources.is_empty() || self.locked() {
            return None;
        }
        let mut list = suggestion_list(cx).child(div().px_2().pb_1().text_xs().text_color(cx.theme().muted_foreground).child(t!("budget.copy_acu_hint")));
        for (index, known) in sources.iter().enumerate() {
            let target = item.id.clone();
            let source = known.source.clone();
            list = list.child(
                suggestion(("copy-acu", index), cx)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.current_item().is_some_and(|item| item.id == target) {
                            this.copy_acu(source.clone(), cx)
                        }
                    }))
                    .child(Icon::new(IconName::ArrowDown).size_4().flex_none())
                    .child(div().flex_1().min_w_0().truncate().text_sm().child(format!("{} · {}", item.item, known.project)))
                    .child(div().text_xs().text_color(cx.theme().muted_foreground).child(t!("budget.copy_acu_rows", count = known.rows))),
            );
        }
        Some(list)
    }

    /// The analysis sheet: yield, a total per input type, the resources and the add row.
    pub(super) fn acu(&self, item: &BudgetItem, detail: Div, cx: &mut Context<Self>) -> Div {
        let disabled = self.locked();
        let unit = if item.unit.is_empty() { "und" } else { &item.unit };
        let productivity = item.productivity.get();
        let hours = item.hours_per_day.get();
        let rows = self.sorted_acu_rows(&item.id);
        let subs: Vec<_> = self.snapshot.sub_rows(&item.id).filter_map(|row| Some((row, self.snapshot.item(&row.sub_id)?))).collect();
        // Accumulate all 5 input-type subtotals in a single pass instead of 5 separate scans per frame.
        let mut subtotals = [0.0_f64; TYPE_TAGS.len()];
        for &(row, input) in &rows {
            if let Some(pos) = TYPE_TAGS.iter().position(|(key, ..)| type_key(&input.type_id) == Some(*key)) {
                subtotals[pos] += row.partial_cost.get();
            }
        }
        if let Some(pos) = TYPE_TAGS.iter().position(|(key, ..)| *key == "subitem") {
            subtotals[pos] += subs.iter().map(|(row, _)| row.partial_cost.get()).sum::<f64>();
        }
        let chip = |label: &str, value: f64, color: u32| {
            div()
                .flex()
                .items_center()
                .rounded_sm()
                .border_1()
                .border_color(rgb(color))
                .overflow_hidden()
                .text_xs()
                .child(div().px_1p5().py_0p5().bg(rgb(color)).text_color(rgb(0xffffff)).font_semibold().child(format!("{label}:")))
                .child(div().px_1p5().py_0p5().child(money(value, 2)))
        };
        let mut chips = div().flex().flex_wrap().gap_1();
        for ((_, label, color), total) in TYPE_TAGS.iter().zip(subtotals) {
            chips = chips.child(chip(label, total, *color));
        }
        chips = chips.child(chip("CU", item.unit_cost.get(), 0x374151));
        let mut top = div().flex().flex_none().flex_wrap().items_end().gap_3().p_2();
        if let Some(form) = self.acu.yield_form.as_ref().filter(|form| form.item == item.id) {
            top = top
                .child(
                    div().flex().flex_col().child(div().text_xs().font_semibold().child(t!("budget.productivity"))).child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(div().w_20().child(Input::new(&form.productivity).small().disabled(disabled)))
                            .child(text(format!("{unit}/{}", t!("budget.per_day"))).text_xs()),
                    ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(div().text_xs().text_color(cx.theme().muted_foreground).child(t!("budget.hours_per_day")))
                        .child(div().w_16().child(Input::new(&form.hours).small().disabled(disabled))),
                );
        }
        let top = top.child(chips);
        let editing = self.editor.as_ref().and_then(|editor| match &editor.kind {
            Edit::Acu(id) => Some((id, editor)),
            _ => None,
        });
        let adding_material = self.acu.adding && self.acu.input_type.as_ref().is_some_and(|id| is_type(id, "material"));
        let show_waste = adding_material
            || (self.acu.adding && self.adding_sub())
            || editing.is_some_and(|(_, editor)| editor.field("budget.waste").is_some())
            || matches!(self.editor.as_ref().map(|editor| &editor.kind), Some(Edit::Sub(_)))
            || rows.iter().any(|(row, _)| row.waste.get() > 0.)
            || subs.iter().any(|(row, _)| row.waste.get() > 0.);
        let cols = [
            self.acu.cols.px(0),
            self.acu.cols.px(1),
            self.acu.cols.px(2),
            self.acu.cols.px(3),
            self.acu.cols.px(4),
            self.acu.cols.px(5),
        ];
        let actions_w = if self.acu.adding || editing.is_some() || !subs.is_empty() || matches!(self.editor.as_ref().map(|e| &e.kind), Some(Edit::Sub(_))) {
            px(ACTIONS)
        } else {
            px(38.)
        };
        let header = header_row(cx)
            .child(cell(Some(px(MARK)), cx))
            .child(header_cell(None, t!("budget.resource"), cx))
            .child(header_cell_resizable("acu-col-unit", cols[0], t!("budget.unit"), 0, ColEdge::Left, |this| &mut this.acu.cols, cx))
            .child(header_cell_resizable("acu-col-crew", cols[1], t!("budget.crew"), 1, ColEdge::Left, |this| &mut this.acu.cols, cx))
            .child(header_cell_resizable("acu-col-qty", cols[2], t!("budget.quantity"), 2, ColEdge::Left, |this| &mut this.acu.cols, cx))
            .when(show_waste, |header| header.child(header_cell_resizable("acu-col-waste", cols[3], t!("budget.waste_short"), 3, ColEdge::Left, |this| &mut this.acu.cols, cx)))
            .child(header_cell_resizable("acu-col-price", cols[4], t!("budget.unit_price_short"), 4, ColEdge::Left, |this| &mut this.acu.cols, cx))
            .child(header_cell_resizable("acu-col-partial", cols[5], t!("budget.partial"), 5, ColEdge::Left, |this| &mut this.acu.cols, cx))
            .child(cell(Some(actions_w), cx));
        let mut body = scroll_body("acu-sheet").track_scroll(&self.acu.marks.view);
        if rows.is_empty() && subs.is_empty() && !self.acu.adding {
            body = body.child(text(t!("budget.empty_acu")).p_3().text_color(cx.theme().muted_foreground)).children(self.acu_sources(item, cx));
        }
        let delete_tip: SharedString = tip_keys("budget.delete", "keys.delete").into();
        for (row, input) in rows.iter().copied() {
            let crew = row.crew_size.get();
            let percent = is_percent_of_labor(&input.unit_name);
            let quantity = if crew > 0. { crew * hours / productivity } else { row.quantity.get() };
            let waste = row.waste.get();
            let price = if percent { row.labor_base } else { row.applied_price };
            let input_name: SharedString = match upper(&input.name) {
                std::borrow::Cow::Borrowed(s) => SharedString::new(s),
                std::borrow::Cow::Owned(s) => SharedString::from(s),
            };
            let input_unit: SharedString = match upper(&input.unit_name) {
                std::borrow::Cow::Borrowed(s) => SharedString::new(s),
                std::borrow::Cow::Owned(s) => SharedString::from(s),
            };
            let line = grid_row(cx)
                .id(record_id("acu-row", &row.id))
                .child(cell(Some(px(MARK)), cx).justify_center().child(marker(type_color(&input.type_id))))
                .child(cell(None, cx).text_sm().child(div().truncate().child(input_name)))
                .child(cell(Some(cols[0]), cx).justify_center().text_sm().child(div().truncate().child(input_unit)));
            if let Some((_, editor)) = editing.filter(|(id, _)| **id == row.id) {
                let line = line
                    .h_9()
                    .bg(cx.theme().accent)
                    .child(match editor.field("budget.crew") {
                        Some(field) => input_cell(Some(cols[1]), field, self.status.busy, cx),
                        None => cell(Some(cols[1]), cx),
                    })
                    .child(match editor.field("budget.quantity") {
                        Some(field) => input_cell(Some(cols[2]), field, self.status.busy, cx),
                        None => number_cell(cols[2], money(quantity, 4), cx).text_color(cx.theme().muted_foreground),
                    })
                    .when(show_waste, |line| {
                        line.child(match editor.field("budget.waste") {
                            Some(field) => input_cell(Some(cols[3]), field, self.status.busy, cx),
                            None => cell(Some(cols[3]), cx),
                        })
                    })
                    .child(number_cell(cols[4], money(price.get(), 2), cx))
                    .child(number_cell(cols[5], money(row.partial_cost.get(), 2), cx))
                    .child(cell(Some(actions_w), cx).px_0().justify_center().child(self.save_cancel("acu-edit", cx)));
                body = body.child(self.escape_cancels(line, cx));
                continue;
            }
            let delete = row.id.clone();
            let (menu_row, menu_input, menu_item, budget) = (row.id.clone(), row.input_id.clone(), row.item_id.clone(), cx.entity().downgrade());
            // A click picks the row; a double click edits its amounts.
            let line = marks::markable(line, &row.id, &self.acu.marks, |this| &mut this.acu.marks, Self::acu_order, Self::edit_acu_key, cx)
                .child(number_cell(cols[1], if crew > 0. { money(crew, 4) } else { String::new() }, cx))
                .child(number_cell(cols[2], money(quantity, 4), cx))
                .when(show_waste, |line| line.child(number_cell(cols[3], if waste > 0. { format!("{waste}%") } else { String::new() }, cx)))
                .child(number_cell(cols[4], money(price.get(), 2), cx))
                .child(number_cell(cols[5], money(row.partial_cost.get(), 2), cx).font_medium())
                .child(cell(Some(actions_w), cx).justify_center().child(keyed_delete_button_with_tip(
                    record_id("delete-acu", &delete),
                    delete_tip.clone(),
                    disabled,
                    cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.delete(BudgetChange::DeleteAcu(delete.clone()), window, cx)
                    }),
                    cx,
                )));
            if disabled || self.editor.is_some() {
                body = body.child(line);
                continue;
            }
            // The row's amounts are this partida's; what is done to its input says how far it
            // reaches, the same three ways to change it and to delete it: this partida, the
            // partidas picked, the whole project.
            // Several rows picked, this one among them: the menu is about all of them.
            let line = line.context_menu(move |menu, window, cx| {
                // Read when the menu opens, not copied for every row drawn.
                let together = budget.upgrade().map(|budget| budget.read(cx).acu.marks.with(&menu_row)).unwrap_or_default();
                if together.len() > 1 {
                    let rows = together;
                    return menu.item(entry(t!("acu_menu.delete_rows", count = rows.len()), &budget, move |this, window, cx| {
                        this.acu.marks.clear();
                        this.delete_all(rows.iter().cloned().map(actions::delete_acu_row).collect(), window, cx)
                    }));
                }
                let (amounts, replicate, insert) = (menu_row.clone(), menu_row.clone(), menu_input.clone());
                // The row itself first (edit, change, delete), then what takes it to other partidas.
                let menu = menu.item(entry(t!("acu_menu.edit_amounts"), &budget, move |this, window, cx| this.edit_acu_row(amounts.clone(), window, cx)));
                let menu = menu.submenu(t!("acu_menu.change_input"), window, cx, {
                    let (budget, row, input) = (budget.clone(), menu_row.clone(), menu_input.clone());
                    move |menu, _, _| {
                        let (here, several, everywhere) = (row.clone(), row.clone(), input.clone());
                        menu.item(entry(t!("acu_menu.here"), &budget, move |this, window, cx| this.replace_acu_input(here.clone(), false, window, cx)))
                            .item(entry(t!("acu_menu.several"), &budget, move |this, window, cx| this.replace_acu_input(several.clone(), true, window, cx)))
                            .item(entry(t!("acu_menu.everywhere"), &budget, move |this, window, cx| this.edit_input_everywhere(everywhere.clone(), window, cx)))
                    }
                });
                let menu = menu.submenu(t!("acu_menu.delete_input"), window, cx, {
                    let (budget, row, input, item) = (budget.clone(), menu_row.clone(), menu_input.clone(), menu_item.clone());
                    move |menu, _, _| {
                        let (row, several, everywhere, item) = (row.clone(), input.clone(), input.clone(), item.clone());
                        menu.item(entry(t!("acu_menu.here"), &budget, move |this, window, cx| this.delete(BudgetChange::DeleteAcu(row.clone()), window, cx)))
                            .item(entry(t!("acu_menu.several"), &budget, move |this, window, cx| this.open_pick(Pick::Remove(several.clone()), Some(item.clone()), window, cx)))
                            .item(entry(t!("acu_menu.everywhere"), &budget, move |this, window, cx| {
                                // Out of every ACU: the input leaves the project with its last row.
                                let rows = this.snapshot.acus.iter().filter(|row| row.input_id == everywhere);
                                let rows = rows.map(|row| BudgetChange::DeleteAcu(row.id.clone())).collect();
                                this.delete_all(rows, window, cx)
                            }))
                    }
                });
                menu.separator().item(entry(t!("acu_menu.replicate"), &budget, move |this, window, cx| this.open_pick(Pick::Amounts(replicate.clone()), None, window, cx))).item(entry(
                    t!("acu_menu.insert"),
                    &budget,
                    move |this, window, cx| this.open_pick(Pick::Insert(insert.clone()), None, window, cx),
                ))
            });
            body = body.child(div().w_full().flex().flex_col().child(line));
        }
        for (row, used) in subs.iter().copied() {
            body = body.child(self.sub_line(row, used, show_waste, cols, actions_w, cx));
        }
        if self.acu.adding {
            body = body.child(self.acu_add_row(show_waste, cols, actions_w, cx));
        }
        let subitem = RecordId::new("input_type", "subitem");
        let footer = div()
            .flex()
            .flex_none()
            .flex_col()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .flex()
                    .child(
                        div().flex_1().flex().justify_center().border_r_1().border_color(cx.theme().border).child(
                            Button::new("open-add-input")
                                .ghost()
                                .small()
                                .icon(IconName::Plus)
                                .label(t!("budget.add_input_row"))
                                .disabled(disabled)
                                .on_click(cx.listener(|this, _, window, cx| this.open_acu_add(None, window, cx))),
                        ),
                    )
                    .child(
                        div().flex_1().flex().justify_center().child(
                            Button::new("open-add-subitem")
                                .ghost()
                                .small()
                                .icon(IconName::Plus)
                                .label(t!("budget.add_subitem_row"))
                                .disabled(disabled)
                                .on_click(cx.listener(move |this, _, window, cx| this.open_acu_add(Some(subitem.clone()), window, cx))),
                        ),
                    ),
            )
            .child(div().px_2().py_1().border_t_1().border_color(cx.theme().border).text_xs().text_color(cx.theme().muted_foreground).child(t!("budget.formula")));
        let body = keyed(
            self,
            body,
            |this| &this.detail_focus,
            ListActions::<Self, _> {
                marks: |this| &mut this.acu.marks,
                order: Self::acu_order,
                edit: Self::edit_acu_key,
                delete: Self::delete_acu_rows,
                add: |this, window, cx| this.open_acu_add(None, window, cx),
                reveal: None,
            },
            cx,
        );
        resizable_pane(detail.child(top).child(header).child(body).child(footer), |this| &mut this.acu.cols, cx)
    }

    /// A subpartida row: the partida it uses, its quantity and waste (edited in place), its
    /// unit cost as the price, and an arrow to its own ACU.
    pub(super) fn sub_line(&self, row: &SubRow, used: &BudgetItem, show_waste: bool, cols: [Pixels; 6], actions_w: Pixels, cx: &mut Context<Self>) -> AnyElement {
        let disabled = self.locked();
        let quantity = row.quantity.get();
        let waste = row.waste.get();
        let sub_name: SharedString = match upper(&used.item) {
            std::borrow::Cow::Borrowed(s) => SharedString::new(s),
            std::borrow::Cow::Owned(s) => s.into(),
        };
        let sub_unit: SharedString = match upper(&used.unit) {
            std::borrow::Cow::Borrowed(s) => SharedString::new(s),
            std::borrow::Cow::Owned(s) => s.into(),
        };
        let line = grid_row(cx)
            .id(record_id("sub-row", &row.id))
            .child(cell(Some(px(MARK)), cx).justify_center().child(marker(SUBITEM_COLOR)))
            .child(cell(None, cx).text_sm().child(div().truncate().child(sub_name)))
            .child(cell(Some(cols[0]), cx).justify_center().text_sm().child(div().truncate().child(sub_unit)))
            .child(cell(Some(cols[1]), cx));
        let editor = self.editor.as_ref().filter(|editor| matches!(&editor.kind, Edit::Sub(id) if *id == row.id));
        if let Some(editor) = editor {
            let line = line
                .h_9()
                .bg(cx.theme().accent)
                .child(match editor.field("budget.quantity") {
                    Some(field) => input_cell(Some(cols[2]), field, self.status.busy, cx),
                    None => cell(Some(cols[2]), cx),
                })
                .when(show_waste, |line| {
                    line.child(match editor.field("budget.waste") {
                        Some(field) => input_cell(Some(cols[3]), field, self.status.busy, cx),
                        None => cell(Some(cols[3]), cx),
                    })
                })
                .child(number_cell(cols[4], money(row.applied_price.get(), 2), cx))
                .child(number_cell(cols[5], money(row.partial_cost.get(), 2), cx))
                .child(cell(Some(actions_w), cx).px_0().justify_center().child(self.save_cancel("sub-edit", cx)));
            return self.escape_cancels(line, cx).into_any_element();
        }
        let delete = row.id.clone();
        let open = used.id.clone();
        // Its last use: the subpartida leaves with the row, and the dialog says so.
        let warning = if used.is_subitem() && self.snapshot.sub_callers(&used.id).nth(1).is_none() { "budget.sub_delete_last" } else { "budget.delete_warning" };
        // Picked, marked and edited as the input rows above (the same keys, the same drag).
        marks::markable(line, &row.id, &self.acu.marks, |this| &mut this.acu.marks, Self::acu_order, Self::edit_acu_key, cx)
            .child(number_cell(cols[2], money(quantity, 4), cx))
            .when(show_waste, |line| line.child(number_cell(cols[3], if waste > 0. { format!("{waste}%") } else { String::new() }, cx)))
            .child(number_cell(cols[4], money(row.applied_price.get(), 2), cx))
            .child(number_cell(cols[5], money(row.partial_cost.get(), 2), cx).font_medium())
            .child(
                cell(Some(actions_w), cx)
                    .justify_center()
                    .child(row_icon_button(
                        record_id("open-sub", &row.id),
                        IconName::ArrowRight,
                        Some(t!("budget.open_sub").into()),
                        false,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.open_sub(open.clone(), cx)
                        }),
                        cx,
                    ))
                    .child(keyed_delete_button(
                        record_id("delete-sub", &row.id),
                        disabled,
                        cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.confirm(BudgetChange::DeleteSub(delete.clone()), "budget.delete_title", warning, window, cx)
                        }),
                        cx,
                    )),
            )
            .into_any_element()
    }
}
