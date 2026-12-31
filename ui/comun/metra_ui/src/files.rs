//! Files and folders as a desktop app needs them: the user's folders as the system knows them
//! (also where OneDrive moved Documents), a file written whole or not at all, a file read up to
//! a size, and a name made safe for a file.

use std::sync::atomic::{AtomicU64, Ordering};

/// The user's Documents folder as Windows knows it (also when OneDrive moves it), else home:
/// where save dialogs start.
pub fn documents_folder() -> std::path::PathBuf {
    documents().filter(|folder| folder.is_dir()).or_else(|| std::env::var_os(HOME).map(Into::into)).unwrap_or_else(std::env::temp_dir)
}

#[cfg(windows)]
const HOME: &str = "USERPROFILE";
#[cfg(not(windows))]
const HOME: &str = "HOME";

/// Where programs keep the user's settings: `AppData\Roaming` on Windows,
/// `~/Library/Application Support` on macOS, `$XDG_CONFIG_HOME` or `~/.config` on Linux.
/// The UI's job, never the core's: the core is handed paths (and on the web there are none).
pub fn settings_folder() -> Option<std::path::PathBuf> {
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
pub fn ask_path(new_name: Option<&str>, prompt: String, cx: &mut gpui_kit::App) -> impl Future<Output = Option<std::path::PathBuf>> + 'static + use<> {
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

static HEAP_RECLAIMER: std::sync::OnceLock<fn()> = std::sync::OnceLock::new();

/// Registers an allocator-level heap purge hook (e.g. `mimalloc`'s `mi_collect(true)`).
/// When registered, [`trim_working_set`] actually decommits unused heap segments back to the OS
/// instead of merely paging out the working set.
pub fn register_heap_reclaimer(f: fn()) {
    let _ = HEAP_RECLAIMER.set(f);
}

/// Reclaims unused memory on the calling thread's heap (`mi_collect(true)` when registered,
/// falling back to the OS working-set trim on Windows).
pub fn trim_working_set() {
    if let Some(reclaim) = HEAP_RECLAIMER.get() {
        reclaim();
        return;
    }
    trim_os_working_set();
}

/// Asks the OS to trim cold process working-set pages (including non-mimalloc Win32, D3D11,
/// DirectWrite, CRT and SQLite pages) after allocator heaps have been purged.
pub fn trim_os_working_set() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::{Memory::SetProcessWorkingSetSizeEx, Threading::GetCurrentProcess};
        let _ = SetProcessWorkingSetSizeEx(GetCurrentProcess(), usize::MAX, usize::MAX, 0);
    }
}

/// Finds a sibling executable (`<name>.exe` on Windows) next to the current binary.
pub fn sibling_exe(name: &str) -> Option<std::path::PathBuf> {
    let path = std::env::current_exe().ok()?.with_file_name(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    path.is_file().then_some(path)
}

/// A project's name made safe for a file name.
pub fn file_safe(name: &str) -> String {
    name.chars().map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' { c } else { '_' }).collect::<String>().trim().to_owned()
}

/// Writes `bytes` beside `path` (a name of its own) and moves it over: a full disk or a crash
/// halfway leaves the file that was there, never half of one; the temporary never stays.
pub fn write_whole(path: &std::path::Path, bytes: impl AsRef<[u8]>) -> std::io::Result<()> {
    // One copy of the body however many byte types call it (String, Vec<u8>, &[u8]...).
    write_whole_inner(path, bytes.as_ref())
}

fn write_whole_inner(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    // The process and a counter: two writes never share a temporary, in this program or another.
    static NEXT: AtomicU64 = AtomicU64::new(0);
    name.push(format!(".{}-{}.tmp", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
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

/// Reads a file the user chose, refusing one past `max` bytes before it fills memory.
pub fn read_capped(path: &std::path::Path, max: u64) -> std::io::Result<Vec<u8>> {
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
