//! The ACU's add row: the input or subpartida being added in the sheet's own columns, its type
//! buttons and hints, and the names that match what is typed (this project's first, with their
//! price; then other projects'). `acu.rs` draws the rows already there.

use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Disableable, Selectable, Sizable,
        button::{Button, ButtonVariants},
    },
    prelude::FluentBuilder,
    *,
};
use metra_comun::RecordId;
use metra_presupuesto::{
    InputType,
    format::{display_code, money},
    is_percent_of_labor,
    search::{self, Query},
};
use rust_i18n::t;

use crate::{Budget, editor::is_type, widgets::*};

impl Budget {
    /// The add row, in the same columns as the sheet, with the matching inputs of this project below.
    pub(crate) fn acu_add_row(&self, show_waste: bool, cols: [Pixels; 6], actions_w: Pixels, cx: &mut Context<Self>) -> Div {
        let Some(form) = &self.acu.form else {
            return div();
        };
        let disabled = self.locked();
        let adding_sub = self.adding_sub();
        let linked = if adding_sub { form.sub.is_some() } else { form.input.is_some() };
        let crew_row = self.acu_row_uses_crew(cx);
        let material = self.acu.input_type.as_ref().is_some_and(|id| is_type(id, "material"));
        let percent = is_percent_of_labor(&form.unit.read(cx).value());
        let mut types = div().flex().flex_wrap().items_center().gap_1().p_1();
        // Subpartidas have their own button («Agregar subpartida»): they are not an input.
        for input_type in self.snapshot.input_types.iter().filter(|kind| !InputType::is_subitem(&kind.id)) {
            let id = input_type.id.clone();
            types = types.child(
                Button::new(record_id("acu-type", &input_type.id))
                    .outline()
                    .xsmall()
                    .child(marker(type_color(&input_type.id)))
                    .label(input_type.name.clone())
                    .selected(self.acu.input_type.as_ref() == Some(&input_type.id))
                    .disabled(disabled || (linked && !adding_sub))
                    .on_click(cx.listener(move |this, _, _, cx| this.set_acu_type(id.clone(), cx))),
            );
        }
        let color = self.acu.input_type.as_ref().map_or(0x9ca3af, type_color);
        let line = grid_row(cx)
            .id("acu-add-row")
            .h_9()
            .bg(cx.theme().accent)
            .child(cell(Some(px(MARK)), cx).justify_center().child(marker(color)))
            .child(input_cell(None, &form.name, disabled, cx))
            .child(input_cell(Some(cols[0]), &form.unit, disabled || linked, cx))
            .child(if crew_row { input_cell(Some(cols[1]), &form.crew, disabled, cx) } else { cell(Some(cols[1]), cx) })
            .child(if crew_row { number_cell(cols[2], t!("budget.auto"), cx).text_color(cx.theme().muted_foreground) } else { input_cell(Some(cols[2]), &form.quantity, disabled, cx) })
            .when(show_waste, |line| line.child(if material || adding_sub { input_cell(Some(cols[3]), &form.waste, disabled, cx) } else { cell(Some(cols[3]), cx) }))
            // A subpartida's price is its unit cost, never typed.
            .child(input_cell(Some(cols[4]), &form.price, disabled || linked || adding_sub, cx))
            .child(cell(Some(cols[5]), cx))
            .child(
                cell(Some(actions_w), cx).justify_center().child(
                    div()
                        .flex()
                        .gap_0p5()
                        .child(
                            Button::new("add-acu-row")
                                .primary()
                                .xsmall()
                                .icon(IconName::Check)
                                .tooltip(t!("budget.save"))
                                .disabled(disabled)
                                .on_click(cx.listener(|this, _, window, cx| this.add_acu_row(window, cx))),
                        )
                        .child(Button::new("close-acu-row").ghost().xsmall().icon(IconName::Close).tooltip(t!("budget.close")).on_click(cx.listener(|this, _, _, cx| this.close_acu_add(cx)))),
                ),
            );
        if adding_sub {
            return self.sub_add_block(types, self.escape_cancels(line, cx), linked, cx);
        }
        // An input appears once per partida: the one already in this ACU is edited in its row.
        let item = self.current_item().map(|item| &item.id);
        let row_of = |input: &RecordId| item.and_then(|item| self.snapshot.acu_row_of(item, input)).map(|row| row.id.clone());
        if let Some(row) = form.input.as_ref().and_then(row_of) {
            let warning = div().flex().items_center().gap_2().px_2().py_1().bg(metra_app::estilo::theme::notice(cx)).child(text(t!("budget.already_in_acu")).flex_1().text_xs()).child(
                Button::new("edit-existing-acu")
                    .outline()
                    .xsmall()
                    .label(t!("budget.edit_its_row"))
                    .disabled(disabled)
                    .on_click(cx.listener(move |this, _, window, cx| this.edit_acu_row(row.clone(), window, cx))),
            );
            return div().flex().flex_col().border_b_1().border_color(cx.theme().border).child(types).child(self.escape_cancels(line, cx)).child(warning);
        }
        let hint = if linked {
            t!("budget.linked_hint").to_string()
        } else if crew_row {
            t!("budget.crew_hint").to_string()
        } else if percent {
            t!("budget.percent_hint").to_string()
        } else {
            t!("budget.quantity_hint").to_string()
        };
        let block = div()
            .flex()
            .flex_col()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(types)
            .child(self.escape_cancels(line, cx))
            .child(div().px_2().py_1().text_xs().text_color(cx.theme().muted_foreground).child(hint));
        if linked {
            return block;
        }
        // Only while typing. This project's inputs come first, with their price (one name,
        // one price); then names from other projects, which take this project's own price.
        let typed = form.name.read(cx).value().to_string();
        let Some(query) = Query::new(&typed) else {
            return block;
        };
        // Every name is folded once per load (project) or catalog read; a keystroke only ranks.
        let mut own: Vec<_> = self.snapshot.search_inputs(&query, SUGGESTIONS).into_iter().map(|input| (input, row_of(&input.id))).collect();
        // Inputs this ACU already has go last, marked: picking one opens its row.
        own.sort_by_key(|(_, row)| row.is_some());
        // The catalog holds this project's names too; they are listed above with their price.
        let mut exact = false;
        let others: Vec<_> = self
            .catalog
            .search_inputs(&query, SUGGESTIONS + own.len())
            .into_iter()
            .filter(|known| {
                let key = search::fold(&known.name);
                exact |= query.is_exact(&key);
                !self.snapshot.has_input_key(&key)
            })
            .take(SUGGESTIONS.saturating_sub(own.len()))
            .collect();
        // A name that is already there is picked from the list (its unit and type come along).
        exact |= self.snapshot.has_input_key(&search::fold(&typed));
        let mut list = suggestion_list(cx);
        for (input, row) in own {
            let id = input.id.clone();
            let used = row.is_some();
            let line = suggestion(record_id("suggest", &input.id), cx)
                .on_click(cx.listener(move |this, _, window, cx| match &row {
                    Some(row) => this.edit_acu_row(row.clone(), window, cx),
                    None => this.pick_input(id.clone(), window, cx),
                }))
                .child(marker(type_color(&input.type_id)))
                .child(div().flex_1().min_w_0().truncate().text_sm().child(input.name.to_uppercase()))
                .child(div().text_xs().text_color(cx.theme().muted_foreground).child(input.type_name.clone()))
                .child(div().w_12().text_sm().child(input.unit_name.clone()));
            list = list.child(if used {
                line.text_color(cx.theme().muted_foreground).child(div().w_20().flex().justify_end().text_xs().text_color(cx.theme().warning).child(t!("budget.in_this_acu")))
            } else {
                line.child(div().w_20().flex().justify_end().text_sm().child(money(input.price.get(), 2)))
            });
        }
        for (index, known) in others.into_iter().enumerate() {
            let picked = known.clone();
            list = list.child(
                suggestion(("catalog", index), cx)
                    .on_click(cx.listener(move |this, _, window, cx| this.pick_catalog_input(&picked, window, cx)))
                    .child(marker(type_color(&known.type_id)))
                    .child(div().flex_1().min_w_0().truncate().text_sm().child(known.name.to_uppercase()))
                    .child(div().text_xs().text_color(cx.theme().muted_foreground).child(known.type_name.clone()))
                    .child(div().w_12().text_sm().child(known.unit.clone()))
                    .child(div().w_20().flex().justify_end().text_xs().text_color(cx.theme().muted_foreground).child(t!("budget.other_project"))),
            );
        }
        if !exact {
            list = list.child(new_name_hint(typed.trim(), cx));
        }
        block.child(list)
    }

    /// The add row with the subpartida type: this project's subpartidas and partidas that match
    /// what is typed (not the partida itself), each with its unit cost. A new one is made on the
    /// subpartidas page, a button away, with what was typed.
    pub(crate) fn sub_add_block(&self, types: Div, line: Stateful<Div>, linked: bool, cx: &mut Context<Self>) -> Div {
        let hint = if linked { t!("budget.sub_linked_hint") } else { t!("budget.sub_hint") };
        let create = Button::new("create-subitem")
            .outline()
            .xsmall()
            .icon(IconName::Plus)
            .label(t!("budget.sub_create_page"))
            .disabled(self.locked())
            .on_click(cx.listener(|this, _, window, cx| this.create_subitem_from_acu(window, cx)));
        let block = div()
            .flex()
            .flex_col()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(types)
            .child(line)
            .child(div().flex().items_center().gap_2().px_2().py_1().child(div().flex_1().text_xs().text_color(cx.theme().muted_foreground).child(hint.to_string())).child(create));
        let (Some(form), Some(item), false) = (&self.acu.form, self.current_item(), linked) else {
            return block;
        };
        let typed = form.name.read(cx).value();
        if typed.trim().is_empty() {
            return block;
        }
        // Subpartidas first (they exist to be used), then the sheet's partidas: ranked once per
        // text and snapshot, not per frame.
        // This partida and those that use it, at any depth, would use themselves: not offered.
        let mut above: rustc_hash::FxHashSet<&RecordId> = rustc_hash::FxHashSet::default();
        let mut queue: Vec<&RecordId> = vec![&item.id];
        above.insert(&item.id);
        let mut next = 0;
        while let Some(&id) = queue.get(next) {
            next += 1;
            for row in self.snapshot.sub_callers(id) {
                if above.insert(&row.item_id) {
                    queue.push(&row.item_id);
                }
            }
        }
        let found: Vec<_> = self.suggest_items(&typed).into_iter().filter(|other| !above.contains(&other.id)).take(SUGGESTIONS).collect();
        if found.is_empty() {
            return block.child(div().px_2().pb_1().text_xs().text_color(cx.theme().muted_foreground).child(t!("budget.sub_none_found")));
        }
        let mut list = suggestion_list(cx);
        for other in found {
            let id = other.id.clone();
            let used = self.snapshot.sub_rows(&item.id).any(|row| row.sub_id == other.id);
            let place = if other.is_subitem() { self.snapshot.subitem_code(&other.id).to_owned() } else { display_code(&other.code) };
            let line = suggestion(record_id("suggest-sub", &other.id), cx)
                .child(marker(type_color(&RecordId::new("input_type", "subitem"))))
                .child(div().flex_1().min_w_0().truncate().text_sm().child(other.item.to_uppercase()))
                .child(div().text_xs().text_color(cx.theme().muted_foreground).child(place))
                .child(div().w_12().text_sm().child(other.unit.clone()));
            list = list.child(if used {
                line.text_color(cx.theme().muted_foreground).child(div().w_20().flex().justify_end().text_xs().text_color(cx.theme().warning).child(t!("budget.in_this_acu")))
            } else {
                line.on_click(cx.listener(move |this, _, window, cx| this.pick_sub(id.clone(), window, cx))).child(div().w_20().flex().justify_end().text_sm().child(money(other.unit_cost.get(), 2)))
            });
        }
        block.child(list)
    }
}
