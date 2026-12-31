//! Budget shell: one bar (the page picker, the state, the actions) over the open page.

use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Disableable, Sizable,
        button::{Button, ButtonVariants},
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
    },
    prelude::FluentBuilder,
    *,
};
use metra_presupuesto::ImportMode;
use rust_i18n::t;

use super::{
    Budget, Module,
    reportes::exchange::{Exchange, Report},
    widgets::colors,
};
use metra_app::estilo::menu::opens;

/// The budget's pages in the order of their menu (the trail's last step), in two groups: the sheet (partidas and
/// their inputs) and what closes the budget (gastos generales and fórmula; the pie sits under
/// the partida's detail, on the sheet). The cronograma is a path of its own beside the budget
/// (`ui_cronograma`). A new page is one more entry in its group.
/// A group of pages: its heading and each page's label, icon and module.
type Group = (&'static str, &'static [(&'static str, IconName, Module)]);

const MODULES: [Group; 2] = [
    (
        "budget.nav_sheet",
        &[("budget.module_items", IconName::FileText, Module::Items), ("budget.module_subitems", IconName::Copy, Module::Subitems), ("budget.module_inputs", IconName::Layers, Module::Inputs)],
    ),
    ("budget.nav_close", &[("budget.module_overheads", IconName::Building2, Module::Overheads), ("budget.module_formula", IconName::Calculator, Module::Formula)]),
];

impl Budget {
    /// The open page's name and icon, as the window's trail ends.
    pub fn page(&self) -> (String, IconName) {
        MODULES.iter().flat_map(|(_, pages)| pages.iter()).find(|(.., module)| *module == self.module).map_or((String::new(), IconName::FileText), |(label, icon, _)| (t!(*label).to_string(), *icon))
    }

    /// The budget's pages as a menu, by group, the open one checked: the window's trail opens
    /// it from its last step. The sheet opens first.
    pub fn page_menu(budget: &Entity<Budget>, mut menu: PopupMenu, cx: &App) -> PopupMenu {
        let open = budget.read(cx).module;
        for (at, (group, pages)) in MODULES.iter().enumerate() {
            if at > 0 {
                menu = menu.separator();
            }
            menu = menu.label(t!(*group));
            for (label, icon, module) in pages.iter() {
                let (budget, module) = (budget.downgrade(), *module);
                menu = menu.item(PopupMenuItem::new(t!(*label)).icon(*icon).checked(module == open).on_click(move |_, _, cx| {
                    // A row being edited is kept first; if it cannot be, the page stays.
                    let _ = budget.update(cx, |this, cx| {
                        if this.keep_typed(cx) {
                            this.open_module(module, cx);
                        }
                    });
                }));
            }
        }
        menu.min_w(px(220.))
    }

    pub(super) fn open_module(&mut self, module: Module, cx: &mut Context<Self>) {
        // Release caches of the module we are leaving so idle RAM stays minimal.
        if self.module != module {
            self.flush_specs(cx);
            self.formula.page = None;
            if self.module == Module::Inputs {
                self.inputs_page.forget_rows();
            } else if self.module == Module::Items {
                self.sheet.forget_rows();
                self.sheet.pending_import = None;
                self.sheet.pending_repeat = Vec::new();
                self.acu.copy_sources = None;
            }
            self.catalog = Default::default();
            self.catalog_asked = None;
            *self.names.get_mut() = None;
            // Lightweight heap sweep only (no OS working-set trim while still working in this tab).
            metra_ui::files::trim_working_set();
        }
        self.module = module;
        self.editor = None;
        // Each page shows its own kind: a subpartida picked there is not the sheet's partida.
        if module == Module::Items && self.current_item().is_some_and(|item| item.is_subitem()) {
            self.sheet.selected = None;
        }
        // Other projects may have changed theirs: read again when the tab opens.
        self.overheads.sources = None;
        cx.notify();
    }

    /// The budget's one bar: whether it only reads, what just happened and its actions (the
    /// page open is picked from the window's trail). Dropdown menus are built lazily on click
    /// (zero per-frame menu/closure allocations). When `compact`, buttons switch to icon-only
    /// with hover tooltips so the bar stays on a single clean row without clipping.
    fn top_bar(&self, compact: bool, cx: &mut Context<Self>) -> Div {
        use metra_app::estilo::icons;
        let theme = colors(cx);
        let budget = cx.entity().downgrade();
        let busy = self.status.busy;
        let locked = self.locked();
        let can_import = !locked && self.editor.is_none();

        let import_btn = can_import.then(|| {
            let budget = budget.clone();
            Button::new("budget-file")
                .ghost()
                .icon(icons::IMPORT)
                .when(!compact, |b| b.label(t!("budget.import")).dropdown_caret(true))
                .tooltip(t!("budget.file_hint"))
                .disabled(busy)
                .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                    let (sheet_b, inputs_b) = (budget.clone(), budget.clone());
                    menu.label(t!("budget.import"))
                        .item(PopupMenuItem::new(t!("budget.exchange_sheet")).on_click(move |_, window, cx| {
                            let _ = sheet_b.update(cx, |this, cx| this.open_import(Exchange::Sheet, window, cx));
                        }))
                        .item(PopupMenuItem::new(t!("budget.exchange_inputs")).on_click(move |_, window, cx| {
                            let _ = inputs_b.update(cx, |this, cx| this.open_import(Exchange::Inputs, window, cx));
                        }))
                })
        });

        let export_btn = {
            let budget = budget.clone();
            Button::new("budget-export")
                .ghost()
                .icon(icons::EXPORT)
                .when(!compact, |b| b.label("Exportar").dropdown_caret(true))
                .tooltip("Exportar reportes directamente a Excel (.xlsx)")
                .disabled(busy)
                .dropdown_menu_with_anchor(Anchor::TopRight, move |mut menu, _, _| {
                    menu = menu.label("Exportar a Excel (.xlsx)");
                    for what in Report::EXCEL {
                        let budget = budget.clone();
                        menu = menu.item(PopupMenuItem::new(what.label()).icon(icons::EXPORT).on_click(move |_, _, cx| {
                            let _ = budget.update(cx, |this, cx| this.export_report_excel(what, cx));
                        }));
                    }
                    menu
                })
        };

        let reports_btn = {
            let budget = budget.clone();
            Button::new("budget-reports")
                .outline()
                .icon(icons::REPORTS)
                .when(!compact, |b| b.label(t!("budget.reports")).dropdown_caret(true))
                .tooltip("Reportes: vista previa en tiempo real y PDF")
                .disabled(busy)
                .dropdown_menu_with_anchor(Anchor::TopRight, move |mut menu, _, _| {
                    menu = menu.label("Vista previa y PDF");
                    for what in Report::PRINT {
                        let budget = budget.clone();
                        menu = menu.item(PopupMenuItem::new(opens(what.label())).icon(icons::REPORTS).on_click(move |_, window, cx| {
                            let _ = budget.update(cx, |this, cx| this.print_verified(what, window, cx));
                        }));
                    }
                    menu
                })
        };

        let project_btn = Button::new("budget-project")
            .ghost()
            .icon(icons::PROJECT)
            .when(!compact, |b| b.label("Proyecto"))
            .tooltip("Proyecto: editar datos, cliente, ubicación, fechas y plazo")
            .disabled(busy || locked)
            .on_click(cx.listener(|_, _, _, cx| cx.emit(super::BudgetEvent::EditProject)));

        let schedule_btn = {
            Button::new("budget-schedule")
                .ghost()
                .icon(icons::SCHEDULE)
                .when(!compact, |b| b.label(t!("project_browser.schedule")).dropdown_caret(true))
                .tooltip(t!("project_browser.schedule_hint"))
                .disabled(busy)
                .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                    let (tab_b, win_b) = (budget.clone(), budget.clone());
                    menu.label(t!("project_browser.schedule"))
                        .item(PopupMenuItem::new("Abrir en esta ventana").on_click(move |_, _, cx| {
                            let _ = tab_b.update(cx, |_, cx| cx.emit(super::BudgetEvent::OpenSchedule { separate_window: false }));
                        }))
                        .item(PopupMenuItem::new("Abrir en ventana separada").on_click(move |_, _, cx| {
                            let _ = win_b.update(cx, |_, cx| cx.emit(super::BudgetEvent::OpenSchedule { separate_window: true }));
                        }))
                })
        };

        let refresh_btn = Button::new("budget-refresh")
            .ghost()
            .icon(icons::REFRESH)
            .tooltip(t!("budget.refresh_hint"))
            .disabled(busy)
            .on_click(cx.listener(|this, _, _, cx| this.run(None, cx)));

        let actions = div().flex().items_center().gap_1p5().children(import_btn).child(export_btn).child(reports_btn).child(project_btn).child(schedule_btn).child(refresh_btn);
        let status = metra_ui::status::status_badge("budget-status", &self.status, cx);
        // One row: whether it only reads at the left (the way back and the project are the
        // window's trail); what just happened and the actions on the whole budget at the right.
        let read_only =
            self.read_only().then(|| div().id("budget-read-only").flex_none().text_xs().text_color(theme.warning).child(t!("budget.read_only")).tooltip(metra_app::tip(t!("budget.read_only_hint"))));
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .h_10()
            .px_2p5()
            .min_w_0()
            .overflow_hidden()
            .bg(cx.theme().background)
            .border_1()
            .border_color(metra_app::estilo::theme::edge(cx))
            .rounded_lg()
            .shadow_xs()
            .children(read_only)
            .child(div().flex_1().min_w_0().overflow_hidden().child(status))
            .child(div().flex_none().flex().items_center().child(actions))
    }
}
impl Render for Budget {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_forms(window, cx);
        self.ensure_sheet_search(window, cx);
        self.ensure_inputs_search(window, cx);
        self.ensure_assistant(window, cx);
        self.ensure_catalog(cx);
        self.ensure_copy_sources(cx);
        self.ensure_overhead_sources(cx);
        self.ensure_formula(window, cx);
        self.ensure_indices(cx);
        // After a row is saved or cancelled its fields are gone: the keys go back to the list
        // the edit began in, or to the sheet.
        if self.editor.is_none() && (self.sheet.refocus || window.focused(cx).is_none()) {
            if let Some(list) = &self.list_keys {
                window.focus(list, cx);
            } else if self.module == Module::Items {
                window.focus(&self.focus, cx);
            }
        }
        self.sheet.refocus = false;
        let viewport_w = window.viewport_size().width;
        let (left_w, right_w) = if self.module == Module::Items {
            let sizes = self.main_split.read(cx).sizes();
            let half = viewport_w * 0.5;
            let left = sizes.first().copied().filter(|w| *w > px(1.)).unwrap_or(half);
            let right = sizes.get(1).copied().filter(|w| *w > px(1.)).unwrap_or(half);
            (left, right)
        } else {
            (viewport_w, viewport_w)
        };
        let compact_top = right_w < px(660.);
        let compact_sheet = left_w < px(860.);
        let bar = self.top_bar(compact_top, cx);
        // Partidas and subpartidas: the list takes the whole left side, top to bottom (its toolbar needs the
        // room); the budget's bar sits over the right half, above the partida's detail and
        // the pie de presupuesto (a little under half: some ten lines, the rest scroll). The
        // other pages have the bar over them.
        let full = |bar: Div, page: Div| div().size_full().flex().flex_col().gap_2().child(bar).child(page.w_full().flex_1().min_h_0());
        let body = match self.module {
            Module::Items => {
                use gpui_kit::component::resizable::{h_resizable, resizable_panel, v_resizable};
                let right = div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(bar)
                    .child(
                        div().flex_1().min_h_0().child(
                            v_resizable("budget-right-split")
                                .child(resizable_panel().size_range(px(180.)..px(1400.)).child(self.details(cx).size_full()))
                                .child(resizable_panel().size(px(280.)).size_range(px(140.)..px(700.)).child(self.footer_sheet(cx).size_full())),
                        ),
                    );
                div().size_full().child(
                    h_resizable("budget-main-split")
                        .with_state(&self.main_split)
                        .child(resizable_panel().size_range(px(320.)..px(1800.)).child(self.item_list(compact_sheet, cx).size_full()))
                        .child(resizable_panel().size_range(px(320.)..px(1800.)).child(right)),
                )
            }
            Module::Subitems => self.subitems_page(bar, cx),
            Module::Inputs => full(bar, self.inputs(cx)),
            Module::Overheads => full(bar, self.overheads(cx)),
            Module::Formula => full(bar, self.formula_page(cx)),
        };
        let content = div().size_full().flex().flex_col().gap_2().children(self.import_choice(cx)).child(div().flex_1().min_h_0().child(body));
        // The assistant floats over the budget; the root follows a drag of its window.
        div()
            .relative()
            .size_full()
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| this.drag_assistant(event, cx)))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.end_assistant_drag()))
            .child(content)
            .child(self.assistant_overlay(window, cx))
    }
}

impl Budget {
    /// Asked when a CSV arrives and the budget already has rows: how its metrado is applied.
    fn import_choice(&self, cx: &mut Context<Self>) -> Option<Div> {
        let rows = self.sheet.pending_import.as_ref()?.len();
        let choice = |id: &'static str, key: &'static str, hint: &'static str, mode: ImportMode, primary: bool, cx: &mut Context<Self>| {
            let button = Button::new(id).small().label(t!(key)).tooltip(t!(hint)).disabled(self.status.busy);
            if primary { button.primary() } else { button.outline() }.on_click(cx.listener(move |this, _, window, cx| this.finish_import(Some(mode), window, cx)))
        };
        Some(
            div()
                .flex()
                .flex_none()
                .flex_wrap()
                .items_center()
                .gap_2()
                .p_2()
                .rounded_md()
                .border_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().accent)
                .child(div().flex_1().min_w_0().text_sm().child(t!("budget.import_choice", rows = rows, items = self.snapshot.items.len())))
                .child(choice("import-metrado", "budget.import_metrado", "budget.import_metrado_hint", ImportMode::Metrado, true, cx))
                .child(choice("import-metrado-add", "budget.import_metrado_add", "budget.import_metrado_add_hint", ImportMode::MetradoAdd, false, cx))
                .child(Button::new("import-cancel").ghost().small().label(t!("budget.cancel")).on_click(cx.listener(|this, _, window, cx| this.finish_import(None, window, cx)))),
        )
    }
}
