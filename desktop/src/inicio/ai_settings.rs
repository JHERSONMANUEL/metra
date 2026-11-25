//! Ajustes → IA: how BIX reaches Claude. The way (automatic, the user's API key, or Claude Code
//! with the user's own plan), the model, where `claude` is, and «Probar». The key is saved
//! encrypted for this Windows user (`ia::save_key`), never in `config.json`. The core only
//! receives the choice: finding the program and keeping the key are this app's.

use rust_i18n::t;

use super::{
    Home,
    layout::{card, field, heading},
};
use crate::{
    comun::on_tokio,
    conexion::config::{self, AiSettings},
};
use bix_core::ia::{MODELS, Provider};
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Disableable, Icon, Selectable, Sizable,
        button::{Button, ButtonVariants},
        input::InputState,
    },
    prelude::FluentBuilder,
    *,
};

pub(crate) enum Check {
    Idle,
    Testing,
    /// It answered: the way it went.
    Passed(&'static str),
    /// Why it did not, in the user's words.
    Failed(SharedString),
}

pub(crate) struct AiSetup {
    settings: AiSettings,
    key: Entity<InputState>,
    path: Entity<InputState>,
    /// A key is saved (it is never shown back, only replaced or removed).
    has_key: bool,
    check: Check,
}

impl AiSetup {
    /// From the settings Home already read at start: the file is not read again.
    pub(crate) fn new(settings: AiSettings, window: &mut Window, cx: &mut Context<Home>) -> Self {
        let has_key = crate::ia::has_key();
        let key = cx.new(|cx| InputState::new(window, cx).placeholder(t!("settings.ai_key_placeholder")).masked(true));
        let path = cx.new(|cx| InputState::new(window, cx).default_value(settings.claude_path.clone().unwrap_or_default()).placeholder(t!("settings.ai_path_placeholder")));
        Self { settings, key, path, has_key, check: Check::Idle }
    }
}

impl Home {
    /// Saves what the card shows (a new key only when one was typed) and builds the client again.
    fn save_ai(&mut self, cx: &mut Context<Self>) -> Result<(), SharedString> {
        let typed = self.ai.key.read(cx).value().trim().to_owned();
        if !typed.is_empty() {
            crate::ia::save_key(Some(&typed)).map_err(|error| SharedString::from(error.to_string()))?;
            self.ai.has_key = true;
        }
        let path = self.ai.path.read(cx).value().trim().to_owned();
        self.ai.settings.claude_path = (!path.is_empty()).then_some(path);
        config::save_ai(self.ai.settings.clone()).map_err(|error| SharedString::from(error.to_string()))?;
        crate::ia::reset();
        Ok(())
    }

    fn set_ai(&mut self, change: impl FnOnce(&mut AiSettings), cx: &mut Context<Self>) {
        change(&mut self.ai.settings);
        self.ai.check = match self.save_ai(cx) {
            Ok(()) => Check::Idle,
            Err(error) => Check::Failed(error),
        };
        cx.notify();
    }

    fn forget_ai_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ai.check = match crate::ia::save_key(None) {
            Ok(()) => {
                self.ai.has_key = false;
                crate::ia::reset();
                Check::Idle
            }
            Err(error) => Check::Failed(error.to_string().into()),
        };
        self.ai.key.update(cx, |state, cx| state.set_value("", window, cx));
        cx.notify();
    }

    /// Saves, then asks Claude for the smallest answer: whether this way works, and if not, why.
    fn test_ai(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.ai.check, Check::Testing) {
            return;
        }
        if let Err(error) = self.save_ai(cx) {
            self.ai.check = Check::Failed(error);
            cx.notify();
            return;
        }
        // The typed key is saved: the field no longer holds it.
        self.ai.key.update(cx, |state, cx| state.set_value("", window, cx));
        let Some(client) = crate::ia::client() else {
            self.ai.check = Check::Failed(
                t!(match self.ai.settings.provider {
                    Provider::Api => "settings.ai_no_key",
                    Provider::ClaudeCode => "settings.ai_no_claude",
                    Provider::Auto => "budget.ai_disabled",
                })
                .into(),
            );
            cx.notify();
            return;
        };
        self.ai.check = Check::Testing;
        cx.notify();
        let runtime = self.runtime.clone();
        cx.spawn(async move |this, cx| {
            let provider = client.provider();
            let result = on_tokio(&runtime, async move { client.check().await }).await;
            let _ = this.update(cx, |state, cx| {
                state.ai.check = match result {
                    Ok(()) => Check::Passed(provider),
                    Err(error) => {
                        tracing::warn!("AI check failed: {error}");
                        Check::Failed(crate::ia::assistant_error::ai_in_words(&error).into())
                    }
                };
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn ai_card(&self, cx: &mut Context<Self>) -> Div {
        let settings = &self.ai.settings;
        let testing = matches!(self.ai.check, Check::Testing);
        let providers = [(Provider::Auto, "settings.ai_auto"), (Provider::Api, "settings.ai_api"), (Provider::ClaudeCode, "settings.ai_claude_code")];
        let mut way = div().flex().flex_wrap().gap_2();
        for (at, (provider, label)) in providers.into_iter().enumerate() {
            way = way.child(
                Button::new(("ai-provider", at))
                    .outline()
                    .small()
                    .label(t!(label))
                    .selected(settings.provider == provider)
                    .disabled(testing)
                    .on_click(cx.listener(move |this, _, _, cx| this.set_ai(|ai| ai.provider = provider, cx))),
            );
        }
        let chosen = settings.model.as_deref().unwrap_or(MODELS[0]);
        let mut models = div().flex().flex_wrap().gap_2();
        for (at, model) in MODELS.into_iter().enumerate() {
            models = models.child(
                Button::new(("ai-model", at))
                    .outline()
                    .small()
                    .label(model)
                    .selected(chosen == model)
                    .disabled(testing)
                    .on_click(cx.listener(move |this, _, _, cx| this.set_ai(|ai| ai.model = (at > 0).then(|| model.to_owned()), cx))),
            );
        }
        let theme = cx.theme();
        let (muted, success, danger) = (theme.muted_foreground, theme.success, theme.danger);
        let label = |text: SharedString| div().text_sm().text_color(muted).child(text);
        let status = match &self.ai.check {
            Check::Idle => None,
            Check::Testing => Some((IconName::LoaderCircle, muted, SharedString::from(t!("settings.ai_testing")))),
            Check::Passed(provider) => Some((IconName::CircleCheck, success, t!("settings.ai_passed", provider = provider).into())),
            Check::Failed(error) => Some((IconName::CircleX, danger, error.clone())),
        };
        let show_key = settings.provider != Provider::ClaudeCode;
        let show_path = settings.provider != Provider::Api;
        card(cx)
            .gap_4()
            .child(heading(t!("settings.ai_section"), t!("settings.ai_desc"), cx))
            .child(div().flex().flex_col().gap_2().child(label(t!("settings.ai_way").into())).child(way))
            .when(show_key, |card| {
                card.child(div().flex().items_end().gap_2().child(field(t!("settings.ai_key"), &self.ai.key, testing, cx)).when(self.ai.has_key, |row| {
                    row.child(Button::new("ai-forget-key").outline().label(t!("settings.ai_forget_key")).disabled(testing).on_click(cx.listener(|this, _, window, cx| this.forget_ai_key(window, cx))))
                }))
                .child(div().text_xs().text_color(muted).child(t!(if self.ai.has_key { "settings.ai_key_saved" } else { "settings.ai_key_hint" })))
            })
            .when(show_path, |card| card.child(field(t!("settings.ai_path"), &self.ai.path, testing, cx)).child(div().text_xs().text_color(muted).child(t!("settings.ai_path_hint"))))
            .child(div().flex().flex_col().gap_2().child(label(t!("settings.ai_model").into())).child(models))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(Button::new("ai-test").primary().icon(IconName::Bot).label(t!("settings.ai_test")).disabled(testing).on_click(cx.listener(|this, _, window, cx| this.test_ai(window, cx))))
                    .children(status.map(|(icon, color, text)| div().flex().items_center().gap_2().min_w_0().text_sm().text_color(color).child(Icon::new(icon).small()).child(text))),
            )
    }
}
