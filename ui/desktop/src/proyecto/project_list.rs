//! «Proyectos»: the page Metra opens on. Not connected, how to connect; connected, the projects
//! of the database: one click opens one, and each row has its own edit and delete.

use super::projects::location;
use crate::comun::estilo::table::record_id;
use crate::inicio::{Command, Home};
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
use metra_ui::form::{card, heading, pill, search_box};
use rust_i18n::t;

impl Home {
    pub(crate) fn overview(&self, cx: &mut Context<Self>) -> Div {
        if self.session.is_none() {
            return self.launcher(cx);
        }
        self.side_panel(cx)
    }

    pub(crate) fn project_panel(&self, cx: &mut Context<Self>) -> Div {
        let Some(session) = &self.session else {
            return card(cx);
        };
        if session.database.is_none() {
            return card(cx).py_8().items_center().child(heading(t!("project_browser.choose_workspace"), t!("project_browser.workspace_hint"), cx)).child(
                Button::new("choose-workspace").primary().label(t!("project_browser.select_workspace")).disabled(self.status.busy).on_click(cx.listener(|this, _, _, cx| {
                    this.side = crate::inicio::Side::Namespaces;
                    cx.notify();
                })),
            );
        }
        if session.metra_tables == Some(false) {
            let mut panel = card(cx).child(heading(t!("project_browser.prepare_title"), t!("project_browser.prepare_hint"), cx));
            if session.can_initialize {
                panel = panel.child(
                    div().flex().child(
                        Button::new("prepare-schema")
                            .primary()
                            .label(t!("project_browser.prepare"))
                            .disabled(self.status.busy)
                            .on_click(cx.listener(|this, _, _, cx| this.execute(Command::Initialize, cx))),
                    ),
                );
            }
            return panel;
        }
        let muted = cx.theme().muted_foreground;
        let mut panel = card(cx).p_0().gap_0().overflow_hidden();
        if session.projects.is_empty() {
            let searching = !session.project_search.is_empty();
            panel = panel.child(
                div()
                    .py_12()
                    .px_6()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_3()
                    .child(Icon::new(IconName::FolderOpen).large().text_color(muted))
                    .child(div().text_lg().font_semibold().child(if searching { t!("project_browser.not_found").to_string() } else { t!("project_browser.empty_title").to_string() }))
                    .child(div().text_sm().text_color(muted).child(if searching { t!("project_browser.search_hint").to_string() } else { t!("project_browser.empty_hint").to_string() })),
            );
        }
        // The project opened last, when it is on this page of this database: first, under its
        // own label, and not again among the rest.
        let place = self.database_place();
        let last = self.last_project.as_ref().filter(|last| place.as_ref() == Some(&last.place)).and_then(|last| session.projects.iter().find(|project| project.name == last.name));
        if let Some(project) = last {
            panel = panel.child(section(t!("project_browser.last_used"), cx)).child(self.project_row(project, cx)).child(section(t!("project_browser.all_projects"), cx));
        }
        for project in session.projects.iter().filter(|project| last.is_none_or(|last| !std::ptr::eq(*project, last))) {
            panel = panel.child(self.project_row(project, cx));
        }
        let paged = !session.project_history.is_empty() || session.has_more_projects;
        panel.when(paged, |panel| {
            panel.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_5()
                    .py_3()
                    .child(div().text_xs().text_color(muted).child(t!("project_browser.page", number = session.project_history.len() + 1)))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                Button::new("previous-projects")
                                    .outline()
                                    .small()
                                    .icon(IconName::ChevronLeft)
                                    .label(t!("project_browser.previous"))
                                    .disabled(self.status.busy || session.project_history.is_empty())
                                    .on_click(cx.listener(|this, _, _, cx| this.execute(Command::PreviousProjects, cx))),
                            )
                            .child(
                                Button::new("next-projects")
                                    .outline()
                                    .small()
                                    .icon(IconName::ChevronRight)
                                    .label(t!("project_browser.next"))
                                    .disabled(self.status.busy || !session.has_more_projects)
                                    .on_click(cx.listener(|this, _, _, cx| this.execute(Command::NextProjects, cx))),
                            ),
                    ),
            )
        })
    }

    /// One project of the list: a click opens it; its own edit and delete as the user may.
    fn project_row(&self, project: &metra_core::proyecto::Project, cx: &mut Context<Self>) -> Stateful<Div> {
        let muted = cx.theme().muted_foreground;
        // A Viewer opens projects only; a project user edits the ones given to it and deletes none.
        let (manage, editable) = self.session.as_ref().map_or((false, false), |session| (session.may_manage_projects(), session.may_edit(&project.name)));
        let location = location(project, " · ");
        let detail = [project.client.as_deref(), (!location.is_empty()).then_some(location.as_str())].into_iter().flatten().collect::<Vec<_>>().join("  —  ");
        let (open, edit, delete) = (project.name.clone(), project.name.clone(), project.name.clone());
        div()
            .id(record_id("project-row", project.name.as_str()))
            .flex()
            .items_center()
            .gap_4()
            .px_5()
            .py_3()
            .border_b_1()
            .border_color(cx.theme().border)
            .when(!self.status.busy, |row| {
                row.cursor_pointer()
                    .map(|row| crate::comun::estilo::row::hoverable(row, false, cx))
                    .on_click(cx.listener(move |this, _, window, cx| this.open_project(open.clone(), false, window, cx)))
            })
            // A folder, its name, and under it whose and where.
            .child(
                div().size_9().flex_none().rounded_lg().bg(cx.theme().accent).text_color(cx.theme().primary).flex().items_center().justify_center().child(Icon::new(IconName::FolderClosed).size_4()),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .flex_1()
                    .min_w_0()
                    .child(div().font_semibold().truncate().child(project.name.clone()))
                    .when(!detail.is_empty(), |text| text.child(div().text_xs().text_color(muted).truncate().child(detail))),
            )
            .children(project.status.as_deref().map(|status| pill(super::project_form::status_label(status), cx)))
            .when(editable, |row| {
                row.child(Button::new(record_id("edit-project", project.name.as_str())).ghost().small().icon(IconName::Pencil).tooltip(t!("project_browser.edit")).disabled(self.status.busy).on_click(
                    cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.open_project(edit.clone(), true, window, cx);
                    }),
                ))
            })
            .when(manage, |row| {
                row.child(
                    Button::new(record_id("delete-project", project.name.as_str())).ghost().small().icon(IconName::Delete).tooltip(t!("project_browser.delete")).disabled(self.status.busy).on_click(
                        cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.confirm_delete_project(delete.clone(), window, cx);
                        }),
                    ),
                )
            })
            .child(Icon::new(IconName::ChevronRight).size_4().flex_none().text_color(muted))
    }

    /// Searches what is typed in the projects' search box (its button and Enter).
    pub(crate) fn search_projects(&mut self, cx: &mut Context<Self>) {
        let query = self.project_query.read(cx).value().to_string();
        self.execute(Command::SearchProjects(query), cx);
    }

    pub(crate) fn project_toolbar(&self, cx: &mut Context<Self>) -> Div {
        let blocked = self.session.as_ref().is_none_or(|session| !session.may_manage_projects());
        div()
            .flex()
            .items_center()
            .gap_2()
            .pt_4()
            .child(search_box(&self.project_query, self.status.busy))
            .child(
                Button::new("refresh-projects")
                    .ghost()
                    .icon(IconName::RefreshCw)
                    .tooltip(t!("project_browser.refresh"))
                    .disabled(self.status.busy)
                    .on_click(cx.listener(|this, _, _, cx| this.execute(Command::Refresh, cx))),
            )
            // Rare maintenance, kept discreet: a quiet icon whose menu holds the one cleanup.
            .child({
                let home = cx.entity().downgrade();
                Button::new("clean-db").ghost().small().icon(IconName::DatabaseZap).tooltip(t!("optimize.clean")).disabled(self.status.busy || blocked).dropdown_menu(move |menu, _, _| {
                    let home = home.clone();
                    menu.item(PopupMenuItem::new(t!("optimize.clean_unused")).on_click(move |_, window, cx| {
                        let _ = home.update(cx, |this, cx| this.ask_clean_db(window, cx));
                    }))
                })
            })
            .child(div().flex_1())
            .child(
                Button::new("new-project")
                    .primary()
                    .label(t!("project_browser.new"))
                    .icon(IconName::Plus)
                    .disabled(self.status.busy || blocked)
                    .on_click(cx.listener(|this, _, window, cx| this.new_project(window, cx))),
            )
    }
}

/// A label over a part of the list («Último usado», «Todos»).
fn section(label: impl Into<SharedString>, cx: &App) -> Div {
    div().px_5().pt_3().pb_1().text_xs().font_semibold().text_color(cx.theme().muted_foreground).border_b_1().border_color(cx.theme().border).child(label.into())
}
