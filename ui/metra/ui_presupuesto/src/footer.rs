//! Pie de presupuesto submodule: under the direct cost, the lines the user adds, each with its
//! name, a variable (`GG`, `UT`, `ST`…) and how it is computed: the gastos generales sheet, an
//! amount typed by hand, a percentage of an expression, or a formula over the variables above
//! it. A new project has only CD; templates (shared by every project) are applied as copies.
//! Amounts are computed by `budget::footer`, never stored.

use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::{
    assets::IconName,
    base::StyledExt,
    component::{
        ActiveTheme, Disableable, Sizable,
        button::{Button, ButtonVariants},
        input::Input,
        menu::{DropdownMenu, PopupMenuItem},
    },
    prelude::FluentBuilder,
    *,
};
use metra_app::errores::rule_in_words;
use metra_app::estilo::toolbar::tool;
use metra_comun::RecordId;
use metra_presupuesto::{BudgetChange, FooterLine, FooterMethod, in_words, references};
use rust_i18n::t;

use crate::{
    Budget, Edit,
    widgets::money,
    widgets::{
        ColEdge, ColWidths, ListActions, cell, colors, fit_money_width, fit_text_width, grid_row, header_cell, header_cell_resizable, header_row, input_cell, keyed, number_cell, pane, record_id,
        resizable_pane, scroll_body, text,
    },
};
use metra_app::marks::{Marks, markable};

const COL_VAR: usize = 0;
const COL_FORMULA: usize = 1;
const COL_AMOUNT: usize = 2;
const COL_SHARE: usize = 3;

const KIND: f32 = 112.;
const BOLD: f32 = 44.;
/// The unified index a line enters the fórmula polinómica with (none: it stays out).
const INDEX: f32 = 46.;
const EDIT_ACTIONS: f32 = 60.;

/// What the pie de presupuesto page keeps.
pub(crate) struct FooterState {
    /// The lines picked (`marks`): a new line goes after the last one, and deleting one of
    /// several deletes them all.
    pub(crate) marks: Marks,
    /// Inline template save/rename prompt (`widgets::TemplatePrompt`).
    pub(crate) template: crate::widgets::TemplatePrompt,
    /// Cached `in_words(total)` so rendering never re-formats Spanish words on every frame.
    words_cache: std::cell::RefCell<Option<(f64, SharedString)>>,
    /// Resizable column widths (`[Variable, Fórmula, Monto, Incidencia]`).
    pub(crate) cols: ColWidths<4>,
}

impl Default for FooterState {
    fn default() -> Self {
        Self {
            marks: Marks::default(),
            template: crate::widgets::TemplatePrompt::default(),
            words_cache: std::cell::RefCell::new(None),
            cols: ColWidths::new([48., 116., 92., 58.], [38., 48., 68., 48.], [110., 260., 180., 110.]),
        }
    }
}

/// How a method is named on screen.
pub(crate) fn method_name(method: FooterMethod) -> String {
    t!(format!("footer.method_{}", method.as_str())).to_string()
}

impl Budget {
    /// Computes content-fitted widths `[Variable, Fórmula, Monto, Incidencia]` respecting manual drags.
    fn footer_col_widths(&self, direct: f64, pie: &metra_presupuesto::Footer, cx: &App) -> [Pixels; 4] {
        let font = cx.theme().font_size;
        let var_label = t!("footer.variable");
        let form_label = t!("footer.formula");
        let amt_label = t!("footer.amount");
        let share_label = t!("footer.share");

        let mut var_w = fit_text_width(&var_label, font, 0.72).max(fit_text_width("CD", font, 0.78));
        let mut form_w = fit_text_width(&form_label, font, 0.72);
        let mut amt_w = fit_text_width(&amt_label, font, 0.75).max(fit_money_width(direct, 2, font, 0.88));
        let mut share_w = fit_text_width(&share_label, font, 0.72).max(fit_money_width(1.0, 4, font, 0.80));

        for line in &pie.lines {
            var_w = var_w.max(fit_text_width(&line.row.alias, font, 0.78));
            let formula = line.row.computed_with();
            if !formula.is_empty() {
                form_w = form_w.max(fit_text_width(&formula, font, 0.78));
            }
            amt_w = amt_w.max(fit_money_width(line.amount, 2, font, 0.88));
            share_w = share_w.max(fit_money_width(pie.share(line.amount), 4, font, 0.80));
        }

        // Cap auto-fit formula width so Descripción always keeps generous breathing room; user can drag wider anytime.
        form_w = form_w.min(156.);

        [
            self.footer.cols.width_or(COL_VAR, var_w),
            self.footer.cols.width_or(COL_FORMULA, form_w),
            self.footer.cols.width_or(COL_AMOUNT, amt_w),
            self.footer.cols.width_or(COL_SHARE, share_w),
        ]
    }

    /// The pie: the direct cost first, then the lines in order; the total and its words below.
    pub(crate) fn footer_sheet(&self, cx: &mut Context<Self>) -> Div {
        let direct = self.direct_cost();
        let theme = colors(cx);
        // Computed once per budget, off the UI thread (`IndexedSnapshot::pie`).
        let pie = self.snapshot.pie();
        let cols = self.footer_col_widths(direct, pie, cx);
        let header = header_row(cx)
            .child(header_cell(None, t!("budget.description"), cx))
            .child(header_cell_resizable("footer-col-var", cols[COL_VAR], t!("footer.variable"), COL_VAR, ColEdge::Left, |this| &mut this.footer.cols, cx))
            .child(header_cell_resizable("footer-col-formula", cols[COL_FORMULA], t!("footer.formula"), COL_FORMULA, ColEdge::Left, |this| &mut this.footer.cols, cx))
            .child(header_cell_resizable("footer-col-amount", cols[COL_AMOUNT], t!("footer.amount"), COL_AMOUNT, ColEdge::Left, |this| &mut this.footer.cols, cx))
            .child(header_cell_resizable("footer-col-share", cols[COL_SHARE], t!("footer.share"), COL_SHARE, ColEdge::Left, |this| &mut this.footer.cols, cx));
        let mut body = scroll_body("footer-sheet").track_scroll(&self.footer.marks.view);
        // The direct cost opens the pie: its variable is CD.
        body = body.child(
            grid_row(cx)
                .font_semibold()
                .child(cell(None, cx).text_sm().child(div().truncate().child(t!("budget.direct_cost"))))
                .child(cell(Some(cols[COL_VAR]), cx).justify_center().text_xs().text_color(theme.muted_foreground).child("CD"))
                .child(cell(Some(cols[COL_FORMULA]), cx))
                .child(number_cell(cols[COL_AMOUNT], money(direct, 2), cx))
                .child(number_cell(cols[COL_SHARE], money(1., 4), cx).text_xs()),
        );
        let new_at = match &self.editor.as_ref().map(|editor| &editor.kind) {
            Some(Edit::Footer { id: None, at }) => Some(*at),
            _ => None,
        };
        let mut placed = false;
        for line in &pie.lines {
            if let Some(Some(at)) = new_at
                && !placed
                && line.row.position >= at
            {
                body = body.child(self.footer_editor_row("footer:new".into(), cols, cx));
                placed = true;
            }
            body = body.child(self.footer_line(line, pie.share(line.amount), cols, cx));
        }
        if new_at.is_some() && !placed {
            body = body.child(self.footer_editor_row("footer:new".into(), cols, cx));
        }
        if pie.lines.is_empty() && new_at.is_none() {
            body = body.child(self.footer_start(cx));
        }
        let total_amount = pie.total();
        let total_words = {
            let mut cache = self.footer.words_cache.borrow_mut();
            match &*cache {
                Some((amount, words)) if amount.to_bits() == total_amount.to_bits() => words.clone(),
                _ => {
                    let words: SharedString = in_words(total_amount).into();
                    *cache = Some((total_amount, words.clone()));
                    words
                }
            }
        };
        let total_name = pie.total_line().map_or(t!("budget.direct_cost").to_string(), |line| line.row.name.clone());
        let total = div()
            .flex()
            .flex_none()
            .flex_col()
            .gap_0p5()
            .p_2()
            .border_t_1()
            .border_color(theme.border)
            .child(div().flex().justify_between().font_semibold().child(total_name).child(money(total_amount, 2)))
            .child(text(total_words).text_xs().text_color(theme.muted_foreground));
        let body = keyed(
            self,
            body,
            |this| &this.footer_focus,
            ListActions::<Self, _> {
                marks: |this| &mut this.footer.marks,
                order: |this| this.snapshot.footer.iter().map(|row| row.id.clone()).collect(),
                edit: |this, id, window, cx| this.edit_footer(id.clone(), window, cx),
                delete: |this, id, window, cx| this.delete_footer(id, window, cx),
                add: Self::add_footer,
                reveal: None,
            },
            cx,
        );
        resizable_pane(pane(cx).child(self.footer_heading(pie, cx)).child(header).child(body).child(total), |this| &mut this.footer.cols, cx)
    }

    /// "Pie de presupuesto", with row actions (↑ ↓ delete for the selected line) and add/templates.
    fn footer_heading(&self, pie: &metra_presupuesto::Footer, cx: &mut Context<Self>) -> Div {
        let disabled = self.locked() || self.editor.is_some();
        let theme = colors(cx);
        let selected_id = self.footer.marks.last().cloned();
        let selected_pos = selected_id.as_ref().and_then(|id| pie.lines.iter().position(|line| line.row.id == *id));
        let prev_id = selected_pos.and_then(|pos| pos.checked_sub(1)).map(|pos| pie.lines[pos].row.id.clone());
        let next_id = selected_pos.and_then(|pos| pie.lines.get(pos + 1)).map(|line| line.row.id.clone());
        let can_reorder = !disabled && self.footer.marks.rows.len() == 1 && !self.footer.template.is_open();
        let can_delete = !disabled && selected_id.is_some() && !self.footer.template.is_open();

        let mut actions = div().flex().items_stretch();
        if let Some((name, _)) = &self.footer.template.input {
            actions = actions
                .child(div().w(px(220.)).child(Input::new(name).disabled(self.status.busy)))
                .child(
                    tool(Button::new("template-save"))
                        .primary()
                        .icon(IconName::Check)
                        .tooltip(t!("budget.save"))
                        .disabled(self.status.busy)
                        .on_click(cx.listener(|this, _, _, cx| this.save_template(cx))),
                )
                .child(tool(Button::new("template-cancel")).ghost().label(t!("budget.cancel")).on_click(cx.listener(|this, _, _, cx| {
                    this.footer.template.cancel();
                    cx.notify();
                })));
        } else {
            let up_first = selected_id.clone();
            let down_first = selected_id.clone();
            let del_id = selected_id;
            let budget = cx.entity().downgrade();
            actions = actions
                .child(
                    tool(Button::new("footer-move-up"))
                        .ghost()
                        .px_1p5()
                        .icon(IconName::ArrowUp)
                        .tooltip(t!("budget.move_up"))
                        .disabled(!can_reorder || prev_id.is_none())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let (Some(first), Some(second)) = (up_first.clone(), prev_id.clone()) {
                                this.footer.marks.only(first.clone());
                                this.submit(Ok(BudgetChange::SwapFooter { first, second }), cx);
                            }
                        })),
                )
                .child(
                    tool(Button::new("footer-move-down"))
                        .ghost()
                        .px_1p5()
                        .icon(IconName::ArrowDown)
                        .tooltip(t!("budget.move_down"))
                        .disabled(!can_reorder || next_id.is_none())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let (Some(first), Some(second)) = (down_first.clone(), next_id.clone()) {
                                this.footer.marks.only(first.clone());
                                this.submit(Ok(BudgetChange::SwapFooter { first, second }), cx);
                            }
                        })),
                )
                .child(
                    tool(Button::new("footer-delete-selected"))
                        .ghost()
                        .px_1p5()
                        .icon(IconName::Delete)
                        .tooltip(crate::widgets::tip_keys("budget.delete", "keys.delete"))
                        .disabled(!can_delete)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if let Some(id) = del_id.as_ref() {
                                this.delete_footer(id, window, cx);
                            }
                        })),
                )
                .child(div().w(px(1.)).my_1p5().mx_0p5().bg(theme.border))
                .child(
                    tool(Button::new("footer-templates")).ghost().label(t!("footer.templates")).tooltip(t!("footer.templates_hint")).disabled(disabled).dropdown_caret(true).dropdown_menu_with_anchor(
                        Anchor::TopRight,
                        move |mut menu, _, cx| {
                            let Some(entity) = budget.upgrade() else { return menu };
                            let (templates, can_save): (Vec<_>, bool) = {
                                let state = entity.read(cx);
                                (state.snapshot.footer_templates.iter().map(|t| (t.id.clone(), t.name.clone(), t.lines, t.preview())).collect(), !state.snapshot.footer.is_empty())
                            };
                            for (id, name, lines, preview) in &templates {
                                let (budget, id) = (budget.clone(), id.clone());
                                // What it holds, so it is chosen knowing what it brings.
                                let label = format!("{}  —  {preview}", t!("footer.apply_template", name = name, lines = lines));
                                menu = menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
                                    let _ = budget.update(cx, |this, cx| this.apply_template(id.clone(), window, cx));
                                }));
                            }
                            // Using one first; then keeping them: save, rename, delete.
                            if !templates.is_empty() {
                                menu = menu.separator();
                            }
                            if can_save {
                                let budget = budget.clone();
                                menu = menu.item(PopupMenuItem::new(t!("footer.save_template")).on_click(move |_, window, cx| {
                                    let _ = budget.update(cx, |this, cx| this.ask_template_name(window, cx));
                                }));
                            }
                            for (id, name, _, _) in &templates {
                                let (budget, id, current) = (budget.clone(), id.clone(), name.clone());
                                let label = t!("footer.rename_template", name = name).to_string();
                                menu = menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
                                    let _ = budget.update(cx, |this, cx| this.ask_template_rename(id.clone(), &current, window, cx));
                                }));
                            }
                            for (id, name, _, _) in &templates {
                                let (budget, id) = (budget.clone(), id.clone());
                                let label = t!("footer.delete_template", name = name).to_string();
                                menu = menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
                                    let _ = budget.update(cx, |this, cx| this.confirm(BudgetChange::DeleteFooterTemplate(id.clone()), "budget.delete_title", "footer.delete_template_warning", window, cx));
                                }));
                            }
                            if templates.is_empty() && !can_save {
                                menu = menu.item(PopupMenuItem::new(t!("footer.no_templates")));
                            }
                            menu
                        },
                    ),
                );
        }
        div()
            .flex()
            .flex_none()
            .items_stretch()
            .justify_between()
            .gap_1()
            .pl_2()
            .border_b_1()
            .border_color(theme.border)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .min_w_0()
                    .py_1p5()
                    // How the pie works is read on hover: the line it took is a row of the pie.
                    .child(div().id("footer-title").truncate().font_semibold().text_sm().child(t!("footer.title")).tooltip(metra_app::tip(t!("footer.hint")))),
            )
            .child(
                actions.child(
                    tool(Button::new("footer-add"))
                        .ghost()
                        .icon(IconName::Plus)
                        .label(t!("footer.add"))
                        .disabled(disabled || self.footer.template.is_open())
                        .on_click(cx.listener(|this, _, window, cx| this.add_footer(window, cx))),
                ),
            )
    }

    /// An empty pie (only CD): start from one of the templates, or a new one line by line.
    fn footer_start(&self, cx: &mut Context<Self>) -> Div {
        let disabled = self.locked() || self.editor.is_some();
        let theme = colors(cx);
        let mut choices = div().flex().flex_wrap().items_center().gap_1();
        for template in self.snapshot.footer_templates.iter() {
            let id = template.id.clone();
            choices = choices.child(
                Button::new(record_id("footer-use", &template.id))
                    .outline()
                    .label(t!("footer.use_template", name = template.name, lines = template.lines))
                    .tooltip(template.preview())
                    .disabled(disabled)
                    .on_click(cx.listener(move |this, _, window, cx| this.apply_template(id.clone(), window, cx))),
            );
        }
        choices = choices
            .child(Button::new("footer-new").primary().icon(IconName::Plus).label(t!("footer.start_new")).disabled(disabled).on_click(cx.listener(|this, _, window, cx| this.add_footer(window, cx))));
        let lead = if self.snapshot.footer_templates.is_empty() { t!("footer.empty") } else { t!("footer.choose") };
        div().flex().flex_col().gap_1().px_4().py_2().child(text(lead.to_string()).text_color(theme.muted_foreground)).child(choices)
    }

    /// The name field for saving the pie as a template; Enter saves.
    fn ask_template_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.locked() {
            return;
        }
        self.footer.template.ask(t!("footer.template_name"), Self::save_template, window, cx);
        cx.notify();
    }

    /// The same field, with the template's name, to give it a new one.
    fn ask_template_rename(&mut self, template: RecordId, current: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.locked() {
            return;
        }
        self.footer.template.ask_rename(template, current, t!("footer.template_name"), Self::save_template, window, cx);
        cx.notify();
    }

    /// The pie as a template of this database (a template with that name is replaced), or the
    /// new name of the template being renamed.
    fn save_template(&mut self, cx: &mut Context<Self>) {
        let Some((name, renaming)) = self.footer.template.take(cx) else {
            return;
        };
        let change = match renaming {
            Some(template) => BudgetChange::RenameFooterTemplate { template, name },
            None => BudgetChange::SaveFooterTemplate { name },
        };
        self.submit(Ok(change), cx);
    }

    /// A template's lines become this project's pie: added when it has none, else in place
    /// of its lines once the user accepts.
    fn apply_template(&mut self, template: RecordId, window: &mut Window, cx: &mut Context<Self>) {
        if self.snapshot.footer.is_empty() {
            self.submit(Ok(BudgetChange::ApplyFooterTemplate { template, replace: false }), cx);
        } else {
            self.confirm(BudgetChange::ApplyFooterTemplate { template, replace: true }, "footer.apply_title", "footer.apply_warning", window, cx);
        }
    }

    fn footer_line(&self, line: &FooterLine, share: f64, cols: [Pixels; 4], cx: &mut Context<Self>) -> AnyElement {
        let row = &line.row;
        let id = record_id("footer", &row.id);
        if matches!(&self.editor, Some(editor) if matches!(&editor.kind, Edit::Footer { id: Some(edited), .. } if *edited == row.id)) {
            return self.footer_editor_row(id, cols, cx);
        }
        let theme = colors(cx);
        let selected = self.footer.marks.has(&row.id);
        // The formula column: only what the line computes with. How it is computed, whether it
        // is highlighted and its IU show while the line is edited, so the name has the room.
        let formula = row.computed_with();
        // A highlighted line is bold and shaded, but the selection's color wins while selected.
        // Found by the headless tests to click on (`footer-UT`); nothing outside test builds.
        let view = grid_row(cx).id(id).debug_selector(|| format!("footer-{}", row.alias));
        markable(
            view,
            &row.id,
            &self.footer.marks,
            |this| &mut this.footer.marks,
            |this| this.snapshot.footer.iter().map(|row| row.id.clone()).collect(),
            |this, id, window, cx| this.edit_footer(id.clone(), window, cx),
            cx,
        )
        .when(row.highlight, |view| view.font_semibold())
        .when(row.highlight && !selected, |view| view.bg(metra_app::estilo::row::title_band(cx)))
        .child(cell(None, cx).text_sm().child(div().truncate().child(row.name.clone())))
        .child(cell(Some(cols[COL_VAR]), cx).justify_center().text_xs().font_medium().text_color(theme.muted_foreground).child(div().truncate().child(row.alias.clone())))
        .child(match line.error.as_ref().map(rule_in_words) {
            Some(error) => {
                cell(Some(cols[COL_FORMULA]), cx).id(record_id("footer-error", &row.id)).text_xs().text_color(theme.danger).child(div().truncate().child(error.clone())).tooltip(metra_app::tip(error)).into_any_element()
            }
            None => cell(Some(cols[COL_FORMULA]), cx).text_xs().text_color(theme.muted_foreground).child(div().truncate().child(formula)).into_any_element(),
        })
        .child(number_cell(cols[COL_AMOUNT], money(line.amount, 2), cx))
        .child(number_cell(cols[COL_SHARE], money(share, 4), cx).text_xs())
        .into_any_element()
    }

    /// The line being edited: name, variable, how it is computed and, for that, its value
    /// and formula. A hint under it says what each method uses.
    fn footer_editor_row(&self, id: ElementId, cols: [Pixels; 4], cx: &mut Context<Self>) -> AnyElement {
        let Some(editor) = &self.editor else {
            return div().into_any_element();
        };
        let (Some(name), Some(alias), Some(value), Some(formula), Some(index)) =
            (editor.field("budget.description"), editor.field("footer.variable"), editor.field("footer.value"), editor.field("footer.formula"), editor.field("formula.index"))
        else {
            return div().into_any_element();
        };
        let theme = colors(cx);
        let method = editor.footer_method.unwrap_or(FooterMethod::Percent);
        let budget = cx.entity().downgrade();
        let kind = Button::new("footer-kind").outline().xsmall().label(method_name(method)).dropdown_caret(true).dropdown_menu_with_anchor(Anchor::TopLeft, move |mut menu, _, _| {
            for choice in FooterMethod::ALL {
                let budget = budget.clone();
                menu = menu.item(PopupMenuItem::new(method_name(choice)).checked(choice == method).on_click(move |_, _, cx| {
                    let _ = budget.update(cx, |this, cx| {
                        if let Some(editor) = &mut this.editor {
                            editor.footer_method = Some(choice);
                        }
                        cx.notify();
                    });
                }));
            }
            menu
        });
        let edit_formula_w = cols[COL_FORMULA].max(px(140.));
        let small = |input, width: f32| input_cell(Some(px(width)), input, self.status.busy, cx).border_r_0();
        let calc = match method {
            FooterMethod::Overhead => cell(Some(edit_formula_w), cx).text_xs().text_color(theme.muted_foreground).child(t!("footer.from_overhead")),
            FooterMethod::Manual => cell(Some(edit_formula_w), cx).px_0().child(small(value, 90.)).child(text(t!("footer.manual_unit")).text_xs().px_1()),
            FooterMethod::Percent => {
                cell(Some(edit_formula_w), cx).px_0().child(small(value, 54.)).child(text("% ×").text_xs().px_0p5()).child(input_cell(None, formula, self.status.busy, cx).border_r_0())
            }
            FooterMethod::Formula => input_cell(Some(edit_formula_w), formula, self.status.busy, cx),
        };
        let row = grid_row(cx)
            .id(id)
            .bg(theme.accent)
            .child(input_cell(None, name, self.status.busy, cx))
            .child(input_cell(Some(cols[COL_VAR].max(px(48.))), alias, self.status.busy, cx))
            .child(cell(Some(px(KIND)), cx).child(kind))
            .child(calc)
            .child(cell(Some(px(BOLD)), cx).id("footer-highlight-cell").tooltip(metra_app::tip(t!("footer.highlight"))).justify_center().child(
                Checkbox::new("footer-highlight").checked(editor.footer_highlight).on_click(cx.listener(|this, checked: &bool, _, cx| {
                    if let Some(editor) = &mut this.editor {
                        editor.footer_highlight = *checked;
                    }
                    cx.notify();
                })),
            ))
            .child(input_cell(Some(px(INDEX)), index, self.status.busy, cx))
            .child(cell(Some(px(EDIT_ACTIONS)), cx).px_0().justify_center().child(self.save_cancel("footer-edit", cx)));
        let hint = div()
            .flex_none()
            .px_2()
            .py_1()
            .bg(theme.accent.opacity(0.5))
            .border_b_1()
            .border_color(theme.border)
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(t!(format!("footer.hint_{}", method.as_str())).to_string());
        self.escape_cancels(div().id("footer-editor").flex().flex_col().flex_none().child(row).child(hint), cx).into_any_element()
    }

    /// A new line after the selected one, or last.
    pub(crate) fn add_footer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.footer.marks.last().and_then(|id| self.snapshot.footer.iter().find(|row| row.id == *id)).map(|row| row.position + 1);
        self.edit(Edit::Footer { id: None, at }, window, cx);
    }

    fn edit_footer(&mut self, id: RecordId, window: &mut Window, cx: &mut Context<Self>) {
        self.footer.marks.only(id.clone());
        self.edit(Edit::Footer { id: Some(id), at: None }, window, cx);
    }

    /// The lines whose formulas use `alias`, but for those in `except`.
    pub(crate) fn footer_users(&self, alias: &str, except: &[RecordId]) -> Vec<String> {
        self.snapshot
            .footer
            .iter()
            .filter(|row| !except.contains(&row.id) && row.method().uses_formula())
            .filter(|row| references(row.base()).iter().any(|name| name.eq_ignore_ascii_case(alias)))
            .map(|row| row.alias.clone())
            .collect()
    }

    /// Deletes the line, or every picked line when it is one of several, in one change. Refused
    /// while a line that stays uses the variable of one that leaves: its formula would break.
    pub(crate) fn delete_footer(&mut self, id: &RecordId, window: &mut Window, cx: &mut Context<Self>) {
        let ids = self.footer.marks.with(id);
        let refused = self.snapshot.footer.iter().filter(|row| ids.contains(&row.id)).find_map(|row| {
            let users = self.footer_users(&row.alias, &ids);
            (!users.is_empty()).then(|| t!("footer.used", alias = row.alias, lines = users.join(", ")).to_string())
        });
        if let Some(error) = refused {
            self.submit(Err(error), cx);
            return;
        }
        let warning = match ids.len() {
            1 => t!("footer.delete_warning"),
            count => t!("footer.delete_rows_warning", count = count),
        };
        self.confirm_all(vec![BudgetChange::DeleteFooters(ids)], "budget.delete_title", warning.to_string(), |_| {}, window, cx);
    }
}

/// A line of the pie in the editor (`editor.rs`).
impl Budget {
    /// A new line starts as a percentage of the direct cost (a profit, a supervision).
    pub(crate) fn footer_fields(&self, id: Option<&RecordId>) -> crate::editor::Start {
        let row = id.and_then(|id| self.snapshot.footer.iter().find(|row| row.id == *id));
        let value = row.filter(|row| row.method().uses_value()).map(|row| row.value().to_string());
        crate::editor::Start {
            fields: vec![
                ("budget.description", row.map(|row| row.name.clone()).unwrap_or_default()),
                ("footer.variable", row.map(|row| row.alias.clone()).unwrap_or_default()),
                ("footer.value", value.unwrap_or_default()),
                ("footer.formula", row.map(|row| row.formula.clone()).unwrap_or_default()),
                ("formula.index", row.and_then(|row| row.index.clone()).unwrap_or_default()),
            ],
            footer_method: Some(row.map_or(FooterMethod::Percent, |row| row.method())),
            footer_highlight: row.is_some_and(|row| row.highlight),
            ..Default::default()
        }
    }

    pub(crate) fn footer_change(&self, typed: &crate::editor::Typed, id: Option<&RecordId>, at: Option<i64>) -> Result<BudgetChange, String> {
        let method = typed.editor.footer_method.unwrap_or(FooterMethod::Percent);
        let alias = typed.text("footer.variable").to_uppercase();
        // Renaming a variable that other formulas use would break them.
        if let Some(row) = id.and_then(|id| self.snapshot.footer.iter().find(|row| row.id == *id)) {
            let users = self.footer_users(&row.alias, std::slice::from_ref(&row.id));
            if !row.alias.eq_ignore_ascii_case(&alias) && !users.is_empty() {
                return Err(t!("footer.used", alias = row.alias, lines = users.join(", ")).to_string());
            }
        }
        // A manual amount or a percentage may be negative (a discount): not `Typed::required`.
        let value = match method {
            FooterMethod::Manual | FooterMethod::Percent => {
                let text = typed.text("footer.value").replace(',', ".");
                match text.trim() {
                    "" => 0.,
                    text => text.parse::<f64>().map_err(|_| t!("sheet.not_a_number", text = text).to_string())?,
                }
            }
            _ => 0.,
        };
        Ok(BudgetChange::SaveFooter {
            id: id.cloned(),
            at,
            alias,
            name: typed.text("budget.description"),
            method,
            value,
            formula: typed.text("footer.formula"),
            highlight: typed.editor.footer_highlight,
            index: self.typed_index(typed)?,
        })
    }
}
