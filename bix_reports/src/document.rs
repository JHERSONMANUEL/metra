//! A printed report as data: its heading, the project's lines, and blocks of tables and text
//! with the role of each row (title by level, total, pie). Nothing here knows of PDF, Excel or
//! fonts: `pdf` and `excel` give it each form.

use serde::{Serialize, Serializer, ser::SerializeMap};

use crate::page::PageSetup;

/// One printed report.
#[derive(Clone, Debug, Serialize)]
pub struct Document {
    /// The heading of its first page ("PRESUPUESTO DE OBRA").
    pub title: String,
    /// The project, at the foot of every page.
    pub project: String,
    /// The project's data under the heading: label and value.
    pub head: Vec<(String, String)>,
    pub blocks: Vec<Block>,
    pub page: Layout,
    /// How titles and partidas look, level by level.
    pub levels: Levels,
    /// The words the outputs write on their own (the page footer, a curve's columns), in the
    /// app's language.
    pub labels: Labels,
}

/// What a document's outputs write besides its own text. The app gives them in its language;
/// the default is Spanish.
#[derive(Clone, Debug, Serialize)]
pub struct Labels {
    /// The language of the text (`es`, `en`): how Typst hyphenates it.
    pub lang: String,
    /// The page footer, around the numbers: «Página» 3 «de» 12.
    pub page: String,
    pub of: String,
    /// A curve written as a table (Excel): period, % of the period, % accumulated.
    pub curve: [String; 3],
    /// The name of an Excel sheet given none.
    pub sheet: String,
}

impl Default for Labels {
    fn default() -> Self {
        Self {
            lang: "es".into(),
            page: "Página".into(),
            of: "de".into(),
            curve: ["Periodo".into(), "% del periodo".into(), "% acumulado".into()],
            sheet: "Reporte".into(),
        }
    }
}

/// How the rows of one level print: a colour (none: the text's) and bold or not.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Look {
    /// Red, green and blue.
    pub color: Option<[u8; 3]>,
    pub bold: bool,
}

/// The look of each level of a budget: titles and subtitles by depth (the fourth stands for every
/// deeper one), and partidas, the last level, all alike whatever their depth. The app gives the
/// one its sheet has; the default is the classic printed one (titles coloured in bold, partidas
/// plain). `look` is the one rule of how every row
/// prints: the template gets its answer for each style, and Excel asks it row by row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Levels {
    pub level1: Look,
    pub level2: Look,
    pub level3: Look,
    pub level4: Look,
    pub item: Look,
}

impl Default for Levels {
    fn default() -> Self {
        let title = |color| Look { color: Some(color), bold: true };
        Self { level1: title([0xc2, 0x26, 0x2d]), level2: title([0x17, 0x80, 0x4a]), level3: title([0x1e, 0x4f, 0xc0]), level4: title([0x6d, 0x28, 0xd9]), item: Look { color: None, bold: false } }
    }
}

/// The colour of the rows inside a partida: a grey that still prints and copies well.
const DETAIL: [u8; 3] = [0x5f, 0x63, 0x68];

impl Levels {
    /// How a row of `style` prints: its level's look, a detail softer, a group or a total in
    /// bold, the rest plain.
    pub fn look(&self, style: RowStyle) -> Look {
        match style {
            RowStyle::Level1 => self.level1,
            RowStyle::Level2 => self.level2,
            RowStyle::Level3 => self.level3,
            RowStyle::Level4 => self.level4,
            RowStyle::Item => self.item,
            RowStyle::Detail => Look { color: Some(DETAIL), bold: false },
            RowStyle::Group | RowStyle::Total => Look { color: None, bold: true },
            RowStyle::Plain | RowStyle::Pie => Look { color: None, bold: false },
        }
    }
}

/// For the template: the look of every style, by its name (`level1`, `detail`…).
impl Serialize for Levels {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(RowStyle::ALL.len()))?;
        for style in RowStyle::ALL {
            map.serialize_entry(&style, &self.look(style))?;
        }
        map.end()
    }
}

/// The page as the template reads it: the sheet as it is oriented and its margins, in mm, the
/// body text in points (already at the content's scale) and that scale as a factor, which the
/// template gives to every other measure of what it draws.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Layout {
    pub width: f32,
    pub height: f32,
    pub margins: [u8; 4],
    pub text: f32,
    pub scale: f32,
}

impl From<&PageSetup> for Layout {
    fn from(setup: &PageSetup) -> Self {
        let setup = setup.checked();
        let (width, height) = setup.size_mm();
        Self { width, height, margins: setup.margins.mm(), text: setup.text_size(), scale: setup.factor() }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Block {
    Table(Table),
    /// A line in bold under a table (the total in words).
    Words {
        text: String,
    },
    /// A centered title in bold between parts (the subpartidas after the partidas).
    Heading {
        text: String,
    },
    /// Lines in a fixed-width font (the fórmula polinómica as written).
    Mono {
        lines: Vec<String>,
    },
    /// A plain remark (nothing to print yet).
    Note {
        text: String,
    },
    /// The blocks after it start a new page, laid out as `page` says (another orientation, say).
    Page {
        page: Layout,
    },
    /// A chart of shares by period (the curva S): bars for each period, a line for the
    /// accumulated.
    Curve(Curve),
}

/// Shares by period, in % (0 to 100): one label, bar and point of the line per period.
#[derive(Clone, Debug, Serialize)]
pub struct Curve {
    pub title: String,
    pub labels: Vec<String>,
    pub bars: Vec<f64>,
    pub line: Vec<f64>,
}

/// Text alignment of a column.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Align {
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Column {
    pub label: String,
    /// Share of the page's width, in %; none: what the others leave.
    pub width: Option<f32>,
    pub align: Align,
}

impl Column {
    pub fn new(label: &str, width: Option<f32>, align: Align) -> Self {
        Self { label: label.to_owned(), width, align }
    }
}

/// The role of a row, which sets how it looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RowStyle {
    Plain,
    /// A title or subtitle of the first level, second, third, or fourth and deeper: each looks
    /// as its `Levels` says.
    Level1,
    Level2,
    Level3,
    Level4,
    /// A partida, in the budget and in its metrado (where it heads its rows): as `Levels::item`.
    Item,
    /// A row inside a partida (a measured line, a group of bars): softer, under its heading.
    Detail,
    /// The heading of a group that is not a title (an input type in an ACU): bold, uncoloured.
    Group,
    /// A total: bold, lined above and below.
    Total,
    /// A line of the pie de presupuesto, under the direct cost.
    Pie,
}

impl RowStyle {
    pub const ALL: [Self; 10] = [Self::Plain, Self::Level1, Self::Level2, Self::Level3, Self::Level4, Self::Item, Self::Detail, Self::Group, Self::Total, Self::Pie];

    /// The title style of a depth (1 = first level).
    pub fn level(depth: usize) -> Self {
        match depth {
            0 | 1 => Self::Level1,
            2 => Self::Level2,
            3 => Self::Level3,
            _ => Self::Level4,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Cell {
    pub text: String,
    /// Columns it takes.
    pub span: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Row {
    pub style: RowStyle,
    pub cells: Vec<Cell>,
    /// Its bar on the table's timeline, if it has one.
    pub bar: Option<Bar>,
}

/// A bar on a timeline (a Gantt): where it starts and ends, as shares of the timeline (0 to 1).
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Bar {
    pub from: f64,
    pub to: f64,
    /// On the ruta crítica: drawn darker.
    pub critical: bool,
    /// A title's: a thin bar over what it holds.
    pub summary: bool,
    /// Avance real, 0 to 100 %: a line along the bar.
    pub progress: f64,
}

/// A column of bars after a table's columns (a Gantt): its share of an A4 across (on a larger
/// sheet it takes all the width the columns leave) and the marks
/// along it (the months), as shares of the timeline with their labels.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Timeline {
    pub width: f32,
    pub ticks: Vec<Tick>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Tick {
    pub at: f64,
    /// Empty: a line without a label (many months crowd).
    pub label: String,
}

impl Row {
    /// One cell per column.
    pub fn new(style: RowStyle, cells: impl IntoIterator<Item = String>) -> Self {
        Self { style, cells: cells.into_iter().map(|text| Cell { text, span: 1 }).collect(), bar: None }
    }

    /// A first cell that takes `span` columns, then one per column.
    pub fn spanning(style: RowStyle, first: String, span: usize, rest: impl IntoIterator<Item = String>) -> Self {
        let mut row = Self::new(style, rest);
        row.cells.insert(0, Cell { text: first, span });
        row
    }

    /// The texts of its cells, for tests and lookups.
    pub fn texts(&self) -> Vec<&str> {
        self.cells.iter().map(|cell| cell.text.as_str()).collect()
    }
}

/// A line above a table: a bold label, a short value and a longer text (the partida of an ACU).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Intro {
    pub label: String,
    pub value: String,
    pub text: String,
    /// How the text looks: a partida's (`Item`) as the partidas do, the rest plain.
    pub style: RowStyle,
}

#[derive(Clone, Debug, Serialize)]
pub struct Table {
    pub intro: Vec<Intro>,
    pub columns: Vec<Column>,
    pub rows: Vec<Row>,
    /// Kept on one page (an ACU), unless it is longer than a page.
    pub together: bool,
    /// A column of bars after the others: each row's `bar` (the Gantt of the programación).
    pub timeline: Option<Timeline>,
}

impl Table {
    pub fn new(columns: Vec<Column>) -> Self {
        Self { intro: Vec::new(), columns, rows: Vec::new(), together: false, timeline: None }
    }
}

impl Document {
    /// An empty document laid out as `setup` says.
    pub fn new(title: &str, project: &str, setup: &PageSetup) -> Self {
        Self { title: title.to_owned(), project: project.to_owned(), head: Vec::new(), blocks: Vec::new(), page: setup.into(), levels: Levels::default(), labels: Labels::default() }
    }

    /// The blocks added after this start a new page laid out as `setup` says: a report whose parts
    /// need different orientations (a landscape table after portrait ones).
    pub fn new_page(&mut self, setup: &PageSetup) {
        self.blocks.push(Block::Page { page: setup.into() });
    }

    /// The same document on other paper.
    pub fn laid_out(mut self, setup: &PageSetup) -> Self {
        self.page = setup.into();
        self
    }

    /// Every table of the document, for tests.
    pub fn tables(&self) -> impl Iterator<Item = &Table> {
        self.blocks.iter().filter_map(|block| match block {
            Block::Table(table) => Some(table),
            _ => None,
        })
    }

    /// Whether a row has exactly these cells, in some table, for tests.
    pub fn has_row(&self, cells: &[&str]) -> bool {
        self.tables().flat_map(|table| &table.rows).any(|row| row.texts() == cells)
    }
}
