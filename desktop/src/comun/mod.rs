//! What every module shares: the tokio bridge (`on_tokio`), the wait at exit, the error log,
//! the interface language, the theme, the extra icons, the tree of a list of partidas (`arbol`:
//! folds and search), the calendar to pick a date from (`fecha`), the print dialog
//! (`impresion`) and «verificar antes de imprimir» (`verificar`).

pub mod app_assets;
pub(crate) mod arbol;
pub mod estilo;
pub(crate) mod fecha;
pub mod i18n;
pub(crate) mod impresion;
pub mod log;
pub mod marks;
pub(crate) mod verificar;

/// The user's Documents folder as Windows knows it (also when OneDrive moves it), else home:
/// where save dialogs start.
pub(crate) fn documents_folder() -> std::path::PathBuf {
    documents().filter(|folder| folder.is_dir()).or_else(|| std::env::var_os(HOME).map(Into::into)).unwrap_or_else(std::env::temp_dir)
}

#[cfg(windows)]
const HOME: &str = "USERPROFILE";
#[cfg(not(windows))]
const HOME: &str = "HOME";

/// Where programs keep the user's settings: `AppData\Roaming` on Windows,
/// `~/Library/Application Support` on macOS, `$XDG_CONFIG_HOME` or `~/.config` on Linux.
/// The UI's job, never the core's: the core is handed paths (and on the web there are none).
pub(crate) fn settings_folder() -> Option<std::path::PathBuf> {
    #[cfg(windows)]
    return known_folder(&windows_sys::Win32::UI::Shell::FOLDERID_RoamingAppData);
    #[cfg(target_os = "macos")]
    return std::env::var_os(HOME).map(|home| std::path::PathBuf::from(home).join("Library/Application Support"));
    #[cfg(not(any(windows, target_os = "macos")))]
    return std::env::var_os("XDG_CONFIG_HOME").map(Into::into).or_else(|| std::env::var_os(HOME).map(|home| std::path::PathBuf::from(home).join(".config")));
}

fn documents() -> Option<std::path::PathBuf> {
    #[cfg(windows)]
    return known_folder(&windows_sys::Win32::UI::Shell::FOLDERID_Documents);
    #[cfg(not(windows))]
    return std::env::var_os(HOME).map(|home| std::path::PathBuf::from(home).join("Documents"));
}

/// A folder of the user as the shell knows it, also where OneDrive or the user moved it.
#[cfg(windows)]
fn known_folder(id: &windows_sys::core::GUID) -> Option<std::path::PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::{System::Com::CoTaskMemFree, UI::Shell::SHGetKnownFolderPath};
    let mut text: *mut u16 = std::ptr::null_mut();
    // SAFETY: a valid id and out pointer. On success `text` ends in a 0; on success or failure
    // Windows' buffer is freed below, once read.
    unsafe {
        let found = SHGetKnownFolderPath(id, 0, std::ptr::null_mut(), &mut text) == 0;
        let folder = found.then(|| {
            let mut len = 0;
            while *text.add(len) != 0 {
                len += 1;
            }
            std::path::PathBuf::from(std::ffi::OsString::from_wide(std::slice::from_raw_parts(text, len)))
        });
        CoTaskMemFree(text.cast());
        folder
    }
}

/// Asks for a new path named like `new_name` or, without one, for an existing folder (`prompt`).
/// The window's own dialog: on the main thread, the window its owner. One on a background thread
/// could hang (a file deleted from it) and leave the app waiting for it, busy.
pub(crate) fn ask_path(new_name: Option<&str>, prompt: String, cx: &mut gpui_kit::App) -> impl Future<Output = Option<std::path::PathBuf>> + 'static + use<> {
    let new = new_name.map(|name| cx.prompt_for_new_path(&documents_folder(), Some(name)));
    let existing = new.is_none().then(|| cx.prompt_for_paths(gpui_kit::PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some(prompt.into()) }));
    async move {
        match (new, existing) {
            (Some(receiver), _) => receiver.await.ok()?.ok()?,
            (None, Some(receiver)) => receiver.await.ok()?.ok()??.into_iter().next(),
            (None, None) => None,
        }
    }
}

/// A fresh path for a test's files: `bix_core`'s, one sweep for the whole run.
#[cfg(test)]
pub(crate) use bix_core::comun::test_path;

use std::{future::Future, sync::Mutex, time::Duration};

use gpui_kit::{
    AnyView, App, Context, Entity, SharedString, Subscription, Window,
    component::{
        input::{InputEvent, InputState},
        tooltip::Tooltip,
    },
};

/// Runs `then` when Enter is pressed in `input`; drop the subscription to stop.
pub(crate) fn on_enter<T: 'static>(input: &Entity<InputState>, cx: &mut Context<T>, then: impl Fn(&mut T, &mut Context<T>) + 'static) -> Subscription {
    cx.subscribe(input, move |this, _, event: &InputEvent, cx| {
        if matches!(event, InputEvent::PressEnter { .. }) {
            then(this, cx);
        }
    })
}

/// A hover text, for `.tooltip(tip(…))`.
pub(crate) fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |window, cx| Tooltip::new(text.clone()).build(window, cx)
}

use tokio::{runtime::Runtime, task::JoinHandle};

/// Work that must finish before the program ends (closing a database), started when the app
/// quits. GPUI polls its quit callbacks for only 200 ms, so they start it here and `main` waits.
static ON_EXIT: Mutex<Vec<JoinHandle<()>>> = Mutex::new(Vec::new());

/// Starts `work` on tokio; `wait_on_exit` waits for it before the program ends.
pub fn finish_before_exit(runtime: &Runtime, work: impl Future<Output = ()> + Send + 'static) {
    let task = runtime.spawn(work);
    if let Ok(mut pending) = ON_EXIT.lock() {
        pending.push(task);
    }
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

/// A project's name made safe for a file name.
pub(crate) fn file_safe(name: &str) -> String {
    name.chars().map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' { c } else { '_' }).collect::<String>().trim().to_owned()
}

/// Writes `bytes` beside `path` (a name of its own) and moves it over: a full disk or a crash
/// halfway leaves the file that was there, never half of one; the temporary never stays.
pub(crate) fn write_whole(path: &std::path::Path, bytes: impl AsRef<[u8]>) -> std::io::Result<()> {
    // One copy of the body however many byte types call it (String, Vec<u8>, &[u8]...).
    write_whole_inner(path, bytes.as_ref())
}

fn write_whole_inner(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}.tmp", bix_core::comun::Uuid::new_v4()));
    let temporary = path.with_file_name(name);
    // On disk before the swap: a power cut never leaves the new name pointing at empty bytes.
    let flushed = std::fs::File::create(&temporary).and_then(|mut file| {
        std::io::Write::write_all(&mut file, bytes)?;
        file.sync_all()
    });
    let written = flushed.and_then(|()| replace_file(&temporary, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    written
}

/// The largest sheet (Excel or CSV) BIX reads.
pub(crate) const SHEET_MAX: u64 = 64 << 20;

/// Reads a file the user chose, refusing one past `max` bytes before it fills memory.
pub(crate) fn read_capped(path: &std::path::Path, max: u64) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let file = std::fs::File::open(path)?;
    let size = file.metadata()?.len();
    if size > max {
        return Err(std::io::ErrorKind::FileTooLarge.into());
    }
    let mut bytes = Vec::with_capacity(size as usize);
    // `take`: a file that grows while it is read still stops at the cap.
    file.take(max + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max {
        return Err(std::io::ErrorKind::FileTooLarge.into());
    }
    Ok(bytes)
}

#[cfg(windows)]
fn replace_file(source: &std::path::Path, destination: &std::path::Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW};
    let source: Vec<u16> = source.as_os_str().encode_wide().chain(Some(0)).collect();
    let destination: Vec<u16> = destination.as_os_str().encode_wide().chain(Some(0)).collect();
    let ok = unsafe { MoveFileExW(source.as_ptr(), destination.as_ptr(), MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH) };
    if ok == 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) }
}

#[cfg(not(windows))]
fn replace_file(source: &std::path::Path, destination: &std::path::Path) -> std::io::Result<()> {
    std::fs::rename(source, destination)
}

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
}
