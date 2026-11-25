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
    },
    prelude::FluentBuilder,
    *,
};
use metra_core::conexion::AuthMode;
use metra_ui::form::{card, field, heading};
use rust_i18n::t;

impl Home {
    pub(crate) fn local_panel(&self, cx: &mut Context<Self>) -> Div {
        let connected = self.session.is_some();
        let mut panel = card(cx).gap_5().child(heading(t!("connections.local_title"), t!("connections.local_hint"), cx));
        // The same two ways in as a server on this PC: a new one, or one already made.
        for (id, title, description, create) in [
            ("create-local", t!("connections.create_local").to_string(), t!("connections.create_local_hint").to_string(), true),
            ("open-local", t!("connections.open_local").to_string(), t!("connections.open_local_hint").to_string(), false),
        ] {
            panel = panel.child(
                div().flex().items_center().justify_between().gap_4().p_5().rounded_lg().bg(cx.theme().muted).child(heading(title, description, cx)).child(
                    Button::new(id)
                        .when(create, |button| button.primary())
                        .when(!create, |button| button.outline())
                        .label(if create { t!("common.create").to_string() } else { t!("common.select").to_string() })
                        .disabled(self.status.busy || connected)
                        .on_click(cx.listener(move |this, _, _, cx| this.local_server(create, cx))),
                ),
            );
        }
        if connected {
            panel = panel.child(div().text_sm().text_color(cx.theme().muted_foreground).child(t!("connections.already_connected")));
        }
        panel
    }

    pub(crate) fn remote_panel(&self, cx: &mut Context<Self>) -> Div {
        if self.auth == AuthMode::Key {
            return card(cx)
                .child(heading(t!("connections.key_title"), t!("connections.key_hint"), cx))
                .child(Input::new(&self.fields.connection_key).content_type(InputContentType::Password).mask_toggle().disabled(self.status.busy))
                .child(
                    div().flex().gap_3().child(
                        Button::new("connect-with-key")
                            .primary()
                            .label(t!("connections.connect_key"))
                            .disabled(self.status.busy || self.session.is_some())
                            .on_click(cx.listener(|this, _, window, cx| this.remote_server(window, cx))),
                    ),
                )
                .child(Button::new("advanced-remote").ghost().label(t!("connections.use_credentials")).disabled(self.status.busy).on_click(cx.listener(|this, _, _, cx| {
                    this.auth = AuthMode::Root;
                    cx.notify();
                })))
                .children(self.remember_box(cx))
                .child(div().text_xs().text_color(cx.theme().muted_foreground).child(t!("connections.key_note")));
        }
        let mut modes = div().flex().flex_wrap().gap_2();
        for mode in AuthMode::ALL {
            modes = modes.child(Button::new(mode.key()).outline().small().label(mode.label()).selected(self.auth == mode).disabled(self.status.busy).on_click(cx.listener(move |this, _, _, cx| {
                this.auth = mode;
                cx.notify();
            })));
        }
        let mut form = card(cx)
            .child(heading(t!("connections.remote_title"), t!("connections.remote_hint"), cx))
            .child(field(t!("connections.ws_address"), &self.fields.url, self.status.busy, cx))
            .child(div().text_sm().font_medium().child(t!("connections.login_mode")))
            .child(modes)
            .child(div().text_sm().text_color(cx.theme().muted_foreground).child(self.auth.description()));
        if matches!(self.auth, AuthMode::Root | AuthMode::Namespace | AuthMode::Database | AuthMode::Member) {
            form = form.child(field(t!("connections.user"), &self.fields.username, self.status.busy, cx));
        }
        if matches!(self.auth, AuthMode::Root | AuthMode::Namespace | AuthMode::Database | AuthMode::Member | AuthMode::Token) {
            form = form.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().text_sm().text_color(cx.theme().muted_foreground).child(if self.auth == AuthMode::Token {
                        t!("connections.jwt").to_string()
                    } else {
                        t!("connections.password").to_string()
                    }))
                    .child(Input::new(&self.fields.secret).content_type(InputContentType::Password).mask_toggle().disabled(self.status.busy)),
            );
        }
        form = form.child(
            div()
                .flex()
                .gap_4()
                .child(field(if self.auth == AuthMode::Root { t!("connections.initial_namespace") } else { t!("connections.access_namespace") }, &self.fields.namespace, self.status.busy, cx))
                .child(field(
                    if matches!(self.auth, AuthMode::Root | AuthMode::Namespace) { t!("connections.initial_database") } else { t!("connections.access_database") },
                    &self.fields.database,
                    self.status.busy,
                    cx,
                )),
        );
        if self.auth == AuthMode::Record {
            form = form.child(field(t!("connections.access_method"), &self.fields.access, self.status.busy, cx)).child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().text_sm().text_color(cx.theme().muted_foreground).child(t!("connections.signin_params")))
                    .child(Input::new(&self.fields.params).mask_toggle().disabled(self.status.busy))
                    .child(div().text_xs().text_color(cx.theme().muted_foreground).child(t!("connections.params_example"))),
            );
        }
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
