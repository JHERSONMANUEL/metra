//! Metra → Delphin: 1. the `.metra` (read and checked), 2. «Crear base Delphin» asks the new file's
//! name and writes it from the base the program carries. The base written is read back and compared.

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::{
    component::{
        ActiveTheme, Disableable,
        button::{Button, ButtonVariants},
    },
    *,
};
use metra_backup::metra_files::ProjectFile;

use super::{Conversiones, Outcome, documents, file_label, heading, outcome, safe_name, step, texts};
use crate::delphin::from_metra;
use crate::delphin::to_metra::Counts;

/// The `.metra` files a project is kept in are a few MB; a larger one is not a project.
const METRA_MAX: u64 = 256 << 20;

#[derive(Default)]
pub(super) struct State {
    file: Option<(PathBuf, Arc<ProjectFile>)>,
    outcome: Option<Outcome>,
}

impl Conversiones {
    pub(super) fn delphin_panel(&self, cx: &mut Context<Self>) -> Div {
        let state = &self.from_metra;
        let quiet = cx.theme().muted_foreground;
        let choose_metra = Button::new("choose-metra").outline().label(texts::CHOOSE_METRA).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.choose_metra(cx)));
        let metra = step(1, texts::STEP_METRA, state.file.is_some(), cx)
            .child(div().flex().items_center().gap_3().child(choose_metra).child(file_label(state.file.as_ref().map(|(p, _)| p.as_path()), cx)))
            .children(state.file.as_ref().map(|(_, file)| div().text_color(quiet).child(format!("{} — {}", file.project.name, texts::counts(&Counts::of(file))))));
        let create = state.file.is_some().then(|| {
            let button = Button::new("create-delphin").primary().label(texts::CREATE).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.create_delphin(cx)));
            step(2, texts::STEP_CREATE, state.outcome.is_some(), cx).child(div().flex().child(button)).children(state.outcome.as_ref().map(|o| outcome("show-delphin", o, cx)))
        });
        div().flex().flex_col().gap_4().child(heading(texts::METRA_TO_DELPHIN, texts::FROM_METRA_HINT, cx)).child(metra).children(create)
    }

    fn choose_metra(&mut self, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some(texts::PICK_METRA.into()) });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let _ = this.update(cx, |state, cx| state.begin(cx));
            let reading = path.clone();
            let read = cx.background_spawn(async move { read_metra(&reading) }).await;
            let _ = this.update(cx, |state, cx| match read {
                Ok(file) => {
                    state.from_metra.file = Some((path, Arc::new(file)));
                    state.from_metra.outcome = None;
                    state.finish(cx);
                }
                Err(error) => state.fail(error, cx),
            });
        })
        .detach();
    }

    /// Asks the new file's name, then writes the base off the UI thread.
    fn create_delphin(&mut self, cx: &mut Context<Self>) {
        let Some((metra, file)) = self.from_metra.file.clone() else { return };
        if self.busy {
            return;
        }
        let folder = metra.parent().map(PathBuf::from).filter(|p| p.is_dir()).unwrap_or_else(documents);
        let receiver = cx.prompt_for_new_path(&folder, Some(&format!("{}.sqlite", safe_name(&file.project.name))));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(mut path))) = receiver.await else { return };
            if path.extension().is_none() {
                path.set_extension("sqlite");
            }
            let _ = this.update(cx, |state, cx| {
                state.from_metra.outcome = None;
                state.begin(cx);
            });
            let done = cx
                .background_spawn(async move {
                    let written = from_metra::write(&file, from_metra::EMPTY_BASE, &path).map_err(|e| e.to_string())?;
                    Ok::<_, String>(Outcome { summary: texts::written(&written), notes: written.notes, path })
                })
                .await;
            let _ = this.update(cx, |state, cx| match done {
                Ok(outcome) => {
                    state.from_metra.outcome = Some(outcome);
                    state.finish(cx);
                }
                Err(error) => state.fail(error, cx),
            });
        })
        .detach();
    }
}

/// A `.metra` read, decoded and checked, or why not, in words.
fn read_metra(path: &std::path::Path) -> Result<ProjectFile, String> {
    read_metra_bytes(path).map(|(_, file)| file)
}

/// A `.metra` read and checked, with its bytes as they are (the plugin sends them to Metra).
pub(super) fn read_metra_bytes(path: &std::path::Path) -> Result<(Vec<u8>, ProjectFile), String> {
    let size = std::fs::metadata(path).map_err(|e| texts::not_read(path, &e))?.len();
    if size > METRA_MAX {
        return Err(texts::not_read(path, &"el archivo es demasiado grande para un proyecto"));
    }
    let bytes = std::fs::read(path).map_err(|e| texts::not_read(path, &e))?;
    let file = ProjectFile::decode(&bytes).map_err(|e| texts::not_read(path, &e))?;
    file.check().map_err(|e| texts::not_read(path, &e))?;
    Ok((bytes, file))
}
