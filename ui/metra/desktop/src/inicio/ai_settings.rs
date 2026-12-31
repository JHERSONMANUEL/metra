//! Ajustes → IA: how Metra reaches Claude. The way (automatic, the user's API key, or Claude Code
//! with the user's own plan), the model, where `claude` is, and «Probar». The key is saved
//! encrypted for this Windows user (`ia::save_key`), never in `config.json`. The core only
//! receives the choice: finding the program and keeping the key are this app's.

use metra_ui::form::{card, field, heading};
use rust_i18n::t;

use super::Home;
use crate::{
    comun::config::{self, AiSettings},
    comun::on_tokio,
};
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
use metra_ia::{CliKind, Provider};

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
    model: Entity<InputState>,
    /// Cached per-provider saved key & detected CLI paths (zero disk/PATH I/O in `render()`).
    has_claude_key: bool,
    has_gemini_key: bool,
    has_openai_key: bool,
    claude_cli_path: Option<String>,
    gemini_cli_path: Option<String>,
    codex_cli_path: Option<String>,
    check: Check,
}

impl AiSetup {
    /// From the settings Home already read at start: the file is not read again.
    pub(crate) fn new(settings: AiSettings, window: &mut Window, cx: &mut Context<Home>) -> Self {
        let has_claude_key = crate::ia::has_key_for(Provider::Api);
        let has_gemini_key = crate::ia::has_key_for(Provider::Gemini);
        let has_openai_key = crate::ia::has_key_for(Provider::OpenAi);
        let claude_cli_path = crate::ia::detected_cli_path(CliKind::Claude);
        let gemini_cli_path = crate::ia::detected_cli_path(CliKind::Gemini);
        let codex_cli_path = crate::ia::detected_cli_path(CliKind::Codex);
        let key = cx.new(|cx| InputState::new(window, cx).placeholder(t!("settings.ai_key_placeholder")).masked(true));
        let path = cx.new(|cx| InputState::new(window, cx).default_value(settings.claude_path.clone().unwrap_or_default()).placeholder("Déjalo vacío para detección automática"));
        let model = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(settings.model.clone().unwrap_or_default())
                .placeholder("Automático (el programa decide el modelo por defecto)")
        });
        Self { settings, key, path, model, has_claude_key, has_gemini_key, has_openai_key, claude_cli_path, gemini_cli_path, codex_cli_path, check: Check::Idle }
    }

    fn has_key_for(&self, provider: Provider) -> bool {
        match provider {
            Provider::Gemini => self.has_gemini_key,
            Provider::OpenAi => self.has_openai_key,
            _ => self.has_claude_key,
        }
    }

    fn set_has_key(&mut self, provider: Provider, value: bool) {
        match provider {
            Provider::Gemini => self.has_gemini_key = value,
            Provider::OpenAi => self.has_openai_key = value,
            _ => self.has_claude_key = value,
        }
    }
}

impl Home {
    /// Saves what the card shows (a new key only when one was typed) and builds the client again.
    fn save_ai(&mut self, cx: &mut Context<Self>) -> Result<(), SharedString> {
        let provider = self.ai.settings.provider;
        let typed = self.ai.key.read(cx).value().trim().to_owned();
        if !typed.is_empty() && !provider.is_cli() {
            crate::ia::save_key_for(provider, Some(&typed)).map_err(|error| SharedString::from(error.to_string()))?;
            self.ai.set_has_key(provider, true);
        }
        let path = self.ai.path.read(cx).value().trim().to_owned();
        self.ai.settings.claude_path = (!path.is_empty()).then_some(path);
        let model = self.ai.model.read(cx).value().trim().to_owned();
        self.ai.settings.model = (!model.is_empty()).then_some(model);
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
        let provider = self.ai.settings.provider;
        self.ai.check = match crate::ia::save_key_for(provider, None) {
            Ok(()) => {
                self.ai.set_has_key(provider, false);
                crate::ia::reset();
                Check::Idle
            }
            Err(error) => Check::Failed(error.to_string().into()),
        };
        self.ai.key.update(cx, |state, cx| state.set_value("", window, cx));
        cx.notify();
    }

    /// Saves, then asks the active provider for the smallest answer: whether this way works, and if not, why.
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
                match self.ai.settings.provider {
                    Provider::Api | Provider::Gemini | Provider::OpenAi => t!("settings.ai_no_key").into(),
                    Provider::ClaudeCode => t!("settings.ai_no_claude").into(),
                    Provider::GeminiCli => "No se encontró `gemini` en esta PC. Instálalo con: npm i -g @google/gemini-cli y ejecuta `gemini` para iniciar sesión con Google.".into(),
                    Provider::CodexCli => "No se encontró `codex` en esta PC. Instálalo con: npm i -g @openai/codex y ejecuta `codex login` con tu cuenta ChatGPT.".into(),
                    Provider::Auto => t!("ai.disabled").into(),
                },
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
        let cli_providers: [(Provider, String); 4] = [
            (Provider::Auto, t!("settings.ai_auto").to_string()),
            (Provider::ClaudeCode, if self.ai.claude_cli_path.is_some() { "Claude Code ●".into() } else { "Claude Code".into() }),
            (Provider::GeminiCli, if self.ai.gemini_cli_path.is_some() { "Gemini CLI ●".into() } else { "Gemini CLI".into() }),
            (Provider::CodexCli, if self.ai.codex_cli_path.is_some() { "ChatGPT (Codex) ●".into() } else { "ChatGPT (Codex)".into() }),
        ];
        let api_providers: [(Provider, String); 3] = [
            (Provider::Api, if self.ai.has_claude_key { "Claude API ●".into() } else { "Claude API".into() }),
            (Provider::Gemini, if self.ai.has_gemini_key { "Gemini API ●".into() } else { "Gemini API".into() }),
            (Provider::OpenAi, if self.ai.has_openai_key { "ChatGPT API ●".into() } else { "ChatGPT API".into() }),
        ];
        let make_row = |items: &[(Provider, String)], id_prefix: &'static str, cx: &mut Context<Self>| {
            let mut row = div().flex().flex_wrap().gap_2();
            for (at, (provider, label)) in items.iter().enumerate() {
                let provider = *provider;
                row = row.child(
                    Button::new((id_prefix, at))
                        .outline()
                        .small()
                        .label(label.clone())
                        .selected(settings.provider == provider)
                        .disabled(testing)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.ai.key.update(cx, |state, cx| state.set_value("", window, cx));
                            this.ai.model.update(cx, |state, cx| state.set_value("", window, cx));
                            this.set_ai(
                                |ai| {
                                    ai.provider = provider;
                                    ai.model = None;
                                },
                                cx,
                            );
                        })),
                );
            }
            row
        };
        let cli_row = make_row(&cli_providers, "ai-cli-provider", cx);
        let api_row = make_row(&api_providers, "ai-api-provider", cx);
        let theme = cx.theme();
        let (muted, success, danger) = (theme.muted_foreground, theme.success, theme.danger);
        let label = |text: SharedString| div().text_sm().text_color(muted).child(text);
        let status = match &self.ai.check {
            Check::Idle => None,
            Check::Testing => Some((IconName::LoaderCircle, muted, SharedString::from(t!("settings.ai_testing")))),
            Check::Passed(provider) => Some((IconName::CircleCheck, success, t!("settings.ai_passed", provider = provider).into())),
            Check::Failed(error) => Some((IconName::CircleX, danger, error.clone())),
        };
        let show_key = matches!(settings.provider, Provider::Api | Provider::Gemini | Provider::OpenAi);
        let show_path = settings.provider == Provider::Auto || settings.provider.is_cli();
        let has_active_key = self.ai.has_key_for(settings.provider);
        let detected = match settings.provider {
            Provider::GeminiCli => self.ai.gemini_cli_path.as_deref(),
            Provider::CodexCli => self.ai.codex_cli_path.as_deref(),
            Provider::ClaudeCode => self.ai.claude_cli_path.as_deref(),
            _ => self.ai.claude_cli_path.as_deref().or(self.ai.gemini_cli_path.as_deref()).or(self.ai.codex_cli_path.as_deref()),
        };
        let path_hint: String = if let Some(found) = detected {
            format!("Detectado automáticamente: {found} (deja este campo vacío para usarlo).")
        } else {
            match settings.provider {
                Provider::GeminiCli => "Sin API key: usa tu cuenta de Google con Gemini CLI (`npm i -g @google/gemini-cli`). Déjalo vacío para detección automática.".into(),
                Provider::CodexCli => "Sin API key: usa tu cuenta ChatGPT Plus/Pro con Codex CLI (`npm i -g @openai/codex` y `codex login`). Déjalo vacío para detección automática.".into(),
                _ => t!("settings.ai_path_hint").to_string(),
            }
        };
        let (key_label, key_hint): (String, String) = match settings.provider {
            Provider::Gemini => (
                "API key de Gemini".into(),
                if has_active_key {
                    "Clave de Gemini guardada cifrada en este equipo. Escribe otra para reemplazarla.".into()
                } else {
                    "Obtén tu clave en aistudio.google.com/apikey (o variable GEMINI_API_KEY).".into()
                },
            ),
            Provider::OpenAi => (
                "API key de OpenAI (ChatGPT)".into(),
                if has_active_key {
                    "Clave de OpenAI guardada cifrada en este equipo. Escribe otra para reemplazarla.".into()
                } else {
                    "Obtén tu clave en platform.openai.com/api-keys (o variable OPENAI_API_KEY).".into()
                },
            ),
            _ => (
                t!("settings.ai_key").to_string(),
                t!(if has_active_key { "settings.ai_key_saved" } else { "settings.ai_key_hint" }).to_string(),
            ),
        };
        card(cx)
            .gap_4()
            .child(heading(
                t!("settings.ai_section"),
                "Usa Claude Code, Gemini CLI o ChatGPT (Codex) sin API key con tu propia cuenta, o conecta con API key.",
                cx,
            ))
            .child(div().flex().flex_col().gap_2().child(label("Sin API (tu cuenta / CLI local)".into())).child(cli_row))
            .child(div().flex().flex_col().gap_2().child(label("Con API key (opcional)".into())).child(api_row))
            .when(show_key, |card| {
                card.child(div().flex().items_end().gap_2().child(field(key_label, &self.ai.key, testing, cx)).when(has_active_key, |row| {
                    row.child(Button::new("ai-forget-key").outline().label(t!("settings.ai_forget_key")).disabled(testing).on_click(cx.listener(|this, _, window, cx| this.forget_ai_key(window, cx))))
                }))
                .child(div().text_xs().text_color(muted).child(key_hint))
            })
            .when(show_path, |card| card.child(field("Ruta del ejecutable (opcional)", &self.ai.path, testing, cx)).child(div().text_xs().text_color(muted).child(path_hint)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(field("Modelo (opcional)", &self.ai.model, testing, cx))
                    .child(div().text_xs().text_color(muted).child("Déjalo vacío para que el programa (Claude Code, Gemini CLI o Codex) elija automáticamente su modelo más reciente sin quedar desfasado.")),
            )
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
