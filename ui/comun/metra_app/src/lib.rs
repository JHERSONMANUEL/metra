//! What every UI screen in Metra shares: the open-project context (`proyecto::ProjectContext` and
//! `renewing`), the Tokio bridge (`on_tokio`, exit cleanup), saved settings (`config`), errors in
//! the user's words (`errores`), the error log (`log`), interface language (`i18n`), Windows DPAPI
//! secret storage (`secrets`), the partidas tree (`arbol`), date picker helpers (`fecha`),
//! the print dialog & Print Studio launcher (`impresion`), verification before printing
//! (`verificar`), and the shared AI assistant plumbing & chat (`ia`).

#[macro_use]
extern crate rust_i18n;

i18n!("../locales", fallback = "es");

pub mod arbol;
pub mod config;
pub mod errores;
pub mod fecha;
pub mod i18n;
#[cfg(feature = "ia")]
pub mod ia;
pub mod impresion;
pub mod log;
pub mod proyecto;
pub mod secrets;
pub mod verificar;

// The look, the marked rows, the forms' pieces and the file helpers are `metra_ui`'s, shared with
// Metra Conversiones: re-exported here under their usual names.
pub use metra_ui::estilo;
pub use metra_ui::files::{ask_path, documents_folder, file_safe, read_capped, settings_folder, write_whole};

/// Rows marked on a list (`metra_ui::marks`), keyed by record unless a list says otherwise.
pub mod marks {
    use metra_comun::RecordId;
    pub use metra_ui::marks::*;
    pub type Marks<K = RecordId> = metra_ui::marks::Marks<K>;
    pub type Drag<K = RecordId> = metra_ui::marks::Drag<K>;
}
pub use metra_ui::{on_enter, tip};

/// The theme not in use, with its icon and its name in the user's language: what a switch offers.
pub fn theme_switch(cx: &gpui_kit::App) -> (gpui_kit::component::ThemeMode, gpui_kit::assets::IconName, String) {
    let (mode, icon) = estilo::theme::other(cx);
    let label = if mode == gpui_kit::component::ThemeMode::Dark { rust_i18n::t!("palette.dark") } else { rust_i18n::t!("palette.light") };
    (mode, icon, label.into_owned())
}

/// The sheet's look for the reports (PDF, printer and Excel), level by level.
pub fn printed_levels(style: &estilo::sheet_style::SheetStyle) -> metra_documento::Levels {
    use estilo::sheet_style::Level;
    let look = |lvl: Level| {
        let s = style.level(lvl);
        metra_documento::Look {
            color: s.tone.printed(),
            bold: s.bold,
            underline: s.underline,
            size_delta: style.size_delta(lvl),
        }
    };
    metra_documento::Levels {
        level1: look(Level::Title1),
        level2: look(Level::Title2),
        level3: look(Level::Title3),
        level4: look(Level::Title4),
        item: look(Level::Item),
    }
}

/// A fresh path for a test's files: `metra_core`'s, one sweep for the whole run.
#[cfg(test)]
pub(crate) use metra_comun::test_path;

use std::{future::Future, sync::Mutex, time::Duration};

use tokio::{runtime::Runtime, task::JoinHandle};

/// Work that must finish before the program ends (closing a database), started when the app
/// quits. GPUI polls its quit callbacks for only 200 ms, so they start it here and `main` waits.
static ON_EXIT: Mutex<Vec<JoinHandle<()>>> = Mutex::new(Vec::new());

/// Starts `work` on tokio; `wait_on_exit` waits for it before the program ends.
pub fn finish_before_exit(runtime: &Runtime, work: impl Future<Output = ()> + Send + 'static) {
    let task = runtime.spawn(work);
    if let Ok(mut pending) = ON_EXIT.lock() {
        pending.retain(|handle| !handle.is_finished());
        pending.push(task);
    }
}

/// Purges mimalloc heaps across the GPUI UI thread, every Tokio worker thread, and the blocking
/// pool *after* GPUI finishes painting the next frame and dropping the previous `RenderedFrame` /
/// closed window entities, then trims the Windows working set so freed RAM visibly returns to the OS.
pub fn reclaim_ram_deferred(runtime: &std::sync::Arc<Runtime>, cx: &mut gpui_kit::App) {
    let runtime = runtime.clone();
    cx.spawn(async move |cx| {
        // Wait for the next GPUI frame & window/entity teardown pass to finish dropping objects.
        cx.background_executor().timer(Duration::from_millis(120)).await;
        cx.update(|_| {
            metra_ui::files::trim_working_set();
        });
        let barrier = std::sync::Arc::new(tokio::sync::Barrier::new(2));
        let mut workers = Vec::with_capacity(2);
        for _ in 0..2 {
            let b = barrier.clone();
            workers.push(runtime.spawn(async move {
                // Barrier guarantees both Tokio worker threads wake up and purge their own heaps.
                let _ = tokio::time::timeout(Duration::from_millis(80), b.wait()).await;
                metra_ui::files::trim_working_set();
            }));
        }
        let blocking = runtime.spawn_blocking(metra_ui::files::trim_working_set);
        drop(runtime.spawn(async move {
            for h in workers {
                let _ = h.await;
            }
            let _ = blocking.await;
            metra_ui::files::trim_os_working_set();
        }));
    })
    .detach();
}

/// Waits, up to `limit`, for what `finish_before_exit` started. Called by `main` once the
/// windows are gone, while the tokio runtime still runs.
pub fn wait_on_exit(runtime: &Runtime, limit: Duration) {
    let pending = ON_EXIT.lock().map(|mut pending| std::mem::take(&mut *pending)).unwrap_or_default();
    if pending.is_empty() {
        return;
    }
    let all = async move {
        for task in pending {
            let _ = task.await;
        }
    };
    // The timer is made inside the runtime: `main` calls this from outside it.
    if runtime.block_on(async move { tokio::time::timeout(limit, all).await }).is_err() {
        tracing::warn!("closing work still running after {limit:?}: the program ends anyway");
    }
}

/// Runs `future` on the tokio runtime and gives back its output. Awaiting it holds no thread,
/// unlike `block_on` inside a background task, which keeps one of the UI's workers waiting on
/// the database or the network.
pub fn on_tokio<T: Send + 'static, F: Future<Output = T> + Send + 'static>(runtime: &Runtime, future: F) -> impl Future<Output = T> + use<T, F> {
    let task = runtime.spawn(future);
    async move {
        match task.await {
            Ok(output) => output,
            // A panic in the task surfaces here, as `block_on` would have raised it.
            Err(error) => std::panic::resume_unwind(error.into_panic()),
        }
    }
}

/// The largest sheet (Excel or CSV) Metra reads.
pub const SHEET_MAX: u64 = 64 << 20;

#[cfg(test)]
mod exit_tests {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    use super::*;

    /// As `main` does it: from outside tokio, once the windows are gone.
    #[test]
    fn exit_waits_for_the_closing_work() {
        let runtime = Runtime::new().unwrap();
        let done = Arc::new(AtomicBool::new(false));
        let flag = done.clone();
        finish_before_exit(&runtime, async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            flag.store(true, Ordering::SeqCst);
        });
        wait_on_exit(&runtime, Duration::from_secs(5));
        assert!(done.load(Ordering::SeqCst));
        // Nothing left: a second call returns at once.
        wait_on_exit(&runtime, Duration::from_secs(5));
    }

    #[test]
    fn reports_print_the_sheets_look() {
        use estilo::sheet_style::{LevelStyle, SheetStyle, Tone};
        let printed = printed_levels(&SheetStyle { title2: LevelStyle { tone: Tone::Green, bold: false, underline: false }, ..Default::default() });
        assert_eq!(
            printed.level2,
            metra_documento::Look { color: Some([0x00, 0x80, 0x00]), bold: false, underline: false, size_delta: 1 },
            "reports follow the sheet"
        );
        assert_eq!(printed.level1.size_delta, printed.level2.size_delta + 1, "topmost title always 1 pt larger");
        assert!(printed.level1.underline, "topmost title underlined by default");
        assert_eq!(printed.item, metra_documento::Look { color: None, bold: false, underline: false, size_delta: 0 });
    }
}
