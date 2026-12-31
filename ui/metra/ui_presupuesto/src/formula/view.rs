//! How the fórmula polinómica page is drawn: heading, settings, warnings, the monomials table,
//! the K check and the inputs without an index.

use super::*;

impl Budget {
    pub(crate) fn formula_page(&self, cx: &mut Context<Self>) -> Div {
        let theme = colors(cx);
        let mut page = pane(cx).child(self.formula_heading(cx));
        if let Some(bar) = self.pending_month_bar(cx) {
            page = page.child(bar);
        }
        if let Some(notice) = self.formula.page.as_ref().and_then(|view| view.notice.clone()) {
            page = page.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .bg(metra_app::estilo::theme::notice(cx))
                    .border_b_1()
                    .border_color(theme.border)
                    .child(text(notice).text_xs().flex_1())
                    .child(Button::new("formula-notice-close").ghost().small().icon(IconName::Close).tooltip(t!("budget.close")).on_click(cx.listener(|this, _, _, cx| {
                        if let Some(view) = this.formula.page.as_mut() {
                            view.notice = None;
                        }
                        cx.notify();
                    }))),
            );
        }
        let Some((data, formula)) = self.shown_polynomial() else {
            return page.child(text(t!("formula.reading")).p_4().text_color(theme.muted_foreground));
        };
        page = page.child(self.formula_settings(data, cx));
        let mut body = scroll_body("formula-sheet");
        if let Some(warnings) = self.formula_warnings(data, formula, cx) {
            body = body.child(warnings);
        }
        if formula.monomials.is_empty() {
            body = body.child(text(t!("formula.empty")).p_4().text_color(theme.muted_foreground));
        } else {
            body = body.child(self.monomial_table(data, formula, cx));
            let lines = formula.lines().into_iter().map(|line| div().child(line));
            body = body.child(div().flex().flex_col().gap_1().p_3().m_2().rounded_md().bg(theme.muted).font_family("Consolas").text_sm().children(lines));
            body = body.child(self.k_check(data, formula, cx));
        }
        if !formula.unassigned.is_empty() {
            body = body.child(self.unassigned_inputs(formula, cx));
        }
        page.child(body)
    }

    fn formula_heading(&self, cx: &mut Context<Self>) -> Div {
        let theme = colors(cx);
        let disabled = self.locked();
        let automatic = self.shown_polynomial().is_none_or(|(_, formula)| formula.automatic);
        div()
            .flex()
            .flex_none()
            .items_stretch()
            .justify_between()
            .gap_2()
            .pl_2()
            .border_b_1()
            .border_color(theme.border)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .py_1p5()
                    .child(div().font_semibold().text_sm().child(t!("formula.title")))
                    .child(text(t!("formula.hint")).text_xs().text_color(theme.muted_foreground)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        tool(Button::new("formula-propose"))
                            .ghost()
                            .icon(IconName::RefreshCw)
                            .label(t!("formula.propose"))
                            .tooltip(t!("formula.propose_hint"))
                            .disabled(disabled || automatic)
                            .on_click(cx.listener(|this, _, _, cx| this.write_formula(FormulaWrite::Grouping(Vec::new()), t!("formula.saved").to_string(), cx))),
                    )
                    .child(
                        tool(Button::new("formula-import"))
                            .ghost()
                            .icon(IconName::Download)
                            .label(t!("formula.import"))
                            .tooltip(t!("formula.import_hint"))
                            .disabled(disabled)
                            .on_click(cx.listener(|this, _, _, cx| this.import(crate::reportes::exchange::Exchange::Indices, cx))),
                    )
                    .child(
                        tool(Button::new("formula-export"))
                            .ghost()
                            .icon(IconName::Upload)
                            .label(t!("formula.export"))
                            .tooltip(t!("formula.export_hint"))
                            .disabled(self.status.busy)
                            .on_click(cx.listener(|this, _, _, cx| this.export(crate::reportes::exchange::Exchange::Indices, cx))),
                    )
                    .child(tool(Button::new("formula-print")).ghost().icon(IconName::Printer).label(opens(t!("print.print"))).disabled(self.status.busy).on_click(cx.listener(|this, _, window, cx| {
                        this.print_verified(crate::reportes::exchange::Report::Formula, window, cx);
                    }))),
            )
    }

    /// The month of a file's values, asked when the file has no month column.
    fn pending_month_bar(&self, cx: &mut Context<Self>) -> Option<Div> {
        let (file, Some((input, _))) = self.formula.page.as_ref()?.pending.as_ref()? else {
            return None;
        };
        let theme = colors(cx);
        Some(
            div()
                .flex()
                .flex_none()
                .flex_wrap()
                .items_center()
                .gap_2()
                .p_2()
                .bg(theme.accent)
                .border_b_1()
                .border_color(theme.border)
                .child(text(t!("formula.which_month", values = file.import.values.len())).flex_1())
                .child(div().w(px(160.)).child(Input::new(input)))
                .child(Button::new("formula-import-month").primary().label(t!("formula.import_now")).disabled(self.locked()).on_click(cx.listener(|this, _, _, cx| this.finish_index_import(cx))))
                .child(Button::new("formula-import-cancel").ghost().label(t!("budget.cancel")).on_click(cx.listener(|this, _, _, cx| {
                    if let Some(view) = this.formula.page.as_mut() {
                        view.pending = None;
                    }
                    cx.notify();
                }))),
        )
    }

    /// The area (1 to 6) and the base month of the indices.
    fn formula_settings(&self, data: &FormulaData, cx: &mut Context<Self>) -> Div {
        let theme = colors(cx);
        let disabled = self.locked();
        let settings = data.settings.clone();
        let mut areas = div().flex().items_center().gap_0p5();
        for area in 1..=AREAS {
            let month = settings.month.clone();
            areas = areas.child(
                Button::new(("formula-area", area as usize))
                    .outline()
                    .label(area.to_string())
                    .selected(settings.area == Some(area))
                    .disabled(disabled)
                    .on_click(cx.listener(move |this, _, _, cx| this.save_settings(Some(area), month.clone(), cx))),
            );
        }
        let budget = cx.entity().downgrade();
        let area = settings.area;
        let current = settings.month.clone();
        let month_label = settings.month.unwrap_or_else(|| t!("formula.no_month").to_string());
        let month = Button::new("formula-month").outline().label(month_label).disabled(disabled).dropdown_caret(true).dropdown_menu_with_anchor(Anchor::TopLeft, move |mut menu, _, cx| {
            let months: Vec<String> = budget.upgrade().and_then(|e| e.read(cx).formula.page.as_ref().and_then(|p| p.data.as_ref()).map(|d| d.months.clone())).unwrap_or_default();
            if months.is_empty() {
                menu = menu.item(PopupMenuItem::new(t!("formula.no_months")));
            }
            for month in &months {
                let (budget, chosen) = (budget.clone(), month.clone());
                menu = menu.item(PopupMenuItem::new(month.clone()).checked(current.as_ref() == Some(month)).on_click(move |_, _, cx| {
                    let _ = budget.update(cx, |this, cx| this.save_settings(area, Some(chosen.clone()), cx));
                }));
            }
            menu
        });
        div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap_3()
            .px_2()
            .py_1p5()
            .border_b_1()
            .border_color(theme.border)
            .text_sm()
            .child(div().flex().items_center().gap_1().child(t!("formula.area")).child(areas))
            .child(div().flex().items_center().gap_1().child(t!("formula.base_month")).child(month))
            .child(text(t!("formula.indices_known", count = data.indices.len(), months = data.months.len())).text_xs().text_color(theme.muted_foreground))
    }

    fn formula_warnings(&self, data: &FormulaData, formula: &Polynomial, cx: &mut Context<Self>) -> Option<Div> {
        if formula.warnings.is_empty() {
            return None;
        }
        let name = |code: &str| data.index_name(code).map_or(String::new(), |name| format!(" {name}"));
        let lines = formula.warnings.iter().map(|warning| {
            let line = match warning {
                Warning::NoIndices => t!("formula.warn_no_indices").to_string(),
                Warning::Unassigned { inputs, share } => t!("formula.warn_unassigned", inputs = inputs, share = money(*share, 2)).to_string(),
                Warning::TooMany(count) => t!("formula.warn_too_many", count = count).to_string(),
                Warning::Small { symbol, coefficient } => t!("formula.warn_small", symbol = symbol, coefficient = format!("{coefficient:.3}")).to_string(),
                Warning::Crowded { symbol, indices } => t!("formula.warn_crowded", symbol = symbol, indices = indices).to_string(),
                Warning::Unknown(code) => t!("formula.warn_unknown", code = code).to_string(),
                Warning::NoBase(code) => t!("formula.warn_no_base", code = format!("{code}{}", name(code))).to_string(),
            };
            div().child(format!("• {line}"))
        });
        Some(div().flex().flex_col().gap_0p5().m_2().p_2().rounded_md().bg(metra_app::estilo::theme::notice(cx)).text_xs().children(lines))
    }

    fn monomial_table(&self, data: &FormulaData, formula: &Polynomial, cx: &mut Context<Self>) -> Div {
        let theme = colors(cx);
        let header = header_row(cx)
            .child(header_cell(Some(px(SYMBOL)), t!("formula.symbol"), cx))
            .child(header_cell(Some(px(COEFFICIENT)), t!("formula.coefficient"), cx))
            .child(header_cell(Some(px(CODE)), "IU", cx))
            .child(header_cell(None, t!("formula.index"), cx))
            .child(header_cell(Some(px(WEIGHT)), t!("formula.weight"), cx))
            .child(header_cell(Some(px(AMOUNT)), t!("formula.amount"), cx))
            .child(header_cell(Some(px(BASE)), "Io", cx))
            .child(cell(Some(px(ACTIONS)), cx));
        let mut table = div().flex().flex_col().flex_none().child(header);
        let renaming = self.formula.page.as_ref().and_then(|view| view.renaming.as_ref());
        let disabled = self.locked();
        let symbols: std::rc::Rc<[String]> = formula.monomials.iter().map(|monomial| monomial.symbol.clone()).collect();
        for (at, monomial) in formula.monomials.iter().enumerate() {
            for (index, term) in monomial.terms.iter().enumerate() {
                let first = index == 0;
                let symbol_cell = match renaming.filter(|(editing, ..)| *editing == at && first) {
                    Some((_, input, _)) => cell(Some(px(SYMBOL)), cx).px_0p5().child(Input::new(input).small()).into_any_element(),
                    None if first => {
                        let current = monomial.symbol.clone();
                        cell(Some(px(SYMBOL)), cx)
                            .id(("formula-symbol", at))
                            .justify_center()
                            .font_semibold()
                            .when(!disabled, |cell| cell.cursor_pointer().on_click(cx.listener(move |this, _, window, cx| this.rename_monomial(at, &current, window, cx))))
                            .child(monomial.symbol.clone())
                            .into_any_element()
                    }
                    None => cell(Some(px(SYMBOL)), cx).into_any_element(),
                };
                let coefficient = if first { format!("{:.3}", monomial.coefficient) } else { String::new() };
                let base = data.base_value(&term.code).map(|value| money(value, 2)).unwrap_or_default();
                let budget = cx.entity().downgrade();
                let code = term.code.clone();
                let symbols = symbols.clone();
                let alone = monomial.terms.len() == 1;
                let mover =
                    Button::new(SharedString::from(format!("formula-move-{}", term.code))).ghost().small().label(t!("formula.move")).disabled(disabled).dropdown_caret(true).dropdown_menu_with_anchor(
                        Anchor::TopRight,
                        move |mut menu, _, _| {
                            for (to, symbol) in symbols.iter().enumerate().filter(|(other, _)| *other != at) {
                                let (budget, code) = (budget.clone(), code.clone());
                                menu = menu.item(PopupMenuItem::new(t!("formula.move_to", symbol = symbol)).on_click(move |_, _, cx| {
                                    let _ = budget.update(cx, |this, cx| this.move_index(&code, Some(to), cx));
                                }));
                            }
                            if !alone {
                                let (budget, code) = (budget.clone(), code.clone());
                                menu = menu.item(PopupMenuItem::new(t!("formula.move_alone")).on_click(move |_, _, cx| {
                                    let _ = budget.update(cx, |this, cx| this.move_index(&code, None, cx));
                                }));
                            }
                            menu
                        },
                    );
                table = table.child(
                    grid_row(cx)
                        .when(first, |row| row.border_t_1().border_color(theme.border))
                        .child(symbol_cell)
                        .child(number_cell(px(COEFFICIENT), coefficient, cx).font_semibold())
                        .child(cell(Some(px(CODE)), cx).justify_center().text_sm().child(term.code.clone()))
                        .child(cell(None, cx).text_sm().child(data.index_name(&term.code).unwrap_or_default().to_owned()))
                        .child(number_cell(px(WEIGHT), format!("{:.3}", term.weight), cx))
                        .child(number_cell(px(AMOUNT), money(term.amount, 2), cx))
                        .child(number_cell(px(BASE), base, cx))
                        .child(cell(Some(px(ACTIONS)), cx).justify_center().child(mover)),
                );
            }
        }
        table.child(
            grid_row(cx)
                .font_semibold()
                .child(cell(Some(px(SYMBOL)), cx))
                .child(number_cell(px(COEFFICIENT), "1.000", cx))
                .child(cell(Some(px(CODE)), cx))
                .child(cell(None, cx).text_sm().child(if formula.automatic { t!("formula.automatic") } else { t!("formula.saved_grouping") }))
                .child(cell(Some(px(WEIGHT)), cx))
                .child(number_cell(px(AMOUNT), money(formula.total, 2), cx))
                .child(cell(Some(px(BASE)), cx))
                .child(cell(Some(px(ACTIONS)), cx)),
        )
    }

    /// K for another month of the indices, against the base month.
    fn k_check(&self, data: &FormulaData, formula: &Polynomial, cx: &mut Context<Self>) -> Div {
        let theme = colors(cx);
        let mut row = div().flex().flex_wrap().items_center().gap_2().px_3().py_2().text_sm();
        if !data.has_base() {
            return row.child(text(t!("formula.k_needs_base")).text_xs().text_color(theme.muted_foreground));
        }
        let check = self.formula.page.as_ref().and_then(|view| view.check.clone());
        let budget = cx.entity().downgrade();
        let chosen = check.as_ref().map(|(month, _)| month.clone());
        let label = chosen.unwrap_or_else(|| t!("formula.k_pick").to_string());
        row = row.child(t!("formula.k_with")).child(Button::new("formula-k-month").outline().small().label(label).dropdown_caret(true).dropdown_menu_with_anchor(
            Anchor::TopLeft,
            move |mut menu, _, cx| {
                let months: Vec<String> = budget
                    .upgrade()
                    .and_then(|e| e.read(cx).formula.page.as_ref().and_then(|p| p.data.as_ref()).map(|d| d.months.iter().filter(|month| Some(*month) != d.settings.month.as_ref()).cloned().collect()))
                    .unwrap_or_default();
                for month in &months {
                    let (budget, month) = (budget.clone(), month.clone());
                    menu = menu.item(PopupMenuItem::new(month.clone()).on_click(move |_, _, cx| {
                        let _ = budget.update(cx, |this, cx| this.check_month(month.clone(), cx));
                    }));
                }
                menu
            },
        ));
        let result = match check {
            Some((_, None)) => t!("formula.reading").to_string(),
            Some((_, Some(values))) => match formula.k_of(&data.base, &values) {
                Ok(k) => format!("K = {k:.3}"),
                Err(missing) => t!("formula.k_missing", codes = missing.join(", ")).to_string(),
            },
            None => String::new(),
        };
        row.child(div().font_semibold().child(result))
    }

    /// Inputs that cost something and have no index: clicking one opens it on Insumos.
    fn unassigned_inputs(&self, formula: &Polynomial, cx: &mut Context<Self>) -> Div {
        let theme = colors(cx);
        let total = formula.total + formula.unassigned.iter().map(|input| input.amount).sum::<f64>();
        let mut list = div()
            .flex()
            .flex_col()
            .flex_none()
            .m_2()
            .child(div().font_semibold().text_sm().py_1().child(t!("formula.unassigned_title")))
            .child(text(t!("formula.unassigned_hint")).text_xs().text_color(theme.muted_foreground).pb_1());
        for missing in formula.unassigned.iter().take(50) {
            let Some(input) = self.snapshot.input(&missing.input) else {
                continue;
            };
            let id = input.id.clone();
            let share = if total > 0. { missing.amount / total * 100. } else { 0. };
            list = list.child(
                metra_app::estilo::row::hoverable(grid_row(cx).id(record_id("formula-unassigned", &input.id)), false, cx)
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| this.edit_input_index(id.clone(), window, cx)))
                    .child(cell(None, cx).text_sm().child(input.name.clone()))
                    .child(cell(Some(px(120.)), cx).text_xs().text_color(theme.muted_foreground).child(input.type_name.clone()))
                    .child(number_cell(px(AMOUNT), money(missing.amount, 2), cx))
                    .child(number_cell(px(WEIGHT), format!("{} %", money(share, 2)), cx)),
            );
        }
        if formula.unassigned.len() > 50 {
            list = list.child(text(t!("formula.unassigned_more", count = formula.unassigned.len() - 50)).text_xs().p_1());
        }
        list
    }
}
