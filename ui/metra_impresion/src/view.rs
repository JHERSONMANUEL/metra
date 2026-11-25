//! Full-screen modern Print Studio UI for `metra_impresion.exe`:
//! - Top action bar: report title, page count pill, theme switch, Excel, PDF, and primary Print.
//! - Left scrollable inspector (364px): Destination & Copies, Paper (all 16 sizes + Custom mm) &
//!   Orientation, Flexible Margins (presets + 4-side mm + ±2mm + Equalize), Typography & Scale,
//!   and Document Header customization.
//! - Right elevated preview stage: high-res paper sheet with shadow, zoom controls, full page
//!   navigation (First / Prev / X of Y / Next / Last), mouse-wheel paging, and live status.

use gpui_kit::{
    assets::IconName,
    base::StyledExt,
    component::{
        ActiveTheme, Disableable, Selectable, Sizable, TitleBar,
        button::{Button, ButtonVariants},
        input::Input,
        menu::{DropdownMenu, PopupMenuItem},
    },
    prelude::FluentBuilder,
    *,
};
use metra_reports::{Margins, PageSetup, Paper, PrintSettings};
use metra_ui::form::{Tone, notice_banner, pill_toned};
use metra_ui::status::status_label;

use crate::studio::{FONT_CHOICES, PageRangeMode, Preview, PrintStudio, SCALE_STEP, THEME_CHOICES, Zoom, margins_label, paper_label, sheet_summary};

const INSPECTOR_WIDTH: f32 = 368.;

type Step = fn(&mut PrintSettings);

fn step_if(can: bool, change: Step) -> Option<Step> {
    can.then_some(change)
}

impl PrintStudio {
    fn group(title: &'static str, cx: &App) -> Div {
        let theme = cx.theme();
        div()
            .flex()
            .flex_col()
            .gap_2p5()
            .p_3()
            .rounded_xl()
            .bg(theme.background)
            .border_1()
            .border_color(metra_ui::estilo::theme::edge(cx))
            .shadow_xs()
            .child(div().text_xs().font_semibold().text_color(theme.muted_foreground).child(title))
    }

    fn line(label: &'static str, content: impl IntoElement, cx: &App) -> Div {
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(div().w(px(78.)).flex_none().text_xs().font_medium().text_color(cx.theme().muted_foreground).child(label))
            .child(div().flex().flex_1().min_w_0().flex_wrap().items_center().gap_1().child(content))
    }

    fn choices<T: Copy + PartialEq + 'static, L: Into<SharedString>>(
        &self,
        id: &'static str,
        options: impl IntoIterator<Item = (T, L)>,
        chosen: T,
        apply: fn(&mut PrintSettings, T),
        cx: &mut Context<Self>,
    ) -> Div {
        let mut row = div().flex().flex_wrap().gap_1();
        for (at, (value, label)) in options.into_iter().enumerate() {
            row =
                row.child(Button::new((id, at)).small().outline().label(label).selected(value == chosen).on_click(cx.listener(move |this, _, _, cx| this.set(|settings| apply(settings, value), cx))));
        }
        row
    }

    fn stepper(id: &'static str, shown: impl IntoElement, (less, more): (Option<Step>, Option<Step>), cx: &mut Context<Self>) -> Div {
        let side = |at: usize, icon: IconName, change: Option<Step>, cx: &mut Context<Self>| {
            Button::new((id, at)).small().outline().icon(icon).disabled(change.is_none()).on_click(cx.listener(move |this, _, _, cx| {
                if let Some(change) = change {
                    this.set(change, cx);
                }
            }))
        };
        div().flex().items_center().gap_1p5().child(side(0, IconName::Minus, less, cx)).child(div().min_w(px(48.)).text_center().text_sm().font_medium().child(shown)).child(side(
            1,
            IconName::Plus,
            more,
            cx,
        ))
    }

    fn top_bar(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let (_, theme_icon) = metra_ui::estilo::theme::other(cx);
        let pages = match &self.preview {
            Preview::Ready { laid, .. } => Some(laid.page_count()),
            _ => None,
        };
        let busy = self.status.busy;
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap_3()
            .h_12()
            .px_4()
            .bg(theme.background)
            .border_b_1()
            .border_color(theme.border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .min_w_0()
                    .child(metra_ui::form::badge(IconName::Printer, cx))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(div().text_sm().font_semibold().truncate().child(self.name.clone()))
                            .child(div().text_xs().text_color(theme.muted_foreground).truncate().child(self.doc.project.clone())),
                    )
                    .children(pages.map(|n| pill_toned(format!("{n} pág."), Tone::Accent, cx))),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .child(Button::new("studio-theme").small().ghost().icon(theme_icon).tooltip("Cambiar tema claro / oscuro").on_click(cx.listener(|this, _, _, cx| this.toggle_theme(cx))))
                    .child(
                        Button::new("studio-excel").small().outline().icon(IconName::FolderClosed).label("Excel (.xlsx)").disabled(busy).on_click(cx.listener(|this, _, _, cx| this.export_excel(cx))),
                    )
                    .child(Button::new("studio-pdf").small().outline().icon(IconName::FileText).label("Guardar PDF").disabled(busy).on_click(cx.listener(|this, _, _, cx| this.export_pdf(cx))))
                    .child(Button::new("studio-print").small().primary().icon(IconName::Printer).label("Imprimir").disabled(busy).on_click(cx.listener(|this, _, _, cx| this.print_now(cx)))),
            )
    }

    fn inspector(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let (muted_fg, muted_bg, border) = (cx.theme().muted_foreground, cx.theme().muted, cx.theme().border);
        let page = self.settings.page;
        let copies = self.settings.copies;
        let entity = cx.entity().downgrade();
        let printers = self.printers.clone();
        let has_printers = printers.as_ref().is_some_and(|p| !p.0.is_empty());
        let no_printers = self.printers.is_some() && !has_printers;
        let chosen = self.settings.printer.clone();

        let printer = Button::new("studio-printer").small().outline().icon(IconName::ChevronDown).label(self.printer_label()).disabled(!has_printers).dropdown_menu(move |mut menu, _, _| {
            if let Some(printers) = &printers {
                let (names, default) = &**printers;
                for name in names {
                    let entity = entity.clone();
                    let pick = (Some(name) != default.as_ref()).then(|| name.clone());
                    let label = if Some(name) == default.as_ref() { format!("{name} (predeterminada)") } else { name.clone() };
                    let checked = chosen.as_ref() == Some(name) || (chosen.is_none() && Some(name) == default.as_ref());
                    menu = menu.item(PopupMenuItem::new(label).checked(checked).on_click(move |_, _, cx| {
                        let pick = pick.clone();
                        let _ = entity.update(cx, |this, cx| this.set(|s| s.printer = pick, cx));
                    }));
                }
            }
            menu
        });

        // All 16 paper sizes + Custom mm.
        let entity_paper = cx.entity().downgrade();
        let current_paper = page.paper;
        let more_papers = Button::new("studio-more-papers")
            .small()
            .outline()
            .icon(IconName::ChevronDown)
            .label(if Paper::COMMON.contains(&current_paper) { "Más tamaños".into() } else { paper_label(current_paper) })
            .selected(!Paper::COMMON.contains(&current_paper))
            .dropdown_menu(move |mut menu, _, _| {
                for paper in Paper::ALL {
                    let entity = entity_paper.clone();
                    let (w, h) = paper.size_mm();
                    let label = format!("{} ({w:.0} × {h:.0} mm)", paper_label(paper));
                    menu = menu.item(PopupMenuItem::new(label).checked(current_paper == paper).on_click(move |_, _, cx| {
                        let _ = entity.update(cx, |this, cx| this.set(|s| s.page.paper = paper, cx));
                    }));
                }
                let entity = entity_paper.clone();
                let (w, h) = current_paper.size_mm();
                menu = menu.separator().item(PopupMenuItem::new("A medida (mm)…").checked(matches!(current_paper, Paper::Custom { .. })).on_click(move |_, _, cx| {
                    let _ = entity.update(cx, |this, cx| this.set(|s| s.page.paper = Paper::Custom { width: w.round() as u16, height: h.round() as u16 }, cx));
                }));
                menu
            });

        let custom_paper_row = matches!(page.paper, Paper::Custom { .. }).then(|| {
            Self::line(
                "Medidas",
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .text_xs()
                    .child(div().w(px(64.)).child(Input::new(&self.custom_paper_inputs[0]).small()))
                    .child("×")
                    .child(div().w(px(64.)).child(Input::new(&self.custom_paper_inputs[1]).small()))
                    .child("mm"),
                cx,
            )
        });

        let margin_choices = Margins::ALL.into_iter().chain([Margins::Custom(page.margins.mm())]).map(|m| (m, margins_label(m)));
        let margins_grid = {
            let sides = [(0, "Sup."), (2, "Inf."), (3, "Izq."), (1, "Der.")];
            let mut row = div().flex().flex_wrap().items_center().gap_2().text_xs();
            for (at, label) in sides {
                row = row.child(div().flex().items_center().gap_1().child(div().text_color(muted_fg).child(label)).child(div().w(px(46.)).child(Input::new(&self.margin_inputs[at]).small())));
            }
            row
        };
        let margin_tools = div()
            .flex()
            .items_center()
            .gap_1()
            .child(Button::new("margin-less").small().ghost().label("−2 mm").on_click(cx.listener(|this, _, _, cx| this.nudge_margins(-2, cx))))
            .child(Button::new("margin-more").small().ghost().label("+2 mm").on_click(cx.listener(|this, _, _, cx| this.nudge_margins(2, cx))))
            .child(Button::new("margin-eq").small().ghost().label("Igualar").on_click(cx.listener(|this, _, _, cx| this.equalize_margins(cx))));

        let text_sizes = PageSetup::TEXT_SIZES;
        let text_stepper = Self::stepper(
            "studio-text",
            format!("{} pt", page.text_pt),
            (step_if(page.text_pt > *text_sizes.start(), |s| s.page.text_pt -= 1), step_if(page.text_pt < *text_sizes.end(), |s| s.page.text_pt += 1)),
            cx,
        );

        let scales = PageSetup::SCALES;
        let scale_field = div().flex().items_center().gap_1().child(div().w(px(54.)).child(Input::new(&self.scale_input).small())).child("%");
        let scale_stepper = Self::stepper(
            "studio-scale",
            scale_field,
            (step_if(page.scale > *scales.start(), |s| s.page.scale = s.page.scale.saturating_sub(SCALE_STEP)), step_if(page.scale < *scales.end(), |s| s.page.scale += SCALE_STEP)),
            cx,
        );
        let scale_presets = self.choices("studio-scale-presets", [75u16, 85, 100, 115].map(|v| (v, format!("{v}%"))), page.scale, |s, v| s.page.scale = v, cx);

        let range_modes = [(PageRangeMode::All, "Todas"), (PageRangeMode::Current, "Actual"), (PageRangeMode::Custom, "Rango")];
        let mut range_row = div().flex().flex_wrap().gap_1();
        for (at, (mode, label)) in range_modes.into_iter().enumerate() {
            range_row = range_row.child(Button::new(("studio-range-mode", at)).small().outline().label(label).selected(self.range_mode == mode).on_click(cx.listener(move |this, _, _, cx| {
                this.range_mode = mode;
                cx.notify();
            })));
        }
        let custom_range_row = (self.range_mode == PageRangeMode::Custom).then(|| Self::line("Intervalo", div().flex_1().child(Input::new(&self.page_range_input).small()), cx));

        let entity_font = cx.entity().downgrade();
        let current_font = self.doc.style.font.clone();
        let font_button = Button::new("studio-font").small().outline().icon(IconName::ChevronDown).label(current_font.clone()).dropdown_menu(move |mut menu, _, _| {
            for (family, label) in FONT_CHOICES {
                let entity = entity_font.clone();
                menu = menu.item(PopupMenuItem::new(label).checked(current_font == family).on_click(move |_, _, cx| {
                    let _ = entity.update(cx, |this, cx| this.set_font(family, cx));
                }));
            }
            menu
        });

        let mut theme_row = div().flex().flex_wrap().gap_1();
        for (at, (key, label)) in THEME_CHOICES.into_iter().enumerate() {
            let active = self.doc.style.theme == key;
            theme_row = theme_row.child(Button::new(("studio-doc-theme", at)).small().outline().label(label).selected(active).on_click(cx.listener(move |this, _, _, cx| {
                this.set_report_theme(key, cx);
            })));
        }

        let destination = Self::group("Destino, páginas y copias", cx)
            .child(Self::line("Impresora", printer, cx))
            .child(Self::line("Páginas", range_row, cx))
            .children(custom_range_row)
            .child(Self::line("Copias", Self::stepper("studio-copies", copies.to_string(), (step_if(copies > 1, |s| s.copies -= 1), step_if(copies < 99, |s| s.copies += 1)), cx), cx));

        let sheet = Self::group("Hoja y orientación", cx)
            .child(Self::line("Papel", self.choices("studio-paper", Paper::COMMON.map(|p| (p, paper_label(p))), page.paper, |s, v| s.page.paper = v, cx), cx))
            .child(Self::line("Otros", more_papers, cx))
            .children(custom_paper_row)
            .child(Self::line("Orientación", self.choices("studio-orient", [(false, "Vertical"), (true, "Horizontal")], page.landscape, |s, v| s.page.landscape = v, cx), cx));

        let margins = Self::group("Márgenes (mm)", cx).child(self.choices("studio-margins", margin_choices, page.margins, |s, v| s.page.margins = v, cx)).child(margins_grid).child(margin_tools);

        let typography = Self::group("Tipografía, estilo y escala", cx)
            .child(Self::line("Fuente", font_button, cx))
            .child(Self::line("Estilo", theme_row, cx))
            .child(Self::line("Texto", text_stepper, cx))
            .child(Self::line("Escala", scale_stepper, cx))
            .child(Self::line("Ajuste", scale_presets, cx))
            .child(Self::line(
                "Tablas",
                Button::new("studio-gridlines")
                    .small()
                    .outline()
                    .selected(self.doc.style.gridlines)
                    .label(if self.doc.style.gridlines { "Cuadrícula activa" } else { "Solo horizontales" })
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_gridlines(cx))),
                cx,
            ));

        let content = Self::group("Encabezado y pie de página", cx)
            .child(Self::line("Título", div().flex_1().child(Input::new(&self.title_input).small()), cx))
            .child(Self::line("Proyecto", div().flex_1().child(Input::new(&self.project_input).small()), cx))
            .child(Self::line("Nota al pie", div().flex_1().child(Input::new(&self.footer_note_input).small()), cx))
            .child(Self::line(
                "Páginas",
                Button::new("studio-page-nums")
                    .small()
                    .outline()
                    .selected(self.doc.style.page_numbers)
                    .label(if self.doc.style.page_numbers { "Numeración visible" } else { "Sin numeración" })
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_page_numbers(cx))),
                cx,
            ))
            .when(!self.original_head.is_empty(), |card| {
                card.child(Self::line(
                    "Ficha",
                    Button::new("studio-toggle-head")
                        .small()
                        .outline()
                        .selected(self.show_head)
                        .label(if self.show_head { "Mostrar datos" } else { "Ocultar datos" })
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_head(cx))),
                    cx,
                ))
            });

        let footer_tools = div()
            .flex()
            .items_center()
            .justify_between()
            .pt_1()
            .child(Button::new("studio-reset").small().ghost().icon(IconName::RefreshCw).label("Restablecer valores").on_click(cx.listener(|this, _, _, cx| this.reset(cx))));

        div()
            .id("studio-inspector")
            .w(px(INSPECTOR_WIDTH))
            .flex_none()
            .h_full()
            .overflow_y_scroll()
            .p_3()
            .flex()
            .flex_col()
            .gap_3()
            .bg(muted_bg)
            .border_r_1()
            .border_color(border)
            .child(destination)
            .child(sheet)
            .child(margins)
            .child(typography)
            .child(content)
            .when(no_printers || page.paper.is_large(), |panel| panel.child(notice_banner("Para planos grandes o sin impresora local, usa «Guardar PDF».", Tone::Muted, cx)))
            .child(footer_tools)
    }

    fn preview_stage(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let viewport = window.viewport_size();
        let room_w = (f32::from(viewport.width) - INSPECTOR_WIDTH - 48.).max(400.);
        let room_h = (f32::from(viewport.height) - 160.).max(320.);
        let (sheet_w, sheet_h) = self.settings.page.size_mm();
        let fit = ((room_w - 40.) / sheet_w).min((room_h - 40.) / sheet_h);
        let scale = match self.zoom {
            Zoom::Fit => fit,
            Zoom::Percent(pct) => (96. / 25.4) * (f32::from(pct) / 100.),
        };
        let (shown, pages) = match &self.preview {
            Preview::Ready { laid, page, .. } => (*page, laid.page_count()),
            _ => (0, 0),
        };
        let previous = shown.checked_sub(1);
        let next = Some(shown + 1).filter(|p| *p < pages);
        let first = (shown > 0).then_some(0);
        let last = pages.checked_sub(1).filter(|&last| shown < last);

        let content = match &self.preview {
            Preview::Ready { image: Some(image), .. } => {
                img(image.clone()).w(px(sheet_w * scale)).h(px(sheet_h * scale)).rounded(px(2.)).border_1().border_color(theme.border).shadow_lg().into_any_element()
            }
            Preview::Failed(error) => div().p_6().text_sm().text_color(theme.danger).child(error.clone()).into_any_element(),
            _ => div().p_6().text_sm().text_color(theme.muted_foreground).child("Preparando vista previa…").into_any_element(),
        };

        let nav_btn = |id: &'static str, icon: IconName, to: Option<usize>, cx: &mut Context<Self>| {
            Button::new(id).small().ghost().icon(icon).disabled(to.is_none()).on_click(cx.listener(move |this, _, _, cx| {
                if let Some(target) = to {
                    this.show_page(target, cx);
                }
            }))
        };

        let mut zoom_bar = div().flex().items_center().gap_1();
        for (at, preset) in Zoom::PRESETS.into_iter().enumerate() {
            zoom_bar = zoom_bar.child(Button::new(("zoom", at)).xsmall().ghost().selected(self.zoom == preset).label(preset.label()).on_click(cx.listener(move |this, _, _, cx| {
                this.zoom = preset;
                cx.notify();
            })));
        }

        let bottom_bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .h_10()
            .px_3()
            .bg(theme.background)
            .border_t_1()
            .border_color(theme.border)
            .child(nav_btn("page-first", IconName::ChevronsLeft, first, cx))
            .child(nav_btn("page-prev", IconName::ChevronLeft, previous, cx))
            .child(div().min_w(px(108.)).text_center().text_xs().font_medium().child(if pages == 0 { String::new() } else { format!("Página {} de {pages}", shown + 1) }))
            .child(nav_btn("page-next", IconName::ChevronRight, next, cx))
            .child(nav_btn("page-last", IconName::ChevronsRight, last, cx))
            .child(metra_ui::estilo::toolbar::rule(cx))
            .child(zoom_bar)
            .child(div().flex_1().min_w_0().px_2().child(status_label(&self.status, cx)))
            .child(pill_toned(sheet_summary(&self.settings.page), Tone::Muted, cx));

        let zoom_is_fit = self.zoom == Zoom::Fit;
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(
                div().id("studio-canvas").flex_1().min_h_0().overflow_scroll().bg(metra_ui::estilo::theme::surface_subtle(cx)).flex().items_center().justify_center().p_5().child(content).on_scroll(
                    cx.listener(move |this, event: &ScrollEvent, _, cx| {
                        if !zoom_is_fit {
                            return;
                        }
                        let dy = f32::from(event.delta.pixel_delta(px(18.)).y);
                        if dy < -4.
                            && let Some(next) = next
                        {
                            this.show_page(next, cx);
                        } else if dy > 4.
                            && let Some(prev) = previous
                        {
                            this.show_page(prev, cx);
                        }
                    }),
                ),
            )
            .child(bottom_bar)
    }
}

impl Render for PrintStudio {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.write_fields(window, cx);
        let title_bar = TitleBar::new().child(div().flex().items_center().gap_2().px_2().text_xs().font_medium().child(format!("Metra Impresión — {}", self.name)));
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(cx.theme().muted)
            .text_color(cx.theme().foreground)
            .child(title_bar)
            .child(self.top_bar(cx))
            .child(div().flex_1().min_h_0().flex().child(self.inspector(cx)).child(self.preview_stage(window, cx)))
    }
}
