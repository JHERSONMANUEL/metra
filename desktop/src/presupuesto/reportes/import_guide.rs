//! The import guide: before a file is chosen, what BIX reads from it. Each column with what
//! goes in it and an example, the rules that matter, and a template to fill in: the budget's
//! own rows as that file, or an example when it has none. A new kind of file to import is one
//! more arm in `columns` and `notes`.

use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, WindowExt,
        button::{Button, ButtonVariants},
        dialog::DialogFooter,
    },
    *,
};
use rust_i18n::t;

use crate::presupuesto::{Budget, reportes::exchange::Exchange};

/// A column of the file: its heading (as the file has it, in any language of the app), the
/// text that says what goes in it, and an example.
type Column = (&'static str, &'static str, &'static str);

fn columns(what: Exchange) -> &'static [Column] {
    match what {
        Exchange::Sheet => &[
            ("Item", "import_guide.sheet_item", "1.2.3"),
            ("Partida", "import_guide.sheet_name", "Excavación de zanjas"),
            ("Unidad", "import_guide.sheet_unit", "m3"),
            ("Metrado", "import_guide.sheet_quantity", "38.50"),
        ],
        Exchange::Inputs => &[
            ("Insumo", "import_guide.inputs_name", "Cemento Portland tipo I"),
            ("Tipo", "import_guide.inputs_kind", "Materiales"),
            ("Unidad", "import_guide.inputs_unit", "bls"),
            ("Precio", "import_guide.inputs_price", "28.50"),
            ("IU", "import_guide.inputs_index", "21"),
        ],
        Exchange::Indices => &[
            ("Código", "import_guide.indices_code", "21"),
            ("Descripción", "import_guide.indices_name", "Cemento Portland tipo I"),
            ("Mes", "import_guide.indices_month", "2025-03"),
            ("Área 1 … Área 6", "import_guide.indices_area", "512.34"),
        ],
    }
}

/// What to know beyond the columns, most important first.
fn notes(what: Exchange) -> &'static [&'static str] {
    match what {
        Exchange::Sheet => &["import_guide.sheet_titles", "import_guide.sheet_existing", "import_guide.files"],
        Exchange::Inputs => &["import_guide.inputs_existing", "import_guide.files"],
        Exchange::Indices => &["import_guide.indices_values", "import_guide.files"],
    }
}

fn title(what: Exchange) -> String {
    let name = match what {
        Exchange::Sheet => t!("budget.exchange_sheet"),
        Exchange::Inputs => t!("budget.exchange_inputs"),
        Exchange::Indices => t!("budget.exchange_indices"),
    };
    t!("import_guide.title", what = name).to_string()
}

impl Budget {
    /// Opens the guide for `what`; from it, the template is saved or the file chosen.
    pub(in crate::presupuesto) fn open_import(&mut self, what: Exchange, window: &mut Window, cx: &mut Context<Self>) {
        if self.locked() {
            return;
        }
        let (template, choose) = (cx.entity().downgrade(), cx.entity().downgrade());
        open_guide(
            what,
            window,
            cx,
            move |_, cx| {
                let _ = template.update(cx, |budget, cx| budget.export(what, cx));
            },
            move |_, cx| {
                let _ = choose.update(cx, |budget, cx| budget.import(what, cx));
            },
        );
    }
}

/// The guide of the unified indices, for Catálogos: the same columns and notes as the budget's.
pub(crate) fn open_index_guide(window: &mut Window, cx: &mut App, template: impl Fn(&mut Window, &mut App) + 'static, choose: impl Fn(&mut Window, &mut App) + 'static) {
    open_guide(Exchange::Indices, window, cx, template, choose);
}

/// The guide's dialog: `template` saves a file to fill in, `choose` (after the dialog closes)
/// picks the file to import.
fn open_guide(what: Exchange, window: &mut Window, cx: &mut App, template: impl Fn(&mut Window, &mut App) + 'static, choose: impl Fn(&mut Window, &mut App) + 'static) {
    let (template, choose) = (std::rc::Rc::new(template), std::rc::Rc::new(choose));
    {
        window.open_dialog(cx, move |modal, _, cx| {
            let theme = cx.theme();
            let (muted, border, band) = (theme.muted_foreground, theme.border, theme.muted);
            let cell = |width: Option<f32>| {
                let cell = div().px_2().py_1();
                match width {
                    Some(width) => cell.w(px(width)).flex_none(),
                    None => cell.flex_1().min_w_0(),
                }
            };
            let mut table = div().flex().flex_col().border_1().border_color(border).rounded_md().overflow_hidden().text_sm().child(
                div()
                    .flex()
                    .bg(band)
                    .text_xs()
                    .text_color(muted)
                    .child(cell(Some(130.)).child(t!("import_guide.column")))
                    .child(cell(None).child(t!("import_guide.what")))
                    .child(cell(Some(170.)).child(t!("import_guide.example"))),
            );
            for (name, what, example) in columns(what) {
                table = table.child(
                    div()
                        .flex()
                        .border_t_1()
                        .border_color(border)
                        .child(cell(Some(130.)).font_weight(FontWeight::SEMIBOLD).child(*name))
                        .child(cell(None).child(t!(*what).to_string()))
                        .child(cell(Some(170.)).text_color(muted).child(*example)),
                );
            }
            let mut body = div().flex().flex_col().gap_3().py_2().child(div().text_sm().child(t!("import_guide.intro"))).child(table);
            for note in notes(what) {
                body = body.child(div().text_sm().text_color(muted).child(t!(*note).to_string()));
            }
            let (template, choose) = (template.clone(), choose.clone());
            modal.title(title(what)).w(px(720.)).child(body).footer(
                DialogFooter::new()
                    .child(
                        Button::new("import-template")
                            .outline()
                            .icon(IconName::FolderClosed)
                            .label(t!("import_guide.template"))
                            .tooltip(t!("import_guide.template_hint"))
                            .on_click(move |_, window, cx| template(window, cx)),
                    )
                    .child(Button::new("import-choose").primary().icon(IconName::FolderOpen).label(t!("import_guide.choose")).on_click(move |_, window, cx| {
                        window.close_dialog(cx);
                        choose(window, cx);
                    })),
            )
        });
    }
}

#[cfg(test)]
mod tests {
    use rust_i18n::t;

    use super::{Exchange, columns, notes};

    /// Every text the guide names is written (a missing one would show its key).
    #[test]
    fn every_column_and_note_has_its_text() {
        for what in [Exchange::Sheet, Exchange::Inputs, Exchange::Indices] {
            let keys = columns(what).iter().map(|column| column.1).chain(notes(what).iter().copied());
            for key in keys {
                for locale in ["es", "en"] {
                    let text = t!(key, locale = locale);
                    assert!(!text.contains("import_guide."), "{locale}: {key} has no text");
                }
            }
        }
    }
}
