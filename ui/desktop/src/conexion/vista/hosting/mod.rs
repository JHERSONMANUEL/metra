mod actions;
mod form;
mod form_actions;

use crate::inicio::Home;
use crate::{comun::config::Config, conexion::hosting::registry::ServerEntry};
use gpui_kit::{
    assets::IconName,
    base::StyledExt,
    component::{
        ActiveTheme, Disableable, Sizable,
        button::{Button, ButtonVariants},
        input::InputState,
    },
    prelude::FluentBuilder,
    *,
};
use metra_ui::form::{card, heading};
use rust_i18n::t;

pub(crate) struct HostFields {
    name: Entity<InputState>,
    port: Entity<InputState>,
    username: Entity<InputState>,
    password: Entity<InputState>,
}

impl HostFields {
    pub(crate) fn new(profile: &Config, window: &mut Window, cx: &mut Context<Home>) -> Self {
        Self {
            name: cx.new(|cx| InputState::new(window, cx).placeholder(t!("hosting.name_placeholder"))),
            port: cx.new(|cx| InputState::new(window, cx).default_value(profile.url.as_deref().and_then(|url| url.rsplit(':').next()).unwrap_or("8000"))),
            username: cx.new(|cx| InputState::new(window, cx).default_value(profile.username.clone().unwrap_or_else(|| "metra_admin".into()))),
            password: cx.new(|cx| InputState::new(window, cx).masked(true).placeholder(t!("hosting.secret_placeholder"))),
        }
    }
}

impl Home {
    pub(crate) fn active_host_id(&self) -> Option<String> {
        let session = self.session.as_ref()?;
        self.servers.iter().find(|entry| entry.host.as_ref().is_some_and(|host| host.owns_session(session))).map(|entry| entry.profile.id.clone())
    }

    pub(crate) fn hosting_panel(&self, cx: &mut Context<Self>) -> Div {
        let mut panel = div().flex().flex_col().gap_5().child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .child(div().text_sm().text_color(cx.theme().muted_foreground).child(t!(
                    "hosting.count",
                    saved = self.servers.len(),
                    running = self.servers.iter().filter(|entry| entry.is_running()).count()
                )))
                // Two ways in (a new server or a folder one already used) and, on demand only, a
                // look at which ones run: nothing polls the processes or the ports by itself.
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            Button::new("refresh-hosts")
                                .ghost()
                                .icon(IconName::RefreshCw)
                                .label(t!("hosting.refresh"))
                                .tooltip(t!("hosting.refresh_hint"))
                                .disabled(self.status.busy)
                                .on_click(cx.listener(|this, _, _, cx| this.refresh_hosts(cx))),
                        )
                        .child(
                            Button::new("open-host")
                                .outline()
                                .icon(IconName::FolderOpen)
                                .label(t!("hosting.open_existing"))
                                .disabled(self.status.busy || !self.servers_ready)
                                .on_click(cx.listener(|this, _, window, cx| this.new_host(false, window, cx))),
                        )
                        .child(
                            Button::new("add-host")
                                .primary()
                                .icon(IconName::Plus)
                                .label(t!("hosting.create"))
                                .disabled(self.status.busy || !self.servers_ready)
                                .on_click(cx.listener(|this, _, window, cx| this.new_host(true, window, cx))),
                        ),
                ),
        );
        if !self.servers_ready {
            // Still being read at start, or it could not be read.
            return panel.child(card(cx).child(if self.status.error { t!("hosting.list_unreadable") } else { t!("hosting.loading") }));
        }
        if self.host_form {
            panel = panel.child(self.host_form_panel(cx));
        }
        if self.servers.is_empty() && !self.host_form {
            panel = panel.child(card(cx).child(heading(t!("hosting.first_title"), t!("hosting.first_hint"), cx)));
        }
        // Which one the app is on, worked out once for the whole list.
        let connected = self.active_host_id();
        for entry in &self.servers {
            panel = panel.child(self.host_card(entry, connected.as_deref() == Some(entry.profile.id.as_str()), cx));
        }
        panel.child(div().text_xs().text_color(cx.theme().muted_foreground).child(t!("hosting.list_note")))
    }

    /// Inicio: each own server still running, with the way to see it and to stop it, so a
    /// server left on is never only a word on screen.
    pub(crate) fn running_hosts(&self, cx: &mut Context<Self>) -> Option<Div> {
        if !self.servers.iter().any(ServerEntry::is_running) {
            return None;
        }
        Some(self.servers.iter().filter(|entry| entry.is_running()).enumerate().fold(div().flex().flex_col().gap_2(), |list, (at, entry)| {
            let id = entry.profile.id.clone();
            list.child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_4()
                    .py_2()
                    .rounded_lg()
                    .bg(cx.theme().muted)
                    .child(div().size_2().rounded_full().bg(cx.theme().success).flex_none())
                    .child(div().flex_1().min_w_0().truncate().text_sm().child(t!("hosting.running_named", name = entry.profile.name.clone(), port = entry.profile.port).to_string()))
                    .child(
                        Button::new(("welcome-see-host", at))
                            .ghost()
                            .small()
                            .label(t!("hosting.see"))
                            .disabled(self.status.busy)
                            .on_click(cx.listener(|this, _, _, cx| this.navigate(crate::inicio::Page::Hosting, cx))),
                    )
                    .child(
                        Button::new(("welcome-stop-host", at))
                            .outline()
                            .small()
                            .label(t!("hosting.stop"))
                            .disabled(self.status.busy)
                            .on_click(cx.listener(move |this, _, _, cx| this.stop_host(&id, cx))),
                    ),
            )
        }))
    }

    fn host_card(&self, entry: &ServerEntry, connected: bool, cx: &mut Context<Self>) -> Div {
        let profile = &entry.profile;
        let running = entry.is_running();
        let has_key = entry.has_key();
        let id = &profile.id;
        let id_key = id.parse::<u64>().unwrap_or_else(|_| id.bytes().fold(0xcbf29ce484222325, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)));
        // Running: connect (only with its key), stop, copy the key. Stopped: start, configure,
        // remove. «Detener» is there whenever it runs, with or without a saved key. Each
        // button takes its own copy of the id, only the buttons shown.
        let mut actions = div().flex().flex_wrap().gap_2();
        if running {
            if connected {
                actions = actions
                    .child(Button::new(("disconnect-host", id_key)).outline().label(t!("hosting.disconnect")).disabled(self.status.busy).on_click(cx.listener(|this, _, _, cx| this.disconnect(cx))));
            } else if has_key {
                let id = id.clone();
                actions = actions.child(
                    Button::new(("connect-host", id_key)).primary().label(t!("hosting.connect")).disabled(self.status.busy).on_click(cx.listener(move |this, _, _, cx| this.connect_host(&id, cx))),
                );
            }
            let stop = id.clone();
            actions =
                actions.child(Button::new(("stop-host", id_key)).outline().label(t!("hosting.stop")).disabled(self.status.busy).on_click(cx.listener(move |this, _, _, cx| this.stop_host(&stop, cx))));
            if has_key {
                let id = id.clone();
                actions = actions.child(
                    Button::new(("copy-host", id_key)).ghost().label(t!("hosting.copy_key")).disabled(self.status.busy).on_click(cx.listener(move |this, _, _, cx| this.copy_host_key(&id, cx))),
                );
            }
        } else {
            let (start, edit, forget) = (id.clone(), id.clone(), id.clone());
            actions = actions
                .child(
                    Button::new(("start-host", id_key))
                        .primary()
                        .label(t!("hosting.start"))
                        .disabled(self.status.busy)
                        .on_click(cx.listener(move |this, _, window, cx| this.start_saved_host(start.clone(), window, cx))),
                )
                .child(
                    Button::new(("edit-host", id_key))
                        .ghost()
                        .label(t!("hosting.configure"))
                        .disabled(self.status.busy)
                        .on_click(cx.listener(move |this, _, window, cx| this.edit_host(edit.clone(), window, cx))),
                )
                .child(Button::new(("forget-host", id_key)).ghost().label(t!("hosting.remove")).disabled(self.status.busy).on_click(cx.listener(move |this, _, _, cx| this.forget_host(&forget, cx))));
        }
        card(cx)
            .child(div().flex().items_center().justify_between().gap_4().child(div().text_xl().font_semibold().child(profile.name.clone())).child(
                div().text_sm().text_color(if running { cx.theme().success } else { cx.theme().muted_foreground }).child(if connected {
                    t!("hosting.state_connected")
                } else if running {
                    t!("hosting.state_running")
                } else {
                    t!("hosting.state_stopped")
                }),
            ))
            .child(
                div().text_sm().child(
                    t!(
                        "hosting.summary",
                        port = profile.port,
                        network = if profile.network { t!("hosting.lan") } else { t!("hosting.this_laptop") },
                        lifetime = if profile.keep_running { t!("hosting.keeps_running") } else { t!("hosting.stops_on_exit") }
                    )
                    .to_string(),
                ),
            )
            .child(div().text_xs().text_color(cx.theme().muted_foreground).child(t!("hosting.folder", path = profile.path.display().to_string()).to_string()))
            .when(running && !connected && !has_key, |card| card.child(div().text_sm().text_color(cx.theme().warning).child(t!("hosting.no_key"))))
            .child(actions)
    }
}
