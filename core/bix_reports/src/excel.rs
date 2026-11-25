//! Spreadsheets: a plain data table ([`Sheet`]: the budget's rows, the inputs, to edit and import
//! again) as CSV or Excel, and a [`Document`] as a formatted Excel sheet, the way it prints
//! (heading, project lines, titles coloured by level, totals in bold).

use std::borrow::Cow;

use rust_xlsxwriter::{Color, Format, FormatAlign, FormatBorder, Workbook, Worksheet, XlsxError};

use crate::document::{Align, Block, Document, Look, RowStyle};

/// A value of a data table.
pub enum Value {
    Text(String),
    Number(f64),
    Empty,
}

/// A data table: one header row, then values; numbers stay numbers (sums and filters work).
pub struct Sheet {
    /// Name of the Excel sheet.
    pub name: Cow<'static, str>,
    /// Column titles: fixed words or the user's language, as the caller gives them.
    pub header: Vec<Cow<'static, str>>,
    /// Column widths in Excel characters.
    pub widths: Vec<f64>,
    pub rows: Vec<Vec<Value>>,
}

/// Why a workbook was not written: what the writer said, for the log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExcelError(pub String);

impl std::fmt::Display for ExcelError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ExcelError {}

impl From<XlsxError> for ExcelError {
    fn from(error: XlsxError) -> Self {
        Self(error.to_string())
    }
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

/// One sheet with a bold, frozen header and real numbers.
pub fn to_xlsx(sheet: &Sheet) -> Result<Vec<u8>, ExcelError> {
    to_xlsx_book(std::slice::from_ref(sheet))
}

/// One sheet per table, in order.
pub fn to_xlsx_book(sheets: &[Sheet]) -> Result<Vec<u8>, ExcelError> {
    let mut workbook = Workbook::new();
    for sheet in sheets {
        write_sheet(workbook.add_worksheet(), sheet)?;
    }
    Ok(workbook.save_to_buffer()?)
}

fn write_sheet(worksheet: &mut Worksheet, sheet: &Sheet) -> Result<(), XlsxError> {
    worksheet.set_name(sheet.name.as_ref())?;
    let bold = Format::new().set_bold();
    let money = Format::new().set_num_format("#,##0.00");
    for (column, title) in sheet.header.iter().enumerate() {
        worksheet.write_string_with_format(0, column as u16, title.as_ref(), &bold)?;
    }
    for (column, width) in sheet.widths.iter().enumerate() {
        worksheet.set_column_width(column as u16, *width)?;
    }
    worksheet.set_freeze_panes(1, 0)?;
    for (index, row) in sheet.rows.iter().enumerate() {
        let line = index as u32 + 1;
        for (column, value) in row.iter().enumerate() {
            match value {
                Value::Text(text) => {
                    worksheet.write_string(line, column as u16, text)?;
                }
                Value::Number(number) => {
                    worksheet.write_number_with_format(line, column as u16, *number, &money)?;
                }
                Value::Empty => {}
            }
        }
    }
    Ok(())
}

/// A number as the document shows it ("1,234.50", "12.5 %") back to a number, so Excel can add
/// it; anything else stays text.
fn as_number(text: &str) -> Option<f64> {
    let shown = text.trim().trim_end_matches('%').trim();
    if !shown.bytes().all(|b| b.is_ascii_digit() || b == b'.' || b == b'-' || b == b',') || shown.bytes().all(|b| b == b',') {
        return None;
    }
    // Only a number with separators is stripped, using a stack buffer (zero heap allocations per
    // cell); and only thousands separators ("1,234.5"): a decimal comma ("3,14") stays text.
    match shown.contains(',') {
        true => {
            if !thousands(shown) {
                return None;
            }
            let mut buf = [0u8; 48];
            let mut len = 0;
            for &b in shown.as_bytes() {
                if b != b',' {
                    if len == buf.len() {
                        return shown.replace(',', "").parse().ok();
                    }
                    buf[len] = b;
                    len += 1;
                }
            }
            std::str::from_utf8(&buf[..len]).ok()?.parse().ok()
        }
        false => shown.parse().ok(),
    }
}

/// `1,234,567.89`: groups of three digits after the first, before any decimals.
fn thousands(shown: &str) -> bool {
    let whole = shown.trim_start_matches('-').split('.').next().unwrap_or_default();
    let mut groups = whole.split(',');
    let first = groups.next().unwrap_or_default();
    (1..=3).contains(&first.len()) && groups.all(|group| group.len() == 3)
}

/// The formats of a document's cells, each made once: a report of 10 000 rows writes 60 000
/// cells with a handful of distinct formats.
#[derive(Default)]
struct Formats(Vec<(FormatKey, Format)>);

/// What tells two cells' formats apart: their row style, column alignment and decimals.
type FormatKey = (RowStyle, Align, Option<usize>);

impl Formats {
    /// A cell of a `style` row in an `align` column; `decimals` for a number.
    fn get(&mut self, levels: &crate::document::Levels, style: RowStyle, align: Align, decimals: Option<usize>) -> &Format {
        let key = (style, align, decimals);
        let at = match self.0.iter().position(|(other, _)| *other == key) {
            Some(at) => at,
            None => {
                let mut format = look_format(levels.look(style));
                if style == RowStyle::Total {
                    format = format.set_border_top(FormatBorder::Thin).set_border_bottom(FormatBorder::Thin);
                }
                format = match align {
                    Align::Left => format.set_align(FormatAlign::Left),
                    Align::Center => format.set_align(FormatAlign::Center),
                    Align::Right => format.set_align(FormatAlign::Right),
                };
                if let Some(decimals) = decimals {
                    let pattern = if decimals == 0 { "#,##0".to_owned() } else { format!("#,##0.{}", "0".repeat(decimals)) };
                    format = format.set_num_format(&pattern);
                }
                self.0.push((key, format));
                self.0.len() - 1
            }
        };
        &self.0[at].1
    }
}

/// `document` as one formatted sheet named `name` (at most 31 characters): heading, project
/// lines, then each table with its header, rows coloured and bold as printed, and numbers that
/// Excel can add.
pub fn document_xlsx(document: &Document, name: &str) -> Result<Vec<u8>, ExcelError> {
    documents_xlsx(&[(name, document)])
}

/// Each document as its own sheet, in order, named as given: a report with several parts
/// (summary, supporting sheets) is one workbook with a tab per part.
pub fn documents_xlsx(documents: &[(&str, &Document)]) -> Result<Vec<u8>, ExcelError> {
    let mut workbook = Workbook::new();
    for (name, document) in documents {
        let sheet = workbook.add_worksheet();
        let name: String = name.chars().filter(|c| !"[]:*?/\\".contains(*c)).take(31).collect();
        sheet.set_name(if name.is_empty() { &document.labels.sheet } else { &name })?;
        write_document(sheet, document)?;
    }
    Ok(workbook.save_to_buffer()?)
}

/// A cell written as `look` says: bold or not, in its colour.
fn look_format(look: Look) -> Format {
    let format = if look.bold { Format::new().set_bold() } else { Format::new() };
    match look.color {
        Some([red, green, blue]) => format.set_font_color(Color::RGB(u32::from_be_bytes([0, red, green, blue]))),
        None => format,
    }
}

/// `text` across the columns `from..=to` of `line`; one column is written, not merged (Excel
/// refuses a merge of a single cell, and the whole file with it).
fn merged(sheet: &mut Worksheet, line: u32, from: u16, to: u16, text: &str, format: &Format) -> Result<(), XlsxError> {
    match to > from {
        true => sheet.merge_range(line, from, line, to, text, format).map(drop),
        false => sheet.write_string_with_format(line, from, text, format).map(drop),
    }
}

/// The body of a document on `sheet`, from its first row.
fn write_document(sheet: &mut Worksheet, document: &Document) -> Result<(), XlsxError> {
    let columns = document.tables().map(|table| table.columns.len()).max().unwrap_or(1).max(1) as u16;
    let last = columns - 1;
    let mut line = 0u32;
    merged(sheet, line, 0, last, &document.title, &Format::new().set_bold().set_font_size(13).set_align(FormatAlign::Center))?;
    line += 2;
    for (label, value) in &document.head {
        sheet.write_string_with_format(line, 0, label, &Format::new().set_bold())?;
        if last >= 1 {
            merged(sheet, line, 1, last, value, &Format::new())?;
        } else {
            sheet.write_string(line, 0, value)?;
        }
        line += 1;
    }
    line += 1;
    let mut widths = vec![10f64; columns as usize];
    let mut formats = Formats::default();
    for block in &document.blocks {
        match block {
            Block::Table(table) => {
                for intro in &table.intro {
                    sheet.write_string_with_format(line, 0, &intro.label, &Format::new().set_bold())?;
                    if last >= 1 {
                        sheet.write_string(line, 1, &intro.value)?;
                    }
                    if last >= 2 {
                        let format = look_format(document.levels.look(intro.style));
                        merged(sheet, line, 2, last, &intro.text, &format)?;
                    }
                    line += 1;
                }
                let header = Format::new().set_bold().set_align(FormatAlign::Center).set_text_wrap().set_background_color(Color::RGB(0xf2f2f2)).set_border(FormatBorder::Thin);
                for (column, title) in table.columns.iter().enumerate() {
                    sheet.write_string_with_format(line, column as u16, &title.label, &header)?;
                    let width = title.width.map_or(48., |share| (share as f64 * 0.9).max(8.));
                    widths[column] = widths[column].max(width);
                }
                line += 1;
                for row in &table.rows {
                    let mut column = 0u16;
                    for cell in &row.cells {
                        let align = table.columns.get(column as usize).map_or(Align::Left, |c| c.align);
                        let end = column + cell.span.max(1) as u16 - 1;
                        let number = (align == Align::Right && !cell.text.ends_with('%')).then(|| as_number(&cell.text)).flatten();
                        let levels = &document.levels;
                        if end > column {
                            merged(sheet, line, column, end.min(last), &cell.text, formats.get(levels, row.style, align, None))?;
                        } else if let Some(number) = number {
                            let decimals = cell.text.rsplit_once('.').map_or(0, |(_, d)| d.len());
                            sheet.write_number_with_format(line, column, number, formats.get(levels, row.style, align, Some(decimals)))?;
                        } else if !cell.text.is_empty() {
                            sheet.write_string_with_format(line, column, &cell.text, formats.get(levels, row.style, align, None))?;
                        } else if row.style == RowStyle::Total {
                            sheet.write_blank(line, column, formats.get(levels, row.style, align, None))?;
                        }
                        column = end + 1;
                    }
                    line += 1;
                }
                line += 1;
            }
            // A new page is nothing to a sheet: the parts follow one another.
            Block::Page { .. } => {}
            Block::Heading { text } => {
                line += 1;
                sheet.write_string_with_format(line, 0, text, &Format::new().set_bold().set_font_size(13))?;
                line += 2;
            }
            Block::Words { text } | Block::Note { text } => {
                sheet.write_string_with_format(line, 0, text, &Format::new().set_bold())?;
                line += 2;
            }
            // The chart's figures as a table: a period per row.
            Block::Curve(curve) => {
                sheet.write_string_with_format(line, 0, &curve.title, &Format::new().set_bold())?;
                line += 1;
                let header = Format::new().set_bold().set_align(FormatAlign::Center).set_background_color(Color::RGB(0xf2f2f2)).set_border(FormatBorder::Thin);
                for (column, title) in document.labels.curve.iter().enumerate().take(last as usize + 1) {
                    sheet.write_string_with_format(line, column as u16, title, &header)?;
                }
                line += 1;
                let percent = Format::new().set_num_format("0.00");
                for ((label, bar), point) in curve.labels.iter().zip(&curve.bars).zip(&curve.line) {
                    sheet.write_string(line, 0, label)?;
                    if last >= 2 {
                        sheet.write_number_with_format(line, 1, *bar, &percent)?;
                        sheet.write_number_with_format(line, 2, *point, &percent)?;
                    }
                    line += 1;
                }
                line += 1;
            }
            Block::Mono { lines } => {
                for text in lines {
                    sheet.write_string_with_format(line, 0, text, &Format::new().set_font_name("Consolas"))?;
                    line += 1;
                }
                line += 1;
            }
        }
    }
    for (column, width) in widths.iter().enumerate() {
        sheet.set_column_width(column as u16, *width)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Column, PageSetup, Row, Table};

    #[test]
    fn a_data_table_goes_to_csv_and_excel() {
        let sheet = Sheet {
            name: "Insumos".into(),
            header: ["Insumo", "Tipo", "Unidad", "Precio"].map(Cow::Borrowed).to_vec(),
            widths: vec![30., 14., 8., 12.],
            rows: vec![
                vec![Value::Text("Cemento; tipo I".into()), Value::Text("Materiales".into()), Value::Text("bls".into()), Value::Number(32.5)],
                vec![Value::Text("Peón".into()), Value::Text("Mano de obra".into()), Value::Text("hh".into()), Value::Number(1250.)],
            ],
        };
        assert!(to_csv(&sheet).contains("\"Cemento; tipo I\",Materiales,bls,32.50"));
        assert!(to_xlsx(&sheet).unwrap().starts_with(b"PK"), "an Excel file is a zip");
    }

    #[test]
    fn shown_numbers_become_numbers_again() {
        assert_eq!(as_number("1,234.50"), Some(1234.5));
        assert_eq!(as_number("-12.0000"), Some(-12.));
        assert_eq!(as_number("01.02"), Some(1.02), "a code would: codes sit in left-aligned columns");
        assert_eq!(as_number("m²"), None);
        assert_eq!(as_number(""), None);
    }

    #[test]
    fn a_document_becomes_a_formatted_sheet() {
        let mut document = Document::new("PRESUPUESTO DE OBRA", "Casa", &PageSetup::default());
        document.head.push(("PROYECTO".into(), "Casa".into()));
        let mut table = Table::new(vec![Column::new("Item", Some(11.), Align::Left), Column::new("Descripción", None, Align::Left), Column::new("Total", Some(13.), Align::Right)]);
        table.rows.push(Row::new(RowStyle::Level1, ["01".into(), "OBRAS".into(), "1,234.50".into()]));
        table.rows.push(Row::spanning(RowStyle::Total, "COSTO DIRECTO".into(), 2, ["1,234.50".into()]));
        document.blocks.push(Block::Table(table));
        document.blocks.push(Block::Words { text: "SON: MIL".into() });
        let bytes = document_xlsx(&document, "Presupuesto: obra/1").unwrap();
        assert!(bytes.starts_with(b"PK"));
    }
}
