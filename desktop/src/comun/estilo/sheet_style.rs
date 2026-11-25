//! How the budget's sheet looks, level by level: a colour and bold or not for the titles and
//! subtitles of each depth (to the fourth), and one for every partida, the last level, whatever
//! its depth: a partida with metrado and ACU looks the same under a title or under a subtitle. Chosen once in Settings and kept in `config.json`; it
//! lives in memory as a global (`current`, `set`) and every screen that lists the budget's
//! tree draws its rows with `tree_row`, so the sheet and the schedule look alike, it costs
//! nothing per partida and nothing is stored in the database.

use gpui_kit::{
    App, Global, Hsla, Rems, Styled,
    base::StyledExt,
    component::{ActiveTheme, ThemeMode},
    rgb,
};

use super::medidas::{SHEET_TEXT, SUBTITLE_GROW, TITLE_GROW};
use serde::{Deserialize, Serialize};

/// The colours offered: few, and all readable on both themes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tone {
    /// The theme's own text colour.
    #[default]
    Default,
    Blue,
    Violet,
    Green,
    Maroon,
    Red,
    Orange,
    Gray,
}

impl Tone {
    pub const ALL: [Self; 8] = [Self::Default, Self::Blue, Self::Violet, Self::Green, Self::Maroon, Self::Red, Self::Orange, Self::Gray];

    /// Its key: what its text is named after.
    pub fn key(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Blue => "blue",
            Self::Violet => "violet",
            Self::Green => "green",
            Self::Maroon => "maroon",
            Self::Red => "red",
            Self::Orange => "orange",
            Self::Gray => "gray",
        }
    }

    /// Its colour on the light theme and on the dark one; none for the theme's own.
    fn hex(self) -> Option<(u32, u32)> {
        Some(match self {
            Self::Default => return None,
            Self::Blue => (0x1d4ed8, 0x60a5fa),
            Self::Violet => (0x6d28d9, 0xa78bfa),
            Self::Green => (0x15803d, 0x4ade80),
            Self::Maroon => (0x881337, 0xfb7185),
            Self::Red => (0xb91c1c, 0xf87171),
            Self::Orange => (0xc2410c, 0xfb923c),
            Self::Gray => (0x4b5563, 0x9ca3af),
        })
    }

    /// The colour to write with, lighter on the dark theme; none for the theme's own.
    pub fn color(self, dark: bool) -> Option<Hsla> {
        self.hex().map(|(light, on_dark)| rgb(if dark { on_dark } else { light }).into())
    }

    /// The colour it prints with: the light theme's, on white paper; none for the text's.
    fn printed(self) -> Option<[u8; 3]> {
        self.hex().map(|(light, _)| {
            let [_, red, green, blue] = light.to_be_bytes();
            [red, green, blue]
        })
    }
}

/// The look of one level.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LevelStyle {
    pub tone: Tone,
    pub bold: bool,
}

/// The levels a sheet has: titles and subtitles by depth (the fourth stands for every deeper
/// one), and partidas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Title1,
    Title2,
    Title3,
    Title4,
    Item,
}

impl Level {
    /// The titles' levels, as Settings lists them; the partidas go apart.
    pub const TITLES: [Self; 4] = [Self::Title1, Self::Title2, Self::Title3, Self::Title4];

    pub fn key(self) -> &'static str {
        match self {
            Self::Title1 => "title1",
            Self::Title2 => "title2",
            Self::Title3 => "title3",
            Self::Title4 => "title4",
            Self::Item => "item",
        }
    }

    /// The size its row writes with, code and numbers too: titles bigger than partidas.
    pub fn text(self) -> Rems {
        let grow = match self {
            Self::Title1 | Self::Title2 => TITLE_GROW,
            Self::Title3 | Self::Title4 => SUBTITLE_GROW,
            Self::Item => 0.,
        };
        Rems(SHEET_TEXT * (1. + grow))
    }

    /// The level of a row: a title by its depth, or a partida at any depth.
    pub fn of(title: bool, depth: usize) -> Self {
        match (title, depth) {
            (false, _) => Self::Item,
            (true, 0 | 1) => Self::Title1,
            (true, 2) => Self::Title2,
            (true, 3) => Self::Title3,
            (true, _) => Self::Title4,
        }
    }
}

/// The whole sheet's look. As BIX starts: titles in bold, blue, green, maroon and red by level
/// (deeper titles share the fourth's), and partidas in the theme's colour, not bold.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SheetStyle {
    pub title1: LevelStyle,
    pub title2: LevelStyle,
    pub title3: LevelStyle,
    pub title4: LevelStyle,
    pub item: LevelStyle,
}

impl Default for SheetStyle {
    fn default() -> Self {
        let title = |tone| LevelStyle { tone, bold: true };
        Self { title1: title(Tone::Blue), title2: title(Tone::Green), title3: title(Tone::Maroon), title4: title(Tone::Red), item: LevelStyle { tone: Tone::Default, bold: false } }
    }
}

impl SheetStyle {
    pub fn level(&self, level: Level) -> LevelStyle {
        match level {
            Level::Title1 => self.title1,
            Level::Title2 => self.title2,
            Level::Title3 => self.title3,
            Level::Title4 => self.title4,
            Level::Item => self.item,
        }
    }

    /// The same look for the reports (PDF, printer and Excel), level by level.
    pub fn printed(&self) -> bix_reports::Levels {
        let look = |style: LevelStyle| bix_reports::Look { color: style.tone.printed(), bold: style.bold };
        bix_reports::Levels { level1: look(self.title1), level2: look(self.title2), level3: look(self.title3), level4: look(self.title4), item: look(self.item) }
    }

    pub fn level_mut(&mut self, level: Level) -> &mut LevelStyle {
        match level {
            Level::Title1 => &mut self.title1,
            Level::Title2 => &mut self.title2,
            Level::Title3 => &mut self.title3,
            Level::Title4 => &mut self.title4,
            Level::Item => &mut self.item,
        }
    }
}

/// One look for the whole app: every screen that lists the budget's tree reads it from here.
impl Global for SheetStyle {}

/// The look chosen in Settings (BIX's own until Home sets it at start).
pub fn current(cx: &App) -> SheetStyle {
    cx.try_global::<SheetStyle>().copied().unwrap_or_default()
}

/// Takes a new look and redraws every window with it. Saving it is the caller's.
pub fn set(style: SheetStyle, cx: &mut App) {
    cx.set_global(style);
    cx.refresh_windows();
}

/// A row of the budget's tree, a title or a partida, as every screen that lists it draws it
/// (the sheet, the schedule, valorizado, recursos): its level's size, bold and colour, titles on
/// their band and the selected row in the selection's colour. Text sizes set on its cells win.
pub fn tree_row<E: Styled>(row: E, title: bool, depth: usize, selected: bool, cx: &App) -> E {
    let level = Level::of(title, depth);
    let style = current(cx).level(level);
    let theme = cx.theme();
    let fill = if selected {
        Some(theme.accent)
    } else if title {
        Some(super::row::title_band(cx))
    } else {
        None
    };
    let mut row = row.text_size(level.text());
    if let Some(fill) = fill {
        row = row.bg(fill);
    }
    if style.bold {
        row = row.font_semibold();
    }
    match style.tone.color(theme.mode == ThemeMode::Dark) {
        Some(tone) => row.text_color(tone),
        None => row,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_takes_the_style_of_its_level() {
        assert_eq!(Level::of(true, 1), Level::Title1);
        assert_eq!(Level::of(true, 2), Level::Title2);
        assert_eq!(Level::of(true, 3), Level::Title3);
        assert_eq!(Level::of(true, 6), Level::Title4, "deeper titles share the fourth");
        assert_eq!(Level::of(false, 2), Level::Item, "a partida under a title");
        assert_eq!(Level::of(false, 5), Level::Item, "and under subtitles: the same look");
        let style = SheetStyle::default();
        assert!(style.level(Level::Title2).bold && !style.level(Level::Item).bold);
        assert!(Level::Title1.text().0 > Level::Title3.text().0 && Level::Title3.text().0 > Level::Item.text().0, "titles write bigger");
        assert_eq!(style.level(Level::of(true, 6)).tone, Tone::Red, "deeper titles keep the fourth's colour");
        assert_eq!(style.level(Level::Item).tone, Tone::Default, "partidas in the text's colour");
        assert_eq!(Tone::Default.color(false), None, "the theme's own colour");
        assert_ne!(Tone::Blue.color(false), Tone::Blue.color(true), "lighter on the dark theme");
        assert_eq!(Tone::Red.printed(), Some([0xb9, 0x1c, 0x1c]), "printed as on the light theme");
        let printed = SheetStyle { title2: LevelStyle { tone: Tone::Green, bold: false }, ..Default::default() }.printed();
        assert_eq!(printed.level2, bix_reports::Look { color: Some([0x15, 0x80, 0x3d]), bold: false }, "reports follow the sheet");
        assert_eq!(printed.item, bix_reports::Look { color: None, bold: false });
    }

    #[test]
    fn settings_saved_before_it_existed_start_with_the_defaults() {
        let style: SheetStyle = serde_json::from_str(r#"{"title1":{"tone":"blue","bold":false}}"#).unwrap();
        assert_eq!(style.title1, LevelStyle { tone: Tone::Blue, bold: false });
        assert_eq!(style.title2, SheetStyle::default().title2);
    }
}
