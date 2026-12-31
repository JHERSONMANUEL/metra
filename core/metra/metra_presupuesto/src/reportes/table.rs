//! Reading a file to import: an Excel sheet becomes the same text a CSV would give, so both
//! formats go through one parser and one set of checks. Writing tables (Excel, CSV) is
//! `metra_documento::excel`.

use metra_comun::rule::Rule;
#[cfg(feature = "excel-import")]
use std::io::Cursor;

#[cfg(feature = "excel-import")]
use calamine::{Data, Reader, Xlsx, open_workbook_from_rs};

/// What an Excel file may unpack to: a real price list is a few MB; a «zip bomb» of a few KB
/// that unpacks to GB would fill the memory before a single row is read.
#[cfg(feature = "excel-import")]
const UNPACKED_MAX: u64 = 512 << 20;

/// The unpacked size the zip's central directory declares for all its parts, or `None` when the
/// directory does not read (calamine then says why) or a part needs ZIP64 (over 4 GB).
#[cfg(feature = "excel-import")]
fn unpacked_size(bytes: &[u8]) -> Option<u64> {
    let u16_at = |at: usize| bytes.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize);
    let u32_at = |at: usize| bytes.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    // The end record is in the last 64 KB + 22 bytes (its comment is at most 64 KB).
    let floor = bytes.len().saturating_sub(65_557);
    let end = (floor..bytes.len().saturating_sub(21)).rev().find(|&at| u32_at(at) == Some(0x0605_4b50))?;
    let (count, mut at) = (u16_at(end + 10)?, u32_at(end + 16)? as usize);
    let mut total = 0u64;
    for _ in 0..count {
        if u32_at(at)? != 0x0201_4b50 {
            return None;
        }
        let size = u32_at(at + 24)?;
        if size == u32::MAX {
            return Some(u64::MAX);
        }
        total += u64::from(size);
        at += 46 + u16_at(at + 28)? + u16_at(at + 30)? + u16_at(at + 32)?;
    }
    Some(total)
}

/// The first sheet of an Excel file as text separated by `;`, the way a CSV would read.
#[cfg(feature = "excel-import")]
pub fn xlsx_text(bytes: Vec<u8>) -> Result<String, Rule> {
    use std::fmt::Write;
    if unpacked_size(&bytes).is_some_and(|size| size > UNPACKED_MAX) {
        return Err(Rule::ExcelRead(format!("unpacks to more than {} MB", UNPACKED_MAX >> 20)));
    }
    let mut workbook: Xlsx<_> = open_workbook_from_rs(Cursor::new(bytes)).map_err(|e| Rule::ExcelRead(format!("{e}")))?;
    let range = workbook.worksheet_range_at(0).ok_or(Rule::ExcelNoSheets)?.map_err(|e| Rule::ExcelRead(format!("{e}")))?;
    let mut text = String::with_capacity(range.height().saturating_mul(64));
    let mut cell_buf = String::new();
    for row in range.rows() {
        for (idx, cell) in row.iter().enumerate() {
            if idx > 0 {
                text.push(';');
            }
            match cell {
                Data::Empty => {}
                Data::Float(value) => {
                    let _ = write!(text, "{value}");
                }
                Data::Int(value) => {
                    let _ = write!(text, "{value}");
                }
                Data::String(s) => push_quoted(&mut text, s),
                other => {
                    cell_buf.clear();
                    let _ = write!(cell_buf, "{other}");
                    push_quoted(&mut text, &cell_buf);
                }
            }
        }
        text.push('\n');
    }
    Ok(text)
}

#[cfg(feature = "excel-import")]
fn push_quoted(out: &mut String, field: &str) {
    if field.contains([';', '"', '\n', '\r']) {
        out.push('"');
        for ch in field.chars() {
            if ch == '"' {
                out.push('"');
            }
            out.push(ch);
        }
        out.push('"');
    } else {
        out.push_str(field);
    }
}

#[cfg(not(feature = "excel-import"))]
pub fn xlsx_text(_bytes: Vec<u8>) -> Result<String, Rule> {
    Err(Rule::ExcelRead("excel-import feature disabled".into()))
}

/// The text of a file to import: an Excel file (`.xlsx`) or a CSV, which Excel may have saved
/// in Windows-1252 instead of UTF-8.
pub fn import_text(bytes: Vec<u8>, excel: bool) -> Result<String, Rule> {
    if excel {
        return xlsx_text(bytes);
    }
    Ok(String::from_utf8(bytes).unwrap_or_else(|error| error.into_bytes().iter().map(|&b| b as char).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use metra_documento::excel::{Sheet, Value};
    use metra_impresion_core::excel::to_xlsx;

    #[test]
    fn an_excel_reads_its_unpacked_size_from_its_directory() {
        let sheet = Sheet { name: "Insumos".into(), header: vec!["Insumo".into()], widths: vec![30.], rows: vec![vec![Value::Text("Arena".into())]] };
        let bytes = to_xlsx(&sheet).unwrap();
        let size = unpacked_size(&bytes).unwrap();
        assert!(size > 0 && size < UNPACKED_MAX, "{size}");
        assert_eq!(unpacked_size(b"not a zip"), None);
    }

    #[test]
    fn an_exported_table_reads_back_as_csv_text() {
        let sheet = Sheet {
            name: "Insumos".into(),
            header: ["Insumo", "Tipo", "Unidad", "Precio"].map(Into::into).to_vec(),
            widths: vec![30., 14., 8., 12.],
            rows: vec![
                vec![Value::Text("Cemento; tipo I".into()), Value::Text("Materiales".into()), Value::Text("bls".into()), Value::Number(32.5)],
                vec![Value::Text("Peón".into()), Value::Text("Mano de obra".into()), Value::Text("hh".into()), Value::Number(1250.)],
            ],
        };
        let text = xlsx_text(to_xlsx(&sheet).unwrap()).unwrap();
        assert_eq!(text, "Insumo;Tipo;Unidad;Precio\n\"Cemento; tipo I\";Materiales;bls;32.5\nPeón;Mano de obra;hh;1250\n");
        assert!(xlsx_text(b"not an excel".to_vec()).is_err());
    }
}
