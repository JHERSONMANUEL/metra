//! The measurements (metrados) of the row on screen, edited in place.

pub(crate) mod steel;

use gpui_kit::{
    assets::IconName,
    base::StyledExt,
    component::{
        ActiveTheme, Disableable, Sizable,
        button::{Button, ButtonVariants},
    },
    prelude::FluentBuilder,
    *,
};
use metra_presupuesto::format::money;
use metra_presupuesto::{Amount, BudgetChange, BudgetItem, Measurement, formula_value};
use rust_i18n::t;

use super::{
    Budget, Edit,
    widgets::{cell, grid_row, header_cell, header_row, input_cell, number_cell},
};
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use metra_app::marks::{Marks, markable};

use super::widgets::*;

/// What the Metrados tab keeps besides the rows themselves.
pub(super) struct MetradosState {
    /// The partida on screen, still without a metrado, is being measured as steel.
    pub(super) steel: bool,
    /// The bars catalog is shown in place of the metrado de acero.
    pub(super) bars: bool,
    /// The row being added is worked out by a formula, not by its dimensions.
    pub(super) formula: bool,
    /// The rows picked (`marks`), of the measurements or of the steel, by their place: deleting
    /// one of several deletes them all.
    pub(super) marks: Marks<usize>,
    /// Scroll state for virtualized measurement and steel lists.
    pub(super) scroll: UniformListScrollHandle,
    /// Resizable column widths (`[Veces, Cant., Largo, Ancho, Alto, Parcial]`).
    pub(super) cols: ColWidths<6>,
}

impl Default for MetradosState {
    fn default() -> Self {
        Self {
            steel: false,
            bars: false,
            formula: false,
            marks: Marks::default(),
            scroll: UniformListScrollHandle::new(),
            cols: ColWidths::new([52., 52., 54., 54., 54., 78.], [38., 38., 40., 40., 40., 56.], [110., 110., 120., 120., 120., 160.]),
        }
    }
}

impl Budget {
    pub(super) fn measurements(&self, item: &BudgetItem, detail: Div, cx: &mut Context<Self>) -> Div {
        // A partida is measured one way: by its bars once it has any, or while the user chose
        // to and it has no rows yet.
        if !item.steel.is_empty() || (self.metrados.steel && item.quantities.is_empty()) {
            return match self.metrados.bars {
                true => self.bars(detail, cx),
                false => self.steel(item, detail, cx),
            };
        }
        let disabled = self.locked();
        let editing = self.editor.as_ref().and_then(|editor| match &editor.kind {
            Edit::Measurement(index) => Some((*index, editor)),
            _ => None,
        });
        let cols = [
            self.metrados.cols.px(0),
            self.metrados.cols.px(1),
            self.metrados.cols.px(2),
            self.metrados.cols.px(3),
            self.metrados.cols.px(4),
            self.metrados.cols.px(5),
        ];
        let actions_w = if editing.is_some() { px(ACTIONS) } else { px(38.) };
        let header = header_row(cx)
            .child(header_cell(None, t!("budget.description"), cx))
            .child(header_cell_resizable("met-col-times", cols[0], t!("budget.times_short"), 0, ColEdge::Left, |this| &mut this.metrados.cols, cx))
            .child(header_cell_resizable("met-col-count", cols[1], t!("budget.count_short"), 1, ColEdge::Left, |this| &mut this.metrados.cols, cx))
            .child(header_cell_resizable("met-col-len", cols[2], t!("budget.length_short"), 2, ColEdge::Left, |this| &mut this.metrados.cols, cx))
            .child(header_cell_resizable("met-col-wid", cols[3], t!("budget.width_short"), 3, ColEdge::Left, |this| &mut this.metrados.cols, cx))
            .child(header_cell_resizable("met-col-hei", cols[4], t!("budget.height_short"), 4, ColEdge::Left, |this| &mut this.metrados.cols, cx))
            .child(header_cell_resizable("met-col-part", cols[5], t!("budget.partial"), 5, ColEdge::Left, |this| &mut this.metrados.cols, cx))
            .child(cell(Some(actions_w), cx));
        let has_new = matches!(editing, Some((None, _)));
        let rows_len = item.quantities.len();
        let count = rows_len + usize::from(has_new);
        let delete_tip: SharedString = tip_keys("budget.delete", "keys.delete").into();
        let list = uniform_list(
            "measurement-sheet",
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                let Some(item) = this.current_item() else {
                    return Vec::new();
                };
                let editor_line = |id: ElementId, editor: &super::Editor, cx: &mut Context<Self>| -> Option<Stateful<Div>> {
                    let line = grid_row(cx)
                        .id(id)
                        .bg(cx.theme().accent)
                        .child(input_cell(None, editor.field("budget.description")?, this.status.busy, cx))
                        .child(input_cell(Some(cols[0]), editor.field("budget.times")?, this.status.busy, cx))
                        .child(input_cell(Some(cols[1]), editor.field("budget.count")?, this.status.busy, cx));
                    let line = match editor.field("budget.row_formula") {
                        Some(formula) => line.child(input_cell(Some(cols[2] + cols[3] + cols[4]), formula, this.status.busy, cx)),
                        None => line
                            .child(input_cell(Some(cols[2]), editor.field("budget.length")?, this.status.busy, cx))
                            .child(input_cell(Some(cols[3]), editor.field("budget.width")?, this.status.busy, cx))
                            .child(input_cell(Some(cols[4]), editor.field("budget.height")?, this.status.busy, cx)),
                    };
                    Some(line.child(cell(Some(cols[5]), cx)).child(cell(Some(actions_w), cx).px_0().justify_center().child(this.save_cancel("measure-edit", cx))))
                };
                let editing = this.editor.as_ref().and_then(|editor| match &editor.kind {
                    Edit::Measurement(index) => Some((*index, editor)),
                    _ => None,
                });
                let total_rows = item.quantities.len();
                range
                    .map(|index| {
                        if index >= total_rows {
                            if let Some((None, editor)) = editing
                                && let Some(line) = editor_line("measure:new".into(), editor, cx)
                            {
                                return this.escape_cancels(line, cx).into_any_element();
                            }
                            return div().into_any_element();
                        }
                        let row = &item.quantities[index];
                        let id = ElementId::from(("measure", index));
                        if let Some((_, editor)) = editing.filter(|(edited, _)| *edited == Some(index))
                            && let Some(line) = editor_line(id.clone(), editor, cx)
                        {
                            return this.escape_cancels(line, cx).into_any_element();
                        }
                        // Evaluate row formula once per visible row.
                        let (formula_wrong, row_total) = match &row.formula {
                            Some(formula) => match formula_value(formula) {
                                Ok(value) => (false, metra_calc::numero::rounded(row.times.get() * row.count.get() * value, metra_calc::numero::MONEY)),
                                Err(_) => (true, 0.),
                            },
                            None => (false, row.total()),
                        };
                        markable(
                            grid_row(cx).id(id).debug_selector(|| format!("measure-{index}")),
                            &index,
                            &this.metrados.marks,
                            |this| &mut this.metrados.marks,
                            move |_| (0..total_rows).collect(),
                            |this, index, window, cx| this.edit(Edit::Measurement(Some(*index)), window, cx),
                            cx,
                        )
                        .child(cell(None, cx).text_sm().child(div().truncate().child(SharedString::from(&row.description))))
                        .child(number_cell(cols[0], money(row.times.get(), 2), cx))
                        .child(number_cell(cols[1], money(row.count.get(), 2), cx))
                        .map(|line| match &row.formula {
                            Some(formula) => {
                                let tone = if formula_wrong { cx.theme().danger } else { cx.theme().muted_foreground };
                                line.child(
                                    cell(Some(cols[2] + cols[3] + cols[4]), cx)
                                        .text_sm()
                                        .text_color(tone)
                                        .child(div().truncate().child(SharedString::from(formula)))
                                        .id(("measure-formula", index))
                                        .when(formula_wrong, |cell| cell.tooltip(metra_app::tip(t!("budget.formula_wrong")))),
                                )
                            }
                            None => line
                                .child(number_cell(cols[2], dimension_text(row.length), cx))
                                .child(number_cell(cols[3], dimension_text(row.width), cx))
                                .child(number_cell(cols[4], dimension_text(row.height), cx)),
                        })
                        .child(number_cell(cols[5], money(row_total, 2), cx).font_medium())
                        .child(cell(Some(actions_w), cx).justify_center().child(keyed_delete_button_with_tip(
                            ("delete-measurement", index),
                            delete_tip.clone(),
                            disabled,
                            cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.remove_measurement(index, window, cx)
                            }),
                            cx,
                        )))
                        .into_any_element()
                    })
                    .collect::<Vec<_>>()
            }),
        );
        let body = metra_app::estilo::scroll::scrolled(div().w_full().flex_1().min_h_0(), list, &self.metrados.scroll);
        let footer = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap_2()
            .px_2()
            .py_1()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(Button::new("new-measurement").ghost().small().icon(IconName::Plus).label(t!("budget.add_measurement")).disabled(disabled).on_click(cx.listener(|this, _, window, cx| {
                this.metrados.formula = false;
                this.edit(Edit::Measurement(None), window, cx)
            })))
            .child(Button::new("new-formula-row").ghost().small().icon(IconName::Plus).label(t!("budget.add_formula_row")).tooltip(t!("budget.formula_row_hint")).disabled(disabled).on_click(
                cx.listener(|this, _, window, cx| {
                    this.metrados.formula = true;
                    this.edit(Edit::Measurement(None), window, cx)
                }),
            ))
            // Offered while the partida has no rows: measured as steel, its metrado is in kilos.
            .child(self.template_menu(item, cx))
            .child(div().text_xs().text_color(cx.theme().muted_foreground).child(t!("budget.measurement_formula")))
            .child(div().font_semibold().child(format!("{} {}", money(item.total_quantity.get(), 2), item.unit)));
        let body = keyed(
            self,
            body,
            |this| &this.detail_focus,
            ListActions::<Self, _> {
                marks: |this| &mut this.metrados.marks,
                order: |this| (0..this.current_item().map_or(0, |item| item.quantities.len())).collect(),
                edit: |this, index, window, cx| this.edit(Edit::Measurement(Some(*index)), window, cx),
                delete: |this, index, window, cx| this.remove_measurement(*index, window, cx),
                add: |this, window, cx| {
                    this.metrados.formula = false;
                    this.edit(Edit::Measurement(None), window, cx)
                },
                reveal: Some(|this, index| this.metrados.scroll.scroll_to_item(*index, ScrollStrategy::Nearest)),
            },
            cx,
        );
        resizable_pane(detail.child(header).child(body).child(footer), |this| &mut this.metrados.cols, cx)
    }
}

impl Budget {
    /// The template of the metrado: the normal rows or the steel bars. Normal is the default;
    /// the menu lists every template (steel for now), so more can be added here.
    pub(super) fn template_menu(&self, item: &BudgetItem, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let steel = !item.steel.is_empty() || (self.metrados.steel && item.quantities.is_empty());
        // A partida measured with bars cannot go back to rows until its bars are removed.
        let has_bars = !item.steel.is_empty();
        let budget = cx.entity().downgrade();
        let current = if steel { t!("steel.template_steel") } else { t!("steel.template_normal") };
        Button::new("metrado-template")
            .outline()
            .small()
            .icon(IconName::Layers)
            .label(format!("{}: {}", t!("steel.template"), current))
            .dropdown_caret(true)
            .disabled(self.locked())
            .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
                let normal = budget.clone();
                let steel_budget = budget.clone();
                menu.item(PopupMenuItem::new(t!("steel.template_normal")).checked(!steel).disabled(has_bars).on_click(move |_, _, cx| {
                    let _ = normal.update(cx, |this, cx| {
                        this.metrados.steel = false;
                        this.editor = None;
                        cx.notify();
                    });
                }))
                .item(PopupMenuItem::new(t!("steel.template_steel")).checked(steel).on_click(move |_, window, cx| {
                    let _ = steel_budget.update(cx, |this, cx| this.start_steel(window, cx));
                }))
            })
    }

    /// «Metrar como acero»: a partida with measurement rows loses them first, after a dialog
    /// (the rows are deleted); then the steel sheet is offered as usual.
    pub(super) fn start_steel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.current_item() else {
            return;
        };
        if item.quantities.is_empty() {
            self.metrados.steel = true;
            self.editor = None;
            cx.notify();
            return;
        }
        let clear = BudgetChange::Measurements { item: item.id.clone(), rows: Vec::new(), expected: item.quantities.clone() };
        // Accepting goes straight to the steel sheet: the choice was made once, in the menu.
        let then = |this: &mut Self| {
            this.metrados.steel = true;
            this.editor = None;
        };
        self.confirm_then(clear, "budget.delete_title", "steel.clear_warning", then, window, cx);
    }

    /// `rows` without the one at `index`, or without every picked row when it is one of several;
    /// none when that row is not there.
    pub(super) fn without_rows<T: Clone>(&self, rows: &[T], index: usize) -> Option<Vec<T>> {
        let gone = self.metrados.marks.with(&index);
        let left: Vec<T> = rows.iter().enumerate().filter(|(at, _)| !gone.contains(at)).map(|(_, row)| row.clone()).collect();
        (index < rows.len()).then_some(left)
    }

    /// Asks before `change` takes `count` rows out of a metrado: one dialog, which counts them
    /// when they are several.
    pub(super) fn remove_rows(&mut self, change: BudgetChange, count: usize, window: &mut Window, cx: &mut Context<Self>) {
        let warning = match count {
            1 => t!("budget.delete_warning"),
            count => t!("budget.delete_measurements_warning", count = count),
        };
        self.confirm_all(vec![change], "budget.delete_title", warning.to_string(), |_| {}, window, cx);
    }

    /// Removes the row, or every picked row when it is one of several, in one change.
    pub(super) fn remove_measurement(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.current_item() else {
            return;
        };
        let Some(rows) = self.without_rows(&item.quantities, index) else {
            return;
        };
        let count = item.quantities.len() - rows.len();
        self.remove_rows(BudgetChange::Measurements { item: item.id.clone(), rows, expected: item.quantities.clone() }, count, window, cx);
    }
}

/// A dimension as the row shows it: money-style, or a dash when the row has none.
fn dimension_text(value: Option<Amount>) -> String {
    value.map_or_else(|| "—".to_string(), |number| metra_presupuesto::format::dimension(number.get()))
}

/// A dimension as the cell takes it: the plain number, or empty when there is none.
fn dimension_field(value: Option<Amount>) -> String {
    value.map(|number| number.get().to_string()).unwrap_or_default()
}

impl Budget {
    /// The row's cells; a new one counts once, one element.
    pub(super) fn measurement_fields(&self, index: Option<usize>) -> Option<super::editor::Start> {
        let item = self.current_item()?;
        let row = index.and_then(|index| item.quantities.get(index));
        let mut fields = vec![
            ("budget.description", row.map(|row| row.description.clone()).unwrap_or_default()),
            ("budget.times", row.map_or(1., |row| row.times.get()).to_string()),
            ("budget.count", row.map_or(1., |row| row.count.get()).to_string()),
        ];
        // A row has a formula or dimensions: as it was made, or as the button pressed says.
        let formula = match row {
            Some(row) => row.formula.clone(),
            None => self.metrados.formula.then(String::new),
        };
        match formula {
            Some(formula) => fields.push(("budget.row_formula", formula)),
            None => fields.extend([
                ("budget.length", dimension_field(row.and_then(|row| row.length))),
                ("budget.width", dimension_field(row.and_then(|row| row.width))),
                ("budget.height", dimension_field(row.and_then(|row| row.height))),
            ]),
        }
        Some(super::editor::Start::of(fields))
    }

    /// The partida's rows with this one in its place (or added last).
    pub(super) fn measurement_change(&self, typed: &super::editor::Typed, index: Option<usize>) -> Result<BudgetChange, String> {
        let item = self.current_item().ok_or_else(|| t!("sheet.pick_item").to_string())?;
        let dimension = |label: &str| typed.optional(label).map(|number| number.map(Amount::new));
        let row = Measurement {
            description: typed.text("budget.description"),
            times: Amount::new(typed.required("budget.times")?),
            count: Amount::new(typed.required("budget.count")?),
            length: dimension("budget.length")?,
            width: dimension("budget.width")?,
            height: dimension("budget.height")?,
            formula: match typed.cell("budget.row_formula") {
                Some(formula) if formula.is_empty() => return Err(t!("budget.formula_needed").to_string()),
                formula => formula,
            },
        };
        let mut rows = item.quantities.clone();
        match index {
            Some(index) => *rows.get_mut(index).ok_or_else(|| t!("sheet.refresh_measurements").to_string())? = row,
            None => rows.push(row),
        }
        Ok(BudgetChange::Measurements { item: item.id.clone(), rows, expected: item.quantities.clone() })
    }
}
