//! The open project's page: its name with its data in one line and «Editar datos» in the
//! heading, and its modules: the budget and its cronograma; the next ones are named on one line.

use super::projects::location;
use crate::inicio::Home;
use gpui_kit::{
    assets::IconName,
    base::StyledExt,
    component::{ActiveTheme, Disableable, Icon, Sizable, button::Button},
    prelude::FluentBuilder,
    *,
};
use metra_ui::form::{badge, card, pill, titled};
use rust_i18n::t;

impl Home {
    /// The open project's data, under its name: whose, where, how long and when (what is set).
    pub(crate) fn project_facts(&self) -> Vec<String> {
        let Some(project) = self.current_project() else { return Vec::new() };
        let location = location(project, ", ");
        let dates = match (&project.start_date, &project.end_date) {
            (Some(start), Some(end)) => Some(format!("{start} – {end}")),
            (start, end) => start.clone().or_else(|| end.clone()),
        };
        [project.client.clone(), (!location.is_empty()).then_some(location), project.term_days.map(|days| t!("project_browser.days", count = days).to_string()), dates].into_iter().flatten().collect()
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
                            .on_click(cx.listener(|this, _, _, cx| this.edit_open_project(cx))),
                    )
                })
                .child(
                    Button::new("export-open-project")
                        .outline()
                        .small()
                        .icon(IconName::ArrowDown)
                        .label(t!("project_browser.export"))
                        .tooltip(t!("project_browser.export_hint"))
                        .disabled(self.status.busy)
                        .on_click(cx.listener(|this, _, _, cx| this.export_project(cx))),
                ),
        )
    }

    /// The open project's page: its modules (its data is in the heading).
    pub(crate) fn project_menu(&self, cx: &mut Context<Self>) -> Div {
        if self.current_project().is_none() {
            return card(cx).child(t!("project_browser.unavailable"));
        }
        let muted = cx.theme().muted_foreground;
        // Each module as one big target: the whole card opens it.
        let module = |id: &'static str, icon: IconName, title: String, hint: String, schedule: bool, cx: &mut Context<Self>| {
            div()
                .id(id)
                .flex()
                .flex_1()
                .min_w(px(300.))
                .max_w(px(460.))
                .items_center()
                .gap_4()
                .p_5()
                .bg(cx.theme().background)
                .border_1()
                .border_color(crate::comun::estilo::theme::edge(cx))
                .rounded_xl()
                .shadow_xs()
                .when(!self.status.busy, |tile| {
                    tile.cursor_pointer().hover(|tile| tile.border_color(cx.theme().primary).shadow_sm()).on_click(cx.listener(move |this, _, _, cx| this.open_budget(schedule, cx)))
                })
                .child(badge(icon, cx))
                .child(titled(title, hint, cx))
                .child(Icon::new(IconName::ChevronRight).size_5().text_color(muted))
        };
        let budget = module("module-budget", IconName::Calculator, t!("project_browser.budget").to_string(), t!("project_browser.budget_hint").to_string(), false, cx);
        let schedule = module("module-schedule", IconName::ChartGantt, t!("project_browser.schedule").to_string(), t!("project_browser.schedule_hint").to_string(), true, cx);
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(div().text_sm().font_semibold().child(t!("project_browser.modules")))
            .child(div().flex().flex_wrap().gap_4().child(budget).child(schedule))
            .child(div().flex().items_center().gap_2().text_xs().text_color(muted).child(Icon::new(IconName::Calendar).size_4()).child(t!("project_browser.coming_modules")))
    }
}
