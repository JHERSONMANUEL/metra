//! The schedule out of Metra and back: a Microsoft Project file (MSPDI XML, which Project,
//! ProjectLibre and GanttProject open), the data with instructions for any AI chat (a `.txt` to
//! upload to ChatGPT, Claude.ai, Gemini...) for the whole schedule within the plazo or only its
//! predecesoras, and that chat's answer back (the `.json` it gives), read, checked and saved by
//! Metra itself: the file says which of the two it is and only that is applied. No assistant and
//! no internet needed.

use gpui_kit::{
    component::{
        Disableable, Sizable,
        button::{Button, ButtonVariants},
        menu::{DropdownMenu, PopupMenuItem},
    },
    *,
};
use metra_cronograma::ScheduleStore;
use metra_cronograma::msproject::{import_project_xml, project_xml, project_xml_with_resources};
use metra_cronograma::ia::{self as cronograma_ia, Request};
use metra_ia::profile::AssistantProfile;
use rust_i18n::t;

use super::Schedule;
use metra_app::estilo::toolbar::tool;
use metra_app::ia::assistant_error::{ai_in_words, notes_in_words};

impl Schedule {
    /// Separate `Exportar` menu (Excel for Valorizado & Insumos — everything except Gantt — plus MS Project & AI).
    pub(super) fn export_tools(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity().downgrade();
        let locked = self.plan.is_none() || self.status.busy;
        let locked_write = self.read_only();
        use metra_app::estilo::icons;
        tool(Button::new("schedule-export"))
            .ghost()
            .small()
            .icon(icons::EXPORT)
            .label("Exportar")
            .dropdown_caret(true)
            .tooltip("Exportar cronograma a Excel (.xlsx), MS Project XML o IA")
            .disabled(locked)
            .dropdown_menu(move |menu, _, _| {
                let excel_valued = entity.clone();
                let excel_supplies = entity.clone();
                let project_only = entity.clone();
                let project_full = entity.clone();
                let import_msp = entity.clone();
                let mut menu = menu
                    .label("Exportar a Excel (.xlsx)")
                    .item(PopupMenuItem::new(t!("schedule.report_valued")).icon(icons::EXPORT).on_click(move |_, _, cx| {
                        let _ = excel_valued.update(cx, |this, cx| this.export_excel_tab(super::Tab::Valued, cx));
                    }))
                    .item(PopupMenuItem::new(t!("schedule.report_supplies")).icon(icons::EXPORT).on_click(move |_, _, cx| {
                        let _ = excel_supplies.update(cx, |this, cx| this.export_excel_tab(super::Tab::Supplies, cx));
                    }))
                    .separator()
                    .label("MS Project")
                    .item(PopupMenuItem::new(t!("schedule.export_project")).icon(icons::EXPORT).on_click(move |_, _, cx| {
                        let _ = project_only.update(cx, |this, cx| this.export_project(false, cx));
                    }))
                    .item(PopupMenuItem::new(t!("schedule.export_project_resources")).icon(icons::EXPORT).on_click(move |_, _, cx| {
                        let _ = project_full.update(cx, |this, cx| this.export_project(true, cx));
                    }))
                    .item(PopupMenuItem::new(t!("schedule.import_project")).icon(icons::IMPORT).disabled(locked_write).on_click(move |_, _, cx| {
                        let _ = import_msp.update(cx, |this, cx| this.open_from_project(cx));
                    }));
                menu = menu.separator().label(t!("schedule.ai_ask"));
                for request in Request::ALL {
                    let save = entity.clone();
                    menu = menu.item(PopupMenuItem::new(request_label(request)).icon(icons::EXPORT).on_click(move |_, _, cx| {
                        let _ = save.update(cx, |this, cx| this.save_for_ai(request, cx));
                    }));
                }
                let open = entity.clone();
                menu.separator().item(PopupMenuItem::new(t!("schedule.import_ai")).icon(icons::IMPORT).disabled(locked_write).on_click(move |_, _, cx| {
                    let _ = open.update(cx, |this, cx| this.open_from_ai(cx));
                }))
            })
    }

    /// Direct `Reportes` button for PDF / Print preview of the open schedule tab.
    pub(super) fn reports_tools(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let locked = self.plan.is_none() || self.status.busy;
        use metra_app::estilo::icons;
        tool(Button::new("schedule-reports"))
            .outline()
            .small()
            .icon(icons::REPORTS)
            .label(t!("budget.reports"))
            .tooltip("Imprimir rápido (PDF) o previsualizar la pestaña actual")
            .disabled(locked)
            .on_click(cx.listener(|this, _, window, cx| this.print_verified(window, cx)))
    }

    /// Asks where, then builds and writes the `.xml` completely off the UI thread (with or without resources).
    fn export_project(&mut self, with_resources: bool, cx: &mut Context<Self>) {
        let (Some(plan), Some(data)) = (self.plan.as_deref().cloned(), self.data.clone()) else { return };
        let snapshot = self.snapshot.clone();
        let name = self.project_name.to_string();
        let receiver = cx.prompt_for_new_path(&metra_app::documents_folder(), Some(&short_name(&name, "xml")));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(mut path))) = receiver.await else { return };
            if path.extension().is_none() {
                path.set_extension("xml");
            }
            let written = cx
                .background_spawn(async move {
                    let xml = if with_resources {
                        project_xml_with_resources(&name, &snapshot, &data, &plan)
                    } else {
                        project_xml(&name, &snapshot.items, &data, &plan)
                    };
                    metra_app::write_whole(&path, xml).map(|()| path)
                })
                .await;
            let _ = this.update(cx, |this, cx| match written {
                Ok(path) => {
                    this.status.say(t!("schedule.exported", path = path.display()));
                    cx.notify();
                }
                Err(error) => this.say_error(t!("schedule.export_failed", error = error), cx),
            });
        })
        .detach();
    }

    /// The data and the instructions for `request`, as they are on screen, as a `.txt` to upload
    /// to any AI chat — built and written completely off the UI thread.
    fn save_for_ai(&mut self, request: Request, cx: &mut Context<Self>) {
        let (Some(plan), Some(data)) = (self.plan.as_deref().cloned(), self.data.clone()) else { return };
        let snapshot = self.snapshot.clone();
        let project_name = self.project_name.clone();
        let name = short_name(&project_name, "txt");
        let receiver = cx.prompt_for_new_path(&metra_app::documents_folder(), Some(&name));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(mut path))) = receiver.await else { return };
            if path.extension().is_none() {
                path.set_extension("txt");
            }
            let written: Result<std::path::PathBuf, String> = cx
                .background_spawn(async move {
                    let profile = AssistantProfile::load(&metra_app::ia::profiles_folder(), "cronograma")
                        .map_err(|error| metra_app::ia::assistant_error::profile_in_words(&error))?;
                    let text = cronograma_ia::export(&profile, &cronograma_ia::data_text(&project_name, &snapshot, &data, &plan), request);
                    metra_app::write_whole(&path, text)
                        .map(|()| path)
                        .map_err(|error| t!("schedule.export_failed", error = error).into_owned())
                })
                .await;
            let _ = this.update(cx, |this, cx| match written {
                Ok(path) => {
                    this.status.say(t!("schedule.saved_for_ai", path = path.display()));
                    cx.notify();
                }
                Err(error) => this.say_error(error, cx),
            });
        })
        .detach();
    }

    /// Reads and parses an MS Project `.xml` file completely off the UI thread, then saves in one tx.
    fn open_from_project(&mut self, cx: &mut Context<Self>) {
        if self.locked() {
            return;
        }
        let (Some(data), Some(plan)) = (self.data.clone(), self.plan.as_deref().cloned()) else { return };
        let snapshot = self.snapshot.clone();
        let receiver = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some(t!("schedule.import_project_file").into()) });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let parsed = cx
                .background_spawn(async move {
                    let xml = read_xml(&path).map_err(|error| t!("schedule.import_failed", error = error).into_owned())?;
                    import_project_xml(&xml, &snapshot.items, &data, &plan)
                })
                .await;
            let _ = this.update(cx, |this, cx| match parsed {
                Ok(imported) => {
                    if this.locked() {
                        return;
                    }
                    if imported.tasks.is_empty() {
                        return this.say_error(t!("schedule.import_nothing"), cx);
                    }
                    let done = t!("schedule.imported_project", count = imported.tasks.len(), matched = imported.matched).into_owned();
                    let ctx = this.ctx.clone();
                    let tasks = imported.tasks;
                    this.write_saying(done.into(), cx, async move {
                        let tasks = &tasks;
                        ctx.renewing(|| ctx.repository.save_tasks(tasks)).await
                    });
                }
                Err(error) => this.say_error(error, cx),
            });
        })
        .detach();
    }

    /// Reads and validates an AI answer file completely off the UI thread, then saves in one tx.
    fn open_from_ai(&mut self, cx: &mut Context<Self>) {
        if self.locked() {
            return;
        }
        let (Some(data), Some(plan)) = (self.data.clone(), self.plan.as_deref().cloned()) else { return };
        let snapshot = self.snapshot.clone();
        let receiver = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some(t!("schedule.import_ai_file").into()) });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let parsed = cx
                .background_spawn(async move {
                    let text = read_answer(&path).map_err(|error| t!("schedule.import_failed", error = error).into_owned())?;
                    cronograma_ia::import(&text, &snapshot, &data, &plan)
                        .map(|proposal| (proposal.dropped, proposal.finish, proposal.to_save(Some(&data.tasks), proposal.parts)))
                        .map_err(|error| ai_in_words(&error))
                })
                .await;
            let _ = this.update(cx, |this, cx| match parsed {
                Ok((dropped, finish, tasks)) => {
                    if this.locked() {
                        return;
                    }
                    let left_out = notes_in_words("", dropped);
                    if tasks.is_empty() {
                        return this.say_error(format!("{} {left_out}", t!("schedule.import_nothing")).trim_end().to_owned(), cx);
                    }
                    let their_finish = finish.map(|date| t!("schedule.import_ai_finish", date = date.display()).into_owned()).unwrap_or_default();
                    let done = [t!("schedule.imported", count = tasks.len()).into_owned(), their_finish, left_out]
                        .into_iter()
                        .filter(|part| !part.is_empty())
                        .collect::<Vec<_>>()
                        .join(" ");
                    let ctx = this.ctx.clone();
                    this.write_saying(done.into(), cx, async move {
                        let tasks = &tasks;
                        ctx.renewing(|| ctx.repository.save_tasks(tasks)).await
                    });
                }
                Err(error) => this.say_error(error, cx),
            });
        })
        .detach();
    }
}

/// What each request is called in the menu.
pub(super) fn request_label(request: Request) -> String {
    match request {
        Request::Complete => t!("schedule.ai_complete"),
        Request::Links => t!("schedule.ai_links"),
    }
    .to_string()
}

/// A short file name from the project's: its first letters and digits (spaces as `_`), so a
/// long name does not make a path Windows refuses. «proyecto» when none is left.
fn short_name(project: &str, extension: &str) -> String {
    const LONGEST: usize = 24;
    let mut name: String = project.split_whitespace().collect::<Vec<_>>().join("_").chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').take(LONGEST).collect();
    if name.trim_matches('_').is_empty() {
        name = "proyecto".to_owned();
    }
    format!("{}.{extension}", name.trim_end_matches('_'))
}

/// An MS Project XML file's text (capped at 128 MB so a huge file with timephased data still opens).
fn read_xml(path: &std::path::Path) -> std::io::Result<String> {
    const MAX: u64 = 128 << 20;
    if std::fs::metadata(path)?.len() > MAX {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, format!("> {} MB", MAX >> 20)));
    }
    Ok(String::from_utf8(std::fs::read(path)?).unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned()))
}

/// An answer file's text. A schedule's answer is a few hundred kB at most: a larger file is
/// not one (and is not read whole into memory).
fn read_answer(path: &std::path::Path) -> std::io::Result<String> {
    const MAX: u64 = 20 << 20;
    if std::fs::metadata(path)?.len() > MAX {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, format!("> {} MB", MAX >> 20)));
    }
    // Valid UTF-8 (the usual case) becomes the String in place; only a damaged file is copied.
    Ok(String::from_utf8(std::fs::read(path)?).unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned()))
}
