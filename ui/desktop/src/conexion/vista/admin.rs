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
        div().flex().flex_col().gap_5().child(self.connected_admin_card(cx)).child(self.own_servers_card(cx)).when(self.remembered, |page| page.child(self.saved_sign_in_card(cx)))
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

    /// The servers this PC runs: how many are on, each one to stop, and the full list.
    fn own_servers_card(&self, cx: &mut Context<Self>) -> Div {
        let running = self.servers.iter().filter(|entry| entry.is_running()).count();
        card(cx).gap_4().child(heading(t!("admin.own_title"), t!("hosting.count", saved = self.servers.len(), running = running).to_string(), cx)).children(self.running_hosts(cx)).child(
            div().flex().child(
                Button::new("admin-hosting")
                    .outline()
                    .icon(IconName::Server)
                    .label(t!("admin.open_servers"))
                    .disabled(self.status.busy)
                    .on_click(cx.listener(|this, _, _, cx| this.navigate(Page::Hosting, cx))),
            ),
        )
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
