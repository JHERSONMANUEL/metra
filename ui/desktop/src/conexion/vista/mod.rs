//! «Conexión»: where the works are. Its pages share one row of tabs: the connection in use,
//! this PC alone, a server on this PC and a remote server.

mod admin;
mod connections;
pub(crate) mod hosting;
pub(crate) mod users;

use gpui_kit::{
    assets::IconName,
    component::{
        Disableable, Selectable,
        button::{Button, ButtonVariants},
    },
    *,
};
use rust_i18n::t;

use crate::inicio::{Home, Page};

impl Home {
    /// The connection's pages, as its tabs and the trail's menu list them.
    pub(crate) fn connection_tabs_list(&self) -> Vec<(Page, String, IconName)> {
        // The way in, simplest first: this PC alone, a server on this PC, a remote server.
        // Users and the rest of a server's administration live in Ajustes › Servidores.
        let mut tabs = Vec::with_capacity(5);
        tabs.push((Page::Database, t!("header.database_title").to_string(), IconName::Settings));
        tabs.push((Page::Local, t!("launcher.local_title").to_string(), IconName::Laptop));
        tabs.push((Page::Hosting, t!("launcher.hosting_title").to_string(), IconName::Server));
        tabs.push((Page::Remote, t!("launcher.remote_title").to_string(), IconName::Globe));
        tabs
    }

    pub(crate) fn connection_tabs(&self, cx: &mut Context<Self>) -> Div {
        self.connection_tabs_list().into_iter().enumerate().fold(div().flex().flex_wrap().gap_2(), |tabs, (at, (page, label, icon))| {
            tabs.child(
                Button::new(("connection-tab", at))
                    .ghost()
                    .icon(icon)
                    .label(label)
                    .selected(self.page == page)
                    .disabled(self.status.busy)
                    .on_click(cx.listener(move |this, _, _, cx| this.navigate(page, cx))),
            )
        })
    }
}
