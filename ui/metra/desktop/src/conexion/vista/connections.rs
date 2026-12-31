use crate::conexion::remembered;
use crate::conexion::server::AuthModeText;
use crate::inicio::{Home, Page};
use gpui_kit::{
    assets::IconName,
    base::StyledExt,
    component::{
        ActiveTheme, Disableable, Selectable, Sizable,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        input::{Input, InputContentType},
        tab::TabBar,
    },
    prelude::FluentBuilder,
    *,
};
use metra_conexion::conexion::{AuthMode, default_replica_root};
use metra_ui::form::{badge, card, field, heading, titled};
use rust_i18n::t;

impl Home {
    /// Unified single-screen connection setup: active connection banner (or quick reconnect)
    /// followed by a segmented Local / Remote switcher and the active form directly below.
    pub(crate) fn connection_screen(&self, cx: &mut Context<Self>) -> Div {
        let active_tab = match self.page {
            Page::Local => 0,
            Page::Remote => 1,
            _ => {
                let prefer_remote = self.session.as_ref().map(|s| s.is_remote()).unwrap_or_else(|| {
                    self.saved.as_ref().is_some_and(|c| c.mode.as_deref() == Some("remote"))
                });
                usize::from(prefer_remote)
            }
        };

        let status_banner = match &self.session {
            Some(session) => {
                let can_users = session.is_remote() && session.can_manage_users;
                Some(
                    card(cx)
                        .flex_row()
                        .items_center()
                        .gap_4()
                        .child(badge(if session.is_remote() { IconName::Cloud } else { IconName::HardDrive }, cx))
                        .child(titled(
                            t!("header.server_title").to_string(),
                            t!("welcome.connected", place = session.location().to_string()).to_string(),
                            cx,
                        ))
                        .when(can_users, |row| {
                            row.child(
                                Button::new("conn-manage-users")
                                    .ghost()
                                    .small()
                                    .icon(IconName::Users)
                                    .label(t!("admin.manage_users"))
                                    .disabled(self.status.busy)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.settings_section = crate::inicio::settings::Section::Servers;
                                        this.navigate(Page::Settings, cx);
                                    })),
                            )
                        })
                        .child(
                            Button::new("conn-disconnect")
                                .outline()
                                .small()
                                .icon(IconName::Unplug)
                                .label(t!("actions.disconnect"))
                                .disabled(self.status.busy)
                                .on_click(cx.listener(|this, _, _, cx| this.disconnect(cx))),
                        )
                        .child(
                            Button::new("conn-open-projects")
                                .primary()
                                .small()
                                .icon(IconName::ArrowRight)
                                .label(t!("welcome.see_connection"))
                                .disabled(self.status.busy)
                                .on_click(cx.listener(|this, _, _, cx| this.navigate(Page::Overview, cx))),
                        ),
                )
            }
            None => self.saved_place().map(|place| {
                card(cx)
                    .flex_row()
                    .items_center()
                    .gap_4()
                    .border_color(cx.theme().primary.opacity(0.45))
                    .child(badge(IconName::Database, cx))
                    .child(titled(t!("launcher.resume_title").to_string(), place, cx))
                    .child(
                        Button::new("reconnect")
                            .primary()
                            .icon(IconName::ArrowRight)
                            .label(t!("actions.reconnect"))
                            .disabled(self.status.busy)
                            .on_click(cx.listener(|this, _, _, cx| this.connect_saved(cx))),
                    )
            }),
        };

        let home = cx.entity().downgrade();
        let mode_tabs = TabBar::new("connection-mode-tabs")
            .segmented()
            .selected_index(active_tab)
            .children(["Carpeta local", "Remoto (Turso Cloud)"])
            .on_click(move |index, _, cx| {
                let _ = home.update(cx, |this, cx| {
                    if this.status.busy {
                        return;
                    }
                    let target = if *index == 1 { Page::Remote } else { Page::Local };
                    if this.page != target {
                        this.navigate(target, cx);
                    }
                });
            });

        let panel = if active_tab == 1 { self.remote_panel(cx) } else { self.local_panel(cx) };

        div()
            .flex()
            .flex_col()
            .gap_5()
            .children(status_banner)
            .child(div().flex().items_center().child(mode_tabs))
            .child(panel)
    }

    pub(crate) fn local_panel(&self, cx: &mut Context<Self>) -> Div {
        card(cx)
            .gap_4()
            .child(heading(
                "Trabajo local (100 % sin conexión)",
                "Tus proyectos se guardan en esta PC con Turso (Rust puro), sin instalar servidores.",
                cx,
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .p_4()
                    .rounded_lg()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().muted)
                    .child(heading(
                        "Elegir carpeta",
                        "Abre una carpeta existente con tus bases .db o selecciona una carpeta vacía para empezar.",
                        cx,
                    ))
                    .child(
                        Button::new("open-local")
                            .primary()
                            .icon(IconName::FolderOpen)
                            .label("Elegir carpeta")
                            .disabled(self.status.busy)
                            .on_click(cx.listener(|this, _, _, cx| this.pick_main_local_folder(cx))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .p_4()
                    .rounded_lg()
                    .border_1()
                    .border_color(cx.theme().border)
                    .child(heading(
                        "Espacio local por defecto",
                        "Abre o crea automáticamente la carpeta de datos local de Metra en esta PC.",
                        cx,
                    ))
                    .child(
                        Button::new("open-quick-local")
                            .outline()
                            .icon(IconName::HardDrive)
                            .label("Abrir por defecto")
                            .disabled(self.status.busy)
                            .on_click(cx.listener(|this, _, _, cx| this.open_quick_local_workspace(cx))),
                    ),
            )
    }

    pub(crate) fn remote_panel(&self, cx: &mut Context<Self>) -> Div {
        let active = if AuthMode::ALL.contains(&self.auth) { self.auth } else { AuthMode::Cloud };
        let mut modes = div().flex().flex_wrap().gap_2();
        for mode in AuthMode::ALL {
            let has_saved = self.remembered_modes.iter().any(|(m, _)| *m == mode);
            let label = if has_saved { format!("{} ●", mode.label()) } else { mode.label() };
            modes = modes.child(Button::new(mode.key()).outline().small().label(label).selected(active == mode).disabled(self.status.busy).on_click(cx.listener(move |this, _, window, cx| {
                this.select_remote_mode(mode, window, cx);
            })));
        }
        let address_label = if active == AuthMode::Cloud { t!("connections.cloud_org") } else { t!("connections.ws_address") };
        let address_example = if active == AuthMode::Cloud {
            "Ejemplo: mi-organizacion  o  https://app.turso.tech/mi-organizacion"
        } else {
            "Ejemplo: libsql://mi-base-org.turso.io"
        };
        let secret_label = match active {
            AuthMode::Cloud => t!("connections.platform_token").to_string(),
            AuthMode::Token => t!("connections.jwt").to_string(),
            _ => t!("connections.password").to_string(),
        };
        let secret_hint = (active == AuthMode::Cloud).then_some(
            "Obtén tu Platform API Token en Turso Dashboard → Settings → API Tokens (o con: turso auth api-tokens mint metra).",
        );
        let saved_for_active = self.remembered_modes.iter().find(|(m, _)| *m == active).map(|(_, summary)| summary.clone());
        let mut form = card(cx)
            .child(heading(t!("connections.remote_title"), t!("connections.remote_hint"), cx))
            .child(div().text_sm().font_medium().child(t!("connections.login_mode")))
            .child(modes)
            .when_some(saved_for_active.filter(|_| self.session.is_none()), |card, summary| {
                card.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_4()
                        .p_4()
                        .rounded_lg()
                        .border_1()
                        .border_color(cx.theme().primary.opacity(0.35))
                        .bg(cx.theme().primary.opacity(0.06))
                        .child(heading(
                            format!("Último acceso guardado · {}", active.label()),
                            summary,
                            cx,
                        ))
                        .child(
                            Button::new("reconnect-saved-remote")
                                .primary()
                                .icon(IconName::ArrowRight)
                                .label("Reconectar")
                                .disabled(self.status.busy)
                                .on_click(cx.listener(move |this, _, _, cx| this.connect_remembered_mode(active, cx))),
                        ),
                )
            })
            .child(div().text_sm().text_color(cx.theme().muted_foreground).child(active.description()))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(field(address_label, &self.fields.url, self.status.busy, cx))
                    .child(div().text_xs().text_color(cx.theme().muted_foreground).child(address_example)),
            );
        if active == AuthMode::Member {
            form = form.child(field(t!("connections.user"), &self.fields.username, self.status.busy, cx));
        }
        form = form.child(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(div().text_sm().text_color(cx.theme().muted_foreground).child(secret_label))
                .child(Input::new(&self.fields.secret).content_type(InputContentType::Password).mask_toggle().disabled(self.status.busy))
                .when_some(secret_hint, |box_el, hint| box_el.child(div().text_xs().text_color(cx.theme().muted_foreground).child(hint))),
        );
        if active == AuthMode::Member {
            form = form.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().text_sm().text_color(cx.theme().muted_foreground).child(t!("connections.jwt")))
                    .child(Input::new(&self.fields.access).content_type(InputContentType::Password).mask_toggle().disabled(self.status.busy)),
            );
        }
        form = form.child(field(t!("connections.initial_database"), &self.fields.database, self.status.busy, cx));
        let custom_replica = self.replica_dir.as_deref().filter(|s| !s.trim().is_empty());
        let replica_display = match custom_replica {
            Some(dir) => dir.to_owned(),
            None => format!("{} (predeterminada)", default_replica_root().display()),
        };
        form = form.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .p_3()
                .rounded_lg()
                .border_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().muted.opacity(0.45))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .child(div().text_sm().font_medium().child("Carpeta de réplicas locales"))
                        .child(div().text_xs().text_color(cx.theme().muted_foreground).truncate().child(replica_display)),
                )
                .when(custom_replica.is_some(), |row| {
                    row.child(
                        Button::new("reset-replica-dir")
                            .ghost()
                            .small()
                            .label("Restablecer")
                            .disabled(self.status.busy)
                            .on_click(cx.listener(|this, _, _, cx| this.reset_replica_dir(cx))),
                    )
                })
                .child(
                    Button::new("pick-replica-dir")
                        .outline()
                        .small()
                        .icon(IconName::FolderOpen)
                        .label("Elegir carpeta")
                        .disabled(self.status.busy)
                        .on_click(cx.listener(|this, _, _, cx| this.pick_replica_dir(cx))),
                ),
        );
        form.children(self.remember_box(cx)).child(div().text_xs().text_color(cx.theme().muted_foreground).child(t!("connections.saved_note"))).child(
            div()
                .flex()
                .gap_3()
                .child(
                    Button::new("connect-remote")
                        .primary()
                        .label(t!("connections.sign_in"))
                        .icon(IconName::ArrowRight)
                        .disabled(self.status.busy || self.session.is_some())
                        .on_click(cx.listener(|this, _, window, cx| this.remote_server(window, cx))),
                )
                .child(Button::new("cancel-remote").ghost().label(t!("connections.back_home")).disabled(self.status.busy).on_click(cx.listener(|this, _, _, cx| this.navigate(Page::Overview, cx)))),
        )
    }
}

impl Home {
    /// «Recordar el acceso»: only where it can be kept encrypted (Windows).
    fn remember_box(&self, cx: &mut Context<Self>) -> Option<Div> {
        remembered::AVAILABLE.then(|| {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(Checkbox::new("remember-login").label(gpui_kit::SharedString::from(t!("connections.remember"))).checked(self.remember).disabled(self.status.busy).on_click(cx.listener(
                    |this, checked: &bool, _, cx| {
                        this.remember = *checked;
                        cx.notify();
                    },
                )))
                .child(div().text_xs().text_color(cx.theme().muted_foreground).child(t!("connections.remember_hint")))
        })
    }
}
