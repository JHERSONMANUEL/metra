//! Every text of the window, in Spanish.

use std::path::Path;

use crate::delphin::from_bix::Written;
use crate::delphin::read::BudgetRow;
use crate::delphin::to_bix::Counts;

pub const TITLE: &str = "BIX Conversiones";
pub const NOT_OPENED: &str = "No se pudo abrir la ventana";
pub const MENU: &str = "Conversores";
pub const SOON: &str = "Pronto";
pub const WORKING: &str = "Trabajando…";

pub const DELPHIN_TO_BIX: &str = "Delphin → BIX";
pub const BIX_TO_DELPHIN: &str = "BIX → Delphin";
pub const S10_TO_BIX: &str = "S10 → BIX";

pub const TO_BIX_HINT: &str = "Convierte un presupuesto de Delphin Express en un archivo .bix para abrirlo en BIX: partidas, metrados, análisis, insumos, pie y cronograma.";
pub const FROM_BIX_HINT: &str = "Convierte un archivo .bix en una base de Delphin Express con ese proyecto: partidas, análisis, presupuesto y cronograma.";

pub const STEP_BASE: &str = "Base de Delphin";
pub const STEP_BUDGET: &str = "Presupuesto";
pub const STEP_CONVERT: &str = "Convertir";
pub const STEP_BIX: &str = "Archivo .bix";
pub const STEP_CREATE: &str = "Crear base";

pub const CHOOSE_BASE: &str = "Elegir base…";
pub const CHOOSE_BIX: &str = "Elegir archivo .bix…";
pub const PICK_BASE: &str = "Base de Delphin (.sqlite)";
pub const PICK_BIX: &str = "Archivo de proyecto de BIX (.bix)";
pub const NOTHING_CHOSEN: &str = "Ninguno elegido";
pub const NO_BUDGETS: &str = "Esta base no tiene presupuestos.";
pub const CONVERT: &str = "Convertir a .bix";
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

/// What a `.bix` holds, in one line.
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

pub fn cost_differs(code: &str, name: &str, delphin: f64, bix: f64) -> String {
    format!("Costo unitario distinto en {code} {name}: Delphin {}, BIX {}", money(delphin), money(bix))
}

pub fn finish_differs(code: &str, name: &str, delphin: &str, bix: &str) -> String {
    format!("Fin distinto en {code} {name}: Delphin {delphin}, BIX {bix} (calendario de la obra)")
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

/// `1234567.8` → `1,234,567.80`.
pub fn money(value: f64) -> String {
    let text = format!("{:.2}", value.abs());
    let (whole, cents) = text.split_once('.').unwrap_or((&text, "00"));
    let mut grouped = String::with_capacity(whole.len() + whole.len() / 3);
    for (at, digit) in whole.chars().enumerate() {
        if at > 0 && (whole.len() - at) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    format!("{}{grouped}.{cents}", if value < 0. { "-" } else { "" })
}

// Opened by BIX as its plugin (`plugin`).
pub const PLUGIN_IMPORT: &str = "Importar proyectos a BIX";
pub const PLUGIN_IMPORT_HINT: &str = "Elige bases de Delphin o archivos .bix (varios a la vez) y marca los proyectos: van directo a la base de datos de BIX.";
pub const PLUGIN_EXPORT: &str = "Exportar proyectos de BIX";
pub const PLUGIN_EXPORT_HINT: &str = "Marca los proyectos y elige el formato: a Delphin van todos en una sola base (exportdbbix.sqlite); a .bix, uno por archivo.";
pub const PLUGIN_NOTHING: &str = "Aún no hay proyectos: elige una o varias bases de Delphin o archivos .bix.";
pub const PLUGIN_NO_PROJECTS: &str = "Esta base de datos no tiene proyectos.";
pub const CHOOSE_SOURCES: &str = "Elegir archivos…";
pub const PICK_SOURCES: &str = "Bases de Delphin (.sqlite) o proyectos de BIX (.bix)";
pub const PICK_FOLDER: &str = "Carpeta donde guardar los proyectos";
/// The Delphin base an export writes, all the projects in it.
pub const EXPORT_BASE: &str = "exportdbbix.sqlite";
pub const NOT_A_BASE: &str = "no es una base de Delphin";
pub const AS_DELPHIN: &str = "Delphin (.sqlite)";
pub const AS_BIX: &str = "BIX (.bix)";
pub const ALL: &str = "Marcar todos / ninguno";
pub const CANCEL: &str = "Cancelar";

/// The button that does the plugin's task, with how many.
pub fn plugin_go(import: bool, count: usize) -> String {
    if import { format!("Importar {count} a BIX") } else { format!("Exportar {count}") }
}

/// What an import sent to BIX, and what could not be read.
pub fn sent(count: usize, failed: &[String]) -> String {
    let mut said = format!("Proyectos enviados a BIX: {count}.");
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
