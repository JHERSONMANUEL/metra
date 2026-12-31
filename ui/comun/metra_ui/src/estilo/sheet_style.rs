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

use super::medidas::SHEET_TEXT;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Minimum and maximum extra size (in points/steps) for subtitles (levels 2–4).
/// Level 1 (topmost title) is always automatically +1 larger than the other titles.
pub const TITLE_SIZE_MIN: i8 = 0;
pub const TITLE_SIZE_MAX: i8 = 4;

fn default_title_size() -> i8 {
    1
}

/// The colours offered: quick presets plus any custom RGB colour chosen from the palette or hex.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tone {
    /// The theme's own text colour.
    #[default]
    Default,
    Red,
    Green,
    Blue,
    Magenta,
    Violet,
    Maroon,
    Orange,
    Gray,
    /// Any custom RGB colour (`[r, g, b]`), serialized as `"#rrggbb"`.
    Custom([u8; 3]),
}

impl Serialize for Tone {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match *self {
            Self::Custom([r, g, b]) => serializer.serialize_str(&format!("#{r:02x}{g:02x}{b:02x}")),
            named => serializer.serialize_str(named.key()),
        }
    }
}

impl<'de> Deserialize<'de> for Tone {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        let s = raw.trim().to_ascii_lowercase();
        Ok(match s.as_str() {
            "default" => Self::Default,
            "red" => Self::Red,
            "green" => Self::Green,
            "blue" => Self::Blue,
            "magenta" => Self::Magenta,
            "violet" => Self::Violet,
            "maroon" => Self::Maroon,
            "orange" => Self::Orange,
            "gray" => Self::Gray,
            _ => Self::parse_hex(&s).map(Self::Custom).unwrap_or(Self::Default),
        })
    }
}

impl Tone {
    /// Quick-access named tones shown directly in each level row.
    pub const ALL: [Self; 9] = [
        Self::Default,
        Self::Red,
        Self::Green,
        Self::Blue,
        Self::Magenta,
        Self::Violet,
        Self::Maroon,
        Self::Orange,
        Self::Gray,
    ];

    /// Extended 24-colour palette for picking any specific colour without typing hex.
    pub const PALETTE: [[u8; 3]; 24] = [
        [0xdc, 0x00, 0x00], [0xb9, 0x1c, 0x1c], [0xe1, 0x1d, 0x48], [0x88, 0x13, 0x37],
        [0xea, 0x58, 0x0c], [0xc2, 0x41, 0x0c], [0xd9, 0x77, 0x06], [0xa1, 0x62, 0x07],
        [0x00, 0x80, 0x00], [0x15, 0x80, 0x3d], [0x04, 0x78, 0x57], [0x0f, 0x76, 0x6e],
        [0x03, 0x69, 0xa1], [0x00, 0x00, 0xee], [0x1d, 0x4e, 0xd8], [0x1e, 0x3a, 0x8a],
        [0x43, 0x38, 0xca], [0x6d, 0x28, 0xd9], [0x7e, 0x22, 0xce], [0xa2, 0x1c, 0xaf],
        [0xe0, 0x00, 0xd0], [0xbe, 0x18, 0x5d], [0x4b, 0x55, 0x63], [0x11, 0x18, 0x27],
    ];

    /// Parses `#RRGGBB` or `RRGGBB` into `[r, g, b]`.
    pub fn parse_hex(text: &str) -> Option<[u8; 3]> {
        let hex = text.trim().strip_prefix('#').unwrap_or(text.trim());
        if hex.len() != 6 || !hex.is_ascii() {
            return None;
        }
        let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
        let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
        let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
        Some([r, g, b])
    }

    /// `#RRGGBB` string for display in inputs; `None` for `Default`.
    pub fn hex_string(self) -> Option<String> {
        self.printed().map(|[r, g, b]| format!("#{r:02X}{g:02X}{b:02X}"))
    }

    /// Its key: what its text is named after.
    pub fn key(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Red => "red",
            Self::Green => "green",
            Self::Blue => "blue",
            Self::Magenta => "magenta",
            Self::Violet => "violet",
            Self::Maroon => "maroon",
            Self::Orange => "orange",
            Self::Gray => "gray",
            Self::Custom(_) => "custom",
        }
    }

    /// Its colour on the light theme and on the dark one; none for the theme's own.
    fn hex(self) -> Option<(u32, u32)> {
        Some(match self {
            Self::Default => return None,
            Self::Red => (0xdc0000, 0xff5c5c),
            Self::Green => (0x008000, 0x4ade80),
            Self::Blue => (0x0000ee, 0x60a5fa),
            Self::Magenta => (0xe000d0, 0xf472b6),
            Self::Violet => (0x6d28d9, 0xa78bfa),
            Self::Maroon => (0x881337, 0xfb7185),
            Self::Orange => (0xc2410c, 0xfb923c),
            Self::Gray => (0x4b5563, 0x9ca3af),
            Self::Custom([r, g, b]) => {
                let light = ((r as u32) << 16) | ((g as u32) << 8) | (b as u32);
                // Keep dark-mode legibility if the user picked a very dark colour.
                let luma = (u32::from(r) * 299 + u32::from(g) * 587 + u32::from(b) * 114) / 1000;
                let dark = if luma < 96 {
                    let lift = |c: u8| c.saturating_add(((255 - c) as u32 * 45 / 100) as u8);
                    ((lift(r) as u32) << 16) | ((lift(g) as u32) << 8) | (lift(b) as u32)
                } else {
                    light
                };
                (light, dark)
            }
        })
    }

    /// The colour to write with, lighter on the dark theme; none for the theme's own.
    pub fn color(self, dark: bool) -> Option<Hsla> {
        self.hex().map(|(light, on_dark)| rgb(if dark { on_dark } else { light }).into())
    }

    /// The colour it prints with: the light theme's, on white paper; none for the text's.
    pub fn printed(self) -> Option<[u8; 3]> {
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
    #[serde(default)]
    pub underline: bool,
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

    /// The default text size for this level (used when no custom `SheetStyle` is supplied).
    pub fn text(self) -> Rems {
        SheetStyle::default().text_size(self)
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

/// The whole sheet's look. Classic budget hierarchy by default:
/// - Level 1 (`01`): Red, bold, underlined, automatically +1 larger than deeper titles.
/// - Level 2 (`01.01`): Green, bold.
/// - Level 3 (`01.01.01`): Blue, bold.
/// - Level 4+ (`01.01.01.01`): Magenta, bold.
/// - Partidas: Theme text colour, regular.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SheetStyle {
    pub title1: LevelStyle,
    pub title2: LevelStyle,
    pub title3: LevelStyle,
    pub title4: LevelStyle,
    pub item: LevelStyle,
    /// Extra size (in points/steps, `0..=4`) for subtitles (levels 2–4) relative to partidas.
    /// Level 1 is always automatically `title_size + 1`.
    #[serde(default = "default_title_size")]
    pub title_size: i8,
}

impl Default for SheetStyle {
    fn default() -> Self {
        let sub = |tone| LevelStyle { tone, bold: true, underline: false };
        Self {
            title1: LevelStyle { tone: Tone::Red, bold: true, underline: true },
            title2: sub(Tone::Green),
            title3: sub(Tone::Blue),
            title4: sub(Tone::Magenta),
            item: LevelStyle { tone: Tone::Default, bold: false, underline: false },
            title_size: default_title_size(),
        }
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

    pub fn level_mut(&mut self, level: Level) -> &mut LevelStyle {
        match level {
            Level::Title1 => &mut self.title1,
            Level::Title2 => &mut self.title2,
            Level::Title3 => &mut self.title3,
            Level::Title4 => &mut self.title4,
            Level::Item => &mut self.item,
        }
    }

    /// Size delta in points for `level` relative to partidas (`0` for partidas, `title_size` for
    /// subtitles, and always `title_size + 1` for the topmost title level).
    #[inline]
    pub fn size_delta(&self, level: Level) -> i8 {
        let sub = self.title_size.clamp(TITLE_SIZE_MIN, TITLE_SIZE_MAX);
        match level {
            Level::Title1 => sub + 1,
            Level::Title2 | Level::Title3 | Level::Title4 => sub,
            Level::Item => 0,
        }
    }

    /// Screen text size in `Rems` for `level`, scaling smoothly with the user's base font size.
    #[inline]
    pub fn text_size(&self, level: Level) -> Rems {
        Rems(SHEET_TEXT + f32::from(self.size_delta(level)) * 0.0625)
    }
}

/// One look for the whole app: every screen that lists the budget's tree reads it from here.
impl Global for SheetStyle {}

/// The look chosen in Settings (Metra's own until Home sets it at start).
pub fn current(cx: &App) -> SheetStyle {
    cx.try_global::<SheetStyle>().copied().unwrap_or_default()
}

/// Takes a new look and redraws every window with it. Saving it is the caller's.
pub fn set(style: SheetStyle, cx: &mut App) {
    cx.set_global(style);
    cx.refresh_windows();
}

/// A row of the budget's tree, a title or a partida, as every screen that lists it draws it
/// (the sheet, the schedule, valorizado, recursos): its level's size, bold, underline and colour,
/// titles on their band and the selected row in the selection's colour. Text sizes set on its cells win.
pub fn tree_row<E: Styled>(row: E, title: bool, depth: usize, selected: bool, cx: &App) -> E {
    let level = Level::of(title, depth);
    let sheet = current(cx);
    let style = sheet.level(level);
    let theme = cx.theme();
    let fill = if selected {
        Some(theme.accent)
    } else if title {
        Some(super::row::title_band(cx))
    } else {
        None
    };
    let mut row = row.text_size(sheet.text_size(level));
    if let Some(fill) = fill {
        row = row.bg(fill);
    }
    if style.bold {
        row = row.font_semibold();
    }
    if style.underline {
        row = row.underline();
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
        assert_eq!(style.title1, LevelStyle { tone: Tone::Red, bold: true, underline: true });
        assert_eq!(style.title2, LevelStyle { tone: Tone::Green, bold: true, underline: false });
        assert_eq!(style.title3, LevelStyle { tone: Tone::Blue, bold: true, underline: false });
        assert_eq!(style.title4, LevelStyle { tone: Tone::Magenta, bold: true, underline: false });
        assert_eq!(style.item, LevelStyle { tone: Tone::Default, bold: false, underline: false });
        assert!(style.size_delta(Level::Title1) == style.size_delta(Level::Title2) + 1, "topmost title always 1 pt larger");
        assert!(style.text_size(Level::Title1).0 > style.text_size(Level::Title2).0 && style.text_size(Level::Title2).0 > style.text_size(Level::Item).0);
        assert_eq!(Tone::Default.color(false), None, "the theme's own colour");
        assert_ne!(Tone::Blue.color(false), Tone::Blue.color(true), "lighter on the dark theme");
        assert_eq!(Tone::Red.printed(), Some([0xdc, 0x00, 0x00]), "printed as on the light theme");
        assert_eq!(Tone::parse_hex("#1a2b3c"), Some([0x1a, 0x2b, 0x3c]));
        let custom: Tone = serde_json::from_str("\"#1a2b3c\"").unwrap();
        assert_eq!(custom, Tone::Custom([0x1a, 0x2b, 0x3c]));
        assert_eq!(serde_json::to_string(&custom).unwrap(), "\"#1a2b3c\"");
    }

    #[test]
    fn settings_saved_before_it_existed_start_with_the_defaults() {
        let style: SheetStyle = serde_json::from_str(r#"{"title1":{"tone":"blue","bold":false}}"#).unwrap();
        assert_eq!(style.title1, LevelStyle { tone: Tone::Blue, bold: false, underline: false });
        assert_eq!(style.title2, SheetStyle::default().title2);
        assert_eq!(style.title_size, 1);
    }
}
