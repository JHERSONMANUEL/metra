//! The error log: what failed, written to a file so a problem can be diagnosed without a
//! debugger. One file per day (`bix-AAAA-MM-DD.log`, UTC dates) in the `logs` folder next to
//! `config.json`, the last `KEEP_DAYS` kept. A panic is written with its backtrace before the app
//! closes. `bix_core` never logs: failures are recorded by the view, where they reach the user
//! (`tracing::warn!` next to the message shown). GPUI's and SurrealDB's own warnings land here too.

use std::{
    fmt::Write as _,
    fs::{self, File, OpenOptions},
    io::{self, Write as _},
    path::{Path, PathBuf},
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

use tracing::{Event, Level, Metadata, field::Field, span};

/// Days of logs kept; older files are removed when BIX starts.
const KEEP_DAYS: usize = 14;

/// Where the log files are: `logs` next to `config.json`.
pub fn folder() -> PathBuf {
    crate::conexion::config::config_path().with_file_name("logs")
}

/// Starts the log for this run. Without a folder to write in, BIX runs without a log.
pub fn init() {
    let folder = folder();
    let Ok(file) = open_today(&folder) else {
        return;
    };
    prune(&folder, KEEP_DAYS);
    // One writer for both: `tracing` holds it, and `log` asks for a `'static` one (kept for the
    // whole program, as it would be anyway).
    let shared = std::sync::Arc::new(FileLog::new(file));
    let kept: &'static std::sync::Arc<FileLog> = Box::leak(Box::new(shared.clone()));
    let for_log: &'static FileLog = kept;
    if tracing::dispatcher::set_global_default(tracing::Dispatch::new(shared)).is_ok() {
        if log::set_logger(for_log).is_ok() {
            log::set_max_level(log::LevelFilter::Warn);
        }
        record_panics();
        tracing::info!(version = env!("CARGO_PKG_VERSION"), "BIX started");
    }
}

/// The log file and its writer: one line per message, `2026-11-07T14:03:09Z  WARN target: text`.
/// BIX's own messages from `info` up; the libraries' (SurrealDB, GPUI) only warnings and errors.
/// No spans: BIX opens none, and the libraries' are not written.
struct FileLog {
    file: Mutex<File>,
}

impl FileLog {
    fn new(file: File) -> Self {
        Self { file: Mutex::new(file) }
    }

    /// One whole line per write, so two threads never mix their lines. `text` adds the message,
    /// or says `false` to leave the line out.
    fn write(&self, level: &str, target: &str, text: impl FnOnce(&mut String) -> bool) {
        let mut line = String::with_capacity(160);
        let secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs());
        let (year, month, day) = civil_date(secs / 86_400);
        let time = secs % 86_400;
        let _ = write!(line, "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z {level:>5} {target}: ", time / 3_600, time / 60 % 60, time % 60);
        if !text(&mut line) {
            return;
        }
        line.push('\n');
        if let Ok(mut file) = self.file.lock() {
            let _ = file.write_all(line.as_bytes());
        }
    }
}

fn own(target: &str) -> bool {
    target.starts_with("desktop") || target.starts_with("bix_core")
}

impl tracing::Subscriber for FileLog {
    /// Asked once per call site (`tracing` keeps the answer), not per message.
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.is_event() && *metadata.level() <= if own(metadata.target()) { Level::INFO } else { Level::WARN }
    }

    fn max_level_hint(&self) -> Option<tracing::level_filters::LevelFilter> {
        Some(tracing::level_filters::LevelFilter::INFO)
    }

    fn new_span(&self, _: &span::Attributes<'_>) -> span::Id {
        span::Id::from_u64(1)
    }

    fn record(&self, _: &span::Id, _: &span::Record<'_>) {}

    fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}

    fn event(&self, event: &Event<'_>) {
        /// The message as written, then the other fields as `name=value`.
        struct Fields<'a>(&'a mut String);
        impl tracing::field::Visit for Fields<'_> {
            fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
                if field.name() == "message" {
                    let _ = write!(self.0, "{value:?} ");
                } else {
                    let _ = write!(self.0, "{}={value:?} ", field.name());
                }
            }
        }
        let metadata = event.metadata();
        self.write(metadata.level().as_str(), metadata.target(), |line| {
            event.record(&mut Fields(line));
            line.truncate(line.trim_end().len());
            true
        });
    }

    fn enter(&self, _: &span::Id) {}

    fn exit(&self, _: &span::Id) {}
}

/// GPUI's messages (the `log` crate), warnings and errors, but for the ones closing a window
/// always writes (`shutdown_noise`).
impl log::Log for FileLog {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.level() <= log::Level::Warn
    }

    fn log(&self, record: &log::Record<'_>) {
        if !log::Log::enabled(self, record.metadata()) {
            return;
        }
        let gpui = record.file().is_some_and(|file| file.contains("gpui-pre-windows"));
        self.write(record.level().as_str(), record.target(), |line| {
            let _ = write!(line, "{}", record.args());
            !(gpui && shutdown_noise(line))
        });
    }

    fn flush(&self) {}
}

/// Closing a window with its X destroys it before GPUI's own cleanup (hide it, revoke drag
/// and drop, destroy it, wake its dispatcher), which then fails on the gone handle: five
/// errors on every close that say nothing. Matched by code, since Windows words them in the
/// user's language: `ERROR_INVALID_WINDOW_HANDLE` and `DRAGDROP_E_INVALIDHWND`.
fn shutdown_noise(message: &str) -> bool {
    ["0x80070578", "0x80040102"].iter().any(|code| message.contains(code))
}

/// A panic goes to the log with its backtrace, then to the usual handler.
fn record_panics() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let backtrace = std::backtrace::Backtrace::force_capture();
        tracing::error!(target: "desktop::panic", "{info}\n{backtrace}");
        previous(info);
    }));
}

fn open_today(folder: &Path) -> io::Result<File> {
    fs::create_dir_all(folder)?;
    let days = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs() / 86_400);
    OpenOptions::new().create(true).append(true).open(folder.join(file_name(days)))
}

/// `bix-2026-11-07.log` for the day `days` after 1970-01-01.
fn file_name(days: u64) -> String {
    let (year, month, day) = civil_date(days);
    format!("bix-{year:04}-{month:02}-{day:02}.log")
}

/// The calendar date `days` after 1970-01-01 (Howard Hinnant's `civil_from_days`).
fn civil_date(days: u64) -> (u64, u64, u64) {
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    (year, month, day)
}

/// Keeps the newest `keep` log files of `folder` (their names sort by date) and removes the rest.
fn prune(folder: &Path, keep: usize) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    let mut logs: Vec<PathBuf> =
        entries.flatten().map(|entry| entry.path()).filter(|path| path.file_name().and_then(|name| name.to_str()).is_some_and(|name| name.starts_with("bix-") && name.ends_with(".log"))).collect();
    logs.sort();
    let old = logs.len().saturating_sub(keep);
    for path in &logs[..old] {
        let _ = fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_named_by_their_calendar_day() {
        assert_eq!(file_name(0), "bix-1970-01-01.log");
        // 2024 is a leap year: 29 February exists, and 1 March follows it.
        assert_eq!(file_name(19_782), "bix-2024-02-29.log");
        assert_eq!(file_name(19_783), "bix-2024-03-01.log");
        assert_eq!(file_name(20_399), "bix-2025-11-07.log");
        assert_eq!(file_name(20_764), "bix-2026-11-07.log");
    }

    #[test]
    fn only_the_newest_days_are_kept() {
        let folder = crate::comun::test_path("logs");
        fs::create_dir_all(&folder).unwrap();
        for day in 1..=5 {
            fs::write(folder.join(format!("bix-2026-11-0{day}.log")), "x").unwrap();
        }
        fs::write(folder.join("notes.txt"), "not a log").unwrap();
        prune(&folder, 2);
        let mut left: Vec<String> = fs::read_dir(&folder).unwrap().flatten().map(|entry| entry.file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        assert_eq!(left, ["bix-2026-11-04.log", "bix-2026-11-05.log", "notes.txt"]);
    }

    #[test]
    fn errors_reach_the_file_and_library_chatter_does_not() {
        let folder = crate::comun::test_path("log_file");
        let file = open_today(&folder).unwrap();
        tracing::subscriber::with_default(FileLog::new(file), || {
            tracing::warn!("no se guardó: la partida ya no existe");
            tracing::info!(target: "surrealdb::core", "detalle interno");
            tracing::warn!(target: "surrealdb::core", "aviso de la base");
        });
        let days = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() / 86_400;
        let text = fs::read_to_string(folder.join(file_name(days))).unwrap();
        assert!(text.contains("no se guardó: la partida ya no existe"), "{text}");
        assert!(text.contains("WARN"), "{text}");
        assert!(text.contains("aviso de la base"), "library warnings are kept: {text}");
        assert!(!text.contains("detalle interno"), "library info is left out: {text}");
    }

    #[test]
    fn only_the_window_closing_errors_are_left_out() {
        assert!(shutdown_noise("El identificador de la ventana no es válido. (0x80070578)"));
        assert!(shutdown_noise("Invalid window handle (0x80040102)"));
        assert!(!shutdown_noise("Failed to create the device (0x887A0005)"));
    }

    #[test]
    fn a_panic_is_written_with_its_backtrace() {
        let folder = crate::comun::test_path("log_panic");
        let file = open_today(&folder).unwrap();
        tracing::subscriber::with_default(FileLog::new(file), || {
            record_panics();
            let caught = std::panic::catch_unwind(|| panic!("fallo de prueba"));
            // Back to the standard hook: the next panics of this run go where they always did.
            let _ = std::panic::take_hook();
            assert!(caught.is_err());
        });
        let days = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() / 86_400;
        let text = fs::read_to_string(folder.join(file_name(days))).unwrap();
        assert!(text.contains("ERROR") && text.contains("fallo de prueba"), "{text}");
        assert!(text.contains("log.rs"), "the place it happened is written: {text}");
    }
}
