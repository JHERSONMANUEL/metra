//! Ajustes › Servidores: running a server, kept out of the way in. Who may use the server
//! connected (its users, for an Owner), the servers of this PC, and the saved sign-in.

use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Disableable,
        button::{Button, ButtonVariants},
    },
    prelude::FluentBuilder,
    *,
};
use metra_ui::form::{card, heading};
use rust_i18n::t;

use crate::inicio::{Home, Page};

impl Home {
    pub(crate) fn servers_settings(&self, cx: &mut Context<Self>) -> Div {
        let replica = self.session.as_ref().filter(|s| s.is_remote()).map(|s| self.local_replica_card(s, cx));
        div()
            .flex()
            .flex_col()
            .gap_5()
            .child(self.connected_admin_card(cx))
            .children(replica)
            .when(self.remembered, |page| page.child(self.saved_sign_in_card(cx)))
    }

    /// Shows where Turso Cloud's offline-first local replica lives on disk, its size, and a button to open it.
    fn local_replica_card(&self, session: &crate::conexion::server::ServerSession, cx: &mut Context<Self>) -> Div {
        let root = session.replica_root().to_path_buf();
        let root_text = root.display().to_string();
        let db_info = session.database.as_deref().map(|db| {
            let size = session.database_size(db).map(crate::proyecto::side::format_bytes).unwrap_or_else(|| "—".into());
            format!("Base activa: {db} ({size} en disco)")
        });
        let muted = cx.theme().muted_foreground;
        let open_dir = root;
        card(cx)
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(heading("Réplica local (Turso)", "Copia SQLite offline-first sincronizada en esta PC.", cx))
                    .child(
                        Button::new("open-replica-folder")
                            .outline()
                            .icon(IconName::FolderOpen)
                            .label("Abrir carpeta")
                            .on_click(move |_, _, _| {
                                #[cfg(windows)]
                                {
                                    let _ = std::process::Command::new("explorer").arg(&open_dir).spawn();
                                }
                            }),
                    ),
            )
            .child(div().text_xs().text_color(muted).child(format!("Ubicación: {root_text}")))
            .children(db_info.map(|info| div().text_xs().text_color(muted).child(info)))
    }

    /// The server in use: its users when the user is its Owner, else why not.
    fn connected_admin_card(&self, cx: &mut Context<Self>) -> Div {
        let muted = cx.theme().muted_foreground;
        let (text, action): (String, Option<Button>) = match &self.session {
            None => (
                t!("admin.not_connected").to_string(),
                Some(Button::new("admin-connect").outline().label(t!("admin.connect")).on_click(cx.listener(|this, _, _, cx| this.navigate(this.connection_page(), cx)))),
            ),
            Some(session) if session.profile.mode.as_deref() != Some("remote") => (t!("admin.local_no_users").to_string(), None),
            Some(session) if session.can_manage_users => match &session.database {
                Some(database) => (
                    t!("admin.users_hint", database = database).to_string(),
                    Some(Button::new("admin-users").primary().icon(IconName::Users).label(t!("admin.manage_users")).on_click(cx.listener(|this, _, _, cx| this.navigate(Page::Users, cx)))),
                ),
                None => (
                    t!("admin.pick_database").to_string(),
                    Some(Button::new("admin-pick").outline().label(t!("admin.pick")).on_click(cx.listener(|this, _, _, cx| this.show_side(crate::inicio::Side::Namespaces, cx)))),
                ),
            },
            Some(_) => (t!("admin.not_owner").to_string(), None),
        };
        let place = self.session.as_ref().map(|session| session.location().to_string()).unwrap_or_else(|| t!("admin.nowhere").to_string());
        card(cx)
            .gap_4()
            .child(heading(t!("admin.connected_title"), place, cx))
            .child(div().text_sm().text_color(muted).child(text))
            .children(action.map(|button| div().flex().child(button.disabled(self.status.busy))))
    }

    /// The remote sign-in kept on this PC, and the way to forget it.
    fn saved_sign_in_card(&self, cx: &mut Context<Self>) -> Div {
        card(cx).gap_4().child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .child(heading(t!("settings.remembered_login"), t!("connections.remember_hint"), cx))
                .child(Button::new("forget-login").outline().label(t!("settings.forget_login")).disabled(self.status.busy).on_click(cx.listener(|this, _, _, cx| this.forget_login(cx)))),
        )
    }
}
