//! Budget shell: one bar (the page picker, the state, the actions) over the open page.

use std::rc::Rc;

use bix_core::presupuesto::ImportMode;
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
use rust_i18n::t;

use super::{
    Budget, Module,
    reportes::exchange::{Exchange, Report},
    widgets::{Handler, colors},
};
use crate::comun::estilo::menu::opens;

/// One action of the top bar: a short label (with an icon, or the icon alone) and its
/// explanation on hover. With `menu`, pressing it opens that list instead (Archivo ▾, Reportes ▾).
pub(super) struct Action {
    pub id: &'static str,
    pub icon: IconName,
    /// None: the icon alone; the tooltip says what it does.
    pub label: Option<String>,
    pub tooltip: String,
    pub disabled: bool,
    /// The one the user comes for most: drawn outlined, the rest plain.
    pub main: bool,
    pub on_press: Option<Handler>,
    pub menu: Vec<MenuEntry>,
}

/// A line of an action's list: a heading over a group, or an entry.
pub(super) enum MenuEntry {
    Heading(String),
    Item(String, Handler),
}

/// The budget's pages in the order of their menu (the trail's last step), in two groups: the sheet (partidas and
/// their inputs) and what closes the budget (gastos generales and fórmula; the pie sits under
/// the partida's detail, on the sheet). The cronograma is a path of its own beside the budget
/// (`crate::cronograma`). A new page is one more entry in its group.
/// A group of pages: its heading and each page's label, icon and module.
type Group = (&'static str, &'static [(&'static str, IconName, Module)]);

const MODULES: [Group; 2] = [
    (
        "budget.nav_sheet",
        &[("budget.module_items", IconName::FileText, Module::Items), ("budget.module_subitems", IconName::Copy, Module::Subitems), ("budget.module_inputs", IconName::Layers, Module::Inputs)],
    ),
    ("budget.nav_close", &[("budget.module_overheads", IconName::Building, Module::Overheads), ("budget.module_formula", IconName::Calculator, Module::Formula)]),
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

    /// The cronograma of this budget, made the first time it is opened; every snapshot the
    /// budget loads reaches it from then on.
    pub(crate) fn schedule(&mut self, cx: &mut Context<Self>) -> Entity<crate::cronograma::Schedule> {
        if let Some(schedule) = &self.schedule {
            return schedule.clone();
        }
        let (repository, credentials, runtime, snapshot, name) = (self.repository.clone(), self.credentials.clone(), self.runtime.clone(), self.snapshot.clone(), self.project_name.clone());
        let schedule = cx.new(|cx| crate::cronograma::Schedule::new(repository, credentials, runtime, snapshot, name, cx));
        let sub = cx.subscribe(&schedule, |this, _, event: &crate::cronograma::ScheduleEvent, cx| match event {
            crate::cronograma::ScheduleEvent::ProjectDatesChanged { start, end, term } => {
                this.reload_budget_only(cx);
                cx.emit(super::BudgetEvent::ProjectDatesChanged { start: *start, end: *end, term: *term });
            }
            crate::cronograma::ScheduleEvent::EditProject => {
                cx.emit(super::BudgetEvent::EditProject);
            }
        });
        self.schedule_sub = Some(sub);
        self.schedule = Some(schedule.clone());
        schedule
    }

    /// The cronograma, once it was opened.
    pub(crate) fn opened_schedule(&self) -> Option<Entity<crate::cronograma::Schedule>> {
        self.schedule.clone()
    }

    pub(super) fn open_module(&mut self, module: Module, cx: &mut Context<Self>) {
        // The formula page holds nothing once left; opening it again reads it again.
        if self.module != module {
            self.formula.page = None;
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

    /// The budget's actions, at the right of the top bar: Archivo (what comes in from a file, for
    /// who may write), Reportes (printed, PDF or Excel) and refreshing.
    /// A new kind of file or a new report is one more entry here.
    fn top_actions(&self) -> Vec<Action> {
        // Each opens its guide first: the columns BIX reads, a template, then the file.
        let import = |what: Exchange| -> Handler { Rc::new(move |this: &mut Budget, window: &mut Window, cx: &mut Context<Budget>| this.open_import(what, window, cx)) };
        let mut file = Vec::new();
        // Importing writes: not offered to a reader, nor while a row is edited.
        if !self.locked() && self.editor.is_none() {
            file.extend([
                MenuEntry::Heading(t!("budget.import").to_string()),
                MenuEntry::Item(t!("budget.exchange_sheet").to_string(), import(Exchange::Sheet)),
                MenuEntry::Item(t!("budget.exchange_inputs").to_string(), import(Exchange::Inputs)),
            ]);
        }
        let reports = Report::ALL
            .into_iter()
            .map(|what| {
                MenuEntry::Item(
                    opens(what.label()),
                    Rc::new(move |this: &mut Budget, window: &mut Window, cx: &mut Context<Budget>| {
                        this.print_verified(what, window, cx);
                    }),
                )
            })
            .collect();
        let mut actions = Vec::new();
        if !file.is_empty() {
            actions.push(Action {
                id: "budget-file",
                icon: IconName::FolderOpen,
                label: Some(t!("budget.file").to_string()),
                tooltip: t!("budget.file_hint").to_string(),
                disabled: self.busy,
                main: false,
                on_press: None,
                menu: file,
            });
        }
        actions.extend([
            Action {
                id: "budget-reports",
                icon: IconName::Printer,
                label: Some(t!("budget.reports").to_string()),
                tooltip: t!("budget.reports_hint").to_string(),
                disabled: self.busy,
                main: true,
                on_press: None,
                menu: reports,
            },
            Action {
                id: "budget-refresh",
                icon: IconName::RefreshCw,
                label: None,
                tooltip: t!("budget.refresh_hint").to_string(),
                disabled: self.busy,
                main: false,
                on_press: Some(Rc::new(|this, _, cx| this.run(None, cx))),
                menu: Vec::new(),
            },
        ]);
        actions
    }
    /// The budget's one bar: whether it only reads, what just happened and its actions (the
    /// page open is picked from the window's trail).
    fn top_bar(&self, cx: &mut Context<Self>) -> Div {
        let theme = colors(cx);
        let budget = cx.entity().downgrade();
        let mut actions = div().flex().items_center().gap_1();
        for action in self.top_actions() {
            let mut button = Button::new(action.id).icon(action.icon).tooltip(action.tooltip).disabled(action.disabled);
            button = if action.main { button.outline() } else { button.ghost() };
            if let Some(label) = action.label {
                button = button.label(label);
            }
            if let Some(on_press) = action.on_press {
                actions = actions.child(button.on_click(cx.listener(move |this, _, window, cx| on_press(this, window, cx))));
                continue;
            }
            let entries = action.menu;
            let budget = budget.clone();
            actions = actions.child(button.dropdown_caret(true).dropdown_menu_with_anchor(Anchor::TopRight, move |mut menu, _, _| {
                for entry in &entries {
                    menu = match entry {
                        MenuEntry::Heading(label) => menu.label(label.clone()),
                        MenuEntry::Item(label, handler) => {
                            let (budget, handler) = (budget.clone(), handler.clone());
                            menu.item(PopupMenuItem::new(label.clone()).on_click(move |_, window, cx| {
                                let _ = budget.update(cx, |this, cx| handler(this, window, cx));
                            }))
                        }
                    };
                }
                menu
            }));
        }
        let message = self.message.clone();
        let status = div()
            .id("budget-status")
            .max_w(px(320.))
            .truncate()
            .text_xs()
            .text_color(if self.error { theme.danger } else { theme.muted_foreground })
            .child(message.clone())
            .when(!message.is_empty(), |status| status.tooltip(crate::comun::tip(message.clone())));
        // One row: whether it only reads at the left (the way back and the project are the
        // window's trail); what just happened and the actions on the whole budget at the right.
        let read_only = self
            .read_only()
            .then(|| div().id("budget-read-only").flex_none().text_xs().text_color(theme.warning).child(t!("budget.read_only")).tooltip(crate::comun::tip(t!("budget.read_only_hint"))));
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_3()
            .h_11()
            .px_1()
            .border_b_1()
            .border_color(theme.border)
            .children(read_only)
            .child(div().flex_1())
            .child(div().flex_none().flex().items_center().gap_2().child(status).child(actions))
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
        let bar = self.top_bar(cx);
        // Partidas and subpartidas: the list takes the whole left side, top to bottom (its toolbar needs the
        // room); the budget's bar sits over the right half, above the partida's detail and
        // the pie de presupuesto (a little under half: some ten lines, the rest scroll). The
        // other pages have the bar over them.
        let full = |bar: Div, page: Div| div().size_full().flex().flex_col().gap_2().child(bar).child(page.w_full().flex_1().min_h_0());
        let body = match self.module {
            Module::Items => div()
                .flex()
                .gap_2()
                .size_full()
                .child(self.item_list(cx).flex_1())
                .child(div().flex_1().min_w_0().flex().flex_col().gap_2().child(bar).child(self.details(cx).flex_1().min_h_0()).child(self.footer_sheet(cx).flex_none().h(relative(0.42)))),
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
    /// Asked when a CSV arrives and the budget already has rows: where the file goes.
    fn import_choice(&self, cx: &mut Context<Self>) -> Option<Div> {
        let rows = self.sheet.pending_import.as_ref()?.len();
        let choice = |id: &'static str, key: &'static str, mode: ImportMode, primary: bool, cx: &mut Context<Self>| {
            let button = Button::new(id).small().label(t!(key)).disabled(self.busy);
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
                .child(choice("import-append", "budget.import_append", ImportMode::Append, true, cx))
                .child(choice("import-replace", "budget.import_replace", ImportMode::Replace, false, cx))
                .child(choice("import-skip", "budget.import_skip", ImportMode::Skip, false, cx))
                .child(choice("import-update", "budget.import_update", ImportMode::Update, false, cx))
                .child(Button::new("import-cancel").ghost().small().label(t!("budget.cancel")).on_click(cx.listener(|this, _, window, cx| this.finish_import(None, window, cx)))),
        )
    }
}
