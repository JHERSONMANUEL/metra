//! Every text of the window, in Spanish.

use std::path::Path;

use crate::delphin::from_metra::Written;
use crate::delphin::read::BudgetRow;
use crate::delphin::to_metra::Counts;

pub const TITLE: &str = "Metra Conversiones";
pub const NOT_OPENED: &str = "No se pudo abrir la ventana";
pub const MENU: &str = "Conversores";
pub const SOON: &str = "Pronto";
pub const WORKING: &str = "Trabajando…";

pub const DELPHIN_TO_METRA: &str = "Delphin → Metra";
pub const METRA_TO_DELPHIN: &str = "Metra → Delphin";
pub const S10_TO_METRA: &str = "S10 → Metra";

pub const TO_METRA_HINT: &str = "Convierte un presupuesto de Delphin Express en un archivo .metra para abrirlo en Metra: partidas, metrados, análisis, insumos, pie y cronograma.";
pub const FROM_METRA_HINT: &str = "Convierte un archivo .metra en una base de Delphin Express con ese proyecto: partidas, análisis, presupuesto y cronograma.";

pub const STEP_BASE: &str = "Base de Delphin";
pub const STEP_BUDGET: &str = "Presupuesto";
pub const STEP_CONVERT: &str = "Convertir";
pub const STEP_METRA: &str = "Archivo .metra";
pub const STEP_CREATE: &str = "Crear base";

pub const CHOOSE_BASE: &str = "Elegir base…";
pub const CHOOSE_METRA: &str = "Elegir archivo .metra…";
pub const PICK_BASE: &str = "Base de Delphin (.sqlite)";
pub const PICK_METRA: &str = "Archivo de proyecto de Metra (.metra)";
pub const NOTHING_CHOSEN: &str = "Ninguno elegido";
pub const NO_BUDGETS: &str = "Esta base no tiene presupuestos.";
pub const CONVERT: &str = "Convertir a .metra";
pub const CREATE: &str = "Crear base Delphin";
pub const DONE: &str = "Listo:";
pub const SHOW_FOLDER: &str = "Mostrar en la carpeta";
pub const NOTES: &str = "Para revisar:";
pub const UNNAMED: &str = "proyecto";

/// A presupuesto's line under its name: client, date and total.
pub fn budget_summary(row: &BudgetRow) -> String {
    let mut parts = Vec::new();
    if let Some(client) = &row.client {
        parts.push(client.clone());
    }
    if let Some(date) = &row.date {
        parts.push(date.clone());
    }
    if let Some(total) = row.total {
        parts.push(format!("S/ {}", money(total)));
    }
    if row.template {
        parts.push("plantilla".into());
    }
    parts.join(" · ")
}

/// What a `.metra` holds, in one line.
pub fn counts(counts: &Counts) -> String {
    let mut text = format!("{} títulos, {} partidas, {} insumos, {} subpartidas", counts.titles, counts.items, counts.inputs, counts.subitems);
    if counts.tasks > 0 {
        text.push_str(&format!(", cronograma de {} partidas y {} predecesoras", counts.tasks, counts.links));
    }
    text
}

/// What was written to Delphin, in one line.
pub fn written(written: &Written) -> String {
    let mut text = format!("{} títulos, {} partidas, {} filas de análisis, {} subpartidas", written.titles, written.items, written.rows, written.analyses);
    if written.tasks > 0 {
        text.push_str(&format!(", cronograma de {} partidas y {} predecesoras", written.tasks, written.links));
    }
    text
}

pub fn not_converted(line: &str) -> String {
    format!("No convertido: {line}")
}

pub fn cost_differs(code: &str, name: &str, delphin: f64, metra: f64) -> String {
    format!("Costo unitario distinto en {code} {name}: Delphin {}, Metra {}", money(delphin), money(metra))
}

pub fn finish_differs(code: &str, name: &str, delphin: &str, metra: &str) -> String {
    format!("Fin distinto en {code} {name}: Delphin {delphin}, Metra {metra} (calendario de la obra)")
}

pub fn file_error(path: &Path, error: &dyn std::fmt::Display) -> String {
    format!("No se pudo escribir {}: {error}", path.display())
}

pub fn not_read(path: &Path, error: &dyn std::fmt::Display) -> String {
    format!("No se pudo leer {}: {error}", path.display())
}

pub fn not_verified(error: &dyn std::fmt::Display) -> String {
    format!("El archivo escrito no pasó la comprobación: {error}")
}

/// `1234567.8` → `1,234,567.80`, as Metra shows it (`metra_calc`).
pub fn money(value: f64) -> String {
    metra_calc::numero::money(value, metra_calc::numero::MONEY)
}

// Opened by Metra as its plugin (`plugin`).
pub const PLUGIN_IMPORT: &str = "Importar proyectos a Metra";
pub const PLUGIN_IMPORT_HINT: &str = "Elige bases de Delphin o archivos .metra (varios a la vez) y marca los proyectos: van directo a la base de datos de Metra.";
pub const PLUGIN_EXPORT: &str = "Exportar proyectos de Metra";
pub const PLUGIN_EXPORT_HINT: &str = "Marca los proyectos y elige el formato: a Delphin van todos en una sola base (exportdbmetra.sqlite); a .metra, uno por archivo.";
pub const PLUGIN_NOTHING: &str = "Aún no hay proyectos: elige una o varias bases de Delphin o archivos .metra.";
pub const PLUGIN_NO_PROJECTS: &str = "Esta base de datos no tiene proyectos.";
pub const CHOOSE_SOURCES: &str = "Elegir archivos…";
pub const PICK_SOURCES: &str = "Bases de Delphin (.sqlite) o proyectos de Metra (.metra)";
pub const PICK_FOLDER: &str = "Carpeta donde guardar los proyectos";
/// The Delphin base an export writes, all the projects in it.
pub const EXPORT_BASE: &str = "exportdbmetra.sqlite";
pub const NOT_A_BASE: &str = "no es una base de Delphin";
pub const AS_DELPHIN: &str = "Delphin (.sqlite)";
pub const AS_METRA: &str = "Metra (.metra)";
pub const ALL: &str = "Marcar todos / ninguno";
pub const CANCEL: &str = "Cancelar";

/// The button that does the plugin's task, with how many.
pub fn plugin_go(import: bool, count: usize) -> String {
    if import { format!("Importar {count} a Metra") } else { format!("Exportar {count}") }
}

/// What an import sent to Metra, and what could not be read.
pub fn sent(count: usize, failed: &[String]) -> String {
    let mut said = format!("Proyectos enviados a Metra: {count}.");
    if !failed.is_empty() {
        said.push_str(&format!(" No se pudieron leer {}: {}", failed.len(), failed.join("; ")));
    }
    said
}

/// What an export wrote, where, and what could not be written.
pub fn exported(count: usize, folder: &Path, failed: &[String]) -> String {
    let mut said = format!("Proyectos exportados: {count}, en {}.", folder.display());
    if !failed.is_empty() {
        said.push_str(&format!(" No se pudieron escribir {}: {}", failed.len(), failed.join("; ")));
    }
    said
}

#[cfg(test)]
mod tests {
    #[test]
    fn money_reads_as_in_a_budget() {
        assert_eq!(super::money(4061096.894), "4,061,096.89");
        assert_eq!(super::money(12.5), "12.50");
        assert_eq!(super::money(-1000.), "-1,000.00");
    }
}
