//! «Proyectos»: the page Metra opens on. Not connected, how to connect; connected, the projects
//! of the database: one click opens one, and each row has its own edit and delete.

use super::plugin::BackupScope;
use super::projects::location;
use super::side::{BulkSelectionBar, HomeWindowAction, ListKind, NamePrompt, ask_name_dialog, bulk_selection_bar, row_select_gutter};
use crate::comun::estilo::table::record_id;
use crate::inicio::{Command, Home};
use gpui_kit::{
    assets::IconName,
    base::StyledExt,
    component::{
        ActiveTheme, Disableable, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        menu::{DropdownMenu, PopupMenuItem},
    },
    prelude::FluentBuilder,
    *,
};
use metra_conexion::proyecto::PROJECT_PAGE_SIZE;
use metra_ui::form::{Tone, card, empty_state, pager_button, pill, pill_toned, search_box};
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
            return card(cx).py_8().items_center().child(
                empty_state(IconName::Layers, t!("project_browser.choose_workspace"), t!("project_browser.workspace_hint"), cx).child(
                    Button::new("choose-workspace")
                        .primary()
                        .icon(IconName::Layers)
                        .label(t!("project_browser.select_workspace"))
                        .disabled(self.status.busy)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.side = crate::inicio::Side::Namespaces;
                            cx.notify();
                        })),
                ),
            );
        }
        if session.metra_tables == Some(false) {
            return card(cx).py_8().items_center().child(
                empty_state(IconName::Database, t!("project_browser.prepare_title"), t!("project_browser.prepare_hint"), cx).when(session.can_initialize, |state| {
                    state.child(
                        Button::new("prepare-schema")
                            .primary()
                            .icon(IconName::Database)
                            .label(t!("project_browser.prepare"))
                            .disabled(self.status.busy)
                            .on_click(cx.listener(|this, _, _, cx| this.execute(Command::Initialize, cx))),
                    )
                }),
            );
        }
        let muted = cx.theme().muted_foreground;
        let manage = session.may_manage_projects();
        let page_offset = session.project_history.len() * PROJECT_PAGE_SIZE;
        let mut panel = card(cx).p_0().gap_0().overflow_hidden();
        if session.projects.is_empty() {
            let searching = !session.project_search.is_empty();
            let (title, hint) = if searching {
                (t!("project_browser.not_found"), t!("project_browser.search_hint"))
            } else {
                (t!("project_browser.empty_title"), t!("project_browser.empty_hint"))
            };
            panel = panel.child(empty_state(IconName::FolderOpen, title, hint, cx).py_12());
        } else if manage {
            let page_names: std::sync::Arc<[String]> = session.projects.iter().map(|p| p.name.clone()).collect();
            let all_page_selected = !page_names.is_empty() && page_names.iter().all(|n| self.selected_projects.contains(n));
            let selected_count = self.selected_projects.len();
            let single_selected = (selected_count == 1).then(|| self.selected_projects.iter().next().cloned()).flatten();
            let editable = single_selected.as_deref().is_some_and(|name| session.may_edit(name));
            let on_edit: Option<HomeWindowAction> = single_selected.as_ref().filter(|_| editable).map(|name| {
                let name = name.clone();
                std::sync::Arc::new(move |this: &mut Home, window: &mut Window, cx: &mut Context<Home>| {
                    this.open_project(name.clone(), true, window, cx);
                }) as HomeWindowAction
            });
            let on_rename: Option<HomeWindowAction> = single_selected.as_ref().filter(|_| editable).map(|name| {
                let name = name.clone();
                std::sync::Arc::new(move |this: &mut Home, window: &mut Window, cx: &mut Context<Home>| {
                    this.ask_rename_project(name.clone(), window, cx);
                }) as HomeWindowAction
            });
            let on_duplicate: Option<HomeWindowAction> = single_selected.as_ref().map(|name| {
                let name = name.clone();
                std::sync::Arc::new(move |this: &mut Home, window: &mut Window, cx: &mut Context<Home>| {
                    this.ask_duplicate_project(name.clone(), window, cx);
                }) as HomeWindowAction
            });
            let page_for_toggle = std::sync::Arc::clone(&page_names);
            let page_for_all = std::sync::Arc::clone(&page_names);
            let page_for_invert = page_names;
            panel = panel.child(bulk_selection_bar(
                BulkSelectionBar {
                    id_prefix: "project",
                    top_border: false,
                    all_selected: all_page_selected,
                    selected_count,
                    disabled: self.status.busy,
                    on_toggle_all: std::sync::Arc::new(move |this, cx| {
                        this.select_projects_on_page(&page_for_toggle, !all_page_selected, cx);
                    }),
                    on_select_all: std::sync::Arc::new(move |this, cx| {
                        this.select_projects_on_page(&page_for_all, true, cx);
                    }),
                    on_invert: std::sync::Arc::new(move |this, cx| {
                        this.invert_projects_on_page(&page_for_invert, cx);
                    }),
                    on_clear: std::sync::Arc::new(|this, cx| {
                        this.selected_projects.clear();
                        cx.notify();
                    }),
                    on_edit,
                    on_rename,
                    on_duplicate,
                    on_export: self.plugin_progress.is_none().then(|| {
                        std::sync::Arc::new(|this: &mut Home, window: &mut Window, cx: &mut Context<Home>| {
                            this.open_export(BackupScope::Projects, window, cx);
                        }) as HomeWindowAction
                    }),
                    on_delete_selected: std::sync::Arc::new(|this, window, cx| {
                        this.confirm_delete_many_projects(window, cx);
                    }),
                },
                cx,
            ));
        }
        // MRU ordering in O(N) using a hash map (zero O(N*M) scan per frame).
        let place = self.database_place();
        let mut by_name: rustc_hash::FxHashMap<&str, &metra_conexion::proyecto::Project> =
            rustc_hash::FxHashMap::with_capacity_and_hasher(session.projects.len(), Default::default());
        for project in session.projects.iter() {
            by_name.insert(project.name.as_str(), project);
        }
        let mut recent: Vec<&metra_conexion::proyecto::Project> = Vec::new();
        let mut seen_recent: rustc_hash::FxHashSet<&str> = rustc_hash::FxHashSet::default();
        if let Some(place) = place.as_deref() {
            for entry in &self.recent_projects {
                if entry.place == place
                    && let Some(&project) = by_name.get(entry.name.as_str())
                    && seen_recent.insert(project.name.as_str())
                {
                    recent.push(project);
                }
            }
        }
        let rest: Vec<&metra_conexion::proyecto::Project> = session
            .projects
            .iter()
            .filter(|project| !seen_recent.contains(project.name.as_str()))
            .collect();
        let order: std::rc::Rc<[String]> = recent.iter().chain(rest.iter()).map(|p| p.name.clone()).collect::<Vec<_>>().into();
        let mut row_num = page_offset;
        panel = panel.on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.end_row_drag()));
        if !recent.is_empty() {
            panel = panel.child(section(t!("project_browser.last_used"), cx));
            for project in &recent {
                row_num += 1;
                panel = panel.child(self.project_row(project, row_num, &order, cx));
            }
            if !rest.is_empty() {
                panel = panel.child(section(t!("project_browser.all_projects"), cx));
            }
        }
        for project in rest {
            row_num += 1;
            panel = panel.child(self.project_row(project, row_num, &order, cx));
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
                                pager_button("previous-projects", false, self.status.busy || session.project_history.is_empty())
                                    .small()
                                    .label(t!("project_browser.previous"))
                                    .on_click(cx.listener(|this, _, _, cx| this.execute(Command::PreviousProjects, cx))),
                            )
                            .child(
                                pager_button("next-projects", true, self.status.busy || !session.has_more_projects)
                                    .small()
                                    .label(t!("project_browser.next"))
                                    .on_click(cx.listener(|this, _, _, cx| this.execute(Command::NextProjects, cx))),
                            ),
                    ),
            )
        })
    }

    /// One numbered project row: left-flush numbering gutter for selection/drag, body click opens directly.
    fn project_row(&self, project: &metra_conexion::proyecto::Project, row_num: usize, order: &std::rc::Rc<[String]>, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = cx.theme();
        let (muted, border, primary) = (theme.muted_foreground, theme.border, theme.primary);
        let manage = self.session.as_ref().is_some_and(|session| session.may_manage_projects());
        let checked = manage && self.selected_projects.contains(&project.name);
        let location = location(project, " · ");
        let detail = match (project.client.as_deref().filter(|s| !s.is_empty()), !location.is_empty()) {
            (Some(client), true) => format!("{client}  —  {location}"),
            (Some(client), false) => client.to_owned(),
            (None, true) => location,
            (None, false) => String::new(),
        };
        let official = project
            .project_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != project.name.trim())
            .map(str::to_owned);
        let name: SharedString = project.name.clone().into();
        let open_body = name.clone();
        let down_name = project.name.clone();
        let move_name = project.name.clone();
        let row_order = order.clone();
        let gutter = div()
            .id(record_id("project-select", project.name.as_str()))
            .flex_none()
            .flex()
            .items_stretch()
            .when(!self.status.busy && manage, |g| {
                g.cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.begin_row_drag(ListKind::Projects, &down_name, row_order.clone(), event.modifiers.shift, cx);
                        }),
                    )
                    .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                        this.move_row_drag(ListKind::Projects, &move_name, event.pressed_button == Some(MouseButton::Left), cx);
                    }))
                    .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.end_row_drag()))
            })
            .child(row_select_gutter(row_num, manage, checked, self.status.busy, cx));
        div()
            .id(record_id("project-row", project.name.as_str()))
            .flex()
            .items_stretch()
            .border_b_1()
            .border_color(border)
            .when(checked, |row| row.bg(primary.opacity(0.06)))
            .when(!self.status.busy, |row| crate::comun::estilo::row::hoverable(row, false, cx))
            .child(gutter)
            .child(
                div()
                    .id(record_id("project-body", project.name.as_str()))
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_3()
                    .py_3()
                    .when(!self.status.busy, |body| {
                        body.cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_project(open_body.to_string(), false, window, cx);
                            }))
                    })
                    .child(
                        div()
                            .size_8()
                            .flex_none()
                            .rounded_md()
                            .bg(theme.muted)
                            .text_color(muted)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(gpui_kit::component::Icon::new(IconName::FolderClosed).small()),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .flex_1()
                            .min_w_0()
                            .child(div().font_semibold().truncate().child(name))
                            .when_some(official, |text, full| text.child(div().text_xs().text_color(cx.theme().foreground.opacity(0.75)).truncate().child(full)))
                            .when(!detail.is_empty(), |text| text.child(div().text_xs().text_color(muted).truncate().child(detail))),
                    )
                    // The mirror of the budget's total: read from the table, never worked out here.
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .flex_col()
                            .items_end()
                            .gap_0p5()
                            .child(div().text_xs().text_color(muted).child(t!("project_browser.total")))
                            .child(div().text_sm().font_medium().when(project.budget_total.is_none(), |amount| amount.text_color(muted)).child(match project.budget_total {
                                Some(total) => format!("S/ {}", metra_calc::numero::money(total, metra_calc::numero::MONEY)),
                                None => "—".to_owned(),
                            })),
                    )
                    .children(project.status.as_deref().map(|status| pill(super::project_form::status_label(status), cx))),
            )
    }

    fn select_projects_on_page(&mut self, page_names: &[String], check: bool, cx: &mut Context<Self>) {
        if check {
            for name in page_names {
                self.selected_projects.insert(name.clone());
            }
        } else {
            for name in page_names {
                self.selected_projects.remove(name);
            }
        }
        cx.notify();
    }

    fn invert_projects_on_page(&mut self, page_names: &[String], cx: &mut Context<Self>) {
        for name in page_names {
            if !self.selected_projects.remove(name) {
                self.selected_projects.insert(name.clone());
            }
        }
        cx.notify();
    }

    fn ask_rename_project(&mut self, old_name: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.status.busy {
            return;
        }
        ask_name_dialog(
            NamePrompt {
                title: t!("project_browser.rename_title", name = old_name).to_string(),
                hint: t!("project_browser.rename_hint").to_string(),
                initial: old_name.clone(),
                placeholder: t!("project_browser.rename_placeholder").to_string(),
                ok_label: t!("common.save").to_string(),
            },
            window,
            cx,
            move |this, new_name, cx| {
                this.execute(Command::RenameProject(old_name.clone(), new_name), cx);
            },
        );
    }

    fn confirm_delete_many_projects(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.status.busy || self.selected_projects.is_empty() {
            return;
        }
        let targets: Vec<String> = self.selected_projects.iter().cloned().collect();
        if targets.len() == 1 {
            self.confirm_delete_project(targets[0].clone(), window, cx);
            return;
        }
        let title = t!("side.delete_selected_title", count = targets.len()).to_string();
        let warning = t!("project_browser.delete_selected_warning", count = targets.len()).to_string();
        let home = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let home = home.clone();
            let targets = targets.clone();
            dialog
                .title(title.clone())
                .description(warning.clone())
                .confirm()
                .ok_text(t!("project_browser.delete"))
                .ok_variant(gpui_kit::component::button::ButtonVariant::Danger)
                .on_ok(move |_, _, cx| {
                    let _ = home.update(cx, |this, cx| this.execute(Command::DeleteProjects(targets.clone()), cx));
                    true
                })
        });
    }

    /// Searches what is typed in the projects' search box (its button and Enter).
    pub(crate) fn search_projects(&mut self, cx: &mut Context<Self>) {
        let query = self.project_query.read(cx).value().to_string();
        self.execute(Command::SearchProjects(query), cx);
    }

    pub(crate) fn project_toolbar(&self, cx: &mut Context<Self>) -> Div {
        let blocked = self.session.as_ref().is_none_or(|session| !session.may_manage_projects());
        let counter = self.session.as_ref().filter(|session| session.has_metra_tables()).map(|session| {
            let total = session.total_projects;
            let word = if total == 1 { "proyecto" } else { "proyectos" };
            if session.project_search.trim().is_empty() {
                format!("Total: {total} {word}")
            } else {
                format!("Encontrados: {total} {word}")
            }
        });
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
                    .on_click(cx.listener(|this, _, _, cx| this.search_projects(cx))),
            )
            // Rare maintenance, kept discreet: a quiet icon whose menu holds the one cleanup.
            .child({
                let home = cx.entity().downgrade();
                Button::new("clean-db").ghost().icon(IconName::BrushCleaning).tooltip(t!("optimize.clean")).disabled(self.status.busy || blocked).dropdown_menu(move |menu, _, _| {
                    let home = home.clone();
                    menu.item(PopupMenuItem::new(t!("optimize.clean_unused")).on_click(move |_, window, cx| {
                        let _ = home.update(cx, |this, cx| this.ask_clean_db(window, cx));
                    }))
                })
            })
            .children(counter.map(|label| pill_toned(label, Tone::Muted, cx)))
            .child(div().flex_1())
            .child(
                Button::new("import-projects-btn")
                    .outline()
                    .icon(metra_ui::estilo::icons::IMPORT)
                    .label(t!("side.import"))
                    .disabled(blocked || self.is_plugin_busy())
                    .on_click(cx.listener(|this, _, window, cx| this.open_import(BackupScope::Projects, window, cx))),
            )
            .child(
                Button::new("export-projects-btn")
                    .outline()
                    .icon(metra_ui::estilo::icons::EXPORT)
                    .label(t!("side.export"))
                    .disabled(
                        self.is_plugin_busy()
                            || self.session.as_ref().is_none_or(|s| !s.has_metra_tables() || s.total_projects == 0),
                    )
                    .on_click(cx.listener(|this, _, window, cx| this.open_export(BackupScope::Projects, window, cx))),
            )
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
