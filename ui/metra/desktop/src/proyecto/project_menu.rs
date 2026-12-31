//! The open project's page: its name with its data in one line and «Editar datos» in the
//! heading, and its modules: the budget and its cronograma; the next ones are named on one line.

use super::projects::location;
use crate::inicio::Home;
use gpui_kit::{
    assets::IconName,
    base::StyledExt,
    component::{
        ActiveTheme, Disableable, Icon, Sizable,
        button::{Button, ButtonVariants},
        menu::{DropdownMenu, PopupMenuItem},
    },
    prelude::FluentBuilder,
    *,
};
use metra_ui::estilo::icons;
use metra_ui::form::{card, pill};
use rust_i18n::t;

impl Home {
    /// The open project's data, under its name: whose, where, how long and when (with crisp icons).
    pub(crate) fn project_facts(&self) -> Vec<(IconName, String)> {
        let Some(project) = self.current_project() else { return Vec::new() };
        let location = location(project, ", ");
        let dates = match (&project.start_date, &project.end_date) {
            (Some(start), Some(end)) => Some(format!("{start} – {end}")),
            (start, end) => start.clone().or_else(|| end.clone()),
        };
        [
            project.client.clone().map(|v| (IconName::User, v)),
            (!location.is_empty()).then_some((IconName::MapPin, location)),
            project.term_days.map(|days| (IconName::Clock, t!("project_browser.days", count = days).to_string())),
            dates.map(|v| (IconName::Calendar, v)),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// Next to the open project's name: its state, «Editar datos» and «Exportar» (the whole
    /// project as a file, for anyone who reads it).
    pub(crate) fn project_header_tools(&self, cx: &mut Context<Self>) -> Option<Div> {
        let project = self.current_project()?;
        let editable = self.session.as_ref().is_some_and(|session| session.may_edit(&project.name));
        Some(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_center()
                .gap_3()
                .children(project.status.as_deref().map(|status| pill(super::project_form::status_label(status), cx)))
                .when(editable, |tools| {
                    tools.child(
                        Button::new("edit-open-project")
                            .outline()
                            .small()
                            .icon(IconName::Pencil)
                            .label(t!("project_browser.edit_data"))
                            .disabled(self.status.busy)
                            .on_click(cx.listener(|this, _, window, cx| this.edit_open_project(window, cx))),
                    )
                })
                .child({
                    let home = cx.entity().downgrade();
                    let disabled = self.is_plugin_busy();
                    Button::new("export-open-project")
                        .outline()
                        .small()
                        .icon(icons::EXPORT)
                        .label(t!("project_browser.export"))
                        .tooltip("Exportar este proyecto a Metra (.metra) o Delphin (.dprj)")
                        .disabled(disabled)
                        .dropdown_menu(move |menu, _, _| {
                            let (to_metra, to_delphin) = (home.clone(), home.clone());
                            menu.item(PopupMenuItem::new("Metra (.metra)").icon(IconName::FileText).on_click(move |_, _, cx| {
                                let _ = to_metra.update(cx, |this, cx| this.export_open_project(super::plugin::ExportFormat::Metra, cx));
                            }))
                            .item(PopupMenuItem::new("Delphin (.dprj)").icon(IconName::Database).on_click(move |_, _, cx| {
                                let _ = to_delphin.update(cx, |this, cx| this.export_open_project(super::plugin::ExportFormat::Delphin, cx));
                            }))
                        })
                }),
        )
    }

    /// The open project's page: its modules (its data is in the heading).
    pub(crate) fn project_menu(&self, cx: &mut Context<Self>) -> Div {
        if self.current_project().is_none() {
            return card(cx).child(t!("project_browser.unavailable"));
        }
        let muted = cx.theme().muted_foreground;
        // Each module as one big target: shared `icons::module_tile` language across the app.
        let budget_popout = Button::new("module-budget-window")
            .ghost()
            .small()
            .icon(icons::POPOUT)
            .tooltip("Abrir presupuesto en ventana separada")
            .disabled(self.status.busy)
            .on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.open_budget_in_window(cx);
            }));
        let budget = icons::module_tile_with(
            "module-budget",
            icons::PRESUPUESTO,
            t!("project_browser.budget"),
            t!("project_browser.budget_hint"),
            Some(budget_popout.into_any_element()),
            cx,
        )
        .when(!self.status.busy, |tile| {
            tile.cursor_pointer().hover(|tile| tile.border_color(cx.theme().primary).shadow_sm()).on_click(cx.listener(|this, _, _, cx| this.open_budget(cx)))
        });
        let popout = Button::new("module-schedule-window")
            .ghost()
            .small()
            .icon(icons::POPOUT)
            .tooltip("Abrir cronograma en ventana separada")
            .disabled(self.status.busy)
            .on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.open_schedule(true, cx);
            }));
        let schedule = icons::module_tile_with(
            "module-schedule",
            icons::CRONOGRAMA,
            t!("project_browser.schedule"),
            t!("project_browser.schedule_hint"),
            Some(popout.into_any_element()),
            cx,
        )
        .when(!self.status.busy, |tile| {
            tile.cursor_pointer().hover(|tile| tile.border_color(cx.theme().primary).shadow_sm()).on_click(cx.listener(|this, _, _, cx| this.open_schedule(false, cx)))
        });
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(div().text_sm().font_semibold().child(t!("project_browser.modules")))
            .child(div().flex().flex_wrap().gap_4().child(budget).child(schedule))
            .child(div().flex().items_center().gap_2().text_xs().text_color(muted).child(Icon::new(IconName::Clock).size_4()).child(t!("project_browser.coming_modules")))
    }
}
