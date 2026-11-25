//! How a document is laid on paper, and what an app remembers of how it prints.

use serde::{Deserialize, Serialize};

/// Paper sizes offered: the office ones (reports go on A4, some on A3) and the large sheets of
/// plans and schedules (a Gantt chart on A1 or A0, or the ANSI and Arch sheets of a plotter).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Paper {
    #[default]
    A4,
    A3,
    A5,
    B5,
    B4,
    Letter,
    Legal,
    Tabloid,
    A2,
    A1,
    A0,
    AnsiC,
    AnsiD,
    AnsiE,
    ArchD,
    ArchE,
    /// Any other sheet, by its measures in mm as held upright (a plotter's roll cut to length).
    Custom {
        width: u16,
        height: u16,
    },
}

impl Paper {
    /// The ISO sheets an app offers first, from the usual one up.
    pub const COMMON: [Self; 5] = [Self::A4, Self::A3, Self::A2, Self::A1, Self::A0];

    /// Office sizes first, then the large sheets (`is_large`), each group by size.
    pub const ALL: [Self; 16] =
        [Self::A5, Self::B5, Self::A4, Self::Letter, Self::Legal, Self::B4, Self::A3, Self::Tabloid, Self::A2, Self::AnsiC, Self::A1, Self::AnsiD, Self::ArchD, Self::A0, Self::AnsiE, Self::ArchE];

    /// Width and height in mm, portrait.
    pub const fn size_mm(self) -> (f32, f32) {
        match self {
            Self::A0 => (841., 1189.),
            Self::A1 => (594., 841.),
            Self::A2 => (420., 594.),
            Self::A3 => (297., 420.),
            Self::A4 => (210., 297.),
            Self::A5 => (148., 210.),
            Self::B4 => (250., 353.),
            Self::B5 => (176., 250.),
            Self::Letter => (215.9, 279.4),
            Self::Legal => (215.9, 355.6),
            Self::Tabloid => (279.4, 431.8),
            Self::AnsiC => (431.8, 558.8),
            Self::AnsiD => (558.8, 863.6),
            Self::AnsiE => (863.6, 1117.6),
            Self::ArchD => (609.6, 914.4),
            Self::ArchE => (914.4, 1219.2),
            Self::Custom { width, height } => (width as f32, height as f32),
        }
    }

    /// Its key in settings and in the app's texts.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::A0 => "a0",
            Self::A1 => "a1",
            Self::A2 => "a2",
            Self::A3 => "a3",
            Self::A4 => "a4",
            Self::A5 => "a5",
            Self::B4 => "b4",
            Self::B5 => "b5",
            Self::Letter => "letter",
            Self::Legal => "legal",
            Self::Tabloid => "tabloid",
            Self::AnsiC => "ansic",
            Self::AnsiD => "ansid",
            Self::AnsiE => "ansie",
            Self::ArchD => "archd",
            Self::ArchE => "arche",
            Self::Custom { .. } => "custom",
        }
    }

    /// The name it goes by everywhere; Letter, Legal and Tabloid have one per language
    /// (`print.paper_*`).
    pub const fn name(self) -> &'static str {
        match self {
            Self::A0 => "A0",
            Self::A1 => "A1",
            Self::A2 => "A2",
            Self::A3 => "A3",
            Self::A4 => "A4",
            Self::A5 => "A5",
            Self::B4 => "B4",
            Self::B5 => "B5",
            Self::Letter => "Letter",
            Self::Legal => "Legal",
            Self::Tabloid => "Tabloid",
            Self::AnsiC => "ANSI C",
            Self::AnsiD => "ANSI D",
            Self::AnsiE => "ANSI E",
            Self::ArchD => "Arch D",
            Self::ArchE => "Arch E",
            Self::Custom { .. } => "Custom",
        }
    }

    /// Larger than A3: a plotter's sheet, for plans and schedules.
    pub const fn is_large(self) -> bool {
        self.size_mm().1 > 432.
    }
}

/// White space around the printed area.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Margins {
    #[default]
    Normal,
    Narrow,
    Wide,
    /// Top, right, bottom, left in mm.
    Custom([u8; 4]),
}

impl Margins {
    /// The ones with a name.
    pub const ALL: [Self; 3] = [Self::Normal, Self::Narrow, Self::Wide];

    /// Top, right, bottom, left in mm; the bottom keeps room for the page number.
    pub const fn mm(self) -> [u8; 4] {
        match self {
            Self::Normal => [14, 12, 16, 12],
            Self::Narrow => [8, 7, 12, 7],
            Self::Wide => [20, 20, 22, 25],
            Self::Custom(mm) => mm,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Narrow => "narrow",
            Self::Wide => "wide",
            Self::Custom(_) => "custom",
        }
    }
}

/// The sheet and how a document is written on it: paper, orientation, margins, the size of its
/// text and the scale of everything drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PageSetup {
    pub paper: Paper,
    pub landscape: bool,
    pub margins: Margins,
    /// Size of the body text in points (`TEXT_SIZES`); titles and notes follow it.
    pub text_pt: u8,
    /// Scale of the content in % (`SCALES`): text, cell padding and, in a chart, its bars. The
    /// sheet and its margins stay, so 75 % puts more on each page.
    pub scale: u16,
}

impl Default for PageSetup {
    fn default() -> Self {
        Self { paper: Paper::default(), landscape: false, margins: Margins::default(), text_pt: Self::TEXT_PT, scale: 100 }
    }
}

impl PageSetup {
    /// The text size reports are designed with.
    pub const TEXT_PT: u8 = 9;
    /// Text sizes a document stays readable and printable with, in points.
    pub const TEXT_SIZES: std::ops::RangeInclusive<u8> = 5..=24;
    /// Scales accepted, in %.
    pub const SCALES: std::ops::RangeInclusive<u16> = 25..=400;

    /// The most of a sheet's side one margin may take: the two together leave room to write.
    pub const MOST_MARGIN: f32 = 0.3;

    /// The largest margin, in mm, at the sides (left, right) and at the ends (top, bottom) of
    /// this sheet as it is oriented.
    pub fn most_margins(&self) -> (u8, u8) {
        let (width, height) = self.size_mm();
        // A sheet wider than 850 mm stops at what a `u8` holds.
        ((width * Self::MOST_MARGIN) as u8, (height * Self::MOST_MARGIN) as u8)
    }

    /// The text size, the scale and margins of any measure within what is accepted (what is
    /// typed, or a file edited by hand, may say anything).
    pub fn checked(mut self) -> Self {
        self.text_pt = self.text_pt.clamp(*Self::TEXT_SIZES.start(), *Self::TEXT_SIZES.end());
        self.scale = self.scale.clamp(*Self::SCALES.start(), *Self::SCALES.end());
        // A custom sheet edited by hand to 0 (or a few mm) would print blank pages: at least a
        // business card's size.
        if let Paper::Custom { width, height } = self.paper {
            self.paper = Paper::Custom { width: width.max(50), height: height.max(50) };
        }
        if let Margins::Custom([top, right, bottom, left]) = self.margins {
            let (sides, ends) = self.most_margins();
            self.margins = Margins::Custom([top.min(ends), right.min(sides), bottom.min(ends), left.min(sides)]);
        }
        self
    }

    /// The scale as a factor: 0.75 for 75 %.
    pub fn factor(&self) -> f32 {
        f32::from(self.checked().scale) / 100.
    }

    /// The body text as written, in points: its size at the content's scale.
    pub fn text_size(&self) -> f32 {
        f32::from(self.checked().text_pt) * self.factor()
    }

    /// Width and height of the sheet in mm, as it is oriented.
    pub const fn size_mm(&self) -> (f32, f32) {
        let (width, height) = self.paper.size_mm();
        if self.landscape { (height, width) } else { (width, height) }
    }
}

/// How documents are printed, as an app remembers it between sessions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PrintSettings {
    pub page: PageSetup,
    /// The printer; none: the computer's default one.
    pub printer: Option<String>,
    pub copies: u16,
}

impl Default for PrintSettings {
    fn default() -> Self {
        Self { page: PageSetup::default(), printer: None, copies: 1 }
    }
}

/// Parses a human-entered page range string (e.g. `"1-3, 5, 8-10"`) into sorted, deduplicated
/// 0-based page indices within `0..total`. Empty input returns all pages `0..total`.
pub fn parse_page_ranges(input: &str, total: usize) -> Vec<usize> {
    if total == 0 {
        return Vec::new();
    }
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return (0..total).collect();
    }
    let mut picked = Vec::new();
    for part in trimmed.split([',', ';']) {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if let Some((a, b)) = part.split_once('-') {
            let Ok(start) = a.trim().parse::<usize>() else { continue };
            let Ok(end) = b.trim().parse::<usize>() else { continue };
            let (lo, hi) = if start <= end { (start, end) } else { (end, start) };
            for p in lo.max(1)..=hi.min(total) {
                picked.push(p - 1);
            }
        } else if let Ok(p) = part.parse::<usize>()
            && (1..=total).contains(&p)
        {
            picked.push(p - 1);
        }
    }
    picked.sort_unstable();
    picked.dedup();
    picked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_settings_read_back_and_old_files_take_defaults() {
        let settings = PrintSettings { page: PageSetup { paper: Paper::A3, landscape: true, margins: Margins::Narrow, text_pt: 11, scale: 75 }, printer: Some("Epson L3250".into()), copies: 2 };
        let text = serde_json::to_string(&settings).unwrap();
        assert_eq!(serde_json::from_str::<PrintSettings>(&text).unwrap(), settings);
        assert_eq!(serde_json::from_str::<PrintSettings>("{}").unwrap(), PrintSettings::default());
        assert_eq!(serde_json::from_str::<PrintSettings>(r#"{"page":{"paper":"letter"}}"#).unwrap().page.paper, Paper::Letter);
        assert_eq!(PrintSettings::default().copies, 1);
    }

    #[test]
    fn every_paper_is_offered_once_and_saved_by_its_key() {
        let mut keys: Vec<&str> = Paper::ALL.iter().map(|paper| paper.as_str()).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), Paper::ALL.len());
        for paper in Paper::ALL {
            let (width, height) = paper.size_mm();
            assert!(width < height, "{}: portrait", paper.name());
            let saved = format!(r#"{{"paper":"{}"}}"#, paper.as_str());
            assert_eq!(serde_json::from_str::<PageSetup>(&saved).unwrap().paper, paper);
        }
        // The large sheets come last, after every office size.
        let first_large = Paper::ALL.iter().position(|paper| paper.is_large()).unwrap();
        assert!(Paper::ALL[first_large..].iter().all(|paper| paper.is_large()));
        assert_eq!(Paper::ALL[first_large], Paper::A2);
        assert_eq!(PageSetup { paper: Paper::A1, landscape: true, ..Default::default() }.size_mm(), (841., 594.));
        assert!(Paper::COMMON.iter().all(|paper| Paper::ALL.contains(paper)));
    }

    #[test]
    fn a_sheet_and_margins_of_any_measure_are_saved_too() {
        let setup = PageSetup { paper: Paper::Custom { width: 914, height: 2500 }, landscape: true, margins: Margins::Custom([10, 5, 12, 30]), ..Default::default() };
        assert_eq!(setup.size_mm(), (2500., 914.));
        assert_eq!(setup.margins.mm(), [10, 5, 12, 30]);
        assert!(setup.paper.is_large());
        let text = serde_json::to_string(&setup).unwrap();
        assert_eq!(serde_json::from_str::<PageSetup>(&text).unwrap(), setup);
    }

    #[test]
    fn text_and_scale_start_as_designed_and_stay_within_reason() {
        let setup = PageSetup::default();
        assert_eq!((setup.text_pt, setup.scale), (9, 100));
        assert_eq!((setup.text_size(), setup.factor()), (9., 1.));
        // Settings that leave them out, and ones edited by hand.
        assert_eq!(serde_json::from_str::<PageSetup>(r#"{"paper":"a3"}"#).unwrap().text_pt, 9);
        let wild: PageSetup = serde_json::from_str(r#"{"text_pt":200,"scale":1}"#).unwrap();
        assert_eq!((wild.checked().text_pt, wild.checked().scale), (24, 25));
        // Margins that would leave no room to write: each stops at 30 % of its side (A4: 63, 89).
        let narrow = PageSetup { margins: Margins::Custom([200, 200, 10, 5]), ..Default::default() }.checked();
        assert_eq!(narrow.margins.mm(), [89, 63, 10, 5]);
        assert_eq!(PageSetup { landscape: true, ..Default::default() }.most_margins(), (89, 63));
        let small = PageSetup { text_pt: 10, scale: 75, ..Default::default() };
        assert_eq!((small.text_size(), small.factor()), (7.5, 0.75));
    }
}
