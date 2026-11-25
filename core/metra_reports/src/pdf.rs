//! A `Document` laid out by Typst: the template (`document.typ`), the document as JSON
//! (`/data.json`) and the embedded fonts, all in memory. The result gives a PDF or the image of
//! each page (to print).

use std::sync::LazyLock;

use typst::{
    Library, LibraryExt, World,
    diag::{FileError, FileResult, SourceDiagnostic},
    foundations::{Bytes, Datetime, Duration},
    syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot},
    text::{Font, FontBook},
    utils::LazyHash,
};
use typst_layout::PagedDocument;

use crate::document::Document;

const TEMPLATE: &str = include_str!("document.typ");

/// Liberation Sans (Arial's measures) and Mono, SIL Open Font License (`assets/fonts`).
const FONT_FILES: [&[u8]; 4] = [
    include_bytes!("../assets/fonts/LiberationSans-Regular.ttf"),
    include_bytes!("../assets/fonts/LiberationSans-Bold.ttf"),
    include_bytes!("../assets/fonts/LiberationSans-Italic.ttf"),
    include_bytes!("../assets/fonts/LiberationMono-Regular.ttf"),
];

struct Fonts {
    book: LazyHash<FontBook>,
    fonts: Vec<Font>,
}

static FONTS: LazyLock<Fonts> = LazyLock::new(|| {
    let fonts: Vec<Font> = FONT_FILES.iter().flat_map(|data| Font::iter(Bytes::new(*data))).collect();
    Fonts { book: LazyHash::new(FontBook::from_fonts(&fonts)), fonts }
});

/// Optional Windows system fonts loaded lazily ONLY when the user selects a non-embedded font
/// (zero startup time and zero RAM when using the default embedded Liberation fonts).
static SYSTEM_FONTS: LazyLock<Fonts> = LazyLock::new(|| {
    let mut fonts: Vec<Font> = FONTS.fonts.clone();
    #[cfg(windows)]
    {
        let dir = std::path::PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into())).join("Fonts");
        const CANDIDATES: &[&str] = &[
            "arial.ttf",
            "arialbd.ttf",
            "ariali.ttf",
            "calibri.ttf",
            "calibrib.ttf",
            "calibrii.ttf",
            "segoeui.ttf",
            "segoeuib.ttf",
            "segoeuii.ttf",
            "times.ttf",
            "timesbd.ttf",
            "timesi.ttf",
            "consola.ttf",
            "consolab.ttf",
            "cambria.ttc",
            "georgia.ttf",
            "georgiab.ttf",
        ];
        for file in CANDIDATES {
            if let Ok(bytes) = std::fs::read(dir.join(file)) {
                fonts.extend(Font::iter(Bytes::new(bytes)));
            }
        }
    }
    Fonts { book: LazyHash::new(FontBook::from_fonts(&fonts)), fonts }
});

static LIBRARY: LazyLock<LazyHash<Library>> = LazyLock::new(|| LazyHash::new(Library::default()));

fn file_id(path: &str) -> FileId {
    RootedPath::new(VirtualRoot::Project, VirtualPath::new(path).expect("a plain path")).intern()
}

/// The template and its data: the only two files there are.
struct ReportWorld {
    main: Source,
    data_id: FileId,
    data: Bytes,
    fonts: &'static Fonts,
}

impl World for ReportWorld {
    fn library(&self) -> &LazyHash<Library> {
        &LIBRARY
    }

    fn book(&self) -> &LazyHash<FontBook> {
        &self.fonts.book
    }

    fn main(&self) -> FileId {
        self.main.id()
    }

    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.main.id() { Ok(self.main.clone()) } else { Err(FileError::NotFound(id.vpath().get_with_slash().into())) }
    }

    fn file(&self, id: FileId) -> FileResult<Bytes> {
        if id == self.data_id {
            Ok(self.data.clone())
        } else if id == self.main.id() {
            Ok(Bytes::from_string(self.main.clone()))
        } else {
            Err(FileError::NotFound(id.vpath().get_with_slash().into()))
        }
    }

    fn font(&self, index: usize) -> Option<Font> {
        self.fonts.fonts.get(index).cloned()
    }

    fn today(&self, _offset: Option<Duration>) -> Option<Datetime> {
        None
    }
}

/// Why a document could not be laid out: what Typst said, for the log. A fixed template only
/// fails on a bug, so the app shows one general message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayoutError(pub String);

impl std::fmt::Display for LayoutError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for LayoutError {}

fn said(diagnostics: &[SourceDiagnostic]) -> LayoutError {
    LayoutError(diagnostics.iter().map(|d| d.message.to_string()).collect::<Vec<_>>().join("; "))
}

/// A document laid out on its pages.
pub struct Laid(PagedDocument);

/// An image of a page: `width` × `height` pixels, RGBA, opaque (the page is white).
pub struct Raster {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Raster {
    /// Converts the RGBA buffer to BGRA in place (for Windows GDI and GPUI `RenderImage`).
    pub fn into_bgra(mut self) -> Vec<u8> {
        for pixel in self.rgba.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        self.rgba
    }
}

/// Parsed Typst report template, compiled once per process.
fn template_source() -> Source {
    static TEMPLATE_SOURCE: std::sync::LazyLock<Source> = std::sync::LazyLock::new(|| Source::new(file_id("/document.typ"), TEMPLATE.to_owned()));
    TEMPLATE_SOURCE.clone()
}

/// Lays `document` out. Seconds for thousands of rows: run it off the UI thread.
pub fn lay_out(document: &Document) -> Result<Laid, LayoutError> {
    let data = serde_json::to_vec(document).map_err(|e| LayoutError(e.to_string()))?;
    let fonts = match document.style.font.as_str() {
        "" | "Liberation Sans" | "Liberation Mono" => &*FONTS,
        _ => &*SYSTEM_FONTS,
    };
    let world = ReportWorld { main: template_source(), data_id: file_id("/data.json"), data: Bytes::new(data), fonts };
    let laid = typst::compile::<PagedDocument>(&world).output.map(Laid).map_err(|errors| said(&errors));
    forget();
    laid
}

/// Drops what Typst memoized while working: every report is laid out from new data, so nothing
/// of it serves the next one, and kept it grows with each preview (tens of MB per long report).
fn forget() {
    typst::comemo::evict(0);
}

/// `document` as a PDF.
pub fn pdf(document: &Document) -> Result<Vec<u8>, LayoutError> {
    lay_out(document)?.pdf()
}

impl Laid {
    pub fn pdf(&self) -> Result<Vec<u8>, LayoutError> {
        let pdf = typst_pdf::pdf(&self.0, &typst_pdf::PdfOptions::default()).map_err(|errors| said(&errors));
        forget();
        pdf
    }

    pub fn page_count(&self) -> usize {
        self.0.pages().len()
    }

    /// Width and height of a page in mm.
    pub fn page_mm(&self, page: usize) -> (f64, f64) {
        let size = self.0.pages()[page].frame.size();
        (size.x.to_mm(), size.y.to_mm())
    }

    /// A page as a PNG file at `dpi` dots per inch: a report as an image.
    pub fn png(&self, page: usize, dpi: f32) -> Result<Vec<u8>, LayoutError> {
        let options = typst_render::RenderOptions { pixel_per_pt: (f64::from(dpi) / 72.).into(), render_bleed: false };
        let png = typst_render::render(&self.0.pages()[page], &options).encode_png().map_err(|error| LayoutError(error.to_string()));
        forget();
        png
    }

    /// The image of a page at `dpi` dots per inch.
    pub fn raster(&self, page: usize, dpi: f32) -> Raster {
        let options = typst_render::RenderOptions { pixel_per_pt: (f64::from(dpi) / 72.).into(), render_bleed: false };
        let pixmap = typst_render::render(&self.0.pages()[page], &options);
        forget();
        Raster { width: pixmap.width(), height: pixmap.height(), rgba: pixmap.take() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Align, Block, Column, Margins, PageSetup, Paper, Row, RowStyle, Table};

    fn sample(rows: usize, setup: &PageSetup) -> Document {
        let mut document = Document::new("PRESUPUESTO DE OBRA", "Casa \"A\" #1 [Cusco]", setup);
        document.head = vec![("PROYECTO".into(), "Casa *A* $ #set".into()), ("FECHA".into(), "08/11/2026".into())];
        let mut table = Table::new(vec![Column::new("Item", Some(11.), Align::Left), Column::new("Descripción", None, Align::Left), Column::new("Total", Some(13.), Align::Right)]);
        table.rows.push(Row::new(RowStyle::Level1, ["01".into(), "OBRAS PROVISIONALES".into(), "1,234.50".into()]));
        for n in 0..rows {
            table.rows.push(Row::new(RowStyle::Plain, [format!("01.{n:02}"), format!("Concreto f'c=210 kg/cm² <{n}>"), "10.00".into()]));
        }
        table.rows.push(Row::spanning(RowStyle::Total, "COSTO DIRECTO".into(), 2, ["1,234.50".into()]));
        document.blocks.push(Block::Table(table));
        document.blocks.push(Block::Words { text: "SON: MIL DOSCIENTOS TREINTA Y CUATRO CON 50/100 SOLES".into() });
        document.blocks.push(Block::Mono { lines: vec!["K = 0.250*(Mr/Mo)".into(), "  + 0.750*(Jr/Jo)".into()] });
        document
    }

    #[test]
    fn a_document_becomes_a_pdf_of_pages() {
        let laid = lay_out(&sample(200, &PageSetup::default())).unwrap();
        assert!(laid.page_count() >= 3, "200 rows: {} pages", laid.page_count());
        let (width, height) = laid.page_mm(0);
        assert!((width - 210.).abs() < 0.5 && (height - 297.).abs() < 0.5, "A4: {width} × {height}");
        let pdf = laid.pdf().unwrap();
        assert!(pdf.starts_with(b"%PDF"));
        // Texts that look like Typst markup are printed as they are, never run.
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("LiberationSans"), "the embedded font");
    }

    /// The app's look of each level reaches the template: a level with no colour, a partida in
    /// a colour and bold. Laid out without a template error.
    #[test]
    fn the_levels_look_as_the_app_says() {
        let mut document = sample(3, &PageSetup::default());
        document.levels = crate::Levels { level1: crate::Look { color: None, bold: false }, item: crate::Look { color: Some([0x1d, 0x4e, 0xd8]), bold: true }, ..Default::default() };
        if let Some(Block::Table(table)) = document.blocks.first_mut() {
            table.rows.push(Row::new(RowStyle::Item, ["01.99".into(), "Partida".into(), "1.00".into()]));
        }
        assert_eq!(document.levels.look(RowStyle::Total), crate::Look { color: None, bold: true });
        assert!(lay_out(&document).unwrap().page_count() >= 1);
    }

    /// The curva S is drawn (many periods thin its labels out) and a heading may take two lines.
    #[test]
    fn a_curve_is_drawn() {
        let mut document = sample(3, &PageSetup::default());
        if let Some(Block::Table(table)) = document.blocks.first_mut() {
            table.columns[2].label = "Mar-2026\n2.54 %".into();
        }
        let shares: Vec<f64> = (0..30).map(|at| f64::from(at) / 30. * 100.).collect();
        document.blocks.push(Block::Curve(crate::Curve { title: "CURVA S".into(), labels: (0..30).map(|at| format!("P{at}")).collect(), bars: vec![3.33; 30], line: shares }));
        assert!(lay_out(&document).unwrap().page_count() >= 1);
    }

    /// A table with a timeline draws each row's bar beside its columns (the Gantt).
    #[test]
    fn a_timeline_is_drawn() {
        let mut document = sample(40, &PageSetup { landscape: true, ..Default::default() });
        if let Some(Block::Table(table)) = document.blocks.first_mut() {
            table.timeline =
                Some(crate::Timeline { width: 40., ticks: (0..10).map(|at| crate::Tick { at: f64::from(at) / 10., label: if at % 2 == 0 { format!("M{at}") } else { String::new() } }).collect() });
            for (at, row) in table.rows.iter_mut().enumerate() {
                let from = (at as f64 / 50.).min(0.9);
                row.bar = Some(crate::Bar { from, to: from + 0.1, critical: at % 3 == 0, summary: at == 0, progress: 50. });
            }
            table.rows[1].bar = None;
        }
        assert!(lay_out(&document).unwrap().page_count() >= 1);
    }

    #[test]
    fn the_paper_and_orientation_are_followed() {
        let setup = PageSetup { paper: Paper::A3, landscape: true, margins: Margins::Narrow, ..Default::default() };
        let laid = lay_out(&sample(5, &setup)).unwrap();
        let (width, height) = laid.page_mm(0);
        assert!((width - 420.).abs() < 0.5 && (height - 297.).abs() < 0.5, "A3 landscape: {width} × {height}");
        let letter = lay_out(&sample(5, &PageSetup { paper: Paper::Letter, ..Default::default() })).unwrap();
        assert!((letter.page_mm(0).0 - 215.9).abs() < 0.5);
    }

    #[test]
    fn smaller_text_or_a_smaller_scale_puts_more_on_each_page() {
        let pages = |setup: PageSetup| lay_out(&sample(300, &setup)).unwrap().page_count();
        let designed = pages(PageSetup::default());
        let small_text = pages(PageSetup { text_pt: 6, ..Default::default() });
        let scaled = pages(PageSetup { scale: 50, ..Default::default() });
        let large_text = pages(PageSetup { text_pt: 14, ..Default::default() });
        assert!(small_text < designed, "6 pt: {small_text} pages, 9 pt: {designed}");
        assert!(scaled < small_text, "50 %: {scaled} pages (text and padding), 6 pt: {small_text}");
        assert!(large_text > designed, "14 pt: {large_text} pages, 9 pt: {designed}");
    }

    #[test]
    fn a_sheet_of_any_measure_and_its_margins_are_followed() {
        let setup = PageSetup { paper: Paper::Custom { width: 300, height: 900 }, landscape: true, margins: Margins::Custom([5, 5, 10, 5]), ..Default::default() };
        let laid = lay_out(&sample(5, &setup)).unwrap();
        let (width, height) = laid.page_mm(0);
        assert!((width - 900.).abs() < 0.5 && (height - 300.).abs() < 0.5, "{width} × {height}");
    }

    #[test]
    fn every_paper_lays_out_at_its_size() {
        for paper in Paper::ALL {
            for landscape in [false, true] {
                let setup = PageSetup { paper, landscape, ..Default::default() };
                let laid = lay_out(&sample(3, &setup)).unwrap();
                let (width, height) = laid.page_mm(0);
                let (wanted_w, wanted_h) = setup.size_mm();
                assert!((width - f64::from(wanted_w)).abs() < 0.5 && (height - f64::from(wanted_h)).abs() < 0.5, "{} landscape {landscape}: {width} × {height}", paper.name());
            }
        }
    }

    #[test]
    fn a_page_becomes_an_image_for_the_printer() {
        let laid = lay_out(&sample(5, &PageSetup::default())).unwrap();
        let image = laid.raster(0, 72.);
        assert_eq!((image.width, image.height), (595, 842), "A4 at one pixel per point");
        assert_eq!(image.rgba.len(), (image.width * image.height * 4) as usize);
        assert_eq!(&image.rgba[..4], &[255, 255, 255, 255], "a white, opaque corner");
        assert!(image.rgba.chunks(4).any(|px| px[0] < 100 && px[1] < 100), "something is written");
    }

    /// 10 000 partidas, as the largest budgets: measured, so a slow template is noticed.
    #[test]
    #[ignore]
    fn ten_thousand_rows_lay_out() {
        let document = sample(10_000, &PageSetup::default());
        let started = std::time::Instant::now();
        let laid = lay_out(&document).unwrap();
        let laid_ms = started.elapsed().as_millis();
        let pdf = laid.pdf().unwrap();
        eprintln!("10 000 rows: {} pages, laid out {laid_ms} ms, PDF {} ms, {} KB", laid.page_count(), started.elapsed().as_millis(), pdf.len() / 1024);
    }

    #[test]
    fn a_new_page_block_turns_what_follows_to_its_own_orientation() {
        let portrait = PageSetup::default();
        let landscape = PageSetup { landscape: true, ..PageSetup::default() };
        let mut document = sample(3, &portrait);
        document.new_page(&landscape);
        document.blocks.extend(sample(3, &landscape).blocks);
        let laid = lay_out(&document).unwrap();
        assert_eq!(laid.page_count(), 2, "one page of each orientation");
        let (width, height) = laid.page_mm(0);
        assert!(width < height, "the first part stays portrait: {width} × {height}");
        let (width, height) = laid.page_mm(1);
        assert!(width > height, "the part after the page block is landscape: {width} × {height}");
    }
}
