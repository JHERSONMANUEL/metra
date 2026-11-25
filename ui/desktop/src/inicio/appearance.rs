//! Settings → «Aspecto del presupuesto», in two parts: the titles and subtitles, a colour and
//! bold or not per level, and the partidas, one look for all (`comun::estilo::sheet_style`). A change is
//! saved at once; the next budget opened and every report show it.

use gpui_kit::{
    base::StyledExt,
    component::{
        ActiveTheme, Disableable, Selectable, Sizable, ThemeMode,
        button::{Button, ButtonVariants},
    },
    *,
};
use metra_ui::form::{card, heading};
use rust_i18n::t;

use super::Home;
use crate::comun::config;
use crate::comun::estilo::sheet_style::{self, Level, LevelStyle, SheetStyle, Tone};

impl Home {
    /// Changes one level and remembers it; a failure to save is told, the choice stays on screen.
    fn set_level_style(&mut self, level: Level, change: impl FnOnce(&mut LevelStyle), cx: &mut Context<Self>) {
        change(self.sheet_style.level_mut(level));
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

    /// One level: its sample as the sheet writes it, the colours to pick and bold.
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
        // The sample is written as the sheet will write that level.
        let mut sample = div().w_40().flex_none().truncate().text_sm().child(t!(format!("sheet_style.{}", level.key())).to_string());
        if style.bold {
            sample = sample.font_semibold();
        }
        if let Some(color) = style.tone.color(dark) {
            sample = sample.text_color(color);
        }
        div().flex().flex_wrap().items_center().gap_4().child(sample).child(tones).child(
            Button::new(SharedString::from(format!("bold-{}", level.key())))
                .outline()
                .small()
                .label(t!("sheet_style.bold"))
                .selected(style.bold)
                .disabled(self.status.busy)
                .on_click(cx.listener(move |this, _, _, cx| this.set_level_style(level, |style| style.bold.toggle(), cx))),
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
        card(cx)
            .gap_4()
            .child(heading(t!("sheet_style.title"), t!("sheet_style.hint"), cx))
            .child(part(t!("sheet_style.titles").to_string(), t!("sheet_style.titles_hint").to_string(), titles, cx))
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
