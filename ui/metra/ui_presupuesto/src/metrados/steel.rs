//! The metrado de acero of the row on screen, edited in place: groups of equal bars whose
//! weight in kilos is the partida's metrado. And the bars catalog of the database, which only
//! fills a new row in (each row keeps its own values).

use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::{
    assets::IconName,
    base::StyledExt,
    component::{
        ActiveTheme, Disableable, Sizable,
        button::{Button, ButtonVariants},
        input::{Input, InputState},
        menu::{DropdownMenu, PopupMenuItem},
    },
    *,
};
use metra_comun::RecordId;
use metra_presupuesto::{Amount, BudgetChange, BudgetItem, SteelRow, nominal_weight};
use rust_i18n::t;

use crate::{
    Budget, Edit, Editor,
    editor::{number, value},
    widgets::*,
};
use metra_app::marks::markable;

// Column widths of the steel sheet and of the catalog.
const SMALL: f32 = 48.;
const BAR: f32 = 72.;
const NUMBER: f32 = 60.;
const EXTRA: f32 = 108.;
const KILOS: f32 = 80.;

/// What the row being edited keeps besides its fields: the bar picked and which extras count.
pub(crate) struct SteelEdit {
    pub(crate) bar: String,
    pub(crate) hooks: bool,
    pub(crate) splices: bool,
}

/// The fields of a steel row, in the order they are shown.
pub(crate) const ROW_FIELDS: [&str; 9] =
    ["budget.description", "steel.similar", "steel.count", "steel.weight", "steel.length", "steel.hook_count", "steel.hook_length", "steel.splice_count", "steel.splice_length"];

/// The fields of a bar of the catalog.
pub(crate) const BAR_FIELDS: [&str; 5] = ["steel.bar_name", "steel.diameter", "steel.weight", "steel.hook", "steel.splice"];

/// A number as a field shows it: no trailing zeros.
fn shown(value: f64) -> String {
    value.to_string()
}

/// The row an editor holds, as typed.
pub(crate) fn typed_row(editor: &Editor, cx: &App) -> Result<SteelRow, String> {
    let steel = editor.steel.as_ref().ok_or_else(|| t!("steel.pick_bar").to_string())?;
    if steel.bar.is_empty() {
        return Err(t!("steel.pick_bar").to_string());
    }
    let field = |label: &str| editor.field(label).map(|input| value(input, cx)).unwrap_or_default();
    let amount = |label: &str| -> Result<Amount, String> { Ok(Amount::new(number(&field(label), false)?.unwrap_or(0.))) };
    Ok(SteelRow {
        description: field("budget.description"),
        similar: amount("steel.similar")?,
        count: amount("steel.count")?,
        bar: steel.bar.clone(),
        weight: amount("steel.weight")?,
        length: amount("steel.length")?,
        hooks: steel.hooks,
        hook_count: amount("steel.hook_count")?,
        hook_length: amount("steel.hook_length")?,
        splices: steel.splices,
        splice_count: amount("steel.splice_count")?,
        splice_length: amount("steel.splice_length")?,
    })
}

impl Budget {
    /// What a steel row starts with: the row being edited, or one bar of the bar the partida
    /// used last (else the catalog's 1/2", else its first) with that bar's catalog values.
    pub(crate) fn steel_fields(&self, item: &BudgetItem, index: Option<usize>) -> (SteelEdit, Vec<(&'static str, String)>) {
        let row = match index.and_then(|index| item.steel.get(index)) {
            Some(row) => row.clone(),
            None => {
                let bars = &self.snapshot.steel_bars;
                let last = item.steel.last().map(|row| row.bar.as_str());
                let bar = last.and_then(|name| bars.iter().find(|bar| bar.name == name)).or_else(|| bars.iter().find(|bar| bar.name == "1/2\"")).or(bars.first());
                let zero = Amount::new(0.);
                SteelRow {
                    description: String::new(),
                    similar: Amount::new(1.),
                    count: Amount::new(1.),
                    bar: bar.map(|bar| bar.name.clone()).or(last.map(str::to_owned)).unwrap_or_default(),
                    weight: bar.map_or(zero, |bar| bar.weight),
                    length: zero,
                    hooks: false,
                    hook_count: Amount::new(2.),
                    hook_length: bar.map_or(zero, |bar| bar.hook),
                    splices: false,
                    splice_count: Amount::new(1.),
                    splice_length: bar.map_or(zero, |bar| bar.splice),
                }
            }
        };
        let new = index.is_none();
        let values = [
            row.description.clone(),
            shown(row.similar.get()),
            shown(row.count.get()),
            shown(row.weight.get()),
            // A new row waits for its length.
            if new { String::new() } else { shown(row.length.get()) },
            shown(row.hook_count.get()),
            shown(row.hook_length.get()),
            shown(row.splice_count.get()),
            shown(row.splice_length.get()),
        ];
        (SteelEdit { bar: row.bar, hooks: row.hooks, splices: row.splices }, ROW_FIELDS.into_iter().zip(values).collect())
    }

    /// The fields of a bar of the catalog: the one being edited, or an empty one.
    pub(crate) fn bar_fields(&self, id: Option<&RecordId>) -> Vec<(&'static str, String)> {
        let bar = id.and_then(|id| self.snapshot.steel_bars.iter().find(|bar| bar.id == *id));
        let values = match bar {
            Some(bar) => [bar.name.clone(), shown(bar.diameter.get()), shown(bar.weight.get()), shown(bar.hook.get()), shown(bar.splice.get())],
            None => Default::default(),
        };
        BAR_FIELDS.into_iter().zip(values).collect()
    }

    /// The change a steel row being edited stands for.
    pub(crate) fn steel_change(&self, editor: &Editor, index: Option<usize>, cx: &App) -> Result<BudgetChange, String> {
        let item = self.current_item().ok_or_else(|| t!("sheet.pick_item").to_string())?;
        let row = typed_row(editor, cx)?;
        let mut rows = item.steel.clone();
        match index {
            Some(index) => *rows.get_mut(index).ok_or_else(|| t!("sheet.refresh_measurements").to_string())? = row,
            None => rows.push(row),
        }
        Ok(BudgetChange::Steel { item: item.id.clone(), rows, expected: item.steel.clone() })
    }

    /// The change a bar being edited stands for. Without a weight, the bar takes the nominal
    /// one of its diameter.
    pub(crate) fn bar_change(&self, editor: &Editor, id: Option<&RecordId>, cx: &App) -> Result<BudgetChange, String> {
        let field = |label: &str| editor.field(label).map(|input| value(input, cx)).unwrap_or_default();
        let amount = |label: &str| number(&field(label), false).map(|number| number.unwrap_or(0.));
        let diameter = amount("steel.diameter")?;
        let weight = match number(&field("steel.weight"), true)? {
            Some(weight) if weight > 0. => weight,
            _ => nominal_weight(diameter),
        };
        Ok(BudgetChange::SaveBar { id: id.cloned(), name: field("steel.bar_name"), diameter, weight, hook: amount("steel.hook")?, splice: amount("steel.splice")? })
    }

    /// A bar picked for the row being edited: its name, weight, hook and splice fill in.
    pub(crate) fn pick_bar(&mut self, bar: &RecordId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bar) = self.snapshot.steel_bars.iter().find(|row| row.id == *bar).cloned() else {
            return;
        };
        let Some(editor) = &mut self.editor else {
            return;
        };
        let Some(steel) = &mut editor.steel else {
            return;
        };
        steel.bar = bar.name.clone();
        let fields: Vec<(Entity<InputState>, f64)> = [("steel.weight", bar.weight), ("steel.hook_length", bar.hook), ("steel.splice_length", bar.splice)]
            .into_iter()
            .filter_map(|(label, amount)| Some((editor.field(label)?.clone(), amount.get())))
            .collect();
        for (field, amount) in fields {
            field.update(cx, |state, cx| state.set_value(shown(amount), window, cx));
        }
        cx.notify();
    }

    /// Removes the row, or every picked row when it is one of several, in one change.
    pub(crate) fn remove_steel(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.current_item() else {
            return;
        };
        let Some(rows) = self.without_rows(&item.steel, index) else {
            return;
        };
        let count = item.steel.len() - rows.len();
        self.remove_rows(BudgetChange::Steel { item: item.id.clone(), rows, expected: item.steel.clone() }, count, window, cx);
    }

    /// Hooks or splices of a row as shown: how many and how long, or a dash when they do not count.
    fn extra(on: bool, count: Amount, length: Amount) -> String {
        match on {
            true => format!("{} × {}", money(count.get(), 0), money(length.get(), 2)),
            false => "—".to_owned(),
        }
    }

    /// The cells of the steel row being edited.
    fn steel_line(&self, id: ElementId, editor: &Editor, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let steel = editor.steel.as_ref()?;
        let field = |label: &str| editor.field(label);
        let small = |input: &Entity<InputState>| div().flex_1().min_w_0().child(Input::new(input).xsmall().w_full().disabled(self.status.busy));
        // A checkbox, then how many × how long: the values stay while the box is off.
        let extra = |box_id: &'static str, on: bool, count: &Entity<InputState>, length: &Entity<InputState>, set: fn(&mut SteelEdit, bool), cx: &mut Context<Self>| {
            cell(Some(px(EXTRA)), cx)
                .px_0p5()
                .gap_0p5()
                .child(Checkbox::new(box_id).checked(on).on_click(cx.listener(move |this, checked: &bool, _, cx| {
                    if let Some(steel) = this.editor.as_mut().and_then(|editor| editor.steel.as_mut()) {
                        set(steel, *checked);
                    }
                    cx.notify();
                })))
                .child(small(count))
                .child(div().text_xs().child("×"))
                .child(small(length))
        };
        let budget = cx.entity().downgrade();
        let bars = self.snapshot.steel_bars.clone();
        let picked = steel.bar.clone();
        let label = if picked.is_empty() { t!("steel.pick_bar").to_string() } else { picked.clone() };
        let bar = Button::new("steel-bar").outline().xsmall().label(label).dropdown_caret(true).dropdown_menu_with_anchor(Anchor::TopLeft, move |mut menu, _, _| {
            if bars.is_empty() {
                menu = menu.item(PopupMenuItem::new(t!("steel.no_bars")));
            }
            for bar in bars.iter() {
                let budget = budget.clone();
                let id = bar.id.clone();
                menu = menu.item(PopupMenuItem::new(bar.name.clone()).checked(bar.name == picked).on_click(move |_, window, cx| {
                    let _ = budget.update(cx, |this, cx| this.pick_bar(&id, window, cx));
                }));
            }
            menu
        });
        // What the row weighs as typed so far.
        let (partial, kilos) = match typed_row(editor, cx) {
            Ok(row) => (money(row.partial(), 2), money(row.kilos(), 2)),
            Err(_) => (String::new(), String::new()),
        };
        let hooks = extra("steel-hooks", steel.hooks, field("steel.hook_count")?, field("steel.hook_length")?, |steel, on| steel.hooks = on, cx);
        let splices = extra("steel-splices", steel.splices, field("steel.splice_count")?, field("steel.splice_length")?, |steel, on| steel.splices = on, cx);
        Some(
            grid_row(cx)
                .id(id)
                .bg(cx.theme().accent)
                .child(input_cell(None, field("budget.description")?, self.status.busy, cx))
                .child(input_cell(Some(px(SMALL)), field("steel.similar")?, self.status.busy, cx))
                .child(input_cell(Some(px(SMALL)), field("steel.count")?, self.status.busy, cx))
                .child(cell(Some(px(BAR)), cx).px_0p5().child(bar))
                .child(input_cell(Some(px(NUMBER)), field("steel.weight")?, self.status.busy, cx))
                .child(input_cell(Some(px(NUMBER)), field("steel.length")?, self.status.busy, cx))
                .child(hooks)
                .child(splices)
                .child(number_cell(px(NUMBER), partial, cx).text_color(cx.theme().muted_foreground))
                .child(number_cell(px(KILOS), kilos, cx).text_color(cx.theme().muted_foreground))
                .child(cell(Some(px(ACTIONS)), cx).px_0().justify_center().child(self.save_cancel("steel-edit", cx))),
        )
    }

    /// The metrado de acero of `item`.
    pub(crate) fn steel(&self, item: &BudgetItem, detail: Div, cx: &mut Context<Self>) -> Div {
        let disabled = self.locked();
        let editing = self.editor.as_ref().and_then(|editor| match &editor.kind {
            Edit::Steel(index) => Some((*index, editor)),
            _ => None,
        });
        let header = header_row(cx)
            .child(header_cell(None, t!("budget.description"), cx))
            .child(header_cell(Some(px(SMALL)), t!("steel.similar_short"), cx))
            .child(header_cell(Some(px(SMALL)), t!("steel.count_short"), cx))
            .child(header_cell(Some(px(BAR)), t!("steel.bar"), cx))
            .child(header_cell(Some(px(NUMBER)), t!("steel.weight_short"), cx))
            .child(header_cell(Some(px(NUMBER)), t!("steel.length_short"), cx))
            .child(header_cell(Some(px(EXTRA)), t!("steel.hooks"), cx))
            .child(header_cell(Some(px(EXTRA)), t!("steel.splices"), cx))
            .child(header_cell(Some(px(NUMBER)), t!("steel.partial"), cx))
            .child(header_cell(Some(px(KILOS)), t!("steel.kilos"), cx))
            .child(cell(Some(px(ACTIONS)), cx));
        let has_new = matches!(editing, Some((None, _)));
        let count = item.steel.len() + usize::from(has_new);
        let delete_tip: SharedString = tip_keys("budget.delete", "keys.delete").into();
        let list = uniform_list(
            "steel-sheet",
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                let Some(item) = this.current_item() else {
                    return Vec::new();
                };
                let editing = this.editor.as_ref().and_then(|editor| match &editor.kind {
                    Edit::Steel(index) => Some((*index, editor)),
                    _ => None,
                });
                let total_rows = item.steel.len();
                range
                    .map(|index| {
                        if index >= total_rows {
                            if let Some((None, editor)) = editing
                                && let Some(line) = this.steel_line("steel:new".into(), editor, cx)
                            {
                                return this.escape_cancels(line, cx).into_any_element();
                            }
                            return div().into_any_element();
                        }
                        let row = &item.steel[index];
                        let id = ElementId::from(("steel", index));
                        if let Some((_, editor)) = editing.filter(|(edited, _)| *edited == Some(index))
                            && let Some(line) = this.steel_line(id.clone(), editor, cx)
                        {
                            return this.escape_cancels(line, cx).into_any_element();
                        }
                        markable(
                            grid_row(cx).id(id).debug_selector(|| format!("steel-{index}")),
                            &index,
                            &this.metrados.marks,
                            |this| &mut this.metrados.marks,
                            move |_| (0..total_rows).collect(),
                            |this, index, window, cx| this.edit(Edit::Steel(Some(*index)), window, cx),
                            cx,
                        )
                        .child(cell(None, cx).text_sm().child(div().truncate().child(SharedString::from(&row.description))))
                        .child(number_cell(px(SMALL), money(row.similar.get(), 0), cx))
                        .child(number_cell(px(SMALL), money(row.count.get(), 0), cx))
                        .child(cell(Some(px(BAR)), cx).justify_center().text_sm().child(SharedString::from(&row.bar)))
                        .child(number_cell(px(NUMBER), money(row.weight.get(), 3), cx))
                        .child(number_cell(px(NUMBER), money(row.length.get(), 2), cx))
                        .child(number_cell(px(EXTRA), Self::extra(row.hooks, row.hook_count, row.hook_length), cx))
                        .child(number_cell(px(EXTRA), Self::extra(row.splices, row.splice_count, row.splice_length), cx))
                        .child(number_cell(px(NUMBER), money(row.partial(), 2), cx))
                        .child(number_cell(px(KILOS), money(row.kilos(), 2), cx).font_medium())
                        .child(cell(Some(px(ACTIONS)), cx).justify_center().child(keyed_delete_button_with_tip(
                            ("delete-steel", index),
                            delete_tip.clone(),
                            disabled,
                            cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.remove_steel(index, window, cx)
                            }),
                            cx,
                        )))
                        .into_any_element()
                    })
                    .collect::<Vec<_>>()
            }),
        );
        let body = metra_app::estilo::scroll::scrolled(div().w_full().flex_1().min_h_0(), list, &self.metrados.scroll);
        // Kilos of each bar, in the order the catalog lists them (thinnest first), then the rest.
        let summary = if item.steel.is_empty() {
            String::new()
        } else {
            let mut totals: rustc_hash::FxHashMap<&str, f64> = rustc_hash::FxHashMap::default();
            for row in &item.steel {
                *totals.entry(row.bar.as_str()).or_default() += row.kilos();
            }
            let mut by_bar: Vec<(&str, f64, usize)> = totals
                .into_iter()
                .map(|(bar, kilos)| {
                    let rank = self.snapshot.steel_bars.iter().position(|row| row.name == bar).unwrap_or(usize::MAX);
                    (bar, kilos, rank)
                })
                .collect();
            by_bar.sort_unstable_by_key(|&(_, _, rank)| rank);
            use std::fmt::Write;
            let mut summary = String::with_capacity(by_bar.len() * 18);
            for (i, (bar, kilos, _)) in by_bar.iter().enumerate() {
                if i > 0 {
                    summary.push_str(" · ");
                }
                let _ = write!(summary, "{bar}: {} kg", money(*kilos, 2));
            }
            summary
        };
        let mut actions = div().flex().items_center().gap_1().child(
            Button::new("new-steel")
                .ghost()
                .small()
                .icon(IconName::Plus)
                .label(t!("steel.add"))
                .disabled(disabled)
                .on_click(cx.listener(|this, _, window, cx| this.edit(Edit::Steel(None), window, cx))),
        );
        actions = actions.child(Button::new("steel-bars").ghost().small().label(t!("steel.catalog")).on_click(cx.listener(|this, _, _, cx| {
            this.metrados.bars = true;
            this.metrados.marks.clear();
            this.editor = None;
            cx.notify();
        })));
        actions = actions.child(self.template_menu(item, cx));
        let hint = if summary.is_empty() { t!("steel.formula").to_string() } else { summary };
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
            .child(actions)
            .child(div().flex_1().min_w_0().truncate().text_xs().text_color(cx.theme().muted_foreground).child(hint))
            .child(div().font_semibold().child(format!("{} {}", money(item.total_quantity.get(), 2), item.unit)));
        let body = keyed(
            self,
            body,
            |this| &this.detail_focus,
            ListActions::<Self, _> {
                marks: |this| &mut this.metrados.marks,
                order: |this| (0..this.current_item().map_or(0, |item| item.steel.len())).collect(),
                edit: |this, index, window, cx| this.edit(Edit::Steel(Some(*index)), window, cx),
                delete: |this, index, window, cx| this.remove_steel(*index, window, cx),
                add: |this, window, cx| this.edit(Edit::Steel(None), window, cx),
                reveal: Some(|this, index| this.metrados.scroll.scroll_to_item(*index, ScrollStrategy::Nearest)),
            },
            cx,
        );
        detail.child(header).child(body).child(footer)
    }

    /// The bars catalog of the database, in place of the metrado while it is open.
    pub(crate) fn bars(&self, detail: Div, cx: &mut Context<Self>) -> Div {
        let disabled = self.locked();
        let editing = self.editor.as_ref().and_then(|editor| match &editor.kind {
            Edit::Bar(id) => Some((id.clone(), editor)),
            _ => None,
        });
        let header = header_row(cx)
            .child(header_cell(None, t!("steel.bar"), cx))
            .child(header_cell(Some(px(EXTRA)), t!("steel.diameter"), cx))
            .child(header_cell(Some(px(EXTRA)), t!("steel.weight"), cx))
            .child(header_cell(Some(px(EXTRA)), t!("steel.hook"), cx))
            .child(header_cell(Some(px(EXTRA)), t!("steel.splice"), cx))
            .child(cell(Some(px(ACTIONS)), cx));
        let line = |id: ElementId, editor: &Editor, cx: &mut Context<Self>| -> Option<Stateful<Div>> {
            Some(
                grid_row(cx)
                    .id(id)
                    .h_9()
                    .bg(cx.theme().accent)
                    .child(input_cell(None, editor.field("steel.bar_name")?, self.status.busy, cx))
                    .child(input_cell(Some(px(EXTRA)), editor.field("steel.diameter")?, self.status.busy, cx))
                    .child(input_cell(Some(px(EXTRA)), editor.field("steel.weight")?, self.status.busy, cx))
                    .child(input_cell(Some(px(EXTRA)), editor.field("steel.hook")?, self.status.busy, cx))
                    .child(input_cell(Some(px(EXTRA)), editor.field("steel.splice")?, self.status.busy, cx))
                    .child(cell(Some(px(ACTIONS)), cx).px_0().justify_center().child(self.save_cancel("bar-edit", cx))),
            )
        };
        let mut body = scroll_body("steel-bars-sheet").track_scroll(&self.metrados.marks.view);
        let count = self.snapshot.steel_bars.len();
        for (index, bar) in self.snapshot.steel_bars.iter().enumerate() {
            let id = ElementId::from(("bar", index));
            if let Some((_, editor)) = editing.as_ref().filter(|(edited, _)| edited.as_ref() == Some(&bar.id))
                && let Some(line) = line(id.clone(), editor, cx)
            {
                body = body.child(self.escape_cancels(line, cx));
                continue;
            }
            // As every list: a click picks, Ctrl+click and dragging mark, a double click edits.
            body = body.child(
                markable(
                    grid_row(cx).id(id).debug_selector(|| format!("bar-{index}")),
                    &index,
                    &self.metrados.marks,
                    |this| &mut this.metrados.marks,
                    move |_| (0..count).collect(),
                    |this, index, window, cx| this.edit_bar(*index, window, cx),
                    cx,
                )
                .child(cell(None, cx).text_sm().child(bar.name.clone()))
                .child(number_cell(px(EXTRA), money(bar.diameter.get(), 1), cx))
                .child(number_cell(px(EXTRA), money(bar.weight.get(), 3), cx))
                .child(number_cell(px(EXTRA), money(bar.hook.get(), 2), cx))
                .child(number_cell(px(EXTRA), money(bar.splice.get(), 2), cx))
                .child(cell(Some(px(ACTIONS)), cx).justify_center().child(keyed_delete_button(
                    ("delete-bar", index),
                    disabled,
                    cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.delete_bar(index, window, cx)
                    }),
                    cx,
                ))),
            );
        }
        if let Some((None, editor)) = &editing
            && let Some(line) = line("bar:new".into(), editor, cx)
        {
            body = body.child(self.escape_cancels(line, cx));
        }
        let footer = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .px_2()
            .py_1()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(Button::new("steel-bars-back").ghost().small().icon(IconName::ArrowLeft).label(t!("steel.back")).on_click(cx.listener(|this, _, _, cx| {
                this.metrados.bars = false;
                this.metrados.marks.clear();
                this.editor = None;
                cx.notify();
            })))
            .child(
                Button::new("new-bar")
                    .ghost()
                    .small()
                    .icon(IconName::Plus)
                    .label(t!("steel.add_bar"))
                    .disabled(disabled)
                    .on_click(cx.listener(|this, _, window, cx| this.edit(Edit::Bar(None), window, cx))),
            )
            .child(div().flex_1().min_w_0().text_xs().text_color(cx.theme().muted_foreground).child(t!("steel.catalog_hint")));
        // The keys of every list: ↑ ↓ pick, Enter edits, Supr deletes, Ins adds a bar.
        let body = keyed(
            self,
            body,
            |this| &this.detail_focus,
            ListActions::<Self, _> {
                marks: |this| &mut this.metrados.marks,
                order: |this| (0..this.snapshot.steel_bars.len()).collect(),
                edit: |this, index, window, cx| this.edit_bar(*index, window, cx),
                delete: |this, index, window, cx| this.delete_bar(*index, window, cx),
                add: |this, window, cx| this.edit(Edit::Bar(None), window, cx),
                reveal: None,
            },
            cx,
        );
        detail.child(header).child(body).child(footer)
    }

    /// Edits the bar of the catalog at `index`.
    fn edit_bar(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.snapshot.steel_bars.get(index).map(|bar| bar.id.clone()) {
            self.edit(Edit::Bar(Some(id)), window, cx);
        }
    }

    /// Deletes the bar of the catalog at `index`, behind the dialog (one bar at a time: the
    /// catalog has no change for several).
    fn delete_bar(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.snapshot.steel_bars.get(index).map(|bar| bar.id.clone()) {
            self.confirm(BudgetChange::DeleteBar(id), "budget.delete_title", "steel.delete_bar_warning", window, cx);
        }
    }
}

impl Budget {
    /// A steel row in the editor: a new one starts at its length, the bar already picked.
    pub(crate) fn steel_start(&self, index: Option<usize>) -> Option<crate::editor::Start> {
        let (state, fields) = self.steel_fields(self.current_item()?, index);
        Some(crate::editor::Start { fields, focus: if index.is_none() { 4 } else { 0 }, steel: Some(state), ..Default::default() })
    }
}
