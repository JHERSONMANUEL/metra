//! Core state, layout worker, 3-page LRU preview cache, and Printer / PDF / Excel exporters
//! for the standalone Metra Print Studio (`metra_impresion.exe`).

use std::sync::Arc;

use gpui_kit::{
    component::input::{InputEvent, InputState},
    *,
};
use metra_reports::{Document, Margins, PageSetup, Paper, PrintPackage, PrintSettings, pdf::Laid};
use metra_ui::status::Status;

/// Preview raster resolution on the longest edge: crisp text without excessive RAM.
const PREVIEW_PIXELS: f32 = 1800.;
/// Bounded LRU cache of rasterized pages (~15–20 MB max) for instant back/forward page flips.
const PAGE_CACHE: usize = 3;
/// Stepper delta for scale buttons (%).
pub(crate) const SCALE_STEP: u16 = 5;

/// Fonts offered in the studio: embedded Liberation fonts (instant, zero disk I/O) plus
/// standard Windows fonts loaded lazily on demand.
pub(crate) const FONT_CHOICES: [(&str, &str); 7] = [
    ("Liberation Sans", "Liberation Sans (integrada)"),
    ("Liberation Mono", "Liberation Mono (integrada)"),
    ("Calibri", "Calibri (Windows)"),
    ("Segoe UI", "Segoe UI (Windows)"),
    ("Arial", "Arial (Windows)"),
    ("Times New Roman", "Times New Roman (Windows)"),
    ("Consolas", "Consolas (Windows)"),
];

/// Visual report themes supported by `document.typ`.
pub(crate) const THEME_CHOICES: [(&str, &str); 3] = [("modern", "Moderno"), ("classic", "Clásico (B/N)"), ("compact", "Compacto")];

/// Which pages to print.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum PageRangeMode {
    #[default]
    All,
    Current,
    Custom,
}

/// Preview zoom mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Zoom {
    #[default]
    Fit,
    Percent(u16),
}

impl Zoom {
    pub(crate) const PRESETS: [Self; 5] = [Self::Fit, Self::Percent(75), Self::Percent(100), Self::Percent(125), Self::Percent(150)];

    pub(crate) fn label(self) -> String {
        match self {
            Self::Fit => "Ajustar".into(),
            Self::Percent(p) => format!("{p}%"),
        }
    }
}

pub(crate) enum Preview {
    Working,
    Failed(String),
    Ready { laid: Arc<Laid>, page: usize, image: Option<Arc<RenderImage>>, cache: Vec<(usize, Arc<RenderImage>)> },
}

pub(crate) struct PrintStudio {
    pub(crate) name: String,
    pub(crate) file: String,
    pub(crate) wide: bool,
    /// Shared document (`Arc::make_mut` only on user edits): `lay_out`, `print_now`, `export_pdf`
    /// and `export_excel` share it in O(1) with zero megabyte clones.
    pub(crate) doc: Arc<Document>,
    pub(crate) excel_tabs: Arc<Vec<(String, Document)>>,
    pub(crate) original_head: Vec<(String, String)>,
    pub(crate) show_head: bool,
    pub(crate) settings: PrintSettings,
    /// Shared printer list (`Arc` avoids cloning `Vec<String>` on every frame of `render()`).
    pub(crate) printers: Option<Arc<(Vec<String>, Option<String>)>>,
    pub(crate) preview: Preview,
    pub(crate) zoom: Zoom,
    pub(crate) range_mode: PageRangeMode,
    pub(crate) status: Status,
    asked: u64,
    laying: bool,
    stale: bool,
    debounce: Option<Task<()>>,
    /// Inputs for scale, 4 custom margins (top, right, bottom, left), custom paper (w, h),
    /// page range, and live editable document title / project subtitle / footer note.
    pub(crate) scale_input: Entity<InputState>,
    pub(crate) margin_inputs: [Entity<InputState>; 4],
    pub(crate) custom_paper_inputs: [Entity<InputState>; 2],
    pub(crate) page_range_input: Entity<InputState>,
    pub(crate) title_input: Entity<InputState>,
    pub(crate) project_input: Entity<InputState>,
    pub(crate) footer_note_input: Entity<InputState>,
    fields_written: bool,
    _subs: Vec<Subscription>,
}

impl PrintStudio {
    pub(crate) fn new(mut package: PrintPackage, window: &mut Window, cx: &mut Context<Self>) -> Self {
        package.settings.page.landscape |= package.wide;
        package.settings.page = package.settings.page.checked();
        let PrintPackage { name, file, wide, settings, mut document, excel_tabs } = package;
        document.apply_page(&settings.page);
        let original_head = document.head.clone();
        let show_head = !original_head.is_empty();

        // Discover Windows printers off the UI thread (network printers can block).
        cx.spawn(async move |this, cx| {
            let found = cx.background_spawn(async { Arc::new(list_printers()) }).await;
            let _ = this.update(cx, |studio, cx| {
                studio.printers = Some(found);
                cx.notify();
            });
        })
        .detach();

        // Free all cached atlas textures when the window closes.
        cx.on_release(|studio, cx| {
            if let Preview::Ready { image, cache, .. } = std::mem::replace(&mut studio.preview, Preview::Working) {
                if let Some(image) = image {
                    cx.drop_image(image, None);
                }
                for (_, cached) in cache {
                    cx.drop_image(cached, None);
                }
            }
        })
        .detach();

        let scale_input = cx.new(|cx| InputState::new(window, cx).default_value(settings.page.scale.to_string()));
        let margin_inputs = settings.page.margins.mm().map(|mm| cx.new(|cx| InputState::new(window, cx).default_value(mm.to_string())));
        let (pw, ph) = settings.page.paper.size_mm();
        let custom_paper_inputs = [cx.new(|cx| InputState::new(window, cx).default_value(format!("{:.0}", pw))), cx.new(|cx| InputState::new(window, cx).default_value(format!("{:.0}", ph)))];
        let page_range_input = cx.new(|cx| InputState::new(window, cx).placeholder("Ej: 1-3, 5"));
        let title_input = cx.new(|cx| InputState::new(window, cx).default_value(document.title.clone()));
        let project_input = cx.new(|cx| InputState::new(window, cx).default_value(document.project.clone()));
        let footer_note_input = cx.new(|cx| InputState::new(window, cx).placeholder("Ej: Elaborado por Ing. …").default_value(document.style.footer_note.clone()));

        let bind = |input: &Entity<InputState>, handler: fn(&mut Self, &mut Context<Self>), cx: &mut Context<Self>| {
            cx.subscribe(input, move |studio, _, event: &InputEvent, cx| match event {
                InputEvent::Change => handler(studio, cx),
                InputEvent::PressEnter { .. } | InputEvent::Blur => {
                    studio.fields_written = false;
                    cx.notify();
                }
                _ => {}
            })
        };

        let mut subs = vec![
            bind(&scale_input, Self::typed_scale, cx),
            bind(&title_input, Self::typed_header, cx),
            bind(&project_input, Self::typed_header, cx),
            bind(&footer_note_input, Self::typed_header, cx),
            bind(&custom_paper_inputs[0], Self::typed_custom_paper, cx),
            bind(&custom_paper_inputs[1], Self::typed_custom_paper, cx),
        ];
        subs.extend(margin_inputs.iter().map(|input| bind(input, Self::typed_margins, cx)));

        let mut studio = Self {
            name,
            file,
            wide,
            doc: Arc::new(document),
            excel_tabs: Arc::new(excel_tabs),
            original_head,
            show_head,
            settings,
            printers: None,
            preview: Preview::Working,
            zoom: Zoom::Fit,
            range_mode: PageRangeMode::All,
            status: Status::default(),
            asked: 0,
            laying: false,
            stale: false,
            debounce: None,
            scale_input,
            margin_inputs,
            custom_paper_inputs,
            page_range_input,
            title_input,
            project_input,
            footer_note_input,
            fields_written: true,
            _subs: subs,
        };
        studio.lay_out(cx);
        studio
    }

    /// Synchronizes text inputs when settings change via buttons/presets.
    pub(crate) fn write_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.fields_written, true) {
            return;
        }
        let page = self.settings.page;
        let (pw, ph) = page.paper.size_mm();
        let pairs: [(&Entity<InputState>, String); 7] = [
            (&self.scale_input, page.scale.to_string()),
            (&self.margin_inputs[0], page.margins.mm()[0].to_string()),
            (&self.margin_inputs[1], page.margins.mm()[1].to_string()),
            (&self.margin_inputs[2], page.margins.mm()[2].to_string()),
            (&self.margin_inputs[3], page.margins.mm()[3].to_string()),
            (&self.custom_paper_inputs[0], format!("{pw:.0}")),
            (&self.custom_paper_inputs[1], format!("{ph:.0}")),
        ];
        for (input, text) in pairs {
            if input.read(cx).value() != text {
                input.update(cx, |state, cx| state.set_value(text, window, cx));
            }
        }
    }

    pub(crate) fn set(&mut self, change: impl FnOnce(&mut PrintSettings), cx: &mut Context<Self>) {
        let prev_page = self.settings.page;
        change(&mut self.settings);
        self.settings.page = self.settings.page.checked();
        if self.settings.page != prev_page {
            self.fields_written = false;
            self.lay_out_soon(cx);
        }
        cx.notify();
    }

    pub(crate) fn nudge_margins(&mut self, delta: i16, cx: &mut Context<Self>) {
        self.set(
            |s| {
                let mm = s.page.margins.mm().map(|v| (i16::from(v) + delta).clamp(0, 60) as u8);
                s.page.margins = Margins::Custom(mm);
            },
            cx,
        );
    }

    pub(crate) fn equalize_margins(&mut self, cx: &mut Context<Self>) {
        self.set(
            |s| {
                let first = s.page.margins.mm()[0];
                s.page.margins = Margins::Custom([first; 4]);
            },
            cx,
        );
    }

    pub(crate) fn toggle_head(&mut self, cx: &mut Context<Self>) {
        self.show_head = !self.show_head;
        Arc::make_mut(&mut self.doc).head = if self.show_head { self.original_head.clone() } else { Vec::new() };
        self.lay_out_soon(cx);
        cx.notify();
    }

    pub(crate) fn set_font(&mut self, family: &str, cx: &mut Context<Self>) {
        if self.doc.style.font != family {
            Arc::make_mut(&mut self.doc).style.font = family.to_owned();
            self.lay_out_soon(cx);
            cx.notify();
        }
    }

    pub(crate) fn set_report_theme(&mut self, theme: &str, cx: &mut Context<Self>) {
        if self.doc.style.theme != theme {
            Arc::make_mut(&mut self.doc).style.theme = theme.to_owned();
            self.lay_out_soon(cx);
            cx.notify();
        }
    }

    pub(crate) fn toggle_gridlines(&mut self, cx: &mut Context<Self>) {
        let style = &mut Arc::make_mut(&mut self.doc).style;
        style.gridlines = !style.gridlines;
        self.lay_out_soon(cx);
        cx.notify();
    }

    pub(crate) fn toggle_page_numbers(&mut self, cx: &mut Context<Self>) {
        let style = &mut Arc::make_mut(&mut self.doc).style;
        style.page_numbers = !style.page_numbers;
        self.lay_out_soon(cx);
        cx.notify();
    }

    pub(crate) fn reset(&mut self, cx: &mut Context<Self>) {
        self.zoom = Zoom::Fit;
        let wide = self.wide;
        self.set(
            |s| {
                s.page = PageSetup { landscape: wide, ..PageSetup::default() };
                s.copies = 1;
            },
            cx,
        );
    }

    pub(crate) fn toggle_theme(&mut self, cx: &mut Context<Self>) {
        let (mode, _) = metra_ui::estilo::theme::other(cx);
        metra_ui::estilo::theme::apply(mode, cx);
        cx.notify();
    }

    fn typed_scale(&mut self, cx: &mut Context<Self>) {
        let raw = self.scale_input.read(cx).value();
        let parsed = raw.trim().trim_end_matches('%').trim().parse::<u16>().ok();
        let Some(scale) = parsed.filter(|s| PageSetup::SCALES.contains(s) && *s != self.settings.page.scale) else {
            return;
        };
        self.settings.page.scale = scale;
        self.lay_out_soon(cx);
        cx.notify();
    }

    fn typed_margins(&mut self, cx: &mut Context<Self>) {
        let mut typed = [0u8; 4];
        for (dst, input) in typed.iter_mut().zip(&self.margin_inputs) {
            let Ok(v) = input.read(cx).value().trim().parse::<u8>() else { return };
            *dst = v;
        }
        let page = PageSetup { margins: Margins::Custom(typed), ..self.settings.page }.checked();
        if page != self.settings.page {
            self.settings.page = page;
            self.lay_out_soon(cx);
            cx.notify();
        }
    }

    fn typed_custom_paper(&mut self, cx: &mut Context<Self>) {
        let Ok(w) = self.custom_paper_inputs[0].read(cx).value().trim().parse::<u16>() else { return };
        let Ok(h) = self.custom_paper_inputs[1].read(cx).value().trim().parse::<u16>() else { return };
        if !(50..=3000).contains(&w) || !(50..=3000).contains(&h) {
            return;
        }
        let page = PageSetup { paper: Paper::Custom { width: w, height: h }, ..self.settings.page }.checked();
        if page != self.settings.page {
            self.settings.page = page;
            self.lay_out_soon(cx);
            cx.notify();
        }
    }

    fn typed_header(&mut self, cx: &mut Context<Self>) {
        let title = self.title_input.read(cx).value().to_string();
        let project = self.project_input.read(cx).value().to_string();
        let footer_note = self.footer_note_input.read(cx).value().to_string();
        if title != self.doc.title || project != self.doc.project || footer_note != self.doc.style.footer_note {
            let doc = Arc::make_mut(&mut self.doc);
            doc.title = title;
            doc.project = project;
            doc.style.footer_note = footer_note;
            self.lay_out_soon(cx);
        }
    }

    pub(crate) fn printer_label(&self) -> String {
        match (&self.settings.printer, &self.printers) {
            (Some(name), _) => name.clone(),
            (None, Some(printers)) => match &printers.1 {
                Some(default) => format!("{default} (predeterminada)"),
                None => "Sin impresoras".into(),
            },
            (None, None) => "Buscando impresoras…".into(),
        }
    }

    fn forget(image: Option<Arc<RenderImage>>, cx: &mut Context<Self>) {
        if let Some(image) = image {
            cx.defer(move |cx| cx.drop_image(image, None));
        }
    }

    fn lay_out_soon(&mut self, cx: &mut Context<Self>) {
        const PAUSE: std::time::Duration = std::time::Duration::from_millis(180);
        self.debounce = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            let _ = this.update(cx, |studio, cx| studio.lay_out(cx));
        }));
    }

    fn lay_out(&mut self, cx: &mut Context<Self>) {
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
        Arc::make_mut(&mut self.doc).apply_page(&self.settings.page);
        let doc = self.doc.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let laid = metra_reports::pdf::lay_out(&doc)?;
                    let image = page_image(&laid, 0);
                    Ok::<_, metra_reports::pdf::LayoutError>((Arc::new(laid), image))
                })
                .await;
            let _ = this.update(cx, |studio, cx| {
                studio.laying = false;
                if studio.stale || studio.asked != asked {
                    if let Ok((_, image)) = result {
                        Self::forget(image, cx);
                    }
                    if std::mem::take(&mut studio.stale) {
                        studio.lay_out(cx);
                    }
                    return;
                }
                studio.preview = match result {
                    Ok((laid, image)) => {
                        let cache = image.as_ref().map(|img| vec![(0, img.clone())]).unwrap_or_default();
                        Preview::Ready { laid, page: 0, image, cache }
                    }
                    Err(error) => Preview::Failed(format!("No se pudo maquetar el reporte: {error}")),
                };
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn show_page(&mut self, page: usize, cx: &mut Context<Self>) {
        let Preview::Ready { laid, page: shown, image, cache } = &mut self.preview else { return };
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
            let _ = this.update(cx, |studio, cx| match &mut studio.preview {
                Preview::Ready { image: current, cache, .. } if studio.asked == asked => {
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

    /// Sends the selected pages of the already laid-out document straight to the Windows printer.
    pub(crate) fn print_now(&mut self, cx: &mut Context<Self>) {
        if self.status.busy {
            return;
        }
        let ready = self.ready_laid();
        let settings = self.settings.clone();
        let name = self.name.clone();
        let range_mode = self.range_mode;
        let current_page = match &self.preview {
            Preview::Ready { page, .. } => *page,
            _ => 0,
        };
        let range_text = self.page_range_input.read(cx).value().to_string();
        let fallback_doc = if ready.is_none() {
            Arc::make_mut(&mut self.doc).apply_page(&settings.page);
            Some(self.doc.clone())
        } else {
            None
        };
        self.status.begin(format!("Imprimiendo {name}…"));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let laid = match ready {
                        Some(laid) => laid,
                        None => Arc::new(metra_reports::pdf::lay_out(fallback_doc.as_ref().unwrap()).map_err(|e| format!("Error al maquetar: {e}"))?),
                    };
                    let total = laid.page_count();
                    let pages = match range_mode {
                        PageRangeMode::All => (0..total).collect(),
                        PageRangeMode::Current => vec![current_page.min(total.saturating_sub(1))],
                        PageRangeMode::Custom => {
                            let parsed = metra_reports::parse_page_ranges(&range_text, total);
                            if parsed.is_empty() {
                                return Err("Rango de páginas inválido (ejemplo: 1-3, 5).".into());
                            }
                            parsed
                        }
                    };
                    send_to_printer(&laid, &settings, &name, &pages)
                })
                .await;
            let _ = this.update(cx, |studio, cx| {
                studio.status.busy = false;
                studio.status.show(result);
                cx.notify();
            });
        })
        .detach();
    }

    /// Exports PDF reusing the preview's laid-out document (instant, zero doc clone unless needed).
    pub(crate) fn export_pdf(&mut self, cx: &mut Context<Self>) {
        if self.status.busy {
            return;
        }
        let receiver = cx.prompt_for_new_path(&metra_ui::files::documents_folder(), Some(&format!("{}.pdf", self.file)));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(mut path))) = receiver.await else { return };
            if path.extension().is_none() {
                path.set_extension("pdf");
            }
            let Ok((ready, fallback_doc)) = this.update(cx, |studio, cx| {
                studio.status.begin("Guardando PDF…");
                cx.notify();
                let ready = studio.ready_laid();
                let fallback = if ready.is_none() {
                    Arc::make_mut(&mut studio.doc).apply_page(&studio.settings.page);
                    Some(studio.doc.clone())
                } else {
                    None
                };
                (ready, fallback)
            }) else {
                return;
            };
            let result = cx
                .background_spawn(async move {
                    let bytes = match ready {
                        Some(laid) => laid.pdf().map_err(|e| format!("Error PDF: {e}"))?,
                        None => metra_reports::pdf::pdf(fallback_doc.as_ref().unwrap()).map_err(|e| format!("Error PDF: {e}"))?,
                    };
                    metra_ui::files::write_whole(&path, bytes).map(|()| format!("PDF guardado en {}", path.display())).map_err(|e| format!("No se pudo guardar: {e}"))
                })
                .await;
            let _ = this.update(cx, |studio, cx| {
                studio.status.busy = false;
                studio.status.show(result);
                cx.notify();
            });
        })
        .detach();
    }

    /// Exports Excel (.xlsx), preserving multi-tab workbooks (e.g., Metrados) and single-sheet reports.
    pub(crate) fn export_excel(&mut self, cx: &mut Context<Self>) {
        if self.status.busy {
            return;
        }
        let receiver = cx.prompt_for_new_path(&metra_ui::files::documents_folder(), Some(&format!("{}.xlsx", self.file)));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(mut path))) = receiver.await else { return };
            if path.extension().is_none() {
                path.set_extension("xlsx");
            }
            let Ok((doc, tabs, name)) = this.update(cx, |studio, cx| {
                studio.status.begin("Exportando Excel…");
                cx.notify();
                Arc::make_mut(&mut studio.doc).apply_page(&studio.settings.page);
                (studio.doc.clone(), studio.excel_tabs.clone(), studio.name.clone())
            }) else {
                return;
            };
            let result = cx
                .background_spawn(async move {
                    let bytes = if tabs.is_empty() {
                        metra_reports::excel::document_xlsx(&doc, &name).map_err(|e| format!("Error Excel: {e}"))?
                    } else {
                        let refs: Vec<(&str, &Document)> = tabs.iter().map(|(label, d)| (label.as_str(), d)).collect();
                        metra_reports::excel::documents_xlsx(&refs).map_err(|e| format!("Error Excel: {e}"))?
                    };
                    metra_ui::files::write_whole(&path, bytes).map(|()| format!("Excel guardado en {}", path.display())).map_err(|e| format!("No se pudo guardar: {e}"))
                })
                .await;
            let _ = this.update(cx, |studio, cx| {
                studio.status.busy = false;
                studio.status.show(result);
                cx.notify();
            });
        })
        .detach();
    }

    fn ready_laid(&self) -> Option<Arc<Laid>> {
        match &self.preview {
            Preview::Ready { laid, .. } if !self.laying && !self.stale && self.debounce.is_none() => Some(laid.clone()),
            _ => None,
        }
    }
}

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

#[cfg(windows)]
fn list_printers() -> (Vec<String>, Option<String>) {
    (metra_reports::printer::printers(), metra_reports::printer::default_printer())
}

#[cfg(not(windows))]
fn list_printers() -> (Vec<String>, Option<String>) {
    (Vec::new(), None)
}

#[cfg(windows)]
fn send_to_printer(laid: &Laid, settings: &PrintSettings, name: &str, pages: &[usize]) -> Result<String, String> {
    use metra_reports::printer::{self, PrintError};
    let printer_name = settings.printer.clone().or_else(printer::default_printer).unwrap_or_default();
    match printer::print_pages(laid, settings, name, None, pages) {
        Ok(pages) => Ok(format!("«{name}» ({pages} pág.) enviado a {printer_name}")),
        Err(PrintError::NoPrinter) => Err("No hay impresora predeterminada en este equipo.".into()),
        Err(PrintError::Printer) => Err(format!("No se pudo abrir la impresora «{printer_name}».")),
        Err(PrintError::Refused) => Err(format!("La impresora «{printer_name}» rechazó el trabajo.")),
    }
}

#[cfg(not(windows))]
fn send_to_printer(_: &Laid, _: &PrintSettings, _: &str, _: &[usize]) -> Result<String, String> {
    Err("La impresión directa solo está disponible en Windows.".into())
}

pub(crate) fn paper_label(paper: Paper) -> String {
    match paper {
        Paper::Letter => "Carta".into(),
        Paper::Legal => "Oficio".into(),
        Paper::Tabloid => "Tabloide".into(),
        Paper::Custom { .. } => "A medida".into(),
        _ => paper.name().to_owned(),
    }
}

pub(crate) fn margins_label(margins: Margins) -> &'static str {
    match margins {
        Margins::Narrow => "Estrecho",
        Margins::Normal => "Normal",
        Margins::Wide => "Amplio",
        Margins::Custom(_) => "A medida",
    }
}

pub(crate) fn sheet_summary(page: &PageSetup) -> String {
    let (w, h) = page.size_mm();
    let fmt = |v: f32| if v.fract() == 0. { format!("{v:.0}") } else { format!("{v:.1}") };
    format!("{} · {} × {} mm · {}%", paper_label(page.paper), fmt(w), fmt(h), page.scale)
}
