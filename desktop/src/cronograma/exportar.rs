//! The schedule out of BIX and back: a Microsoft Project file (MSPDI XML, which Project,
//! ProjectLibre and GanttProject open), the data with instructions for any AI chat (a `.txt` to
//! upload to ChatGPT, Claude.ai, Gemini...) for the whole schedule or one part of it (only the
//! predecesoras, only the durations, fitting the plazo), and that chat's answer back (the
//! `.json` it gives), read, checked and saved by BIX itself, whole or only a part of it, no
//! assistant and no internet needed.

use bix_core::cronograma::msproject::project_xml;
use bix_core::ia::cronograma::{self, Parts, Request};
use bix_core::ia::profile::AssistantProfile;
use gpui_kit::{
    assets::IconName,
    component::{
        Disableable, Sizable,
        button::{Button, ButtonVariants},
        menu::{DropdownMenu, PopupMenuItem},
    },
    *,
};
use rust_i18n::t;

use super::Schedule;
use crate::comun::estilo::toolbar::tool;
use crate::conexion::server::renewing;
use crate::ia::assistant_error::{ai_in_words, notes_in_words};

impl Schedule {
    /// The `Exportar` button of the top bar, with its menu.
    pub(super) fn export_tools(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity().downgrade();
        let locked = self.plan.is_none() || self.busy;
        let locked_write = self.read_only();
        tool(Button::new("schedule-export")).ghost().small().icon(IconName::ChevronDown).label(t!("schedule.export")).tooltip(t!("schedule.export_tip")).disabled(locked).dropdown_menu(
            move |menu, _, _| {
                let project = entity.clone();
                let mut menu = menu.item(PopupMenuItem::new(t!("schedule.export_project")).icon(IconName::FileText).on_click(move |_, _, cx| {
                    let _ = project.update(cx, |this, cx| this.export_project(cx));
                }));
                menu = menu.separator().label(t!("schedule.ai_ask"));
                for request in Request::ALL {
                    let save = entity.clone();
                    menu = menu.item(PopupMenuItem::new(request_label(request)).icon(IconName::FileText).on_click(move |_, _, cx| {
                        let _ = save.update(cx, |this, cx| this.save_for_ai(request, cx));
                    }));
                }
                menu = menu.separator().label(t!("schedule.ai_apply"));
                for (label, parts) in apply_choices() {
                    let open = entity.clone();
                    menu = menu.item(PopupMenuItem::new(label).icon(IconName::FolderOpen).disabled(locked_write).on_click(move |_, _, cx| {
                        let _ = open.update(cx, |this, cx| this.open_from_ai(parts, cx));
                    }));
                }
                menu
            },
        )
    }

    /// Asks where, then writes the `.xml` off the UI thread.
    fn export_project(&mut self, cx: &mut Context<Self>) {
        let (Some(plan), Some(data)) = (self.plan.clone(), self.data.clone()) else { return };
        let name = self.project_name.to_string();
        // Built now, from the plan on screen; only the writing waits for the dialog.
        let xml = project_xml(&name, &self.snapshot.items, &data, &plan);
        let receiver = cx.prompt_for_new_path(&crate::comun::documents_folder(), Some(&short_name(&name, "xml")));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(mut path))) = receiver.await else { return };
            if path.extension().is_none() {
                path.set_extension("xml");
            }
            let written = cx.background_spawn(async move { crate::comun::write_whole(&path, xml).map(|()| path) }).await;
            let _ = this.update(cx, |this, cx| match written {
                Ok(path) => {
                    this.error = false;
                    this.message = t!("schedule.exported", path = path.display()).into();
                    cx.notify();
                }
                Err(error) => this.say_error(t!("schedule.export_failed", error = error), cx),
            });
        })
        .detach();
    }

    /// The data and the instructions for `request`, as they are on screen, as a `.txt` to upload
    /// to any AI chat.
    fn save_for_ai(&mut self, request: Request, cx: &mut Context<Self>) {
        // The instructions are the cronograma assistant's (its `export`), as the user may have edited them.
        let profile = match AssistantProfile::load(&crate::ia::profiles_folder(), "cronograma") {
            Ok(profile) => profile,
            Err(error) => return self.say_error(crate::ia::assistant_error::profile_in_words(&error), cx),
        };
        let (Some(plan), Some(data)) = (&self.plan, &self.data) else { return };
        let text = cronograma::export(&profile, &cronograma::data_text(&self.project_name, &self.snapshot, data, plan), request.instruction(&profile));
        let name = short_name(&self.project_name, "txt");
        let receiver = cx.prompt_for_new_path(&crate::comun::documents_folder(), Some(&name));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(mut path))) = receiver.await else { return };
            if path.extension().is_none() {
                path.set_extension("txt");
            }
            let written = cx.background_spawn(async move { crate::comun::write_whole(&path, text).map(|()| path) }).await;
            let _ = this.update(cx, |this, cx| match written {
                Ok(path) => {
                    this.error = false;
                    this.message = t!("schedule.saved_for_ai", path = path.display()).into();
                    cx.notify();
                }
                Err(error) => this.say_error(t!("schedule.export_failed", error = error), cx),
            });
        })
        .detach();
    }

    /// The chat's answer from a file (its `.json`, or any text holding it), read off the UI
    /// thread, checked against the budget and saved at once (only its `parts`): what is not valid
    /// is left out and said.
    fn open_from_ai(&mut self, parts: Parts, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some(t!("schedule.import_ai_file").into()) });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let read = cx.background_spawn(async move { read_answer(&path) }).await;
            let _ = this.update(cx, |this, cx| match read {
                Ok(text) => this.import_answer(&text, parts, cx),
                Err(error) => this.say_error(t!("schedule.import_failed", error = error), cx),
            });
        })
        .detach();
    }

    /// Checks an answer and saves what it changes in one transaction.
    fn import_answer(&mut self, text: &str, parts: Parts, cx: &mut Context<Self>) {
        if self.locked() {
            return;
        }
        let checked = {
            let (Some(data), Some(plan)) = (&self.data, &self.plan) else { return };
            cronograma::import(text, &self.snapshot, data, plan).map(|proposal| (proposal.dropped, proposal.to_save(Some(&data.tasks), parts)))
        };
        let (dropped, tasks) = match checked {
            Ok(checked) => checked,
            Err(error) => return self.say_error(ai_in_words(&error), cx),
        };
        let left_out = notes_in_words("", dropped);
        if tasks.is_empty() {
            return self.say_error(format!("{} {left_out}", t!("schedule.import_nothing")).trim_end().to_owned(), cx);
        }
        let done = format!("{} {left_out}", t!("schedule.imported", count = tasks.len())).trim_end().to_owned();
        let repository = self.repository.clone();
        let credentials = self.credentials.clone();
        self.write_saying(done.into(), cx, async move {
            let (repository, tasks) = (&repository, &tasks);
            renewing(credentials.as_ref(), repository.connection(), move || repository.save_tasks(tasks)).await
        });
    }
}

/// What each request is called in the menu.
pub(super) fn request_label(request: Request) -> String {
    match request {
        Request::Complete => t!("schedule.ai_complete"),
        Request::Links => t!("schedule.ai_links"),
        Request::Durations => t!("schedule.ai_durations"),
        Request::FitTerm => t!("schedule.ai_fit_term"),
    }
    .to_string()
}

/// The ways an answer may be applied: whole, or one part of it.
fn apply_choices() -> [(String, Parts); 4] {
    [
        (t!("schedule.apply_all").to_string(), Parts::ALL),
        (t!("schedule.apply_links").to_string(), Request::Links.parts()),
        (t!("schedule.apply_durations").to_string(), Request::Durations.parts()),
        (t!("schedule.apply_dates").to_string(), Parts { start: true, progress: true, ..Parts::NONE }),
    ]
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
