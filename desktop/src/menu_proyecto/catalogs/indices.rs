//! The unified indices from a file: the guide of what it must hold, the template to fill, the
//! import for every project and the month asked when the file leaves it out.

use bix_core::menu_proyecto::{CatalogChange, CatalogList, Usage};
use bix_core::presupuesto::formula::{
    UnifiedIndex,
    indices::{IndexImport, indices_table, parse_indices},
};
use gpui_kit::{
    component::{
        ActiveTheme, Disableable, Sizable,
        button::{Button, ButtonVariants},
        input::{Input, InputState},
    },
    *,
};
use rust_i18n::t;

use crate::comun::on_tokio;
use crate::conexion::error::{SessionError, rule_in_words};
use crate::inicio::{Home, Page};

impl Home {
    /// What the file must hold, before it is chosen: the budget's guide of the indices.
    pub(super) fn open_index_guide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || !self.may_edit_catalogs() {
            return;
        }
        let (template, choose) = (cx.entity().downgrade(), cx.entity().downgrade());
        crate::presupuesto::open_index_guide(
            window,
            cx,
            move |_, cx| {
                let _ = template.update(cx, |this, cx| this.save_index_template(cx));
            },
            move |window, cx| {
                let _ = choose.update(cx, |this, cx| this.import_index_catalog(window, cx));
            },
        );
    }

    /// The template: every index of the catalog (not only the rows shown), one per row with its
    /// code and name, the month and the six areas to fill in. CSV or Excel, as the name typed ends.
    fn save_index_template(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.session.clone() else {
            return;
        };
        let runtime = self.runtime.clone();
        let receiver = cx.prompt_for_new_path(&crate::comun::documents_folder(), Some(&t!("catalogs.template_name")));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(mut path))) = receiver.await else {
                return;
            };
            let read = on_tokio(&runtime, async move { session.renewing(|| async { session.catalog(CatalogList::Indices, "", Usage::All).await.map_err(SessionError::from) }).await }).await;
            let names: Vec<UnifiedIndex> = match read {
                Ok((rows, _)) => rows.into_iter().map(|row| UnifiedIndex { code: row.a, name: row.name }).collect(),
                Err(error) => {
                    let _ = this.update(cx, |this, cx| {
                        tracing::warn!("indices not read for the template: {error}");
                        this.error = true;
                        this.message = error.into();
                        cx.notify();
                    });
                    return;
                }
            };
            if path.extension().is_none() {
                path.set_extension("csv");
            }
            let excel = path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("xlsx"));
            let result = cx
                .background_spawn(async move {
                    let table = indices_table(&names, crate::comun::i18n::words);
                    let bytes = match excel {
                        true => bix_reports::excel::to_xlsx(&table).map_err(|error| rule_in_words(&bix_core::comun::Rule::from(error)))?,
                        false => bix_reports::excel::to_csv(&table).into_bytes(),
                    };
                    crate::comun::write_whole(&path, bytes).map_err(|error| error.to_string())?;
                    Ok::<_, String>(path)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.error = result.is_err();
                this.message = match result {
                    Ok(path) => t!("catalogs.template_saved", path = path.display()).to_string(),
                    Err(error) => {
                        tracing::warn!("index template not saved: {error}");
                        error
                    }
                }
                .into();
                cx.notify();
            });
        })
        .detach();
    }

    /// Picks a file of unified indices (Excel or CSV) and imports it for every project; a file
    /// without months asks for the month first (`month_panel`).
    fn import_index_catalog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || !self.may_edit_catalogs() {
            return;
        }
        self.catalogs.form = None;
        self.catalogs.replace = None;
        let receiver = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some(t!("catalogs.import_indices").into()) });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let excel = path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("xlsx"));
            // Reading and unpacking the file, off the window's thread.
            let read = cx
                .background_spawn(async move {
                    let bytes = crate::comun::read_capped(&path, crate::comun::SHEET_MAX).map_err(|error| t!("sheet.not_read", path = path.display(), error = error).to_string())?;
                    bix_core::presupuesto::reportes::table::import_text(bytes, excel).and_then(|text| parse_indices(&text)).map_err(|rule| rule_in_words(&rule))
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match read {
                _ if this.page != Page::Catalogs || this.catalogs.list != CatalogList::Indices || this.catalogs.similar => {}
                Ok(file) if file.needs_month => {
                    let input = cx.new(|cx| InputState::new(window, cx).placeholder(t!("catalogs.month_placeholder")));
                    input.update(cx, |state, cx| state.focus(window, cx));
                    let enter = crate::comun::on_enter(&input, cx, Self::import_in_month);
                    this.catalogs.month = Some((file, input, enter));
                    cx.notify();
                }
                Ok(file) => this.write_index_import(file.import, file.skipped.len(), cx),
                Err(error) => {
                    tracing::warn!("indices not read: {error}");
                    this.error = true;
                    this.message = error.into();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The month typed for a file without one: its values take it and the import goes.
    fn import_in_month(&mut self, cx: &mut Context<Self>) {
        let Some((file, input, _)) = self.catalogs.month.as_ref() else {
            return;
        };
        let month = input.read(cx).value().to_string();
        let skipped = file.skipped.len();
        match file.clone().in_month(&month) {
            Ok(import) => self.write_index_import(import, skipped, cx),
            Err(rule) => {
                self.error = true;
                self.message = rule_in_words(&rule).into();
                cx.notify();
            }
        }
    }

    fn write_index_import(&mut self, import: IndexImport, skipped: usize, cx: &mut Context<Self>) {
        let done = move |count: usize| match skipped {
            0 => t!("catalogs.indices_imported", count = count).to_string(),
            _ => t!("catalogs.indices_imported_skipped", count = count, skipped = skipped).to_string(),
        };
        self.change_catalog(CatalogChange::ImportIndices(import), done, cx);
    }

    /// The month a file of indices left out, asked over the rows.
    pub(super) fn month_panel(&self, cx: &mut Context<Self>) -> Option<Div> {
        let (_, input, _) = self.catalogs.month.as_ref()?;
        let (muted, border) = (cx.theme().muted_foreground, cx.theme().border);
        Some(
            div()
                .flex()
                .items_center()
                .gap_2()
                .p_3()
                .border_1()
                .border_color(border)
                .rounded_md()
                .child(div().flex_1().min_w_0().text_sm().text_color(muted).child(t!("catalogs.month_needed")))
                .child(div().w(px(200.)).child(Input::new(input).small()))
                .child(Button::new("catalog-month-go").primary().small().label(t!("catalogs.import_go")).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.import_in_month(cx))))
                .child(Button::new("catalog-month-cancel").ghost().small().label(t!("catalogs.cancel")).on_click(cx.listener(|this, _, _, cx| {
                    this.catalogs.month = None;
                    cx.notify();
                }))),
        )
    }
}
