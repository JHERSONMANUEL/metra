//! The server form on screen, for a new server («Crear servidor») or a folder one already used
//! («Abrir existente»). At a glance only what everyone needs: a name, its folder, the Root
//! password and two choices (share on the network, keep running when Metra closes). «Opciones
//! avanzadas» holds the port and the Root user.
//! What it does is in `form_actions.rs`.

use super::Home;
use gpui_kit::{
    assets::IconName,
    base::Disableable,
    component::ActiveTheme,
    component::{
        Sizable,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        input::{Input, InputContentType},
    },
    *,
};
use metra_ui::form::field;
use rust_i18n::t;

impl Home {
    pub(crate) fn host_form_panel(&self, cx: &mut Context<Self>) -> Div {
        let editing = self.host_edit.is_some();
        let (title, hint) = match (editing, self.host_create) {
            (true, _) => (t!("hosting.configure_title"), t!("hosting.configure_note")),
            (false, true) => (t!("hosting.new"), t!("hosting.form_hint")),
            (false, false) => (t!("hosting.open_title"), t!("hosting.existing_folder_hint")),
        };
        let (title, hint) = (title.to_string(), hint.to_string());
        let muted = cx.theme().muted_foreground;
        // The ready password is fine for this PC alone, not for a server the network can reach.
        let weak_on_network = self.host_network && self.host_fields.password.read(cx).value().trim() == super::form_actions::DEFAULT_ROOT_PASSWORD;
        let mut form = super::card(cx).child(super::heading(title, hint, cx)).child(field(t!("hosting.display_name"), &self.host_fields.name, self.status.busy, cx));
        if !editing {
            let create = self.host_create;
            let picked = self.host_path.as_ref().map(|path| path.display().to_string());
            form = form.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().text_sm().text_color(muted).child(if create { t!("hosting.data_folder") } else { t!("hosting.existing_folder") }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(
                                Button::new("choose-host-path")
                                    .outline()
                                    .icon(IconName::FolderOpen)
                                    .label(if picked.is_some() { t!("hosting.change_folder").to_string() } else { t!("hosting.choose_folder").to_string() })
                                    .disabled(self.status.busy)
                                    .on_click(cx.listener(move |this, _, _, cx| this.choose_host_path(create, cx))),
                            )
                            .child(div().flex_1().min_w_0().truncate().text_sm().text_color(muted).child(picked.unwrap_or_else(|| t!("hosting.no_folder").to_string()))),
                    )
                    .child(div().text_xs().text_color(muted).child(if create { t!("hosting.new_folder_hint") } else { t!("hosting.existing_folder_hint") })),
            );
        }
        form = form
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().text_sm().text_color(muted).child(if editing {
                        t!("hosting.secret_optional")
                    } else if self.host_create {
                        t!("hosting.root_password")
                    } else {
                        t!("hosting.secret_existing")
                    }))
                    .child(Input::new(&self.host_fields.password).content_type(InputContentType::Password).mask_toggle().disabled(self.status.busy))
                    .child(if weak_on_network {
                        div().text_xs().text_color(cx.theme().warning).child(t!("hosting.default_password_shared"))
                    } else {
                        div().text_xs().text_color(muted).child(if self.host_create && !editing { t!("hosting.default_password_hint") } else { t!("hosting.root_password_hint") })
                    }),
            )
            .child(choice("host-network", t!("hosting.share_lan").to_string(), t!("hosting.share_lan_hint").to_string(), self.host_network, self.status.busy, muted, cx, |this| {
                this.host_network = !this.host_network
            }))
            .child(choice("host-lifetime", t!("hosting.keep_running").to_string(), t!("hosting.keep_running_hint").to_string(), self.host_keep_running, self.status.busy, muted, cx, |this| {
                this.host_keep_running = !this.host_keep_running
            }))
            .child(
                Button::new("host-advanced")
                    .ghost()
                    .small()
                    .icon(if self.host_advanced { IconName::ChevronDown } else { IconName::ChevronRight })
                    .label(t!("hosting.advanced"))
                    .disabled(self.status.busy)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.host_advanced = !this.host_advanced;
                        cx.notify();
                    })),
            );
        if self.host_advanced {
            let advanced = div().flex().flex_col().gap_4().pl_4().border_l_2().border_color(cx.theme().border);
            let advanced =
                advanced.child(div().flex().gap_4().child(div().w(px(140.)).child(field(t!("hosting.local_port"), &self.host_fields.port, self.status.busy, cx))).child(div().flex_1().child(field(
                    t!("hosting.root_user"),
                    &self.host_fields.username,
                    self.status.busy,
                    cx,
                ))));
            form = form.child(advanced);
        }
        form.child(
            div()
                .flex()
                .gap_3()
                .child(
                    Button::new("save-host")
                        .primary()
                        .label(if editing {
                            t!("hosting.save_settings").to_string()
                        } else if self.host_create {
                            t!("hosting.create").to_string()
                        } else {
                            t!("hosting.add_existing").to_string()
                        })
                        .disabled(self.status.busy || (!editing && self.host_path.is_none()))
                        .on_click(cx.listener(|this, _, _, cx| this.save_host(cx))),
                )
                .child(Button::new("cancel-host").ghost().label(t!("common.cancel")).disabled(self.status.busy).on_click(cx.listener(|this, _, _, cx| {
                    this.host_form = false;
                    this.host_edit = None;
                    cx.notify();
                }))),
        )
    }
}

/// A yes/no choice of the form: its box and, below, what it means.
#[allow(clippy::too_many_arguments)]
fn choice(id: &'static str, label: String, hint: String, checked: bool, busy: bool, muted: Hsla, cx: &mut Context<Home>, flip: fn(&mut Home)) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(Checkbox::new(id).label(SharedString::from(label)).checked(checked).disabled(busy).on_click(cx.listener(move |this, _: &bool, _, cx| {
            flip(this);
            cx.notify();
        })))
        .child(div().pl_6().text_xs().text_color(muted).child(hint))
}
