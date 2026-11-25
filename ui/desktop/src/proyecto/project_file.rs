//! The open project saved as a `.metra` file, from its own menu. Bringing projects in, and taking
//! several out, is Metra Conversiones' (`plugin`).

use gpui_kit::*;
use rust_i18n::t;

use crate::{
    comun::{documents_folder, file_safe, on_tokio},
    inicio::Home,
};

impl Home {
    /// Saves the open project as a `.metra` file, to take to another database or keep as a copy.
    /// Any reader may save it.
    pub(crate) fn export_project(&mut self, cx: &mut Context<Self>) {
        if self.status.busy {
            return;
        }
        let (Some(session), Some(name)) = (self.session.clone(), self.open_project_name().map(str::to_owned)) else {
            return;
        };
        let file = format!("{} {}.metra", t!("project_file.name"), file_safe(&name));
        let receiver = cx.prompt_for_new_path(&documents_folder(), Some(&file));
        let runtime = self.runtime.clone();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(mut path))) = receiver.await else {
                return;
            };
            if path.extension().is_none() {
                path.set_extension("metra");
            }
            let _ = this.update(cx, |state, cx| state.begin(t!("project_file.exporting"), cx));
            let read = on_tokio(&runtime, async move { session.call(|| session.export_project(&name)).await }).await;
            let result: Result<std::path::PathBuf, String> = cx
                .background_spawn(async move {
                    let bytes = read.map_err(|error| error.to_string())?;
                    crate::comun::write_whole(&path, bytes).map_err(|error| t!("sheet.not_saved", path = path.display(), error = error).to_string())?;
                    Ok(path)
                })
                .await;
            let _ = this.update(cx, |state, cx| {
                state.status.busy = false;
                state.status.error = result.is_err();
                state.status.message = match result {
                    Ok(path) => t!("project_file.exported", path = path.display()).to_string(),
                    Err(error) => {
                        tracing::warn!("export project failed: {error}");
                        error
                    }
                }
                .into();
                cx.notify();
            });
        })
        .detach();
    }
}
