//! Usuarios: an Owner manages who may use the database. Database users (a role, every project)
//! and project users (only the projects ticked for them, seen or edited). The rules live in
//! the database (`conexion/server/users.rs`); this page lists and edits them.

use metra_ui::form::{card, field, heading};
use std::collections::BTreeSet;

use gpui_kit::{
    assets::IconName,
    base::StyledExt,
    component::{
        ActiveTheme, Disableable, Selectable, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        input::{Input, InputContentType, InputState},
    },
    prelude::FluentBuilder,
    *,
};
use rust_i18n::t;

use crate::inicio::Home;
use crate::{
    comun::errores::SessionError,
    comun::{estilo::table::record_id, on_tokio},
    conexion::server::role_label,
};
use metra_conexion::conexion::{DatabaseUser, ProjectMember, Role};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Database,
    Member,
}

/// The user being created or changed.
pub(crate) struct UserForm {
    kind: Kind,
    /// Its name before the change; none for a new user.
    editing: Option<String>,
    role: Role,
    sees: BTreeSet<String>,
    edits: BTreeSet<String>,
}

pub(crate) struct Users {
    pub(crate) database: Vec<DatabaseUser>,
    pub(crate) members: Vec<ProjectMember>,
    pub(crate) projects: Vec<String>,
    pub(crate) form: Option<UserForm>,
    name: Entity<InputState>,
    password: Entity<InputState>,
}

impl Users {
    pub(crate) fn new(window: &mut Window, cx: &mut App) -> Self {
        Self {
            database: Vec::new(),
            members: Vec::new(),
            projects: Vec::new(),
            form: None,
            name: cx.new(|cx| InputState::new(window, cx).placeholder("ana.perez")),
            password: cx.new(|cx| InputState::new(window, cx).masked(true)),
        }
    }
}

type Lists = (Vec<DatabaseUser>, Vec<ProjectMember>, Vec<String>);

impl Home {
    /// Reads the users and the projects again (entering the page, after each change).
    pub(crate) fn load_users(&mut self, cx: &mut Context<Self>) {
        self.load_users_with_status(None, cx);
    }

    fn load_users_with_status(&mut self, done: Option<SharedString>, cx: &mut Context<Self>) {
        let Some(session) = self.session.clone() else { return };
        self.begin(t!("users.loading"), cx);
        let runtime = self.runtime.clone();
        cx.spawn(async move |this, cx| {
            let result = on_tokio(&runtime, async move {
                session.renewing(|| async { Ok::<Lists, SessionError>(session.users_overview().await?) }).await
            })
            .await;
            let _ = this.update(cx, |state, cx| {
                state.status.busy = false;
                match result {
                    Ok((database, members, projects)) => {
                        state.users.database = database;
                        state.users.members = members;
                        state.users.projects = projects;
                        match done {
                            Some(message) => state.status.say(message),
                            None => state.status.say(t!("users.hint")),
                        }
                    }
                    Err(error) => {
                        tracing::warn!("users not read: {error}");
                        state.status.say_error(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_user_form(&mut self, kind: Kind, editing: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let role = editing.as_ref().and_then(|name| self.users.database.iter().find(|user| user.name == *name)).map_or(Role::Editor, |user| user.role);
        let member = editing.as_ref().and_then(|name| self.users.members.iter().find(|member| member.name == *name));
        let sees = member.map(|member| member.sees.iter().cloned().collect()).unwrap_or_default();
        let edits = member.map(|member| member.edits.iter().cloned().collect()).unwrap_or_default();
        let name = editing.clone().unwrap_or_default();
        self.users.name.update(cx, |field, cx| field.set_value(name, window, cx));
        self.users.password.update(cx, |field, cx| field.set_value("", window, cx));
        self.users.form = Some(UserForm { kind, editing, role, sees, edits });
        cx.notify();
    }

    fn save_user(&mut self, cx: &mut Context<Self>) {
        let (Some(session), Some(form)) = (self.session.clone(), self.users.form.as_ref()) else { return };
        let name = self.users.name.read(cx).value().trim().to_string();
        let password = self.users.password.read(cx).value().to_string();
        let new = form.editing.is_none();
        let (kind, role) = (form.kind, form.role);
        let sees: Vec<String> = form.sees.iter().cloned().collect();
        let edits: Vec<String> = form.edits.iter().cloned().collect();
        self.begin(t!("home.refreshing"), cx);
        let runtime = self.runtime.clone();
        cx.spawn(async move |this, cx| {
            let result = on_tokio(&runtime, async move {
                session
                    .renewing(|| async {
                        match kind {
                            Kind::Database => session.save_database_user(&name, &password, role, new).await.map_err(SessionError::from),
                            Kind::Member => session.save_project_member(&name, &password, &sees, &edits, new).await.map_err(SessionError::from),
                        }
                    })
                    .await
            })
            .await;
            let _ = this.update(cx, |state, cx| state.after_user_change(result, "users.saved", cx));
        })
        .detach();
    }

    fn confirm_remove_user(&mut self, kind: Kind, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let weak = weak.clone();
            let name = name.clone();
            dialog
                .title(t!("users.remove_title", name = name))
                .description(t!("users.remove_warning").to_string())
                .confirm()
                .ok_text(t!("users.remove"))
                .ok_variant(gpui_kit::component::button::ButtonVariant::Danger)
                .on_ok(move |_, _, cx| {
                    let name = name.clone();
                    let _ = weak.update(cx, |state, cx| state.remove_user(kind, name, cx));
                    true
                })
        });
    }

    fn remove_user(&mut self, kind: Kind, name: String, cx: &mut Context<Self>) {
        let Some(session) = self.session.clone() else { return };
        self.begin(t!("home.refreshing"), cx);
        let runtime = self.runtime.clone();
        cx.spawn(async move |this, cx| {
            let result = on_tokio(&runtime, async move {
                session
                    .renewing(|| async {
                        match kind {
                            Kind::Database => session.remove_database_user(&name).await.map_err(SessionError::from),
                            Kind::Member => session.remove_project_member(&name).await.map_err(SessionError::from),
                        }
                    })
                    .await
            })
            .await;
            let _ = this.update(cx, |state, cx| state.after_user_change(result, "users.removed", cx));
        })
        .detach();
    }

    /// Done: the lists are read again; a refusal is shown and the form stays open.
    fn after_user_change(&mut self, result: Result<(), SessionError>, done: &str, cx: &mut Context<Self>) {
        self.status.busy = false;
        match result {
            Ok(()) => {
                self.users.form = None;
                self.load_users_with_status(Some(t!(done).into()), cx);
            }
            Err(error) => {
                tracing::warn!("user not changed: {error}");
                self.status.say_error(error);
                cx.notify();
            }
        }
    }

    pub(crate) fn users_panel(&self, cx: &mut Context<Self>) -> Div {
        div().flex().flex_col().gap_5().child(self.database_users_card(cx)).child(self.project_users_card(cx))
    }

    fn database_users_card(&self, cx: &mut Context<Self>) -> Div {
        let mut list = div().flex().flex_col().gap_1();
        for user in &self.users.database {
            let name = user.name.clone();
            let edit = name.clone();
            list = list.child(self.user_row(
                &user.name,
                role_label(user.role),
                ("edit-db-user", "remove-db-user"),
                cx.listener(move |this, _, window, cx| this.open_user_form(Kind::Database, Some(edit.clone()), window, cx)),
                cx.listener(move |this, _, window, cx| this.confirm_remove_user(Kind::Database, name.clone(), window, cx)),
                cx,
            ));
        }
        card(cx)
            .child(heading(t!("users.database_title"), t!("users.database_hint"), cx))
            .child(self.new_user_button("new-db-user", Kind::Database, cx))
            .when(self.users.form.as_ref().is_some_and(|form| form.kind == Kind::Database), |card| card.child(self.user_form(cx)))
            .child(self.users_list(self.users.database.is_empty(), list, cx))
    }

    fn project_users_card(&self, cx: &mut Context<Self>) -> Div {
        let mut list = div().flex().flex_col().gap_1();
        for member in &self.users.members {
            let name = member.name.clone();
            let edit = name.clone();
            let access = t!("users.access", sees = member.sees.len(), edits = member.edits.len()).to_string();
            list = list.child(self.user_row(
                &member.name,
                access,
                ("edit-member", "remove-member"),
                cx.listener(move |this, _, window, cx| this.open_user_form(Kind::Member, Some(edit.clone()), window, cx)),
                cx.listener(move |this, _, window, cx| this.confirm_remove_user(Kind::Member, name.clone(), window, cx)),
                cx,
            ));
        }
        card(cx)
            .child(heading(t!("users.members_title"), t!("users.members_hint"), cx))
            .child(div().text_xs().text_color(cx.theme().muted_foreground).child(t!("users.members_warning")))
            .child(self.new_user_button("new-member", Kind::Member, cx))
            .when(self.users.form.as_ref().is_some_and(|form| form.kind == Kind::Member), |card| card.child(self.user_form(cx)))
            .child(self.users_list(self.users.members.is_empty(), list, cx))
    }

    fn new_user_button(&self, id: &'static str, kind: Kind, cx: &mut Context<Self>) -> Div {
        div().child(
            Button::new(id)
                .outline()
                .small()
                .icon(IconName::Plus)
                .label(t!("users.new_user"))
                .disabled(self.status.busy)
                .on_click(cx.listener(move |this, _, window, cx| this.open_user_form(kind, None, window, cx))),
        )
    }

    fn users_list(&self, empty: bool, list: Div, cx: &mut Context<Self>) -> Div {
        if empty {
            return div().text_sm().text_color(cx.theme().muted_foreground).child(t!("users.none"));
        }
        list
    }

    fn user_row(
        &self,
        name: &str,
        detail: String,
        ids: (&'static str, &'static str),
        edit: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        remove: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) -> Div {
        let id = |prefix: &str| SharedString::from(format!("{prefix}-{name}"));
        div()
            .flex()
            .items_center()
            .gap_3()
            .px_3()
            .py_2()
            .rounded_md()
            .border_1()
            .border_color(cx.theme().border)
            .child(div().flex_1().min_w_0().text_sm().font_medium().truncate().child(name.to_owned()))
            .child(div().text_sm().text_color(cx.theme().muted_foreground).child(detail))
            .child(Button::new(id(ids.0)).ghost().small().label(t!("users.edit")).disabled(self.status.busy).on_click(edit))
            .child(Button::new(id(ids.1)).ghost().small().label(t!("users.remove")).disabled(self.status.busy).on_click(remove))
    }

    fn user_form(&self, cx: &mut Context<Self>) -> Div {
        let Some(form) = &self.users.form else { return div() };
        let new = form.editing.is_none();
        let mut block = div().flex().flex_col().gap_3().p_3().rounded_md().bg(cx.theme().muted).child(
            div().flex().gap_4().child(field(t!("users.name"), &self.users.name, self.status.busy || !new, cx)).child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .flex_1()
                    .child(div().text_sm().text_color(cx.theme().muted_foreground).child(if new { t!("users.password").to_string() } else { t!("users.password_keep").to_string() }))
                    .child(Input::new(&self.users.password).content_type(InputContentType::Password).mask_toggle().disabled(self.status.busy)),
            ),
        );
        block = match form.kind {
            Kind::Database => block.child(self.role_picker(form.role, cx)),
            Kind::Member => block.child(self.project_picker(form, cx)),
        };
        block.child(
            div().flex().gap_3().child(Button::new("save-user").primary().small().label(t!("users.save")).disabled(self.status.busy).on_click(cx.listener(|this, _, _, cx| this.save_user(cx)))).child(
                Button::new("cancel-user").ghost().small().label(t!("users.cancel")).disabled(self.status.busy).on_click(cx.listener(|this, _, _, cx| {
                    this.users.form = None;
                    cx.notify();
                })),
            ),
        )
    }

    fn role_picker(&self, current: Role, cx: &mut Context<Self>) -> Div {
        let mut roles = div().flex().gap_2();
        for role in Role::ALL {
            roles = roles.child(Button::new(SharedString::from(format!("role-{role:?}"))).outline().small().label(role_label(role)).selected(current == role).disabled(self.status.busy).on_click(
                cx.listener(move |this, _, _, cx| {
                    if let Some(form) = &mut this.users.form {
                        form.role = role;
                    }
                    cx.notify();
                }),
            ));
        }
        roles
    }

    /// One row per project: «Ve» and «Edita»; editing implies seeing.
    fn project_picker(&self, form: &UserForm, cx: &mut Context<Self>) -> Div {
        if self.users.projects.is_empty() {
            return div().text_sm().text_color(cx.theme().muted_foreground).child(t!("users.no_projects"));
        }
        let header =
            div().flex().gap_3().text_xs().text_color(cx.theme().muted_foreground).child(div().flex_1()).child(div().w_16().child(t!("users.sees"))).child(div().w_16().child(t!("users.edits")));
        let mut rows = div().flex().flex_col().gap_1().child(header);
        for project in &self.users.projects {
            let edits = form.edits.contains(project);
            let sees = edits || form.sees.contains(project);
            let (see, edit) = (project.clone(), project.clone());
            rows = rows.child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(div().flex_1().min_w_0().text_sm().truncate().child(project.clone()))
                    .child(div().w_16().child(Checkbox::new(record_id("sees", project.as_str())).checked(sees).disabled(self.status.busy || edits).on_click(cx.listener(
                        move |this, checked: &bool, _, cx| {
                            if let Some(form) = &mut this.users.form {
                                match checked {
                                    true => form.sees.insert(see.clone()),
                                    false => form.sees.remove(&see),
                                };
                            }
                            cx.notify();
                        },
                    ))))
                    .child(div().w_16().child(Checkbox::new(record_id("edits", project.as_str())).checked(edits).disabled(self.status.busy).on_click(cx.listener(
                        move |this, checked: &bool, _, cx| {
                            if let Some(form) = &mut this.users.form {
                                match checked {
                                    true => {
                                        form.edits.insert(edit.clone());
                                        form.sees.insert(edit.clone());
                                    }
                                    false => {
                                        form.edits.remove(&edit);
                                    }
                                };
                            }
                            cx.notify();
                        },
                    )))),
            );
        }
        rows
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use gpui_kit::TestAppContext;
    use metra_conexion::proyecto::Project;

    use super::{Kind, Role};
    use crate::conexion::server::ServerSession;
    use crate::inicio::{
        Page,
        tests::{open, settle},
    };

    /// The page lists, creates, changes and removes both kinds of users. A local space stands
    /// in for a server: it accepts the same definitions.
    #[gpui_kit::test]
    fn an_owner_manages_users_from_the_page(cx: &mut TestAppContext) {
        let runtime = Arc::new(tokio::runtime::Runtime::new().unwrap());
        let mut session = runtime.block_on(async {
            let mut session = ServerSession::local(crate::comun::test_path("users_page.server"), true).await.unwrap();
            session.create_namespace("obra".into()).await.unwrap();
            session.create_database("a".into()).await.unwrap();
            for name in ["Casa", "Colegio"] {
                session.save_project(None, Project::new(name).unwrap()).await.unwrap();
            }
            session
        });
        session.can_manage_users = true;
        let view = open(cx, runtime);
        view.update(cx, |home, _, cx| {
            home.session = Some(session);
            home.navigate(Page::Users, cx);
        });
        settle(cx, view, |home| !home.status.busy);
        let projects = view.home(cx).read_with(cx, |home, _| home.users.projects.clone());
        assert_eq!(projects, ["Casa", "Colegio"]);
        view.draw(cx);

        // A database user, then its role changed.
        let fill = |name: &'static str, password: &'static str| {
            move |home: &mut crate::inicio::Home, window: &mut gpui_kit::Window, cx: &mut gpui_kit::Context<crate::inicio::Home>| {
                home.users.name.update(cx, |field, cx| field.set_value(name, window, cx));
                home.users.password.update(cx, |field, cx| field.set_value(password, window, cx));
            }
        };
        view.update(cx, |home, window, cx| home.open_user_form(Kind::Database, None, window, cx));
        view.update(cx, fill("ana", "ana-pass-123"));
        view.draw(cx);
        view.update(cx, |home, _, cx| home.save_user(cx));
        settle(cx, view, |home| !home.status.busy && home.users.form.is_none());
        settle(cx, view, |home| !home.status.busy);
        let users = view.home(cx).read_with(cx, |home, _| home.users.database.iter().map(|u| (u.name.clone(), u.role)).collect::<Vec<_>>());
        assert_eq!(users, [("ana".to_string(), Role::Editor)]);
        view.update(cx, |home, window, cx| {
            home.open_user_form(Kind::Database, Some("ana".into()), window, cx);
            if let Some(form) = &mut home.users.form {
                form.role = Role::Viewer;
            }
            home.save_user(cx);
        });
        settle(cx, view, |home| !home.status.busy && home.users.form.is_none());
        settle(cx, view, |home| !home.status.busy);
        assert_eq!(view.home(cx).read_with(cx, |home, _| home.users.database[0].role), Role::Viewer);

        // A project user who edits Casa (and so sees it).
        view.update(cx, |home, window, cx| home.open_user_form(Kind::Member, None, window, cx));
        view.update(cx, fill("luis", "luis-pass-123"));
        view.update(cx, |home, _, cx| {
            if let Some(form) = &mut home.users.form {
                form.edits.insert("Casa".into());
            }
            cx.notify();
        });
        view.draw(cx);
        view.update(cx, |home, _, cx| home.save_user(cx));
        settle(cx, view, |home| !home.status.busy && home.users.form.is_none());
        settle(cx, view, |home| !home.status.busy);
        let members = view.home(cx).read_with(cx, |home, _| home.users.members.clone());
        assert_eq!(members.len(), 1);
        assert_eq!((members[0].sees.clone(), members[0].edits.clone()), (vec!["Casa".to_string()], vec!["Casa".to_string()]));
        view.draw(cx);

        // A refusal stays on screen with the form open.
        view.update(cx, |home, window, cx| home.open_user_form(Kind::Member, None, window, cx));
        view.update(cx, fill("luis", "corta"));
        view.update(cx, |home, _, cx| home.save_user(cx));
        settle(cx, view, |home| !home.status.busy);
        let (error, open_form) = view.home(cx).read_with(cx, |home, _| (home.status.message.to_string(), home.users.form.is_some()));
        assert!(open_form && error == rust_i18n::t!("users.short_password"), "{error}");

        // Removed (what the dialog's OK does).
        view.update(cx, |home, _, cx| home.remove_user(Kind::Member, "luis".into(), cx));
        settle(cx, view, |home| !home.status.busy && home.users.members.is_empty());
        view.update(cx, |home, _, cx| home.remove_user(Kind::Database, "ana".into(), cx));
        settle(cx, view, |home| !home.status.busy && home.users.database.is_empty());
        view.draw(cx);
    }
}
