use metra_ui::form::{card, heading};
use rust_i18n::t;

use super::Home;
use crate::comun::estilo::menu::{side_item, side_menu};
use crate::comun::i18n::{self, Language};
use crate::{comun::config, comun::log, inicio::update};
use gpui_kit::{
    assets::IconName,
    base::StyledExt,
    component::{
        ActiveTheme, Disableable, Selectable, Sizable, ThemeMode,
        button::{Button, ButtonVariants},
    },
    *,
};

/// The part of the settings on screen.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Section {
    #[default]
    Look,
    Ai,
    /// A server's administration: its users, the servers of this PC, the saved sign-in.
    Servers,
    Program,
}

impl Home {
    pub(crate) fn settings_panel(&self, cx: &mut Context<Self>) -> Div {
        // Four parts on a side menu, one on screen at a time: how Metra looks (language and theme
        // side by side, then the sheet), the AI, the servers, and the program (updates, files).
        let section = self.settings_section;
        let entry = |id: &'static str, icon: IconName, label: SharedString, part: Section, cx: &mut Context<Self>| {
            side_item(id, icon, label, section == part, cx).on_click(cx.listener(move |this, _, _, cx| {
                this.settings_section = part;
                cx.notify();
            }))
        };
        let menu = side_menu()
            .child(entry("settings-look", IconName::Sun, t!("settings.group_look").into(), Section::Look, cx))
            .child(entry("settings-ai", IconName::Bot, t!("settings.group_ai").into(), Section::Ai, cx))
            .child(entry("settings-servers", IconName::Server, t!("settings.group_servers").into(), Section::Servers, cx))
            .child(entry("settings-system", IconName::Settings, t!("settings.group_system").into(), Section::Program, cx));
        let page = div().flex_1().min_w_0().flex().flex_col().gap_5();
        let page = match section {
            Section::Look => {
                let current_lang = i18n::current_language();
                let is_dark = cx.theme().mode == ThemeMode::Dark;
                let mut lang_buttons = div().flex().flex_wrap().gap_3();
                for &lang in &Language::ALL {
                    let is_selected = current_lang == lang;
                    lang_buttons = lang_buttons.child(Button::new(lang.code()).label(lang.label()).icon(IconName::Languages).selected(is_selected).outline().disabled(self.status.busy).on_click(
                        cx.listener(move |_, _, _, cx| {
                            i18n::set_language(lang);
                            let _ = config::save_locale(lang.code());
                            cx.notify();
                        }),
                    ));
                }
                let lang_card = card(cx).gap_4().child(heading(t!("settings.language_section"), t!("settings.language_desc"), cx)).child(lang_buttons);
                let theme_card = card(cx)
                    .gap_4()
                    .child(heading(t!("settings.appearance_section"), t!("settings.appearance_desc"), cx))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_3()
                            .child(Button::new("theme-light").outline().selected(!is_dark).label(t!("settings.theme_light")).icon(IconName::Sun).on_click(|_, _, cx| {
                                crate::comun::estilo::theme::apply(ThemeMode::Light, cx);
                            }))
                            .child(Button::new("theme-dark").outline().selected(is_dark).label(t!("settings.theme_dark")).icon(IconName::Moon).on_click(|_, _, cx| {
                                crate::comun::estilo::theme::apply(ThemeMode::Dark, cx);
                            })),
                    )
                    .child(text_size_row(cx));
                page.child(div().flex().flex_wrap().gap_5().child(lang_card.flex_1().min_w(px(320.))).child(theme_card.flex_1().min_w(px(320.)))).child(self.sheet_style_card(cx))
            }
            Section::Ai => page.child(self.ai_card(cx)),
            Section::Servers => page.child(self.servers_settings(cx)),
            Section::Program => {
                let config_file_path = config::config_path().to_string_lossy().to_string();
                let logs = log::folder();
                let logs_path = logs.to_string_lossy().to_string();
                let system_card = card(cx).gap_4().child(heading(t!("settings.system_section"), t!("settings.system_desc"), cx)).child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .p_4()
                        .rounded_lg()
                        .bg(cx.theme().muted)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(div().text_sm().text_color(cx.theme().muted_foreground).child(t!("settings.version")))
                                .child(div().text_sm().font_medium().child(update::CURRENT)),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(div().text_sm().text_color(cx.theme().muted_foreground).child(t!("settings.config_path")))
                                .child(div().text_xs().text_color(cx.theme().foreground).child(config_file_path)),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .min_w_0()
                                        .child(div().text_sm().text_color(cx.theme().muted_foreground).child(t!("settings.logs_path")))
                                        .child(div().text_xs().text_color(cx.theme().foreground).child(logs_path)),
                                )
                                .child(Button::new("open-logs").outline().icon(IconName::FolderOpen).label(t!("settings.open_logs")).on_click(move |_, _, cx| {
                                    // The folder exists once Metra has written its first line.
                                    let _ = std::fs::create_dir_all(&logs);
                                    cx.open_with_system(&logs);
                                })),
                        ),
                );
                page.child(self.updates_card(cx)).child(system_card)
            }
        };
        div().flex().items_start().gap_6().max_w(px(1100.)).child(menu).child(page)
    }
}

/// «Tamaño del texto»: smaller, the size in use, bigger, and back to Metra's own. Every window
/// follows at once (tables, rows and columns are in rem); the choice is saved in `config.json`.
fn text_size_row(cx: &App) -> Div {
    use crate::comun::estilo::{
        medidas::{BASE_TEXT, TEXT_SIZES},
        theme,
    };
    let size = theme::text_size() as u8;
    let change = |size: Option<u8>| {
        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            theme::set_text_size(size, cx);
            if let Err(error) = config::save_text_size(size) {
                tracing::warn!("text size not saved: {error}");
            }
        }
    };
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(div().text_sm().mr_2().child(t!("settings.text_size")))
        .child(
            Button::new("text-smaller")
                .outline()
                .small()
                .icon(IconName::Minus)
                .tooltip(t!("settings.text_smaller"))
                .disabled(size <= *TEXT_SIZES.start())
                .on_click(change(Some(size.saturating_sub(1)))),
        )
        .child(div().w_12().text_center().text_sm().child(t!("settings.text_px", size = size)))
        .child(Button::new("text-bigger").outline().small().icon(IconName::Plus).tooltip(t!("settings.text_bigger")).disabled(size >= *TEXT_SIZES.end()).on_click(change(Some(size + 1))))
        .child(Button::new("text-reset").ghost().small().label(t!("settings.text_reset")).disabled(f32::from(size) == BASE_TEXT).on_click(change(None)))
        .child(div().text_xs().text_color(cx.theme().muted_foreground).child(t!("settings.text_size_hint")))
}
