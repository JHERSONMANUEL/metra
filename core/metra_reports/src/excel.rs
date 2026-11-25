//! Spreadsheets: a plain data table ([`Sheet`]: the budget's rows, the inputs, to edit and import
//! again) as CSV or Excel, and a [`Document`] as a formatted Excel sheet, the way it prints
//! (heading, project lines, titles coloured by level, totals in bold).
//!
//! [`Sheet`], [`to_csv`] and [`ExportTablePackage`] are plain data, always here. Writing `.xlsx`
//! (`to_xlsx`, `document_xlsx`…) needs the feature `excel` (`rust_xlsxwriter`): only the reports
//! studio turns it on, so `metra.exe` never compiles or links it.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

#[cfg(feature = "excel")]
mod xlsx;
#[cfg(feature = "excel")]
pub use xlsx::{ExcelError, document_xlsx, documents_xlsx, to_xlsx, to_xlsx_book};

/// A value of a data table.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Value {
    Text(String),
    Number(f64),
    Empty,
}

/// A data table: one header row, then values; numbers stay numbers (sums and filters work).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sheet {
    /// Name of the Excel sheet.
    pub name: Cow<'static, str>,
    /// Column titles: fixed words or the user's language, as the caller gives them.
    pub header: Vec<Cow<'static, str>>,
    /// Column widths in Excel characters.
    pub widths: Vec<f64>,
    pub rows: Vec<Vec<Value>>,
}

/// A CSV field, quoted when it holds a separator, a quote or a line break.
pub fn quote(field: &str) -> String {
    if field.contains([',', ';', '"', '\n', '\r']) { format!("\"{}\"", field.replace('"', "\"\"")) } else { field.to_owned() }
}

/// Writes a CSV field directly into `out`, quoting when needed (zero intermediate allocations).
fn push_csv_field(out: &mut String, field: &str, prefix_apostrophe: bool) {
    let needs_quote = field.contains([',', ';', '"', '\n', '\r']);
    if !needs_quote && !prefix_apostrophe {
        out.push_str(field);
        return;
    }
    if needs_quote {
        out.push('"');
    }
    if prefix_apostrophe {
        out.push('\'');
    }
    if needs_quote && field.contains('"') {
        for ch in field.chars() {
            if ch == '"' {
                out.push('"');
            }
            out.push(ch);
        }
    } else {
        out.push_str(field);
    }
    if needs_quote {
        out.push('"');
    }
}

/// Comma separated, numbers with two decimals, with a BOM so spreadsheet programs read accents.
pub fn to_csv(sheet: &Sheet) -> String {
    let mut out = String::with_capacity(sheet.rows.len().saturating_mul(64) + 128);
    out.push('\u{feff}');
    for (at, title) in sheet.header.iter().enumerate() {
        if at > 0 {
            out.push(',');
        }
        out.push_str(title);
    }
    out.push_str("\r\n");
    // Written straight into the one text: no list of fields per row, no text per number.
    for row in &sheet.rows {
        for (at, value) in row.iter().enumerate() {
            if at > 0 {
                out.push(',');
            }
            match value {
                // A text Excel would run as a formula (`=`, `@`, `+`, `-`) goes in as text.
                Value::Text(text) => {
                    let formula = text.starts_with(['=', '@', '+', '-', '\t', '\r']);
                    push_csv_field(&mut out, text, formula);
                }
                Value::Number(number) => {
                    use std::fmt::Write;
                    // A value that rounds to zero is written «0.00», never «-0.00».
                    let number = if number.abs() < 0.005 { 0. } else { *number };
                    let _ = write!(out, "{number:.2}");
                }
                Value::Empty => {}
            }
        }
        out.push_str("\r\n");
    }
    out
}

/// A plain table to save as `.xlsx`, handed by `metra.exe` to the reports studio
/// (`metra_reportes.exe --export-table <job> --out <xlsx>`), which has the Excel writer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExportTablePackage {
    pub name: String,
    pub sheet: Sheet,
}

impl ExportTablePackage {
    /// Streams the package as JSON to `path` via a buffered writer.
    pub fn write_to(&self, path: &std::path::Path) -> std::io::Result<()> {
        let file = std::fs::File::create(path)?;
        let writer = std::io::BufWriter::with_capacity(1 << 16, file);
        serde_json::to_writer(writer, self).map_err(std::io::Error::other)
    }

    /// Reads a package written by [`Self::write_to`].
    pub fn read_from(path: &std::path::Path) -> std::io::Result<Self> {
        let file = std::fs::File::open(path)?;
        let reader = std::io::BufReader::with_capacity(1 << 16, file);
        serde_json::from_reader(reader).map_err(std::io::Error::other)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inputs() -> Sheet {
        Sheet {
            name: "Insumos".into(),
            header: ["Insumo", "Tipo", "Unidad", "Precio"].map(Cow::Borrowed).to_vec(),
            widths: vec![30., 14., 8., 12.],
            rows: vec![
                vec![Value::Text("Cemento; tipo I".into()), Value::Text("Materiales".into()), Value::Text("bls".into()), Value::Number(32.5)],
                vec![Value::Text("Peón".into()), Value::Text("Mano de obra".into()), Value::Text("hh".into()), Value::Number(1250.)],
            ],
        }
    }

    #[test]
    fn a_data_table_goes_to_csv() {
        assert!(to_csv(&inputs()).contains("\"Cemento; tipo I\",Materiales,bls,32.50"));
    }

    #[test]
    fn a_table_package_reads_back_as_written() {
        let package = ExportTablePackage { name: "Insumos".into(), sheet: inputs() };
        let path = std::env::temp_dir().join(format!("metra_export_table_{}.json", std::process::id()));
        package.write_to(&path).unwrap();
        let read = ExportTablePackage::read_from(&path);
        let _ = std::fs::remove_file(&path);
        assert_eq!(read.unwrap(), package);
    }
}
