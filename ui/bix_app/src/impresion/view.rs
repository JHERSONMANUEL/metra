//! How the print dialog is drawn: modern grouped option cards on the left and an elevated
//! page preview stage with full page controls on the right.

use super::*;
use gpui_kit::base::StyledExt;
use std::borrow::Cow;

impl PrintDialog {
    /// A compact modern section card inside the print options panel.
    fn group(title: impl Into<SharedString>, cx: &App) -> Div {
        let theme = cx.theme();
        div()
            .flex()
            .flex_col()
            .gap_2p5()
            .p_3()
            .rounded_lg()
            .bg(theme.background)
            .border_1()
            .border_color(crate::estilo::theme::edge(cx))
            .child(div().text_xs().font_semibold().text_color(theme.muted_foreground).child(title.into()))
    }

    /// One labelled line of the dialog.
    fn line(label: impl Into<SharedString>, content: impl IntoElement, cx: &App) -> Div {
        div()
            .flex()
            .items_center()
            .gap_2p5()
            .child(div().w(px(84.)).flex_none().text_xs().font_medium().text_color(cx.theme().muted_foreground).child(label.into()))
            .child(div().flex().flex_1().flex_wrap().items_center().gap_1().child(content))
    }

    /// Buttons of which one is chosen.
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

    /// A value with a button to lower it and another to raise it; a side without a change is
    /// disabled (the value is at its end).
    fn stepper(id: &'static str, shown: impl IntoElement, (less_hint, more_hint): (Cow<'static, str>, Cow<'static, str>), (less, more): (Option<Step>, Option<Step>), cx: &mut Context<Self>) -> Div {
        let side = |at: usize, icon: IconName, hint: Cow<'static, str>, change: Option<Step>, cx: &mut Context<Self>| {
            Button::new((id, at)).small().outline().icon(icon).tooltip(hint).disabled(change.is_none()).on_click(cx.listener(move |this, _, _, cx| {
                if let Some(change) = change {
                    this.set(change, cx);
                }
            }))
        };
        div().flex().items_center().gap_1p5().child(side(0, IconName::Minus, less_hint, less, cx)).child(div().min_w(px(48.)).text_center().text_sm().font_medium().child(shown)).child(side(
            1,
            IconName::Plus,
            more_hint,
            more,
            cx,
        ))
    }

    /// The page shown, fitted into the preview's room, over a sleek navigation bar.
    fn preview(&self, (room_w, room_h): (f32, f32), cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let (muted, border, danger, backdrop) = (theme.muted_foreground, theme.border, theme.danger, crate::estilo::theme::surface_subtle(cx));
        let note = |text: String| div().px_4().text_sm().text_center().text_color(muted).child(text);
        let (sheet_w, sheet_h) = self.settings.page.size_mm();
        let fit = ((room_w - 36.) / sheet_w).min((room_h - 36.) / sheet_h);
        let (shown, pages) = match &self.preview {
            Preview::Ready { laid, page, .. } => (*page, laid.page_count()),
            _ => (0, 0),
        };
        let content = match &self.preview {
            Preview::Ready { image: Some(image), .. } => img(image.clone()).w(px(sheet_w * fit)).h(px(sheet_h * fit)).rounded(px(2.)).border_1().border_color(border).shadow_lg().into_any_element(),
            Preview::Failed(error) => note(error.clone()).text_color(danger).into_any_element(),
            _ => note(t!("print.preview_working").to_string()).into_any_element(),
        };
        let turn = |id: &'static str, icon: IconName, hint: String, to: Option<usize>, cx: &mut Context<Self>| {
            Button::new(id).small().ghost().icon(icon).tooltip(hint).disabled(to.is_none()).on_click(cx.listener(move |this, _, _, cx| {
                if let Some(page) = to {
                    this.show_page(page, cx);
                }
            }))
        };
        let previous = shown.checked_sub(1);
        let next = Some(shown + 1).filter(|page| *page < pages);
        let bar = div()
            .flex()
            .items_center()
            .gap_1()
            .px_2p5()
            .py_1p5()
            .rounded_lg()
            .bg(theme.background)
            .border_1()
            .border_color(crate::estilo::theme::edge(cx))
            .text_xs()
            .child(turn("print-previous-page", IconName::ChevronLeft, t!("print.previous_page").to_string(), previous, cx))
            .child(div().min_w(px(104.)).text_center().font_medium().child(match pages {
                0 => String::new(),
                pages => t!("print.page_of", page = shown + 1, pages = pages).to_string(),
            }))
            .child(turn("print-next-page", IconName::ChevronRight, t!("print.next_page").to_string(), next, cx))
            .child(div().flex_1())
            .child(bix_ui::form::pill_toned(format!("{} · {}%", sheet_label(&self.settings.page), self.settings.page.scale), bix_ui::form::Tone::Muted, cx));
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap_2()
            .w(px(room_w))
            .child(div().flex().items_center().justify_center().h(px(room_h)).rounded_xl().border_1().border_color(border).bg(backdrop).child(content).on_scroll(cx.listener(
                move |this, event: &ScrollEvent, _, cx| {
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
                },
            )))
            .child(bar)
    }
}

impl Render for PrintDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (_, preview_room) = room(window);
        let page = self.settings.page;
        let entity = cx.entity().downgrade();
        let printers = self.printers.clone();
        let has_printers = printers.as_ref().is_some_and(|p| !p.0.is_empty());
        let no_printers = self.printers.is_some() && !has_printers;
        let chosen = self.settings.printer.clone();
        let printer = Button::new("print-printer").small().outline().icon(IconName::ChevronDown).label(self.printer_label()).disabled(!has_printers).dropdown_menu(move |mut menu, _, _| {
            if let Some(printers) = &printers {
                let (names, default) = &**printers;
                for name in names {
                    let entity = entity.clone();
                    // The default one is kept as "default", so it follows Windows if that changes.
                    let pick = (Some(name) != default.as_ref()).then(|| name.clone());
                    let label = if Some(name) == default.as_ref() { t!("print.default_printer", name = name).to_string() } else { name.clone() };
                    let checked = chosen.as_ref() == Some(name) || (chosen.is_none() && Some(name) == default.as_ref());
                    menu = menu.item(PopupMenuItem::new(label).checked(checked).on_click(move |_, _, cx| {
                        let pick = pick.clone();
                        let _ = entity.update(cx, |this, cx| this.set(|settings| settings.printer = pick, cx));
                    }));
                }
            }
            menu
        });
        let copies = self.settings.copies;
        let (muted, success, danger) = (cx.theme().muted_foreground, cx.theme().success, cx.theme().danger);
        let text_sizes = PageSetup::TEXT_SIZES;
        let text = Self::stepper(
            "print-text",
            format!("{} pt", page.text_pt),
            (t!("print.text_smaller"), t!("print.text_larger")),
            (step_if(page.text_pt > *text_sizes.start(), |s| s.page.text_pt -= 1), step_if(page.text_pt < *text_sizes.end(), |s| s.page.text_pt += 1)),
            cx,
        );
        let scales = PageSetup::SCALES;
        self.write_fields(window, cx);
        // The named margins, then «a medida», which starts from the ones in use.
        let margin_choices = Margins::ALL.into_iter().chain([Margins::Custom(page.margins.mm())]).map(|margins| (margins, margins_label(margins)));
        let margins = self.choices("print-margins", margin_choices, page.margins, |s, v| s.page.margins = v, cx);
        let custom_margins = matches!(page.margins, Margins::Custom(_)).then(|| {
            // As they are read on a sheet: left, right, top, bottom (kept as top, right, bottom, left).
            let sides = [(3, t!("print.margin_left")), (1, t!("print.margin_right")), (0, t!("print.margin_top")), (2, t!("print.margin_bottom"))];
            let mut row = div().flex().flex_wrap().items_center().gap_2().text_xs();
            for (at, label) in sides {
                row = row.child(div().flex().items_center().gap_1().child(div().text_color(muted).child(label.to_string())).child(div().w(px(50.)).child(Input::new(&self.margin_inputs[at]).small())));
            }
            Self::line(t!("print.margins_mm"), row, cx)
        });
        let scale_field = div().flex().items_center().gap_1().child(div().w(px(58.)).child(Input::new(&self.scale_input).small())).child("%");
        let scale = Self::stepper(
            "print-scale",
            scale_field,
            (t!("print.scale_down"), t!("print.scale_up")),
            (step_if(page.scale > *scales.start(), |s| s.page.scale = s.page.scale.saturating_sub(SCALE_STEP)), step_if(page.scale < *scales.end(), |s| s.page.scale += SCALE_STEP)),
            cx,
        );
        let destination_group = Self::group(t!("print.printer"), cx).child(Self::line(t!("print.printer"), printer, cx)).child(Self::line(
            t!("print.copies"),
            Self::stepper("print-copies", copies.to_string(), (t!("print.fewer"), t!("print.more")), (step_if(copies > 1, |s| s.copies -= 1), step_if(copies < 99, |s| s.copies += 1)), cx),
            cx,
        ));
        let sheet_group = Self::group(t!("print.paper"), cx)
            .child(Self::line(t!("print.paper"), self.choices("print-paper", Paper::COMMON.map(|paper| (paper, paper_name(paper))), page.paper, |s, v| s.page.paper = v, cx), cx))
            .child(Self::line(
                t!("print.orientation"),
                self.choices("print-orientation", [(false, t!("print.portrait")), (true, t!("print.landscape"))], page.landscape, |s, v| s.page.landscape = v, cx),
                cx,
            ))
            .child(Self::line(t!("print.margins"), margins, cx))
            .children(custom_margins);
        let style_group = Self::group(t!("print.scale"), cx).child(Self::line(t!("print.text_size"), text, cx)).child(Self::line(t!("print.scale"), scale, cx));
        let options = div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(OPTIONS_WIDTH))
            .gap_2p5()
            .child(destination_group)
            .child(sheet_group)
            .child(style_group)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .pt_1()
                    .child(
                        Button::new("print-save-default")
                            .small()
                            .outline()
                            .label(t!("print.save_default"))
                            .tooltip(t!("print.save_default_hint"))
                            .on_click(cx.listener(|this, _, _, cx| this.save_default(cx))),
                    )
                    .child(Button::new("print-reset").small().ghost().label(t!("print.reset")).tooltip(t!("print.reset_hint")).on_click(cx.listener(|this, _, _, cx| this.reset(cx))))
                    .children(self.default_saved.map(|saved| match saved {
                        Ok(()) => div().text_xs().text_color(success).child(t!("print.default_saved")),
                        Err(()) => div().text_xs().text_color(danger).child(t!("print.default_not_saved")),
                    })),
            )
            // A plotter's sheet, or a computer without printers: the PDF is the way.
            .when(no_printers || page.paper.is_large(), |options| options.child(bix_ui::form::notice_banner(t!("print.pdf_note").to_string(), bix_ui::form::Tone::Muted, cx)));
        div().flex().gap_4().py_2().child(options).child(self.preview(preview_room, cx))
    }
}
