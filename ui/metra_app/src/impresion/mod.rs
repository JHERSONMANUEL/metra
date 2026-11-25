//! Launches the standalone `metra_impresion.exe` Print Studio for any report in Metra
//! (budget, ACUs, metrados, fórmula polinómica, cronograma).
//!
//! All document construction, zstd `.metraprint` serialization, and process spawning run off
//! the UI thread (`background_spawn`), so the main Metra desktop process holds zero Typst
//! layout state, zero rasterized preview pages, and zero printer GDI code.

use std::{path::PathBuf, sync::Arc};

use gpui_kit::{component::WindowExt, *};
use metra_reports::{Document, PrintPackage, PrintSettings};

use crate::config;

/// Makes the report for the settings chosen. Owns what it shows (the data as it was when
/// Print was clicked), so it builds off the UI thread.
pub type Builder = Arc<dyn Fn(&PrintSettings) -> Document + Send + Sync>;

/// Optional multi-sheet Excel tabs builder (used by multi-part reports like Metrados).
pub type TabsBuilder = Arc<dyn Fn(&PrintSettings) -> Vec<(String, Document)> + Send + Sync>;

/// Built report closures produced once the database read completes.
pub struct BuiltReport {
    pub doc: Builder,
    pub excel_tabs: Option<TabsBuilder>,
}

/// What Print Studio opens.
pub struct PrintJob {
    /// The report's name, shown in Print Studio's title bar.
    pub name: String,
    /// Suggested file name without extension (e.g. `Presupuesto`).
    pub file: String,
    /// A wide report (cronograma): Print Studio opens in landscape orientation.
    pub wide: bool,
    /// The builder (and optional Excel tabs), once the database read finishes.
    pub build: Task<Result<BuiltReport, String>>,
}

/// `metra_impresion.exe` beside Metra's own executable, discovered once.
pub fn print_exe() -> Option<&'static std::path::Path> {
    static PATH: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    PATH.get_or_init(|| {
        let path = std::env::current_exe().ok()?.with_file_name(format!("metra_impresion{}", std::env::consts::EXE_SUFFIX));
        path.is_file().then_some(path)
    })
    .as_deref()
}

/// Opens the report in the standalone `metra_impresion.exe` Print Studio.
/// If `metra_impresion.exe` is missing beside `metra.exe`, alerts the user clearly.
pub fn open_print(job: PrintJob, window: &mut Window, cx: &mut App) {
    let PrintJob { name, file, wide, build } = job;
    let Some(exe) = print_exe() else {
        let expected = format!("metra_impresion{}", std::env::consts::EXE_SUFFIX);
        tracing::warn!("print studio executable not found beside current exe: {expected}");
        window.open_alert_dialog(cx, move |dialog, _, _| dialog.title("Metra Impresión no encontrado").description(format!("No se encontró `{expected}` junto al ejecutable de Metra.")));
        return;
    };
    let mut settings = config::print_settings();
    settings.page.landscape |= wide;
    settings.page = settings.page.checked();
    cx.background_spawn(async move {
        let built = match build.await {
            Ok(built) => built,
            Err(error) => {
                tracing::warn!("print studio aborted: report could not be read: {error}");
                return;
            }
        };
        let document = (built.doc)(&settings);
        let tabs = built.excel_tabs.map(|f| f(&settings)).unwrap_or_default();
        let package = PrintPackage { name, file, wide, settings, document, excel_tabs: tabs };
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let job_path = std::env::temp_dir().join(format!("metra_print_{}_{stamp}.metraprint", std::process::id()));
        if let Err(error) = package.write_to(&job_path) {
            tracing::warn!("print studio aborted: could not write job file {}: {error}", job_path.display());
            return;
        }
        if let Err(error) = std::process::Command::new(exe).args(["--job"]).arg(&job_path).spawn() {
            let _ = std::fs::remove_file(&job_path);
            tracing::warn!("print studio aborted: could not spawn {}: {error}", exe.display());
        }
    })
    .detach();
}

/// Delegates plain `.xlsx` table export (templates, catalogs) to `metra_impresion.exe --export-table`
/// so `metra.exe` never links `rust_xlsxwriter` or `zip`. Call from a background thread.
pub fn export_table_xlsx(sheet: &metra_reports::excel::Sheet, out: &std::path::Path) -> Result<(), String> {
    let exe = print_exe().ok_or_else(|| format!("No se encontró metra_impresion{} junto al ejecutable de Metra.", std::env::consts::EXE_SUFFIX))?;
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let job_path = std::env::temp_dir().join(format!("metra_table_{}_{stamp}.json", std::process::id()));
    let pkg = metra_reports::excel::ExportTablePackage { name: sheet.name.to_string(), sheet: sheet.clone() };
    pkg.write_to(&job_path).map_err(|e| e.to_string())?;
    let output = std::process::Command::new(exe).args(["--export-table"]).arg(&job_path).args(["--out"]).arg(out).output();
    let _ = std::fs::remove_file(&job_path);
    match output {
        Ok(out) if out.status.success() => Ok(()),
        Ok(out) => {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_owned();
            Err(if err.is_empty() { "No se pudo exportar a Excel.".into() } else { err })
        }
        Err(error) => Err(error.to_string()),
    }
}
