//! Gastos generales submodule: the fixed and variable sections, each with titles, subtitles
//! and rows edited in place. A row costs quantity × months × share / 100 × price; an empty
//! months cell of a variable row follows the project's term (days / 30). Everything shown is
//! computed by `Overhead::sheet` from what is stored, once per budget
//! (`IndexedSnapshot::overhead_sheet`). The arrows move a heading with everything it holds.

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
use metra_app::estilo::toolbar::tool;
use metra_comun::RecordId;
use metra_presupuesto::{BudgetChange, OverheadKind, OverheadLine, OverheadSection};
use rust_i18n::t;

use crate::{
    Budget, Edit,
    widgets::money,
    widgets::{
        ColEdge, ColWidths, ListActions, cell, colors, grid_row, header_cell, header_cell_resizable, header_row, indent, input_cell, keyed, keyed_delete_button, number_cell, pane, record_id,
        resizable_pane, row_icon_button, text,
    },
};
use metra_app::estilo::row_number::{gutter, numbered};
use metra_app::marks::{Marks, markable};

const ACTIONS: f32 = 88.;

/// A row of the virtual sheet (only the rows on screen are built): a section's heading, one
/// of its lines (by place), the line being created, or the note of an empty section.
#[derive(Clone, Copy)]
pub(crate) enum SheetRow {
    Section(OverheadSection),
    Line(OverheadSection, usize),
    New { heading: bool },
    Empty,
}

/// What the gastos generales page keeps.
pub(crate) struct OverheadsState {
    /// The lines picked (`marks`): a new line goes next to the last one, and deleting one of
    /// several deletes them all.
    pub(crate) marks: Marks,
    /// Other projects whose gastos generales can be copied: read when the page opens (None:
    /// not yet; Some(None): on the way).
    pub(crate) sources: Option<Option<Vec<metra_presupuesto::OverheadSource>>>,
    /// Inline template save/rename prompt (`widgets::TemplatePrompt`).
    template: crate::widgets::TemplatePrompt,
    /// The list's scroll, which its scrollbar follows.
    scroll: UniformListScrollHandle,
    /// Resizable column widths (`[Código, Und., Cant., Meses, Part., Precio, Parcial]`).
    pub(crate) cols: ColWidths<7>,
}

impl Default for OverheadsState {
    fn default() -> Self {
        Self {
            marks: Marks::default(),
            sources: None,
            template: crate::widgets::TemplatePrompt::default(),
            scroll: UniformListScrollHandle::new(),
            cols: ColWidths::new([64., 48., 56., 56., 54., 86., 102.], [44., 34., 40., 40., 40., 58., 68.], [140., 100., 120., 120., 110., 160., 180.]),
        }
    }
}

impl OverheadsState {
    pub(super) fn reset_window_inputs(&mut self) {
        self.template.cancel();
    }
}

/// The section's name on screen.
fn section_name(section: OverheadSection) -> String {
    match section {
        OverheadSection::Fixed => t!("overhead.fixed").to_string(),
        OverheadSection::Variable => t!("overhead.variable").to_string(),
    }
}

impl Budget {
    pub(crate) fn overheads(&self, cx: &mut Context<Self>) -> Div {
        let overhead = &self.snapshot.overhead;
        let sheet = self.snapshot.overhead_sheet();
        let direct = self.direct_cost();
        let theme = colors(cx);
        let term = match (overhead.term_days, overhead.term_months()) {
            (Some(days), Some(months)) => t!("overhead.term", days = days, months = money(months, 2)).to_string(),
            _ => t!("overhead.no_term").to_string(),
        };
        let top = div()
            .flex()
            .flex_none()
            .items_start()
            .justify_between()
            .gap_2()
            .p_2()
            .border_b_1()
            .border_color(theme.border)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .py_1p5()
                    .child(div().font_semibold().child(t!("overhead.title")))
                    .child(
                        text(term)
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            // No term: the variable costs cannot be priced, so it is said in a strip.
                            .when(overhead.term_days.is_none(), |term| term.text_sm().px_2().py_0p5().rounded_md().bg(metra_app::estilo::theme::notice(cx)).text_color(theme.foreground)),
                    )
                    .child(text(t!("overhead.hint")).text_xs().text_color(theme.muted_foreground)),
            )
            .child(div().flex().flex_none().items_center().gap_1().child(self.overhead_templates_menu(cx)).child(self.copy_overheads_menu(cx)));
        let rows = self.overhead_rows();
        let cols = [
            self.overheads.cols.px(0),
            self.overheads.cols.px(1),
            self.overheads.cols.px(2),
            self.overheads.cols.px(3),
            self.overheads.cols.px(4),
            self.overheads.cols.px(5),
            self.overheads.cols.px(6),
        ];
        let header = header_row(cx)
            .child(gutter(None, rows.len(), cx))
            .child(header_cell_resizable("ov-col-code", cols[0], t!("budget.code"), 0, ColEdge::Right, |this| &mut this.overheads.cols, cx))
            .child(header_cell(None, t!("budget.description"), cx))
            .child(header_cell_resizable("ov-col-unit", cols[1], t!("budget.unit"), 1, ColEdge::Left, |this| &mut this.overheads.cols, cx))
            .child(header_cell_resizable("ov-col-qty", cols[2], t!("overhead.quantity"), 2, ColEdge::Left, |this| &mut this.overheads.cols, cx))
            .child(header_cell_resizable("ov-col-months", cols[3], t!("overhead.months"), 3, ColEdge::Left, |this| &mut this.overheads.cols, cx))
            .child(header_cell_resizable("ov-col-share", cols[4], t!("overhead.share"), 4, ColEdge::Left, |this| &mut this.overheads.cols, cx))
            .child(header_cell_resizable("ov-col-price", cols[5], t!("overhead.price"), 5, ColEdge::Left, |this| &mut this.overheads.cols, cx))
            .child(header_cell_resizable("ov-col-partial", cols[6], t!("budget.partial"), 6, ColEdge::Left, |this| &mut this.overheads.cols, cx))
            .child(cell(Some(px(ACTIONS)), cx));
        let body = uniform_list(
            "overhead-sheet",
            rows.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                let this: &Budget = this;
                let sheet = this.snapshot.overhead_sheet();
                range
                    .map(|index| {
                        let row = match rows[index] {
                            SheetRow::Section(section) => this.section_row(section, sheet.part(section).total, cols, cx).into_any_element(),
                            SheetRow::Line(section, at) => {
                                let part = sheet.part(section);
                                let moves = (part.can_move(at, true), part.can_move(at, false));
                                this.overhead_line(&part.lines[at], moves, cols, cx)
                            }
                            SheetRow::New { heading } => this.overhead_editor_row("overhead:new".into(), heading, cols, cx),
                            SheetRow::Empty => grid_row(cx).child(text(t!("overhead.empty")).px_4().text_color(cx.theme().muted_foreground)).into_any_element(),
                        };
                        numbered(index + 1, rows.len(), row, cx)
                    })
                    .collect::<Vec<_>>()
            }),
        );
        let body = metra_app::estilo::scroll::scrolled(div().w_full().flex_1().min_h_0(), body, &self.overheads.scroll);
        let share = sheet.share_of(direct);
        let footer = div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2()
            .p_2()
            .border_t_1()
            .border_color(theme.border)
            .child(text(t!("overhead.direct", direct = money(direct, 2), share = money(share, 2))).text_color(theme.muted_foreground))
            .child(div().font_semibold().child(format!("{}  {}", t!("overhead.total"), money(sheet.total, 2))));
        let body = keyed(
            self,
            body,
            |this| &this.page_focus,
            ListActions::<Self, _> {
                marks: |this| &mut this.overheads.marks,
                order: Self::overhead_order,
                edit: |this, id, window, cx| this.edit_overhead(id.clone(), window, cx),
                delete: |this, id, window, cx| this.delete_overhead(id, window, cx),
                add: Self::insert_overhead,
                reveal: Some(Self::reveal_overhead),
            },
            cx,
        );
        resizable_pane(pane(cx).child(top).child(header).child(body).child(footer), |this| &mut this.overheads.cols, cx)
    }

    /// «Plantillas ▾»: save, apply, rename or delete gastos generales templates in this database.
    fn overhead_templates_menu(&self, cx: &mut Context<Self>) -> Div {
        let disabled = self.locked() || self.editor.is_some();
        let mut actions = div().flex().flex_none().items_center().gap_1();
        if let Some((input, _)) = &self.overheads.template.input {
            return actions
                .child(div().w(px(180.)).child(Input::new(input).small()).on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                    if event.keystroke.key == "escape" {
                        cx.stop_propagation();
                        this.overheads.template.cancel();
                        cx.notify();
                    }
                })))
                .child(
                    tool(Button::new("overhead-template-save")).primary().small().label(t!("budget.save")).disabled(disabled).on_click(cx.listener(|this, _, _, cx| this.save_overhead_template(cx))),
                )
                .child(tool(Button::new("overhead-template-cancel")).ghost().small().label(t!("budget.cancel")).on_click(cx.listener(|this, _, _, cx| {
                    this.overheads.template.cancel();
                    cx.notify();
                })));
        }
        let budget = cx.entity().downgrade();
        actions = actions.child(
            tool(Button::new("overhead-templates")).ghost().label(t!("overhead.templates")).tooltip(t!("overhead.templates_hint")).disabled(disabled).dropdown_caret(true).dropdown_menu_with_anchor(
                Anchor::TopRight,
                move |mut menu, _, cx| {
                    let Some(entity) = budget.upgrade() else { return menu };
                    let (templates, can_save): (Vec<_>, bool) = {
                        let state = entity.read(cx);
                        (state.snapshot.overhead_templates.iter().map(|t| (t.id.clone(), t.name.clone(), t.lines)).collect(), !state.snapshot.overhead.rows.is_empty())
                    };
                    for (id, name, lines) in &templates {
                        let (budget, id) = (budget.clone(), id.clone());
                        let label = t!("overhead.apply_template", name = name, lines = lines).to_string();
                        menu = menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
                            let _ = budget.update(cx, |this, cx| this.apply_overhead_template(id.clone(), window, cx));
                        }));
                    }
                    if !templates.is_empty() {
                        menu = menu.separator();
                    }
                    if can_save {
                        let budget = budget.clone();
                        menu = menu.item(PopupMenuItem::new(t!("overhead.save_template")).on_click(move |_, window, cx| {
                            let _ = budget.update(cx, |this, cx| this.ask_overhead_template_name(window, cx));
                        }));
                    }
                    for (id, name, _) in &templates {
                        let (budget, id, current) = (budget.clone(), id.clone(), name.clone());
                        let label = t!("overhead.rename_template", name = name).to_string();
                        menu = menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
                            let _ = budget.update(cx, |this, cx| this.ask_overhead_template_rename(id.clone(), &current, window, cx));
                        }));
                    }
                    for (id, name, _) in &templates {
                        let (budget, id) = (budget.clone(), id.clone());
                        let label = t!("overhead.delete_template", name = name).to_string();
                        menu = menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
                            let _ = budget.update(cx, |this, cx| this.confirm(BudgetChange::DeleteOverheadTemplate(id.clone()), "budget.delete_title", "overhead.delete_template_warning", window, cx));
                        }));
                    }
                    if templates.is_empty() && !can_save {
                        menu = menu.item(PopupMenuItem::new(t!("overhead.no_templates")));
                    }
                    menu
                },
            ),
        );
        actions
    }

    fn ask_overhead_template_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.locked() {
            return;
        }
        self.overheads.template.ask(t!("overhead.template_name"), Self::save_overhead_template, window, cx);
        cx.notify();
    }

    fn ask_overhead_template_rename(&mut self, template: RecordId, current: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.locked() {
            return;
        }
        self.overheads.template.ask_rename(template, current, t!("overhead.template_name"), Self::save_overhead_template, window, cx);
        cx.notify();
    }

    fn save_overhead_template(&mut self, cx: &mut Context<Self>) {
        let Some((name, renaming)) = self.overheads.template.take(cx) else {
            return;
        };
        let change = match renaming {
            Some(template) => BudgetChange::RenameOverheadTemplate { template, name },
            None => BudgetChange::SaveOverheadTemplate { name },
        };
        self.submit(Ok(change), cx);
    }

    fn apply_overhead_template(&mut self, template: RecordId, window: &mut Window, cx: &mut Context<Self>) {
        if self.snapshot.overhead.rows.is_empty() {
            self.submit(Ok(BudgetChange::ApplyOverheadTemplate { template, replace: false }), cx);
        } else {
            self.confirm(BudgetChange::ApplyOverheadTemplate { template, replace: true }, "overhead.apply_title", "overhead.apply_warning", window, cx);
        }
    }

    /// «Copiar de otro proyecto ▾»: any project with gastos generales serves as a template; the
    /// copy is this project's own.
    fn copy_overheads_menu(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let budget = cx.entity().downgrade();
        tool(Button::new("overhead-copy"))
            .ghost()
            .icon(IconName::Copy)
            .label(t!("overhead.copy"))
            .tooltip(t!("overhead.copy_hint"))
            .disabled(self.locked() || self.editor.is_some())
            .dropdown_caret(true)
            .dropdown_menu_with_anchor(Anchor::TopRight, move |mut menu, _, cx| {
                let Some(entity) = budget.upgrade() else { return menu };
                let (sources, loading): (Vec<_>, bool) = {
                    let state = entity.read(cx);
                    let list = state
                        .overheads
                        .sources
                        .as_ref()
                        .and_then(Option::as_ref)
                        .map(|sources| sources.iter().map(|source| (source.project.clone(), source.name.clone(), source.lines)).collect())
                        .unwrap_or_default();
                    (list, matches!(state.overheads.sources, Some(None)))
                };
                for (project, name, lines) in &sources {
                    let (budget, project) = (budget.clone(), project.clone());
                    let label = t!("overhead.copy_from", name = name, lines = lines).to_string();
                    menu = menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
                        let _ = budget.update(cx, |this, cx| this.copy_overheads(project.clone(), window, cx));
                    }));
                }
                if sources.is_empty() {
                    let note = if loading { t!("budget.loading") } else { t!("overhead.no_sources") };
                    menu = menu.item(PopupMenuItem::new(note.to_string()));
                }
                menu
            })
    }

    /// Copies another project's lines: straight away into an empty sheet, else in place of its
    /// lines once the user accepts.
    fn copy_overheads(&mut self, from: RecordId, window: &mut Window, cx: &mut Context<Self>) {
        if self.snapshot.overhead.rows.is_empty() {
            self.submit(Ok(BudgetChange::CopyOverheads { from, replace: false }), cx);
        } else {
            self.confirm(BudgetChange::CopyOverheads { from, replace: true }, "overhead.copy_title", "overhead.copy_warning", window, cx);
        }
    }

    /// What the sheet shows, in order: each section with its lines, and the line being created
    /// before the first line from its place on (or last).
    pub(crate) fn overhead_rows(&self) -> Vec<SheetRow> {
        let sheet = self.snapshot.overhead_sheet();
        let mut rows = Vec::with_capacity(sheet.parts.iter().map(|part| part.lines.len() + 2).sum());
        for part in &sheet.parts {
            rows.push(SheetRow::Section(part.section));
            let new = match &self.editor.as_ref().map(|editor| &editor.kind) {
                Some(Edit::Overhead { id: None, section, at, kind }) if *section == part.section => Some((*at, kind.is_heading())),
                _ => None,
            };
            let mut pending = new;
            for (index, line) in part.lines.iter().enumerate() {
                if let Some((Some(at), heading)) = pending
                    && line.row.position >= at
                {
                    rows.push(SheetRow::New { heading });
                    pending = None;
                }
                rows.push(SheetRow::Line(part.section, index));
            }
            match pending {
                Some((_, heading)) => rows.push(SheetRow::New { heading }),
                None if part.lines.is_empty() => rows.push(SheetRow::Empty),
                None => {}
            }
        }
        rows
    }

    /// The section's heading: its name, total and what can be added to it.
    fn section_row(&self, section: OverheadSection, total: f64, cols: [Pixels; 7], cx: &mut Context<Self>) -> Div {
        let disabled = self.locked() || self.editor.is_some();
        let add = |id: &'static str, label: String, kind: OverheadKind, cx: &mut Context<Self>| {
            Button::new(SharedString::from(format!("{id}-{}", section.as_str())))
                .ghost()
                .small()
                .icon(IconName::Plus)
                .label(label)
                .disabled(disabled)
                .on_click(cx.listener(move |this, _, window, cx| this.add_overhead(section, kind, window, cx)))
        };
        metra_app::estilo::row::summary(grid_row(cx), cx)
            .child(cell(Some(cols[0]), cx).text_sm().child(match section {
                OverheadSection::Fixed => "1",
                OverheadSection::Variable => "2",
            }))
            .child(
                cell(None, cx).justify_between().text_sm().child(section_name(section)).child(
                    div()
                        .flex()
                        .gap_0p5()
                        .child(add("overhead-add-title", t!("overhead.add_title").to_string(), OverheadKind::Title, cx))
                        .child(add("overhead-add-subtitle", t!("overhead.add_subtitle").to_string(), OverheadKind::Subtitle, cx))
                        .child(add("overhead-add-row", t!("overhead.add_row").to_string(), OverheadKind::Row, cx)),
                ),
            )
            .child(number_cell(cols[6], money(total, 2), cx))
            .child(cell(Some(px(ACTIONS)), cx))
    }

    /// A line as shown; `moves` says whether it can go up and down.
    fn overhead_line(&self, line: &OverheadLine, moves: (bool, bool), cols: [Pixels; 7], cx: &mut Context<Self>) -> AnyElement {
        let row = &line.row;
        let id = record_id("overhead", &row.id);
        if matches!(&self.editor, Some(editor) if matches!(&editor.kind, Edit::Overhead { id: Some(edited), .. } if *edited == row.id)) {
            return self.overhead_editor_row(id, row.kind().is_heading(), cols, cx);
        }
        let theme = colors(cx);
        let disabled = self.locked() || self.editor.is_some();
        let heading = row.kind().is_heading();
        let indent = indent(line.depth);
        // Found by the headless tests to click on (`overhead-01.02`); nothing outside test builds.
        let view = grid_row(cx).id(id).debug_selector(|| format!("overhead-{}", line.code));
        let mut view = markable(view, &row.id, &self.overheads.marks, |this| &mut this.overheads.marks, Self::overhead_order, |this, id, window, cx| this.edit_overhead(id.clone(), window, cx), cx)
            .when(heading, |view| view.font_semibold())
            .child(cell(Some(cols[0]), cx).text_sm().child(div().truncate().child(line.code.clone())))
            .child(cell(None, cx).pl(indent + px(6.)).text_sm().child(div().truncate().child(row.name.clone())));
        if heading {
            view = view.child(cell(Some(cols[1]), cx)).child(cell(Some(cols[2]), cx)).child(cell(Some(cols[3]), cx)).child(cell(Some(cols[4]), cx)).child(cell(Some(cols[5]), cx));
        } else {
            let months = match line.months {
                Some(months) => money(months, 2),
                None => "—".into(),
            };
            view = view
                .child(cell(Some(cols[1]), cx).justify_center().text_sm().child(div().truncate().child(row.unit.clone())))
                .child(number_cell(cols[2], money(row.quantity(), 2), cx))
                .child(number_cell(cols[3], months, cx).when(line.follows_term || line.months.is_none(), |cell| cell.text_color(theme.muted_foreground)))
                .child(number_cell(cols[4], money(row.share(), 2), cx))
                .child(number_cell(cols[5], money(row.price(), 2), cx));
        }
        let mover = |key: &'static str, icon: IconName, up: bool, can: bool, cx: &mut Context<Self>| {
            let id = row.id.clone();
            let tip: SharedString = if up { t!("budget.move_up").into() } else { t!("budget.move_down").into() };
            row_icon_button(
                record_id(key, &row.id),
                icon,
                Some(tip),
                disabled || !can,
                cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    // A heading takes what it holds; computed on the budget as it is now.
                    if let Some(places) = this.snapshot.overhead_sheet().moved(&id, up) {
                        this.overheads.marks.only(id.clone());
                        this.submit(Ok(BudgetChange::MoveOverheads(places)), cx);
                    }
                }),
                cx,
            )
        };
        let remove = row.id.clone();
        view.child(number_cell(cols[6], money(line.amount, 2), cx))
            .child(
                cell(Some(px(ACTIONS)), cx)
                    .justify_center()
                    .child(mover("overhead-up", IconName::ArrowUp, true, moves.0, cx))
                    .child(mover("overhead-down", IconName::ArrowDown, false, moves.1, cx))
                    .child(keyed_delete_button(
                        record_id("overhead-delete", &row.id),
                        disabled,
                        cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.delete_overhead(&remove, window, cx);
                        }),
                        cx,
                    )),
            )
            .into_any_element()
    }

    /// The line being edited: only the name for a heading, every value for a row.
    fn overhead_editor_row(&self, id: ElementId, heading: bool, cols: [Pixels; 7], cx: &mut Context<Self>) -> AnyElement {
        let Some(editor) = &self.editor else {
            return div().into_any_element();
        };
        let field = |label: &str| editor.field(label);
        let Some(name) = field("budget.description") else {
            return div().into_any_element();
        };
        let mut row = grid_row(cx).id(id).bg(cx.theme().accent).child(cell(Some(cols[0]), cx)).child(input_cell(None, name, self.status.busy, cx));
        if heading {
            row = row.child(cell(Some(cols[1]), cx)).child(cell(Some(cols[2]), cx)).child(cell(Some(cols[3]), cx)).child(cell(Some(cols[4]), cx)).child(cell(Some(cols[5]), cx));
        } else {
            for (label, width) in [("budget.unit", cols[1]), ("overhead.quantity", cols[2]), ("overhead.months", cols[3]), ("overhead.share", cols[4]), ("overhead.price", cols[5])] {
                row = match field(label) {
                    Some(input) => row.child(input_cell(Some(width), input, self.status.busy, cx)),
                    None => row.child(cell(Some(width), cx)),
                };
            }
        }
        let row = row.child(cell(Some(cols[6]), cx)).child(cell(Some(px(ACTIONS)), cx).px_0().justify_center().child(self.save_cancel("overhead-edit", cx)));
        self.escape_cancels(row, cx).into_any_element()
    }

    /// A new line in `section`: a row right after the selected line, a heading after all the
    /// selected line holds; at the end of the section when nothing there is selected.
    pub(crate) fn add_overhead(&mut self, section: OverheadSection, kind: OverheadKind, window: &mut Window, cx: &mut Context<Self>) {
        let sheet = self.snapshot.overhead_sheet();
        let selected = self.overheads.marks.last().and_then(|id| sheet.line(id)).filter(|line| line.row.section() == section);
        let at = selected.and_then(|line| {
            let last = match kind {
                OverheadKind::Row => line.row.id.clone(),
                _ => sheet.block(&line.row.id).last()?.clone(),
            };
            Some(sheet.line(&last)?.row.position + 1)
        });
        self.edit(Edit::Overhead { id: None, section, at, kind }, window, cx);
    }

    /// Ins: a row right after the line picked, in its section; nothing picked, nothing to place.
    fn insert_overhead(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let sheet = self.snapshot.overhead_sheet();
        let section = self.overheads.marks.last().and_then(|id| sheet.line(id)).map(|line| line.row.section());
        if let Some(section) = section {
            self.add_overhead(section, OverheadKind::Row, window, cx);
        }
    }

    pub(crate) fn edit_overhead(&mut self, id: RecordId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.snapshot.overhead.row(&id) else {
            return;
        };
        let (section, kind) = (row.section(), row.kind());
        self.overheads.marks.only(id.clone());
        self.edit(Edit::Overhead { id: Some(id), section, at: None, kind }, window, cx);
    }

    /// A key picked `id`: the list scrolls to its line (the section headings count as rows).
    fn reveal_overhead(&self, id: &RecordId) {
        let sheet = self.snapshot.overhead_sheet();
        let line = |section: &OverheadSection, at: &usize| sheet.parts.iter().find(|part| part.section == *section).and_then(|part| part.lines.get(*at));
        let at = self.overhead_rows().iter().position(|row| matches!(row, SheetRow::Line(section, at) if line(section, at).is_some_and(|line| line.row.id == *id)));
        if let Some(at) = at {
            self.overheads.scroll.scroll_to_item(at, ScrollStrategy::Nearest);
        }
    }

    /// The lines as drawn, for a drag that marks from one to another.
    fn overhead_order(&self) -> Vec<RecordId> {
        let sheet = self.snapshot.overhead_sheet();
        sheet.parts.iter().flat_map(|part| &part.lines).map(|line| line.row.id.clone()).collect()
    }

    /// Deletes the line, or every picked line when it is one of several, in one change. A heading
    /// goes with everything it holds; the dialog says so, or counts the lines that leave.
    pub(crate) fn delete_overhead(&mut self, id: &RecordId, window: &mut Window, cx: &mut Context<Self>) {
        let sheet = self.snapshot.overhead_sheet();
        let picked = self.overheads.marks.with(id);
        // A picked heading and a picked line it holds: that line leaves once.
        let mut seen = rustc_hash::FxHashSet::default();
        let ids: Vec<RecordId> = picked.iter().flat_map(|row| sheet.block(row)).filter(|line| seen.insert(line.clone())).collect();
        let warning = match (picked.len(), ids.len()) {
            (_, 0) => return,
            (1, 1) => t!("overhead.delete_warning"),
            (1, _) => t!("overhead.delete_heading_warning"),
            (_, count) => t!("overhead.delete_rows_warning", count = count),
        };
        self.confirm_all(vec![BudgetChange::DeleteOverheads(ids)], "budget.delete_title", warning.to_string(), |_| {}, window, cx);
    }
}

/// A line of the gastos generales in the editor (`editor.rs`).
impl Budget {
    /// A heading has only its name. A new row starts as one unit for the whole term, at full share.
    pub(crate) fn overhead_fields(&self, id: Option<&RecordId>, section: OverheadSection, kind: OverheadKind) -> crate::editor::Start {
        let row = id.and_then(|id| self.snapshot.overhead.row(id));
        let mut fields = vec![("budget.description", row.map(|row| row.name.clone()).unwrap_or_default())];
        if !kind.is_heading() {
            let unit = match section {
                OverheadSection::Fixed => "glb",
                OverheadSection::Variable => "mes",
            };
            let shown = |value: f64| value.to_string();
            fields.extend([
                ("budget.unit", row.map_or(unit.to_owned(), |row| row.unit.clone())),
                ("overhead.quantity", shown(row.map_or(1., |row| row.quantity()))),
                ("overhead.months", row.and_then(|row| row.own_months()).map(shown).unwrap_or_default()),
                ("overhead.share", shown(row.map_or(100., |row| row.share()))),
                ("overhead.price", row.map(|row| shown(row.price())).unwrap_or_default()),
            ]);
        }
        crate::editor::Start::of(fields)
    }

    pub(crate) fn overhead_change(&self, typed: &crate::editor::Typed, id: Option<&RecordId>, section: OverheadSection, at: Option<i64>, kind: OverheadKind) -> Result<BudgetChange, String> {
        Ok(BudgetChange::SaveOverhead {
            id: id.cloned(),
            section,
            at,
            kind,
            name: typed.text("budget.description"),
            unit: typed.text("budget.unit"),
            quantity: typed.optional("overhead.quantity")?.unwrap_or(1.),
            // Empty: the whole term (variable) or no time factor (fixed).
            months: typed.optional("overhead.months")?,
            share: typed.optional("overhead.share")?.unwrap_or(100.),
            price: typed.optional("overhead.price")?.unwrap_or(0.),
        })
    }
}
