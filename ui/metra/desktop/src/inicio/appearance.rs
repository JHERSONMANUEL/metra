//! Settings → «Aspecto del presupuesto», in three parts: the titles and subtitles (colour,
//! custom palette/hex, bold, underline per level), title size (subtitles configurable, level 1
//! always +1 larger automatically), and the partidas, one look for all (`comun::estilo::sheet_style`).
//! Every change applies in real time to open sheets, schedules, and printed reports (PDF, Excel, HTML).

use gpui_kit::{
    assets::IconName,
    base::StyledExt,
    component::{
        ActiveTheme, Disableable, Selectable, Sizable, ThemeMode, WindowExt,
        button::{Button, ButtonVariants},
        dialog::DialogFooter,
        input::{Input, InputEvent, InputState},
    },
    *,
};
use metra_ui::form::{card, heading};
use rust_i18n::t;

use super::Home;
use crate::comun::config;
use crate::comun::estilo::sheet_style::{self, Level, LevelStyle, SheetStyle, TITLE_SIZE_MAX, TITLE_SIZE_MIN, Tone};

struct ColorPaletteDialog {
    home: WeakEntity<Home>,
    level: Level,
    current: Tone,
    hex_input: Entity<InputState>,
    _sub: Subscription,
}

impl ColorPaletteDialog {
    fn pick(&self, rgb_bytes: [u8; 3], window: &mut Window, cx: &mut Context<Self>) {
        let level = self.level;
        let _ = self.home.update(cx, |home, cx| {
            home.set_level_style(level, |s| s.tone = Tone::Custom(rgb_bytes), cx);
        });
        window.close_dialog(cx);
    }

    fn apply_hex(&self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.hex_input.read(cx).value().to_string();
        if let Some(rgb_bytes) = Tone::parse_hex(&raw) {
            self.pick(rgb_bytes, window, cx);
        }
    }
}

impl Render for ColorPaletteDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let typed = self.hex_input.read(cx).value().to_string();
        let parsed = Tone::parse_hex(&typed);
        let preview_rgb = parsed.or_else(|| self.current.printed()).unwrap_or([0x11, 0x18, 0x27]);
        let preview_color: Hsla = rgb(u32::from_be_bytes([0, preview_rgb[0], preview_rgb[1], preview_rgb[2]])).into();
        let selected_rgb = self.current.printed();

        let mut grid = div().flex().flex_wrap().gap_2();
        for (idx, swatch) in Tone::PALETTE.into_iter().enumerate() {
            let color: Hsla = rgb(u32::from_be_bytes([0, swatch[0], swatch[1], swatch[2]])).into();
            let is_selected = selected_rgb == Some(swatch);
            let hex_label = format!("#{:02X}{:02X}{:02X}", swatch[0], swatch[1], swatch[2]);
            grid = grid.child(
                div()
                    .id(SharedString::from(format!("pal-swatch-{idx}")))
                    .size_7()
                    .rounded_md()
                    .cursor_pointer()
                    .bg(color)
                    .border_2()
                    .border_color(if is_selected { cx.theme().ring } else { cx.theme().border })
                    .tooltip(crate::comun::tip(hex_label))
                    .on_click(cx.listener(move |this, _, window, cx| this.pick(swatch, window, cx))),
            );
        }

        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(div().text_xs().text_color(cx.theme().muted_foreground).child("Elige un color de la paleta o escribe un código hexadecimal (#RRGGBB):"))
            .child(grid)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .pt_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(div().size_7().flex_none().rounded_md().bg(preview_color).border_1().border_color(cx.theme().border))
                    .child(div().flex_1().child(Input::new(&self.hex_input).small()))
                    .child(
                        Button::new("pal-apply-hex")
                            .primary()
                            .small()
                            .label("Aplicar")
                            .disabled(parsed.is_none())
                            .on_click(cx.listener(|this, _, window, cx| this.apply_hex(window, cx))),
                    ),
            )
    }
}

impl Home {
    /// Changes one level and remembers it; a failure to save is told, the choice stays on screen.
    fn set_level_style(&mut self, level: Level, change: impl FnOnce(&mut LevelStyle), cx: &mut Context<Self>) {
        change(self.sheet_style.level_mut(level));
        self.remember_sheet_style(cx);
    }

    fn set_title_size(&mut self, delta: i8, cx: &mut Context<Self>) {
        self.sheet_style.title_size = delta.clamp(TITLE_SIZE_MIN, TITLE_SIZE_MAX);
        self.remember_sheet_style(cx);
    }

    fn remember_sheet_style(&mut self, cx: &mut Context<Self>) {
        // Every screen open takes it at once, the sheet and the schedule alike.
        sheet_style::set(self.sheet_style, cx);
        if let Err(error) = config::save_sheet_style(self.sheet_style) {
            tracing::warn!("sheet style not saved: {error}");
            self.status.say_error(error);
        }
        cx.notify();
    }

    fn open_color_palette(&mut self, level: Level, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.sheet_style.level(level).tone;
        let initial_hex = current.hex_string().unwrap_or_else(|| "#DC0000".to_owned());
        let hex_input = cx.new(|cx| InputState::new(window, cx).placeholder("#RRGGBB").default_value(initial_hex));
        let home = cx.entity().downgrade();
        let title = format!("Color — {}", t!(format!("sheet_style.{}", level.key())));
        let dialog = cx.new(|cx| {
            let sub = cx.subscribe_in(&hex_input, window, |this: &mut ColorPaletteDialog, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. } => this.apply_hex(window, cx),
                _ => {}
            });
            ColorPaletteDialog { home, level, current, hex_input, _sub: sub }
        });
        window.open_dialog(cx, move |modal, _, _| {
            let footer = DialogFooter::new().child(Button::new("pal-close").ghost().label("Cerrar").on_click(|_, window, cx| {
                window.close_dialog(cx);
            }));
            modal.title(title.clone()).w(px(360.)).child(dialog.clone()).footer(footer)
        });
    }

    /// One level: its sample as the sheet writes it (size, colour, bold, underline),
    /// quick swatches, custom colour palette button, and bold/underline toggles.
    fn level_row(&self, level: Level, cx: &mut Context<Self>) -> Div {
        let dark = cx.theme().mode == ThemeMode::Dark;
        let style = self.sheet_style.level(level);
        let mut tones = div().flex().flex_wrap().items_center().gap_1();
        for tone in Tone::ALL {
            let color = tone.color(dark).unwrap_or(cx.theme().foreground);
            tones = tones.child(
                div()
                    .id(SharedString::from(format!("tone-{}-{}", level.key(), tone.key())))
                    .size_6()
                    .rounded_full()
                    .cursor_pointer()
                    .bg(color)
                    .border_2()
                    .border_color(if style.tone == tone { cx.theme().ring } else { cx.theme().background })
                    .tooltip(crate::comun::tip(t!(format!("sheet_style.{}", tone.key())).to_string()))
                    .on_click(cx.listener(move |this, _, _, cx| this.set_level_style(level, |style| style.tone = tone, cx))),
            );
        }
        // Custom colour palette button (shows the chosen custom swatch when active).
        let is_custom = matches!(style.tone, Tone::Custom(_));
        let palette_btn = if is_custom {
            let color = style.tone.color(dark).unwrap_or(cx.theme().foreground);
            let tip = style.tone.hex_string().unwrap_or_else(|| t!("sheet_style.custom").to_string());
            div()
                .id(SharedString::from(format!("tone-{}-palette", level.key())))
                .size_6()
                .rounded_full()
                .cursor_pointer()
                .bg(color)
                .border_2()
                .border_color(cx.theme().ring)
                .tooltip(crate::comun::tip(format!("{tip} — {}", t!("sheet_style.palette"))))
                .on_click(cx.listener(move |this, _, window, cx| this.open_color_palette(level, window, cx)))
                .into_any_element()
        } else {
            Button::new(SharedString::from(format!("tone-{}-palette", level.key())))
                .outline()
                .xsmall()
                .icon(IconName::Palette)
                .tooltip(t!("sheet_style.palette"))
                .disabled(self.status.busy)
                .on_click(cx.listener(move |this, _, window, cx| this.open_color_palette(level, window, cx)))
                .into_any_element()
        };
        tones = tones.child(palette_btn);

        // The sample is written exactly as the sheet will write that level (real size, bold, underline, colour).
        let mut sample = div()
            .w_40()
            .flex_none()
            .truncate()
            .text_size(self.sheet_style.text_size(level))
            .child(t!(format!("sheet_style.{}", level.key())).to_string());
        if style.bold {
            sample = sample.font_semibold();
        }
        if style.underline {
            sample = sample.underline();
        }
        if let Some(color) = style.tone.color(dark) {
            sample = sample.text_color(color);
        }
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_3()
            .child(sample)
            .child(tones)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        Button::new(SharedString::from(format!("bold-{}", level.key())))
                            .outline()
                            .small()
                            .label(t!("sheet_style.bold"))
                            .selected(style.bold)
                            .disabled(self.status.busy)
                            .on_click(cx.listener(move |this, _, _, cx| this.set_level_style(level, |style| style.bold.toggle(), cx))),
                    )
                    .child(
                        Button::new(SharedString::from(format!("underline-{}", level.key())))
                            .outline()
                            .small()
                            .label(t!("sheet_style.underline"))
                            .selected(style.underline)
                            .disabled(self.status.busy)
                            .on_click(cx.listener(move |this, _, _, cx| this.set_level_style(level, |style| style.underline.toggle(), cx))),
                    ),
            )
    }

    pub(super) fn sheet_style_card(&self, cx: &mut Context<Self>) -> Div {
        // Each part: its name, what it covers, then its levels.
        let part = |title: String, hint: String, rows: Vec<Div>, cx: &App| {
            div()
                .flex()
                .flex_col()
                .gap_2()
                .pt_3()
                .border_t_1()
                .border_color(cx.theme().border)
                .child(div().text_sm().font_semibold().child(title))
                .child(div().text_xs().text_color(cx.theme().muted_foreground).child(hint))
                .children(rows)
        };
        let titles = Level::TITLES.into_iter().map(|level| self.level_row(level, cx)).collect();
        let items = vec![self.level_row(Level::Item, cx)];

        let sub_delta = self.sheet_style.size_delta(Level::Title2);
        let top_delta = self.sheet_style.size_delta(Level::Title1);
        let size_controls = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        Button::new("title-size-dec")
                            .outline()
                            .small()
                            .icon(IconName::Minus)
                            .disabled(self.status.busy || sub_delta <= TITLE_SIZE_MIN)
                            .on_click(cx.listener(move |this, _, _, cx| this.set_title_size(sub_delta - 1, cx))),
                    )
                    .child(div().px_2().text_sm().font_medium().child(format!("+{sub_delta} pt")))
                    .child(
                        Button::new("title-size-inc")
                            .outline()
                            .small()
                            .icon(IconName::Plus)
                            .disabled(self.status.busy || sub_delta >= TITLE_SIZE_MAX)
                            .on_click(cx.listener(move |this, _, _, cx| this.set_title_size(sub_delta + 1, cx))),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("Subtítulos (niveles 2–4): +{sub_delta} pt · Título principal (nivel 1): +{top_delta} pt (automático)")),
            );

        card(cx)
            .gap_4()
            .child(heading(t!("sheet_style.title"), t!("sheet_style.hint"), cx))
            .child(part(t!("sheet_style.titles").to_string(), t!("sheet_style.titles_hint").to_string(), titles, cx))
            .child(part(
                "Tamaño de títulos".to_owned(),
                "Configura el tamaño de los subtítulos respecto a las partidas; el título principal (nivel 1) siempre es 1 punto más grande automáticamente. Se refleja en pantalla y al imprimir.".to_owned(),
                vec![size_controls],
                cx,
            ))
            .child(part(t!("sheet_style.items").to_string(), t!("sheet_style.items_hint").to_string(), items, cx))
            .child(div().flex().child(
                Button::new("sheet-style-reset").ghost().small().label(t!("sheet_style.reset")).disabled(self.status.busy || self.sheet_style == SheetStyle::default()).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.sheet_style = SheetStyle::default();
                        this.remember_sheet_style(cx);
                    },
                )),
            ))
    }
}
