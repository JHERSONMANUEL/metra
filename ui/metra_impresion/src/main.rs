// Release builds are a window app on Windows: no console opens beside it.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Metra Impresión: standalone Print Studio executable for Metra reports.
//! Runs Typst layout, high-resolution preview caching, Windows GDI printing, PDF and Excel
//! export in its own process so the main Metra app stays light on CPU and RAM.

mod studio;
mod view;

use std::path::PathBuf;

use gpui_kit::{
    component::{ThemeMode, TitleBar},
    *,
};
use metra_reports::{Align, Block, Column, Document, PageSetup, PrintPackage, PrintSettings, Row, RowStyle, Table};

gpui_kit::assets::icon_assets!(
    PrintIcons,
    [ArrowLeft, ArrowRight, Check, ChevronDown, ChevronLeft, ChevronRight, ChevronsLeft, ChevronsRight, FileText, FolderClosed, Minus, Moon, Plus, Printer, RefreshCw, Settings, Sun, ZoomIn, ZoomOut,]
);

const APP_ASSETS: metra_ui::assets::WithKit<PrintIcons> = metra_ui::assets::WithKit(PrintIcons);

fn main() {
    if let Some((job, out)) = export_table_args() {
        let code = run_export_table(&job, &out);
        std::process::exit(code);
    }
    let package = match job_path_from_args() {
        Some(path) => {
            let loaded = PrintPackage::read_from(&path);
            let _ = std::fs::remove_file(&path);
            match loaded {
                Ok(pkg) => pkg,
                Err(error) => error_package(&format!("No se pudo abrir el trabajo de impresión: {error}")),
            }
        }
        None => sample_package(),
    };

    application().with_assets(APP_ASSETS).run(move |cx| {
        init(cx);
        metra_ui::estilo::theme::apply(ThemeMode::Light, cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let title = format!("Metra Impresión — {}", package.name);
        let options = WindowOptions {
            titlebar: Some(TitlebarOptions { title: Some(title.into()), ..TitleBar::title_bar_options() }),
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(1360.), px(880.)), cx))),
            window_min_size: Some(size(px(960.), px(640.))),
            ..TitleBar::window_options()
        };
        if let Err(error) = open_window(options, cx, move |window, cx| cx.new(|cx| studio::PrintStudio::new(package, window, cx))) {
            eprintln!("No se pudo abrir Metra Impresión: {error}");
            cx.quit();
        }
    });
}

/// Parses `--export-table <job> --out <xlsx>` for headless Excel table export (no window opens).
fn export_table_args() -> Option<(PathBuf, PathBuf)> {
    let mut args = std::env::args_os().skip(1);
    let mut job = None;
    let mut out = None;
    while let Some(arg) = args.next() {
        if arg == "--export-table" {
            job = args.next().map(PathBuf::from);
        } else if arg == "--out" {
            out = args.next().map(PathBuf::from);
        }
    }
    job.zip(out)
}

fn run_export_table(job: &std::path::Path, out: &std::path::Path) -> i32 {
    let loaded = metra_reports::excel::ExportTablePackage::read_from(job);
    let _ = std::fs::remove_file(job);
    let pkg = match loaded {
        Ok(pkg) => pkg,
        Err(error) => {
            eprintln!("No se pudo leer la tabla a exportar: {error}");
            return 1;
        }
    };
    let bytes = match metra_reports::excel::to_xlsx(&pkg.sheet) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("No se pudo generar el archivo Excel: {error}");
            return 1;
        }
    };
    if let Err(error) = metra_ui::files::write_whole(out, bytes) {
        eprintln!("No se pudo guardar {}: {error}", out.display());
        return 1;
    }
    0
}

/// Parses `--job <path>` from command-line arguments.
fn job_path_from_args() -> Option<PathBuf> {
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--job" {
            return args.next().map(PathBuf::from);
        }
    }
    None
}

/// Visible fallback document when a `--job` file cannot be read (so release builds never exit silently).
fn error_package(message: &str) -> PrintPackage {
    let setup = PageSetup::default();
    let mut doc = Document::new("ERROR DE IMPRESIÓN", "Metra Impresión", &setup);
    doc.head = vec![("DETALLE".into(), message.to_owned())];
    PrintPackage { name: "Error de impresión".into(), file: "error".into(), wide: false, settings: PrintSettings::default(), document: doc, excel_tabs: Vec::new() }
}

/// Standalone preview document when `metra_impresion.exe` is launched directly without `--job`.
fn sample_package() -> PrintPackage {
    let setup = PageSetup::default();
    let mut doc = Document::new("VISTA PREVIA DE IMPRESIÓN", "Metra Impresión", &setup);
    doc.head = vec![("ESTADO".into(), "Modo independiente".into()), ("USO".into(), "Abre un reporte desde Metra para imprimir o exportar".into())];
    let mut table = Table::new(vec![
        Column::new("Ítem", Some(12.), Align::Left),
        Column::new("Descripción", None, Align::Left),
        Column::new("Und.", Some(10.), Align::Center),
        Column::new("Parcial", Some(18.), Align::Right),
    ]);
    table.rows.push(Row::new(RowStyle::Level1, ["01".into(), "OBRAS PRELIMINARES".into(), String::new(), "1,500.00".into()]));
    table.rows.push(Row::new(RowStyle::Item, ["01.01".into(), "Trazo, niveles y replanteo".into(), "m2".into(), "1,500.00".into()]));
    table.rows.push(Row::new(RowStyle::Total, [String::new(), "COSTO DIRECTO".into(), String::new(), "1,500.00".into()]));
    doc.blocks.push(Block::Table(table));
    PrintPackage { name: "Vista previa".into(), file: "reporte".into(), wide: false, settings: PrintSettings::default(), document: doc, excel_tabs: Vec::new() }
}
