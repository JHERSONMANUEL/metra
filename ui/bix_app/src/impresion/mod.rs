//! The print dialog, inside BIX, as large as the window lets it: on one side the printer, the
//! sheet (A4 to A0; `bix_reports` knows more), orientation, margins, text size, scale and
//! copies; on the other the report as it will come out, page by page. Then print (straight to
//! the printer), or save as PDF (no printer needed) or Excel. What was chosen is remembered
//! (`config.json`) for the next report, or saved as the default without printing. Its own
//! entity, so choosing redraws only the dialog.
//!
//! Any page prints through it (the budget's reports, the cronograma's): it is handed a
//! `PrintJob`, how the report is made for the settings chosen and who delivers it (`Output`,
//! `deliver`). This file holds the dialog's state and what it does (lay out, preview, print,
//! save); `view` draws it.

mod view;

use std::{path::PathBuf, rc::Rc, sync::Arc};

use bix_core::comun::Rule;
use bix_reports::{Document, Margins, PageSetup, Paper, PrintSettings, pdf::Laid};
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Disableable, Selectable, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        dialog::DialogFooter,
        input::{Input, InputEvent, InputState},
        menu::{DropdownMenu, PopupMenuItem},
    },
    prelude::FluentBuilder,
    *,
};
use rust_i18n::t;

use crate::{config, errores::rule_in_words};

/// Width of the options' side, in pixels of the dialog.
const OPTIONS_WIDTH: f32 = 388.;
/// The longer side of the image a page is drawn into: sharp on a large preview, light to draw.
const PREVIEW_PIXELS: f32 = 1600.;
/// Maximum rasterized preview pages kept in memory (~15 MB peak) for instant back/forward flips.
const PAGE_CACHE: usize = 3;
/// What a press beside the scale's field moves it by, in %.
const SCALE_STEP: u16 = 5;

/// The dialog's width and the room its preview has (width, height), from the window's size:
/// it takes nearly all of it, so a maximized window gives a full-size preview.
fn room(window: &Window) -> (f32, (f32, f32)) {
    let viewport = window.viewport_size();
    let width = (f32::from(viewport.width) * 0.94).clamp(900., 1600.);
    let height = (f32::from(viewport.height) - 290.).clamp(380., 1200.);
    (width, (width - OPTIONS_WIDTH - 96., height))
}

/// The report as it will come out.
enum Preview {
    /// Being read or laid out.
    Working,
    Failed(String),
    /// Laid out, showing `page` (from 0); `cache` keeps up to `PAGE_CACHE` rendered pages.
    Ready {
        laid: Arc<Laid>,
        page: usize,
        image: Option<Arc<RenderImage>>,
        cache: Vec<(usize, Arc<RenderImage>)>,
    },
}

/// Makes the report for the settings chosen. Owns what it shows (the data as it was when the
/// dialog opened), so it lays out off the UI thread.
pub type Builder = Arc<dyn Fn(&PrintSettings) -> Document + Send + Sync>;

/// Hands the report over as the settings say: the page that opened the dialog makes it and
/// says how it went.
pub type Deliver = Rc<dyn Fn(PrintSettings, Output, &mut App)>;

/// Optional multi-sheet Excel tabs builder (used by multi-part reports like Metrados).
pub type TabsBuilder = Arc<dyn Fn(&PrintSettings) -> Vec<(String, Document)> + Send + Sync>;

/// Built report closures produced once the database read completes.
pub struct BuiltReport {
    pub doc: Builder,
    pub excel_tabs: Option<TabsBuilder>,
}

/// What the dialog prints.
pub struct PrintJob {
    /// The report's name, in the dialog's title.
    pub name: String,
    /// The file offered when saved, without its extension: the report's name (`Presupuesto`).
    pub file: String,
    /// A wide report (a cronograma): the dialog opens on a landscape sheet.
    pub wide: bool,
    /// The builder (and optional Excel tabs), once what it needs beyond the page is read.
    pub build: Task<Result<BuiltReport, String>>,
    pub deliver: Deliver,
}

/// Where a report goes from the print dialog. `Printer` and `Pdf` carry the already laid-out
/// preview when ready so printing/saving skips a redundant Typst re-layout.
#[derive(Clone)]
pub enum Output {
    /// To the printer of the settings (or the computer's default one).
    Printer(Option<Arc<Laid>>),
    /// A PDF file at this path.
    Pdf(PathBuf, Option<Arc<Laid>>),
    /// A formatted Excel file at this path.
    Excel(PathBuf),
}

impl Output {
    /// Delivers directly from the already laid-out preview when available (zero DB read, zero re-layout).
    pub fn deliver_ready(&self, settings: &PrintSettings, name: &str) -> Option<Result<String, String>> {
        let laid_out = |error: bix_reports::pdf::LayoutError| {
            tracing::warn!("report not laid out: {error}");
            t!("print.layout_failed").to_string()
        };
        match self {
            Self::Pdf(path, Some(laid)) => Some(laid.pdf().map_err(laid_out).and_then(|bytes| saved(path, bytes))),
            Self::Printer(Some(laid)) => Some(print_laid(laid, settings, name)),
            _ => None,
        }
    }
}

/// Makes `document` into `output`; what to say when done. Blocking (layout takes seconds on
/// large reports): run off the UI thread.
pub fn deliver(document: &Document, output: &Output, settings: &PrintSettings, name: &str) -> Result<String, String> {
    if let Some(done) = output.deliver_ready(settings, name) {
        return done;
    }
    let laid_out = |error: bix_reports::pdf::LayoutError| {
        tracing::warn!("report not laid out: {error}");
        t!("print.layout_failed").to_string()
    };
    match output {
        Output::Pdf(path, _) => saved(path, bix_reports::pdf::pdf(document).map_err(laid_out)?),
        Output::Excel(path) => saved(path, bix_reports::excel::document_xlsx(document, name).map_err(|error| rule_in_words(&Rule::ExcelWrite(error.0)))?),
        Output::Printer(_) => {
            let laid = bix_reports::pdf::lay_out(document).map_err(laid_out)?;
            print_laid(&laid, settings, name)
        }
    }
}

/// Runs `work` (reading what a report needs, building and delivering it) off the UI thread and
/// says on the screen's `status` how it went. Each screen says first what it prints.
pub fn deliver_in_background<V: 'static>(cx: &mut Context<V>, status: fn(&mut V) -> &mut bix_ui::status::Status, work: impl Future<Output = Result<String, String>> + Send + 'static) {
    let work = cx.background_spawn(work);
    cx.spawn(async move |this, cx| {
        let result = work.await;
        if let Err(error) = &result {
            tracing::warn!("report not delivered: {error}");
        }
        let _ = this.update(cx, |view, cx| {
            status(view).show(result);
            cx.notify();
        });
    })
    .detach();
}

/// Writes a report's file; what to say about it.
pub fn saved(path: &std::path::Path, bytes: Vec<u8>) -> Result<String, String> {
    crate::write_whole(path, bytes).map(|()| t!("print.saved", path = path.display()).to_string()).map_err(|error| t!("print.not_saved", path = path.display(), error = error).to_string())
}

#[cfg(windows)]
fn print_laid(laid: &Laid, settings: &PrintSettings, name: &str) -> Result<String, String> {
    use bix_reports::printer::{self, PrintError};
    let printer_name = settings.printer.clone().or_else(printer::default_printer).unwrap_or_default();
    match printer::print(laid, settings, name, None) {
        Ok(pages) => Ok(t!("print.printed", report = name, pages = pages, printer = printer_name).to_string()),
        Err(PrintError::NoPrinter) => Err(t!("print.no_printer").to_string()),
        Err(PrintError::Printer) => Err(t!("print.unreachable", printer = printer_name).to_string()),
        Err(PrintError::Refused) => Err(t!("print.refused", printer = printer_name).to_string()),
    }
}

#[cfg(not(windows))]
fn print_laid(_: &Laid, _: &PrintSettings, _: &str) -> Result<String, String> {
    Err(t!("print.only_windows").to_string())
}

pub struct PrintDialog {
    file: String,
    settings: PrintSettings,
    /// The computer's printers and its default one; `None` while they are read (`Arc` avoids per-frame clones).
    printers: Option<Arc<(Vec<String>, Option<String>)>>,
    deliver: Deliver,
    /// Ready once what the report needs is read; the preview waits for it.
    builder: Option<Builder>,
    preview: Preview,
    /// Counts what the preview was asked for: an answer to an older question is dropped.
    asked: u64,
    /// A layout is running off the UI thread, and the settings changed meanwhile: one layout
    /// at a time (each holds the whole report in memory), then one more for the last settings.
    laying: bool,
    stale: bool,
    /// What saving these settings as the default came to, said until they change again.
    default_saved: Option<Result<(), ()>>,
    /// Where the scale is typed (`70`), and the margins of any measure in mm, in the order
    /// `Margins::Custom` keeps them: top, right, bottom, left.
    scale_input: Entity<InputState>,
    margin_inputs: [Entity<InputState>; 4],
    /// Whether those fields show the settings in use: a button that changes them (or a sheet
    /// that narrows the margins) leaves the fields behind until the next frame writes them.
    fields_written: bool,
    _typed: Vec<Subscription>,
    /// The pending layout: a new change replaces it, so a burst of changes lays out once.
    debounce: Option<Task<()>>,
}

impl PrintDialog {
    fn new(file: String, wide: bool, build: Task<Result<BuiltReport, String>>, deliver: Deliver, window: &mut Window, cx: &mut Context<Self>) -> Self {
        // Asking Windows for its printers can take a moment with network ones.
        cx.spawn(async move |this, cx| {
            let found = cx.background_spawn(async { Arc::new(printers()) }).await;
            let _ = this.update(cx, |dialog, cx| {
                dialog.printers = Some(found);
                cx.notify();
            });
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let built = build.await;
            let _ = this.update(cx, |dialog, cx| match built {
                Ok(built) => {
                    dialog.builder = Some(built.doc);
                    dialog.lay_out(cx);
                }
                Err(error) => {
                    tracing::warn!("report not read for its preview: {error}");
                    dialog.preview = Preview::Failed(error);
                    cx.notify();
                }
            });
        })
        .detach();
        // The cached page images live in the window's atlas until they are taken out.
        cx.on_release(|dialog, cx| {
            if let Preview::Ready { image, cache, .. } = std::mem::replace(&mut dialog.preview, Preview::Working) {
                if let Some(image) = image {
                    cx.drop_image(image, None);
                }
                for (_, cached) in cache {
                    cx.drop_image(cached, None);
                }
            }
        })
        .detach();
        let mut settings = config::print_settings();
        settings.page.landscape |= wide;
        settings.page = settings.page.checked();
        let scale_input = cx.new(|cx| InputState::new(window, cx).default_value(settings.page.scale.to_string()));
        let margins = settings.page.margins.mm();
        let margin_inputs = margins.map(|mm| cx.new(|cx| InputState::new(window, cx).default_value(mm.to_string())));
        let typed = |input: &Entity<InputState>, take: fn(&mut Self, &mut Context<Self>), cx: &mut Context<Self>| {
            cx.subscribe(input, move |dialog, _, event: &InputEvent, cx| match event {
                InputEvent::Change => take(dialog, cx),
                // What was typed and not taken (`7`, `abc`) gives way to the value in use.
                InputEvent::PressEnter { .. } | InputEvent::Blur => {
                    dialog.fields_written = false;
                    cx.notify();
                }
                _ => {}
            })
        };
        let mut _typed = vec![typed(&scale_input, Self::typed_scale, cx)];
        _typed.extend(margin_inputs.iter().map(|input| typed(input, Self::typed_margins, cx)));
        Self {
            file,
            settings,
            printers: None,
            deliver,
            builder: None,
            preview: Preview::Working,
            asked: 0,
            laying: false,
            stale: false,
            default_saved: None,
            scale_input,
            margin_inputs,
            fields_written: true,
            _typed,
            debounce: None,
        }
    }

    /// Takes the margins as they are typed, once the four are measures in mm. One too wide for
    /// the sheet is narrowed (`PageSetup::checked`), and its field says so when it is left.
    fn typed_margins(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.settings.page.margins, Margins::Custom(_)) {
            return;
        }
        let mut typed = [0u8; 4];
        for (mm, input) in typed.iter_mut().zip(&self.margin_inputs) {
            let Ok(value) = input.read(cx).value().trim().parse::<u8>() else {
                return;
            };
            *mm = value;
        }
        let page = PageSetup { margins: Margins::Custom(typed), ..self.settings.page }.checked();
        if page != self.settings.page {
            self.settings.page = page;
            self.default_saved = None;
            self.lay_out_soon(cx);
            cx.notify();
        }
    }

    /// Writes the settings in use into the fields that are behind them.
    fn write_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.fields_written, true) {
            return;
        }
        let page = self.settings.page;
        let fields = std::iter::once((&self.scale_input, page.scale.to_string())).chain(self.margin_inputs.iter().zip(page.margins.mm().map(|mm| mm.to_string())));
        for (input, text) in fields {
            if input.read(cx).value() != text {
                input.update(cx, |input, cx| input.set_value(text, window, cx));
            }
        }
    }

    /// Takes the scale as it is typed, once it is one (`7` on the way to `70` is not).
    fn typed_scale(&mut self, cx: &mut Context<Self>) {
        let typed = self.scale_input.read(cx).value();
        let typed = typed.trim().trim_end_matches('%').trim().parse::<u16>().ok();
        let Some(scale) = typed.filter(|scale| PageSetup::SCALES.contains(scale) && *scale != self.settings.page.scale) else {
            return;
        };
        self.settings.page.scale = scale;
        self.default_saved = None;
        self.lay_out_soon(cx);
        cx.notify();
    }

    /// Saves the settings as they are for the next reports, without printing.
    fn save_default(&mut self, cx: &mut Context<Self>) {
        let saved = config::save_print(&self.settings);
        if let Err(error) = &saved {
            tracing::warn!("print settings not saved: {error:?}");
        }
        self.default_saved = Some(saved.map_err(|_| ()));
        cx.notify();
    }

    /// Back to how BIX prints out of the box: A4 upright, normal margins, 9 pt, 100 %, one copy.
    /// The printer stays.
    fn reset(&mut self, cx: &mut Context<Self>) {
        self.set(
            |settings| {
                settings.page = PageSetup::default();
                settings.copies = 1;
            },
            cx,
        );
    }

    /// The printer the job goes to, as shown.
    fn printer_label(&self) -> String {
        match (&self.settings.printer, &self.printers) {
            (Some(name), _) => name.clone(),
            (None, Some(printers)) => match &printers.1 {
                Some(default) => t!("print.default_printer", name = default).to_string(),
                None => t!("print.no_printers").to_string(),
            },
            (None, None) => t!("print.searching").to_string(),
        }
    }

    /// Changes the settings; the preview follows when the page itself changed.
    fn set(&mut self, change: impl FnOnce(&mut PrintSettings), cx: &mut Context<Self>) {
        let page = self.settings.page;
        change(&mut self.settings);
        self.settings.page = self.settings.page.checked();
        self.default_saved = None;
        if self.settings.page != page {
            self.fields_written = false;
            self.lay_out_soon(cx);
        }
        cx.notify();
    }

    /// Takes the page's image out of the window once this update is over (the window is busy
    /// until then).
    fn forget(image: Option<Arc<RenderImage>>, cx: &mut Context<Self>) {
        if let Some(image) = image {
            cx.defer(move |cx| cx.drop_image(image, None));
        }
    }

    /// Lays the report out once the settings stop changing for a moment (typing a scale or
    /// clicking margins lays out only the last value). The page on screen stays until then.
    fn lay_out_soon(&mut self, cx: &mut Context<Self>) {
        const PAUSE: std::time::Duration = std::time::Duration::from_millis(200);
        self.debounce = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            let _ = this.update(cx, |dialog, cx| dialog.lay_out(cx));
        }));
    }

    /// Lays the report out as the settings say, off the UI thread (seconds on a large budget),
    /// and shows its first page.
    fn lay_out(&mut self, cx: &mut Context<Self>) {
        let Some(builder) = self.builder.clone() else {
            return;
        };
        // Typst cannot be stopped halfway: a second layout beside the first would double the
        // memory for a result nobody waits for. The one running ends, then the last settings go.
        if self.laying {
            self.stale = true;
            return;
        }
        self.debounce = None;
        self.laying = true;
        self.asked += 1;
        let asked = self.asked;
        if let Preview::Ready { image, cache, .. } = std::mem::replace(&mut self.preview, Preview::Working) {
            Self::forget(image, cx);
            for (_, cached) in cache {
                Self::forget(Some(cached), cx);
            }
        }
        cx.notify();
        let settings = self.settings.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let document = builder(&settings);
                    let laid = bix_reports::pdf::lay_out(&document)?;
                    let image = page_image(&laid, 0);
                    Ok::<_, bix_reports::pdf::LayoutError>((Arc::new(laid), image))
                })
                .await;
            let _ = this.update(cx, |dialog, cx| {
                dialog.laying = false;
                if dialog.stale || dialog.asked != asked {
                    if let Ok((_, image)) = result {
                        Self::forget(image, cx);
                    }
                    if std::mem::take(&mut dialog.stale) {
                        dialog.lay_out(cx);
                    }
                    return;
                }
                dialog.preview = match result {
                    Ok((laid, image)) => {
                        let cache = image.as_ref().map(|img| vec![(0, img.clone())]).unwrap_or_default();
                        Preview::Ready { laid, page: 0, image, cache }
                    }
                    Err(error) => {
                        tracing::warn!("report not laid out for its preview: {error}");
                        Preview::Failed(t!("print.layout_failed").to_string())
                    }
                };
                cx.notify();
            });
        })
        .detach();
    }

    /// Shows another page of the report already laid out (instant if in the 3-page LRU cache).
    fn show_page(&mut self, page: usize, cx: &mut Context<Self>) {
        let Preview::Ready { laid, page: shown, image, cache } = &mut self.preview else {
            return;
        };
        let page = page.min(laid.page_count().saturating_sub(1));
        if page == *shown {
            return;
        }
        *shown = page;
        if let Some(pos) = cache.iter().position(|(p, _)| *p == page) {
            let entry = cache.remove(pos);
            let cached = entry.1.clone();
            cache.push(entry);
            *image = Some(cached);
            cx.notify();
            return;
        }
        self.asked += 1;
        let asked = self.asked;
        let laid = laid.clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let rendered = cx.background_spawn(async move { page_image(&laid, page) }).await;
            let _ = this.update(cx, |dialog, cx| match &mut dialog.preview {
                Preview::Ready { image: current, cache, .. } if dialog.asked == asked => {
                    if let Some(img) = &rendered {
                        cache.retain(|(p, _)| *p != page);
                        cache.push((page, img.clone()));
                        while cache.len() > PAGE_CACHE {
                            let (_, evicted) = cache.remove(0);
                            Self::forget(Some(evicted), cx);
                        }
                    }
                    *current = rendered;
                    cx.notify();
                }
                _ => Self::forget(rendered, cx),
            });
        })
        .detach();
    }

    /// Remembers the settings, closes the dialog and hands the report over; reuses the preview's
    /// laid-out document for Print/PDF when ready (zero redundant layout).
    fn run(&mut self, kind: OutputKind, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(error) = config::save_print(&self.settings) {
            tracing::warn!("print settings not saved: {error:?}");
        }
        let ready = match &self.preview {
            Preview::Ready { laid, .. } if !self.laying && !self.stale && self.debounce.is_none() => Some(laid.clone()),
            _ => None,
        };
        let (settings, deliver) = (self.settings.clone(), self.deliver.clone());
        window.close_dialog(cx);
        let extension = match kind {
            OutputKind::Printer => return deliver(settings, Output::Printer(ready), cx),
            OutputKind::Pdf => "pdf",
            OutputKind::Excel => "xlsx",
        };
        let receiver = cx.prompt_for_new_path(&crate::documents_folder(), Some(&format!("{}.{extension}", self.file)));
        cx.spawn(async move |_, cx| {
            let Ok(Ok(Some(mut path))) = receiver.await else {
                return;
            };
            if path.extension().is_none() {
                path.set_extension(extension);
            }
            let output = if kind == OutputKind::Pdf { Output::Pdf(path, ready) } else { Output::Excel(path) };
            cx.update(|cx| deliver(settings, output, cx));
        })
        .detach();
    }

    /// How many pages the report has as laid out; none while it is being prepared.
    #[cfg(any(test, feature = "test-support"))]
    pub fn previewed(&self) -> Option<(usize, usize, bool)> {
        match &self.preview {
            Preview::Ready { laid, page, image, .. } => Some((*page, laid.page_count(), image.is_some())),
            _ => None,
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn page(&self) -> PageSetup {
        self.settings.page
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn choose(&mut self, change: impl FnOnce(&mut PrintSettings), cx: &mut Context<Self>) {
        self.set(change, cx);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn turn_to(&mut self, page: usize, cx: &mut Context<Self>) {
        self.show_page(page, cx);
    }
}

/// One press of a stepper's button.
type Step = fn(&mut PrintSettings);

/// `change` when the value can still move that way.
fn step_if(can: bool, change: Step) -> Option<Step> {
    can.then_some(change)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OutputKind {
    Printer,
    Pdf,
    Excel,
}

#[cfg(windows)]
fn printers() -> (Vec<String>, Option<String>) {
    (bix_reports::printer::printers(), bix_reports::printer::default_printer())
}

#[cfg(not(windows))]
fn printers() -> (Vec<String>, Option<String>) {
    (Vec::new(), None)
}

/// A page of the report as an image GPUI draws (BGRA), sized for the preview whatever the sheet.
fn page_image(laid: &Laid, page: usize) -> Option<Arc<RenderImage>> {
    if page >= laid.page_count() {
        return None;
    }
    let (width, height) = laid.page_mm(page);
    let dpi = PREVIEW_PIXELS / (width.max(height) as f32 / 25.4);
    let raster = laid.raster(page, dpi);
    let (w, h) = (raster.width, raster.height);
    let frame = image::Frame::new(image::RgbaImage::from_raw(w, h, raster.into_bgra())?);
    Some(Arc::new(RenderImage::new(vec![frame])))
}

/// A paper's name: the international one, or the language's for the ones that have one.
fn paper_name(paper: Paper) -> String {
    match paper {
        Paper::Letter | Paper::Legal | Paper::Tabloid | Paper::Custom { .. } => t!(format!("print.paper_{}", paper.as_str())).to_string(),
        _ => paper.name().to_owned(),
    }
}

/// `594 × 841 mm`; tenths only for the sizes that have them (Letter: 215.9).
fn size_label((width, height): (f32, f32)) -> String {
    let side = |mm: f32| if mm.fract() == 0. { format!("{mm:.0}") } else { format!("{mm:.1}") };
    format!("{} × {} mm", side(width), side(height))
}

/// The sheet as oriented: `A1 · 841 × 594 mm`.
fn sheet_label(page: &PageSetup) -> String {
    format!("{} · {}", paper_name(page.paper), size_label(page.size_mm()))
}

fn margins_label(margins: Margins) -> String {
    t!(format!("print.margins_{}", margins.as_str())).to_string()
}

/// `bix_impresion.exe` beside BIX's own executable, discovered once.
pub fn print_exe() -> Option<&'static std::path::Path> {
    static PATH: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    PATH.get_or_init(|| {
        let path = std::env::current_exe().ok()?.with_file_name(format!("bix_impresion{}", std::env::consts::EXE_SUFFIX));
        path.is_file().then_some(path)
    })
    .as_deref()
}

/// Launches the standalone `bix_impresion.exe` Print Studio with a serialized `PrintPackage`
/// (all document building, compression and process spawning happen off the UI thread, so BIX
/// stays responsive and keeps zero Typst/raster memory).
fn launch_external(exe: &'static std::path::Path, name: String, file: String, wide: bool, build: Task<Result<BuiltReport, String>>, cx: &mut App) {
    let mut settings = config::print_settings();
    settings.page.landscape |= wide;
    settings.page = settings.page.checked();
    cx.background_spawn(async move {
        let built = match build.await {
            Ok(built) => built,
            Err(error) => {
                tracing::warn!("print studio aborted: report could not be read: {error}");
                return;
            }
        };
        let document = (built.doc)(&settings);
        let tabs = built.excel_tabs.map(|f| f(&settings)).unwrap_or_default();
        let package = bix_reports::PrintPackage { name, file, wide, settings, document, excel_tabs: tabs };
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let job_path = std::env::temp_dir().join(format!("bix_print_{}_{stamp}.bixprint", std::process::id()));
        if let Err(error) = package.write_to(&job_path) {
            tracing::warn!("print studio aborted: could not write job file {}: {error}", job_path.display());
            return;
        }
        if let Err(error) = std::process::Command::new(exe).args(["--job"]).arg(&job_path).spawn() {
            let _ = std::fs::remove_file(&job_path);
            tracing::warn!("print studio aborted: could not spawn {}: {error}", exe.display());
        }
    })
    .detach();
}

/// Opens the print studio: uses the standalone `bix_impresion.exe` when present beside `desktop.exe`,
/// falling back seamlessly to the in-app `PrintDialog` otherwise (and in headless UI tests).
pub fn open_print(job: PrintJob, window: &mut Window, cx: &mut App) -> Option<Entity<PrintDialog>> {
    let PrintJob { name, file, wide, build, deliver } = job;
    if !cfg!(any(test, feature = "test-support"))
        && let Some(exe) = print_exe()
    {
        launch_external(exe, name, file, wide, build, cx);
        return None;
    }
    let title = t!("print.title", report = name).to_string();
    let dialog = cx.new(|cx| PrintDialog::new(file, wide, build, deliver, window, cx));
    let shown = dialog.clone();
    window.open_dialog(cx, move |modal, window, _| {
        let (pdf, excel, print) = (dialog.clone(), dialog.clone(), dialog.clone());
        modal.title(title.clone()).w(px(room(window).0)).child(dialog.clone()).footer(
            DialogFooter::new()
                .child(
                    Button::new("print-excel")
                        .outline()
                        .icon(IconName::FolderClosed)
                        .label(t!("print.save_excel"))
                        .tooltip(t!("print.save_excel_hint"))
                        .on_click(move |_, window, cx| excel.update(cx, |this, cx| this.run(OutputKind::Excel, window, cx))),
                )
                .child(
                    Button::new("print-pdf")
                        .outline()
                        .icon(IconName::FileText)
                        .label(t!("print.save_pdf"))
                        .tooltip(t!("print.save_pdf_hint"))
                        .on_click(move |_, window, cx| pdf.update(cx, |this, cx| this.run(OutputKind::Pdf, window, cx))),
                )
                .child(Button::new("print-print").primary().label(t!("print.print")).on_click(move |_, window, cx| print.update(cx, |this, cx| this.run(OutputKind::Printer, window, cx)))),
        )
    });
    Some(shown)
}
