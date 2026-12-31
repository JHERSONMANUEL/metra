//! How the sheet is drawn: the list of rows, a title's heading, a partida's row, the row
//! being added and its suggestions.

use super::*;
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};

impl Budget {
    pub(crate) fn item_list(&self, compact: bool, cx: &mut Context<Self>) -> Div {
        let disabled = self.locked() || self.editor.is_some();
        let selected = self.sheet.selected.is_some();
        let arrow = |id: &'static str, icon: IconName, tip: &'static str, keys: &'static str, direction: Move, cx: &mut Context<Self>| {
            flow_tool(Button::new(id))
                .px_0()
                .w(px(32.))
                .ghost()
                .icon(icon)
                .tooltip(tip_keys(tip, keys))
                .disabled(disabled || !selected)
                .on_click(cx.listener(move |this, _, _, cx| this.move_selected(direction, cx)))
        };
        let clipboard_badge = cx.try_global::<crate::hoja::clipboard::BudgetClipboard>().map(|clip| {
            let count = clip.bundle.total_nodes();
            let source = clip.bundle.source_project.clone();
            let is_cut = self.is_cut_in_this_project(cx);
            (count, source, is_cut)
        });
        let toolbar = flow(cx)
            .child(
                flow_tool(Button::new("new-title"))
                    .ghost()
                    .icon(IconName::Layers)
                    .when(!compact, |b| b.label(t!("budget.add_title")))
                    .tooltip(t!("budget.add_title"))
                    .disabled(disabled)
                    .on_click(cx.listener(|this, _, window, cx| this.add(ItemKind::Title, window, cx))),
            )
            .child(
                flow_tool(Button::new("new-item"))
                    .ghost()
                    .icon(IconName::Plus)
                    .when(!compact, |b| b.label(t!("budget.add_item")))
                    .tooltip(t!("budget.add_item"))
                    .disabled(disabled)
                    .on_click(cx.listener(|this, _, window, cx| this.add(ItemKind::Item, window, cx))),
            )
            .child(rule(cx))
            .child(
                flow_tool(Button::new("edit-selected"))
                    .ghost()
                    .icon(IconName::Pencil)
                    .when(!compact, |b| b.label(t!("budget.edit")))
                    .tooltip(tip_keys("budget.edit_tip", "keys.edit"))
                    .disabled(disabled || !selected)
                    .on_click(cx.listener(|this, _, window, cx| this.edit_selected(window, cx))),
            )
            .child(
                flow_tool(Button::new("delete-selected"))
                    .ghost()
                    .icon(IconName::Delete)
                    .when(!compact, |b| b.label(t!("budget.delete")))
                    .tooltip(tip_keys("budget.delete_tip", "keys.delete"))
                    .disabled(disabled || !selected)
                    .on_click(cx.listener(|this, _, window, cx| this.delete_selected(window, cx))),
            )
            .child(
                flow_tool(Button::new("cut-selected"))
                    .ghost()
                    .icon(IconName::Scissors)
                    .when(!compact, |b| b.label("Cortar"))
                    .tooltip("Cortar para mover (Ctrl+X)")
                    .disabled(disabled || !selected)
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(id) = this.sheet.selected.clone() {
                            this.cut_item(id, cx);
                        }
                    })),
            )
            .when_some(clipboard_badge, |bar, (count, source, is_cut)| {
                let selected_id = self.sheet.selected.clone();
                if is_cut {
                    let target_is_title = selected_id.as_ref().and_then(|id| self.snapshot.item(id)).is_some_and(|r| r.is_title());
                    let budget = cx.entity().downgrade();
                    bar.child(rule(cx))
                        .child(
                            flow_tool(Button::new("paste-cut"))
                                .primary()
                                .icon(IconName::Copy)
                                .label(if compact { format!("Mover ({count})") } else { format!("Pegar cortado ({count})") })
                                .tooltip("Elegir ubicación: Arriba, Abajo o Dentro (Ctrl+V pega abajo)")
                                .dropdown_caret(true)
                                .disabled(disabled)
                                .dropdown_menu_with_anchor(Anchor::TopLeft, move |mut menu, _, _| {
                                    let (b1, id1) = (budget.clone(), selected_id.clone());
                                    menu = menu.item(PopupMenuItem::new("Arriba (misma jerarquía)").on_click(move |_, _, cx| {
                                        let _ = b1.update(cx, |this, cx| this.paste_new(id1.as_ref(), crate::hoja::clipboard::PastePlace::Above, cx));
                                    }));
                                    let (b2, id2) = (budget.clone(), selected_id.clone());
                                    menu = menu.item(PopupMenuItem::new("Abajo (misma jerarquía)").on_click(move |_, _, cx| {
                                        let _ = b2.update(cx, |this, cx| this.paste_new(id2.as_ref(), crate::hoja::clipboard::PastePlace::Below, cx));
                                    }));
                                    if target_is_title {
                                        let (b3, id3) = (budget.clone(), selected_id.clone());
                                        menu = menu.item(PopupMenuItem::new("Dentro (jerarquía inferior)").on_click(move |_, _, cx| {
                                            let _ = b3.update(cx, |this, cx| this.paste_new(id3.as_ref(), crate::hoja::clipboard::PastePlace::Inside, cx));
                                        }));
                                    }
                                    let b4 = budget.clone();
                                    menu.separator().item(PopupMenuItem::new("Cancelar corte (Esc)").on_click(move |_, _, cx| {
                                        let _ = b4.update(cx, |this, cx| this.cancel_cut(cx));
                                    }))
                                }),
                        )
                } else {
                    bar.child(rule(cx)).child(
                        flow_tool(Button::new("paste-clipboard"))
                            .outline()
                            .icon(IconName::Copy)
                            .label(if compact { format!("{count}") } else { format!("Pegar ({count})") })
                            .tooltip(format!("Pegar con opciones desde «{source}» (Ctrl+V rápido · Ctrl+Shift+V opciones)"))
                            .disabled(disabled)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_paste_dialog(selected_id.clone(), crate::hoja::clipboard::PastePlace::Below, window, cx);
                            })),
                    )
                }
            })
            .child(rule(cx))
            .child(arrow("move-up", IconName::ArrowUp, "budget.move_up", "keys.move_up", Move::Up, cx))
            .child(arrow("move-down", IconName::ArrowDown, "budget.move_down", "keys.move_down", Move::Down, cx))
            .child(arrow("move-out", IconName::ArrowLeft, "budget.move_out", "keys.move_out", Move::Out, cx))
            .child(arrow("move-in", IconName::ArrowRight, "budget.move_in", "keys.move_in", Move::In, cx))
            .child(rule(cx))
            .child(
                flow_tool(Button::new("unfold-all"))
                    .ghost()
                    .icon(IconName::ChevronDown)
                    .when(!compact, |b| b.label(t!("sheet.unfold")))
                    .tooltip(t!("sheet.unfold_all"))
                    .on_click(cx.listener(|this, _, _, cx| this.fold_all(None, false, cx))),
            )
            .child(
                flow_tool(Button::new("fold-all"))
                    .ghost()
                    .icon(IconName::ChevronRight)
                    .when(!compact, |b| b.label(t!("sheet.fold")))
                    .tooltip(t!("sheet.fold_all"))
                    .on_click(cx.listener(|this, _, _, cx| this.fold_all(None, true, cx))),
            )
            .child(rule(cx))
            .child(
                flow_tool(Button::new("review"))
                    .ghost()
                    .icon(IconName::Check)
                    .when(!compact, |b| b.label(t!("review.button")))
                    .tooltip(t!("review.tip"))
                    .on_click(cx.listener(|this, _, window, cx| this.open_review(window, cx))),
            )
            // Pushed to the right end of whichever line they land on.
            .child(
                div()
                    .ml_auto()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .children(self.sheet.search.as_ref().map(|(search, _)| {
                        let w = if compact { px(190.) } else { px(260.) };
                        div().w(w).child(Input::new(search).cleanable(true).prefix(self.search_in_picker(cx)))
                    }))
                    .child(self.assistant_button(Scope::Budget, cx)),
            );
        let rows = self.rows().list.clone();
        let cols = self.sheet_col_widths(cx);
        let header = header_row(cx)
            .child(gutter(None, rows.len(), cx))
            .child(header_cell_resizable("sheet-col-item", cols[0], t!("budget.item_column"), 0, ColEdge::Right, |this| &mut this.sheet.cols, cx))
            .child(header_cell(None, t!("budget.item_level"), cx))
            .child(header_cell_resizable("sheet-col-unit", cols[1], t!("budget.item_unit"), 1, ColEdge::Left, |this| &mut this.sheet.cols, cx))
            .child(header_cell_resizable("sheet-col-qty", cols[2], t!("budget.measured_short"), 2, ColEdge::Left, |this| &mut this.sheet.cols, cx))
            .child(header_cell_resizable("sheet-col-cu", cols[3], t!("budget.unit_cost_short"), 3, ColEdge::Left, |this| &mut this.sheet.cols, cx))
            .child(header_cell_resizable("sheet-col-partial", cols[4], t!("budget.partial"), 4, ColEdge::Left, |this| &mut this.sheet.cols, cx).justify_end());
        // Only the rows on screen are built and laid out (a virtual list), however long the
        // budget; every row has the same height for that.
        let body = if rows.is_empty() {
            // An empty budget says how to begin and offers it right there.
            metra_ui::form::empty_state(IconName::FileText, t!("budget.empty_items"), t!("budget.empty_start"), cx)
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
                                SheetRow::New => this.new_item_row(cols, cx),
                                SheetRow::Item(at) => this.item_row(&this.snapshot.items[at], cols, cx),
                            };
                            numbered(index + 1, rows.len(), row, cx)
                        })
                        .collect::<Vec<_>>()
                }),
            );
            let scrolled = metra_app::estilo::scroll::scrolled(div().w_full().flex_1().min_h_0(), list, &self.sheet.scroll);
            if self.locked() || self.editor.is_some() {
                scrolled.into_any_element()
            } else {
                let budget = cx.entity().downgrade();
                scrolled
                    .capture_any_mouse_down(cx.listener(|this, event: &MouseDownEvent, _, _| {
                        if event.button == MouseButton::Right {
                            this.sheet.menu_target = None;
                        }
                    }))
                    .context_menu(move |popup, window, cx| {
                        let Some(b) = budget.upgrade() else {
                            return popup;
                        };
                        let state = b.read(cx);
                        let Some((ref id, title)) = state.sheet.menu_target else {
                            return popup;
                        };
                        if state.snapshot.item(id).is_none() {
                            return popup;
                        }
                        let menu = crate::hoja::menu::RowMenu {
                            has_copied: state.has_clipboard(cx),
                            is_cut: state.is_cut_in_this_project(cx),
                            marked: if state.sheet.marked.contains(id) { state.sheet.marked.len() } else { 0 },
                            id: Rc::new(id.clone()),
                            title,
                        };
                        menu.build(&budget, popup, window, cx)
                    })
                    .into_any_element()
            }
        };
        resizable_pane(
            pane(cx)
                .track_focus(&self.focus)
                .on_key_down(cx.listener(Self::sheet_key))
                .child(toolbar)
                .child(header)
                .child(body)
                .children(self.item_suggestions(cx))
                .child(div().flex_none().px_2().py_1().border_t_1().border_color(cx.theme().border).text_xs().text_color(cx.theme().muted_foreground).child(t!("budget.sheet_hint"))),
            |this| &mut this.sheet.cols,
            cx,
        )
    }

    /// The cells of a title or item being created or edited: its code as a field with «Editar
    /// ítem», else as Metra gives it (`code`).
    fn item_editor_cells(&self, code: &str, title: bool, cols: [Pixels; 5], cx: &mut Context<Self>) -> Option<Vec<Div>> {
        let editor = self.editor.as_ref()?;
        let code = match editor.field("budget.code") {
            Some(field) => input_cell(Some(cols[0]), field, self.status.busy, cx),
            None => cell(Some(cols[0]), cx).text_sm().text_color(cx.theme().muted_foreground).child(display_code(code)),
        };
        let field = editor.field("budget.description")?;
        let name = input_cell(None, field, self.status.busy, cx);
        let mut cells = vec![code, name];
        if title {
            cells.push(cell(Some(cols[1]), cx));
        } else {
            cells.push(input_cell(Some(cols[1]), editor.field("budget.item_unit")?, self.status.busy, cx));
        }
        cells.push(cell(Some(cols[2] + cols[3] + cols[4]), cx).px_0().justify_end().child(self.save_cancel("item-edit", cx)));
        Some(cells)
    }

    fn new_item_row(&self, cols: [Pixels; 5], cx: &mut Context<Self>) -> AnyElement {
        let Some(Edit::Item { kind, .. }) = self.editor.as_ref().map(|e| &e.kind) else {
            return div().into_any_element();
        };
        let code = self.rows().pending.clone().unwrap_or_default();
        let Some(cells) = self.item_editor_cells(&code, *kind == ItemKind::Title, cols, cx) else {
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
    pub(crate) fn heading_name(&self, item: &BudgetItem, cx: &mut Context<Self>) -> AnyElement {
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
                .child(div().flex_1().min_w_0().child(Input::new(text).small().disabled(self.status.busy)))
                .child(div().w_16().child(Input::new(unit).small().disabled(self.status.busy)))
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
                    .icon(IconName::Pencil)
                    .label(t!("budget.edit"))
                    .disabled(self.locked())
                    .on_click(cx.listener(move |this, _, window, cx| this.edit_subitem(id.clone(), window, cx))),
            )
            .into_any_element()
    }

    /// The picker at the left of the search field: where it looks (all, item, partida, unit or
    /// input), the one in use checked.
    fn search_in_picker(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        metra_app::arbol::search_in_picker(self.sheet.search_in, cx.entity().downgrade(), Self::search_in)
    }

    /// The sheet's column widths `[Ítem, Und., Metrado, CU, Parcial]`: «Ítem» auto-fits to the
    /// widest code unless the user dragged it; every column is resizable by dragging its divider.
    fn sheet_col_widths(&self, cx: &App) -> [Pixels; 5] {
        let (digits, dots) = self.snapshot.widest_code();
        let text = metra_app::estilo::sheet_style::current(cx).text_size(Level::Title1).0 * (digits.max(2) as f32 * DIGIT + dots as f32 * DOT);
        let auto_item = f32::from(cx.theme().font_size * (FOLD.0 + CELL_PADDING.0 + text) + px(1.));
        [
            self.sheet.cols.width_or(0, auto_item),
            self.sheet.cols.px(1),
            self.sheet.cols.px(2),
            self.sheet.cols.px(3),
            self.sheet.cols.px(4),
        ]
    }

    fn item_row(&self, item: &BudgetItem, cols: [Pixels; 5], cx: &mut Context<Self>) -> AnyElement {
        let title = item.is_title();
        // Found by the headless tests to click on (`row-01.02`); nothing outside test builds.
        let row = grid_row(cx).id(record_id("row", &item.id)).debug_selector(|| format!("row-{}", item.code));
        if self.editing_item(&item.id)
            && let Some(cells) = self.item_editor_cells(&item.code, title, cols, cx)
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
            let icon = if folded { IconName::ChevronRight } else { IconName::ChevronDown };
            fold.child(row_icon_button(
                record_id("fold", &item.id),
                icon,
                None,
                false,
                cx.listener(move |this, _, _, cx| this.toggle_collapse(RecordId::clone(&toggle), cx)),
                cx,
            ))
        });
        // The level's look, as chosen in Settings and shared with the schedule (`tree_row`).
        let size = metra_app::estilo::sheet_style::current(cx).text_size(Level::of(title, item.depth()));
        let (click, down, over, menu_id) = (id.clone(), id.clone(), id.clone(), id);
        let mut row = tree_row(hoverable(row, is_selected, cx), title, item.depth(), is_selected, cx)
            .when(self.is_row_cut(item, cx), |r| r.opacity(0.45))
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
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, event: &MouseDownEvent, _, _| metra_app::marks::press(&mut this.sheet.drag, &down, event.modifiers.control)))
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| match event.pressed_button {
                Some(MouseButton::Left) => this.drag_to(&over, cx),
                _ => this.sheet.drag = None,
            }))
            .child(cell(Some(cols[0]), cx).pl_0().child(fold).child(div().truncate().child(display_code(&item.code))))
            .child(name);
        // The level's size, over each number cell's own.
        row = if title {
            row.child(cell(Some(cols[1]), cx)).child(cell(Some(cols[2]), cx)).child(cell(Some(cols[3]), cx)).child(number_cell(cols[4], money(self.title_total(item), 2), cx).text_size(size))
        } else {
            row.child(cell(Some(cols[1]), cx).justify_center().child(div().truncate().child(SharedString::from(&item.unit))))
                .child(number_cell(cols[2], money(item.total_quantity.get(), 2), cx).text_size(size))
                .child(number_cell(cols[3], money(item.unit_cost.get(), 2), cx).text_size(size))
                .child(number_cell(cols[4], money(item.total_cost.get(), 2), cx).text_size(size))
        };
        // The row's menu is hoisted to the list container; record this row on right-click.
        if self.locked() || self.editor.is_some() {
            return row.into_any_element();
        }
        row.on_mouse_down(MouseButton::Right, cx.listener(move |this, _, _, _| {
            this.sheet.menu_target = Some((RecordId::clone(&menu_id), title));
        }))
        .into_any_element()
    }
}
