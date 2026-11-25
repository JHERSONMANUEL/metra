//! How the sheet is drawn: the list of rows, a title's heading, a partida's row, the row
//! being added and its suggestions.

use super::*;

impl Budget {
    pub(in crate::presupuesto) fn item_list(&self, cx: &mut Context<Self>) -> Div {
        let disabled = self.locked() || self.editor.is_some();
        let selected = self.sheet.selected.is_some();
        let arrow = |id: &'static str, icon: IconName, tip: &'static str, keys: &'static str, direction: Move, cx: &mut Context<Self>| {
            // An icon alone: a fixed width, wider than the icon, and no padding to squeeze it out.
            flow_tool(Button::new(id))
                .px_0()
                .w(px(40.))
                .ghost()
                .icon(icon)
                .tooltip(tip_keys(tip, keys))
                .disabled(disabled || !selected)
                .on_click(cx.listener(move |this, _, _, cx| this.move_selected(direction, cx)))
        };
        // One run of tools, in order, going on to a second line when the first is full; the
        // search and the assistant together at the end of the last line.
        let toolbar = flow(cx)
            .child(
                flow_tool(Button::new("new-title"))
                    .ghost()
                    .icon(IconName::Plus)
                    .label(t!("budget.add_title"))
                    .disabled(disabled)
                    .on_click(cx.listener(|this, _, window, cx| this.add(ItemKind::Title, window, cx))),
            )
            .child(
                flow_tool(Button::new("new-item"))
                    .ghost()
                    .icon(IconName::Plus)
                    .label(t!("budget.add_item"))
                    .disabled(disabled)
                    .on_click(cx.listener(|this, _, window, cx| this.add(ItemKind::Item, window, cx))),
            )
            .child(rule(cx))
            .child(
                flow_tool(Button::new("edit-selected"))
                    .ghost()
                    .label(t!("budget.edit"))
                    .tooltip(tip_keys("budget.edit_tip", "keys.edit"))
                    .disabled(disabled || !selected)
                    .on_click(cx.listener(|this, _, window, cx| this.edit_selected(window, cx))),
            )
            .child(
                flow_tool(Button::new("delete-selected"))
                    .ghost()
                    .icon(IconName::Delete)
                    .label(t!("budget.delete"))
                    .tooltip(tip_keys("budget.delete_tip", "keys.delete"))
                    .disabled(disabled || !selected)
                    .on_click(cx.listener(|this, _, window, cx| this.delete_selected(window, cx))),
            )
            .child(rule(cx))
            .child(arrow("move-up", IconName::ArrowUp, "budget.move_up", "keys.move_up", Move::Up, cx))
            .child(arrow("move-down", IconName::ArrowDown, "budget.move_down", "keys.move_down", Move::Down, cx))
            .child(rule(cx))
            .child(arrow("move-out", IconName::ArrowLeft, "budget.move_out", "keys.move_out", Move::Out, cx))
            .child(arrow("move-in", IconName::ArrowRight, "budget.move_in", "keys.move_in", Move::In, cx))
            .child(rule(cx))
            .child(
                flow_tool(Button::new("unfold-all"))
                    .ghost()
                    .icon(IconName::ChevronDown)
                    .label(t!("sheet.unfold"))
                    .tooltip(t!("sheet.unfold_all"))
                    .on_click(cx.listener(|this, _, _, cx| this.fold_all(None, false, cx))),
            )
            .child(
                flow_tool(Button::new("fold-all"))
                    .ghost()
                    .icon(IconName::ChevronRight)
                    .label(t!("sheet.fold"))
                    .tooltip(t!("sheet.fold_all"))
                    .on_click(cx.listener(|this, _, _, cx| this.fold_all(None, true, cx))),
            )
            .child(rule(cx))
            .child(
                flow_tool(Button::new("review"))
                    .ghost()
                    .icon(IconName::Check)
                    .label(t!("review.button"))
                    .tooltip(t!("review.tip"))
                    .on_click(cx.listener(|this, _, window, cx| this.open_review(window, cx))),
            )
            .child(rule(cx))
            // Pushed to the right end of whichever line they land on.
            .child(
                div()
                    .ml_auto()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .children(self.sheet.search.as_ref().map(|(search, _)| div().w_72().child(Input::new(search).cleanable(true).prefix(self.search_in_picker(cx)))))
                    .child(self.assistant_button(Scope::Budget, cx)),
            );
        let rows = self.rows().list.clone();
        let item_width = self.item_width(cx);
        let header = header_row(cx)
            .child(gutter(None, rows.len(), cx))
            .child(header_cell(Some(item_width), t!("budget.item_column"), cx))
            .child(header_cell(None, t!("budget.item_level"), cx))
            .child(header_cell(Some(px(UNIT)), t!("budget.item_unit"), cx))
            .child(header_cell(Some(px(AMOUNT)), t!("budget.measured_short"), cx))
            .child(header_cell(Some(px(AMOUNT)), t!("budget.unit_cost_short"), cx))
            .child(header_cell(Some(px(TOTAL)), t!("budget.partial"), cx).justify_end());
        // Only the rows on screen are built and laid out (a virtual list), however long the
        // budget; every row has the same height for that.
        let body = if rows.is_empty() {
            // An empty budget says how to begin and offers it right there.
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .p_6()
                .child(div().text_sm().font_semibold().child(t!("budget.empty_items")))
                .child(div().text_xs().text_color(cx.theme().muted_foreground).child(t!("budget.empty_start")))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            Button::new("empty-new-title")
                                .primary()
                                .icon(IconName::Plus)
                                .label(t!("budget.add_title"))
                                .disabled(disabled)
                                .on_click(cx.listener(|this, _, window, cx| this.add(ItemKind::Title, window, cx))),
                        )
                        .child(
                            Button::new("empty-new-item")
                                .outline()
                                .icon(IconName::Plus)
                                .label(t!("budget.add_item"))
                                .disabled(disabled)
                                .on_click(cx.listener(|this, _, window, cx| this.add(ItemKind::Item, window, cx))),
                        ),
                )
                .into_any_element()
        } else {
            let list = uniform_list(
                "budget-sheet",
                rows.len(),
                cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                    let this: &Budget = this;
                    range
                        .map(|index| {
                            let row = match rows[index] {
                                SheetRow::New => this.new_item_row(cx),
                                SheetRow::Item(at) => this.item_row(&this.snapshot.items[at], cx),
                            };
                            numbered(index + 1, rows.len(), row, cx)
                        })
                        .collect::<Vec<_>>()
                }),
            );
            crate::comun::estilo::scroll::scrolled(div().w_full().flex_1().min_h_0(), list, &self.sheet.scroll).into_any_element()
        };
        pane(cx)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::sheet_key))
            .child(toolbar)
            .child(header)
            .child(body)
            .children(self.item_suggestions(cx))
            .child(div().flex_none().px_2().py_1().border_t_1().border_color(cx.theme().border).text_xs().text_color(cx.theme().muted_foreground).child(t!("budget.sheet_hint")))
    }

    /// The cells of a title or item being created or edited: its code as a field with «Editar
    /// ítem», else as BIX gives it (`code`).
    fn item_editor_cells(&self, code: &str, title: bool, cx: &mut Context<Self>) -> Option<Vec<Div>> {
        let editor = self.editor.as_ref()?;
        let code = match editor.field("budget.code") {
            Some(field) => input_cell(Some(self.item_width(cx)), field, self.busy, cx),
            None => cell(Some(self.item_width(cx)), cx).text_sm().text_color(cx.theme().muted_foreground).child(display_code(code)),
        };
        let field = editor.field("budget.description")?;
        let name = input_cell(None, field, self.busy, cx);
        let mut cells = vec![code, name];
        if title {
            cells.push(cell(Some(px(UNIT)), cx));
        } else {
            cells.push(input_cell(Some(px(UNIT)), editor.field("budget.item_unit")?, self.busy, cx));
        }
        cells.push(cell(Some(px(AMOUNT * 2. + TOTAL)), cx).px_0().justify_end().child(self.save_cancel("item-edit", cx)));
        Some(cells)
    }

    fn new_item_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(Edit::Item { kind, .. }) = self.editor.as_ref().map(|e| &e.kind) else {
            return div().into_any_element();
        };
        let code = self.rows().pending.clone().unwrap_or_default();
        let Some(cells) = self.item_editor_cells(&code, *kind == ItemKind::Title, cx) else {
            return div().into_any_element();
        };
        let row = grid_row(cx).id("new-item-row").bg(cx.theme().accent).children(cells);
        self.escape_cancels(row, cx).into_any_element()
    }

    /// Partidas of the shared catalog (every project, and this one's own) while the
    /// description of an item is typed. A name not there yet joins the catalog when saved.
    fn item_suggestions(&self, cx: &mut Context<Self>) -> Option<Div> {
        let editor = self.editor.as_ref()?;
        let Edit::Item { kind: ItemKind::Item, .. } = &editor.kind else {
            return None;
        };
        let typed = editor.field("budget.description")?.read(cx).value().to_string();
        let query = Query::new(&typed)?;
        let found = self.catalog.search_items(&query, SUGGESTIONS);
        // Once a name is written in full, the list has done its job.
        if found.iter().any(|item| query.is_exact(&search::fold(&item.name))) {
            return None;
        }
        let mut list = suggestion_list(cx);
        for (index, item) in found.into_iter().enumerate() {
            let (picked_name, picked_unit) = (item.name.clone(), item.unit.clone());
            list = list.child(
                suggestion(("item-suggest", index), cx)
                    .on_click(cx.listener(move |this, _, window, cx| this.pick_item_name(&picked_name, &picked_unit, window, cx)))
                    .child(div().flex_1().min_w_0().truncate().text_sm().child(item.name.clone()))
                    .child(div().w_12().text_sm().child(item.unit.clone())),
            );
        }
        Some(list.child(new_name_hint(typed.trim(), cx)))
    }

    /// The name of the row on screen. A subpartida has no row in the sheet, so its name and unit
    /// are edited here (Enter saves, Escape cancels).
    pub(in crate::presupuesto) fn heading_name(&self, item: &BudgetItem, cx: &mut Context<Self>) -> AnyElement {
        let name = div().truncate().text_sm().font_semibold().child(SharedString::from(&item.item));
        if !item.is_subitem() {
            return name.into_any_element();
        }
        let editing = self.editor.as_ref().filter(|editor| matches!(&editor.kind, Edit::Item { id: Some(id), .. } if *id == item.id));
        if let Some(editor) = editing
            && let (Some(text), Some(unit)) = (editor.field("budget.description"), editor.field("budget.item_unit"))
        {
            let fields = div()
                .id("subitem-name")
                .flex()
                .items_center()
                .gap_1()
                .child(div().flex_1().min_w_0().child(Input::new(text).small().disabled(self.busy)))
                .child(div().w_16().child(Input::new(unit).small().disabled(self.busy)))
                .child(self.save_cancel("subitem-edit", cx));
            return self.escape_cancels(fields, cx).into_any_element();
        }
        let id = item.id.clone();
        div()
            .flex()
            .items_center()
            .gap_1()
            .min_w_0()
            .child(name)
            .child(div().text_xs().text_color(cx.theme().muted_foreground).child(item.unit.clone()))
            .child(
                Button::new("rename-subitem")
                    .ghost()
                    .small()
                    .label(t!("budget.edit"))
                    .disabled(self.locked())
                    .on_click(cx.listener(move |this, _, window, cx| this.edit_subitem(id.clone(), window, cx))),
            )
            .into_any_element()
    }

    /// The picker at the left of the search field: where it looks (all, item, partida, unit or
    /// input), the one in use checked.
    fn search_in_picker(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        crate::comun::arbol::search_in_picker(self.sheet.search_in, cx.entity().downgrade(), Self::search_in)
    }

    /// The «Ítem» column: as wide as the budget's widest code, plus the fold arrow and the
    /// padding. The widest code is found with the budget's index (off the UI thread); here it is
    /// a few multiplications, with the text size in use. The widest codes are the deepest, so
    /// they are sized at the deep titles' size (a level 1 or 2 code is short).
    fn item_width(&self, cx: &App) -> Pixels {
        let (digits, dots) = self.snapshot.widest_code();
        let text = Level::Title3.text().0 * (digits.max(2) as f32 * DIGIT + dots as f32 * DOT);
        cx.theme().font_size * (FOLD.0 + CELL_PADDING.0 + text) + px(1.)
    }

    fn item_row(&self, item: &BudgetItem, cx: &mut Context<Self>) -> AnyElement {
        let title = item.is_title();
        // Found by the headless tests to click on (`row-01.02`); nothing outside test builds.
        let row = grid_row(cx).id(record_id("row", &item.id)).debug_selector(|| format!("row-{}", item.code));
        if self.editing_item(&item.id)
            && let Some(cells) = self.item_editor_cells(&item.code, title, cx)
        {
            return self.escape_cancels(row.bg(cx.theme().accent).children(cells), cx).into_any_element();
        }
        let folded = self.sheet.is_folded(&item.id);
        let is_selected = self.sheet.selected.as_ref() == Some(&item.id) || self.sheet.marked.contains(&item.id);
        // One copy of the id for the row's listeners; each copies it again only when it fires.
        let id = Rc::new(item.id.clone());
        let name = cell(None, cx).child(div().truncate().child(SharedString::from(&item.item)));
        // The fold arrow sits with the code; the codes themselves show the levels.
        let fold = div().w(FOLD).flex_none().when(title, |fold| {
            let toggle = id.clone();
            fold.child(
                Button::new(record_id("fold", &item.id))
                    .ghost()
                    .xsmall()
                    .icon(if folded { IconName::ChevronRight } else { IconName::ChevronDown })
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_collapse(RecordId::clone(&toggle), cx))),
            )
        });
        // The level's look, as chosen in Settings and shared with the schedule (`tree_row`).
        let size = Level::of(title, item.depth()).text();
        let (click, down, over) = (id.clone(), id.clone(), id);
        let mut row = tree_row(hoverable(row, is_selected, cx), title, item.depth(), is_selected, cx)
            .cursor_pointer()
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                // The sheet keeps the keyboard after a click.
                this.list_keys = None;
                window.focus(&this.focus, cx);
                // Ctrl adds the row to the marked ones, or takes it out.
                if event.modifiers().control {
                    return this.mark(RecordId::clone(&click), false, cx);
                }
                this.select(RecordId::clone(&click), cx);
                if event.click_count() >= 2 {
                    this.edit_item(RecordId::clone(&click), false, window, cx);
                }
            }))
            // Dragging over the rows marks them, as in a spreadsheet.
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, event: &MouseDownEvent, _, _| crate::comun::marks::press(&mut this.sheet.drag, &down, event.modifiers.control)))
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| match event.pressed_button {
                Some(MouseButton::Left) => this.drag_to(&over, cx),
                _ => this.sheet.drag = None,
            }))
            .child(cell(Some(self.item_width(cx)), cx).pl_0().child(fold).child(display_code(&item.code)))
            .child(name);
        // The level's size, over each number cell's own.
        row = if title {
            row.child(cell(Some(px(UNIT)), cx)).child(cell(Some(px(AMOUNT)), cx)).child(cell(Some(px(AMOUNT)), cx)).child(number_cell(px(TOTAL), money(self.title_total(item), 2), cx).text_size(size))
        } else {
            row.child(cell(Some(px(UNIT)), cx).justify_center().child(SharedString::from(&item.unit)))
                .child(number_cell(px(AMOUNT), money(item.total_quantity.get(), 2), cx).text_size(size))
                .child(number_cell(px(AMOUNT), money(item.unit_cost.get(), 2), cx).text_size(size))
                .child(number_cell(px(TOTAL), money(item.total_cost.get(), 2), cx).text_size(size))
        };
        // The row's menu only offers changes.
        if self.locked() || self.editor.is_some() {
            return row.into_any_element();
        }
        let budget = cx.entity().downgrade();
        let menu = crate::presupuesto::hoja::menu::RowMenu {
            own: self.sheet.copied.as_ref().is_some_and(|(copied, _)| *copied == item.id),
            copied: self.sheet.copied.as_ref().map(|(_, copied)| *copied),
            marked: if self.sheet.marked.contains(&item.id) { self.sheet.marked.len() } else { 0 },
            id: item.id.clone(),
            title,
        };
        // The menu wraps the row in an element sized to its content; a full-width column
        // stretches it back so every row lines up under the header.
        let row = row.context_menu(move |popup, window, cx| menu.clone().build(&budget, popup, window, cx));
        div().w_full().flex().flex_col().child(row).into_any_element()
    }
}
