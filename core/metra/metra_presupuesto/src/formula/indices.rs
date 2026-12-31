//! Unified price indices from a file (CSV, or Excel through `table::import_text`): the INEI
//! table as it is published or typed. The header names the columns, in any order:
//!
//! - `Código` (or `Cód.`, `IU`, `N°`): the index, 1 to 99;
//! - `Descripción` (or `Nombre`, `Elemento`): its name, optional;
//! - `Mes` (or `Periodo`, `Fecha`): the month of the values, optional (`2025-03`, `03/2025`,
//!   `marzo 2025`, `mar-25`…); without it the whole file is one month, asked when importing;
//! - `Área 1` … `Área 6` (or just `1` … `6`): the values of each geographic area; or one
//!   `Área` column and one `Valor` column, a row per area.
//!
//! The El Peruano table repeats code and areas twice side by side: each code column starts a
//! block of its own. Rows whose code is not a number (titles, notes) are skipped, and so are
//! cells without a number (an index the INEI does not compute for an area). A file with names
//! and no values only renames the list.

use metra_comun::{
    DbError, RecordId,
    db::Conn,
    rule::{Field, Rule},
};
use serde::{Deserialize, Serialize};

use crate::formula::{AREAS, UnifiedIndex, index_code};
use metra_comun::texto::{fold, parse_number, split_line};

/// One value read: an index in a month and area.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImportedValue {
    pub code: String,
    pub month: String,
    pub area: i64,
    pub value: f64,
}

/// What importing writes: names by code, and values by month and area.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct IndexImport {
    pub names: Vec<UnifiedIndex>,
    pub values: Vec<ImportedValue>,
}

/// Writes an import for every project of the database: names by code, values by month and
/// area (one already there takes the new value). Caller runs this inside a transaction.
pub(crate) async fn write_import(conn: &Conn, import: &IndexImport) -> Result<(), DbError> {
    const CHUNK: usize = 500;
    #[derive(serde::Serialize)]
    struct NameRow<'a> {
        id: RecordId,
        code: &'a str,
        name: &'a str,
    }
    #[derive(serde::Serialize)]
    struct ValueRow<'a> {
        id: RecordId,
        month: &'a str,
        code: &'a str,
        area: i64,
        value: f64,
    }
    #[derive(serde::Serialize)]
    struct MonthRow<'a> {
        id: RecordId,
        month: &'a str,
    }

    for chunk in import.names.chunks(CHUNK) {
        let batch: Vec<NameRow<'_>> = chunk.iter().map(|r| NameRow { id: RecordId::new("unified_index", &r.code), code: &r.code, name: &r.name }).collect();
        conn.sql(
            "INSERT INTO unified_index(id, code, name) \
             SELECT json_extract(value, '$.id'), json_extract(value, '$.code'), json_extract(value, '$.name') \
             FROM json_each(:rows) \
             ON CONFLICT(id) DO UPDATE SET code = excluded.code, name = excluded.name",
        )
        .bind_json("rows", &batch)
        .run()
        .await?;
    }
    for chunk in import.values.chunks(CHUNK) {
        let batch: Vec<ValueRow<'_>> = chunk
            .iter()
            .map(|r| ValueRow {
                id: RecordId::new("unified_index_value", format!("{}_{}_{}", r.month, r.code, r.area)),
                month: &r.month,
                code: &r.code,
                area: r.area,
                value: r.value,
            })
            .collect();
        conn.sql(
            "INSERT INTO unified_index_value(id, month, code, area, value) \
             SELECT json_extract(value, '$.id'), json_extract(value, '$.month'), json_extract(value, '$.code'), \
                    json_extract(value, '$.area'), json_extract(value, '$.value') \
             FROM json_each(:rows) \
             ON CONFLICT(id) DO UPDATE SET month = excluded.month, code = excluded.code, area = excluded.area, value = excluded.value",
        )
        .bind_json("rows", &batch)
        .run()
        .await?;
    }
    let months = import.months();
    for chunk in months.chunks(CHUNK) {
        let batch: Vec<MonthRow<'_>> = chunk.iter().map(|m| MonthRow { id: RecordId::new("unified_index_month", m), month: m }).collect();
        conn.sql(
            "INSERT INTO unified_index_month(id, month) \
             SELECT json_extract(value, '$.id'), json_extract(value, '$.month') \
             FROM json_each(:rows) \
             ON CONFLICT(id) DO UPDATE SET month = excluded.month",
        )
        .bind_json("rows", &batch)
        .run()
        .await?;
    }
    Ok(())
}

/// Zero-alloc check that `code` is already a normalized INEI code (`"01"`..=`"99"` or `"47-1"`..=`"99-9"`).
#[inline]
fn is_normalized_index_code(code: &str) -> bool {
    let b = code.as_bytes();
    let base_ok = b.len() >= 2 && b[0].is_ascii_digit() && b[1].is_ascii_digit() && &b[..2] != b"00";
    base_ok && (b.len() == 2 || (b.len() == 4 && b[2] == b'-' && (b'1'..=b'9').contains(&b[3])))
}

/// Zero-alloc check that `month` is already normalized `"YYYY-MM"` (`1900..=2100`, `01..=12`).
#[inline]
fn is_normalized_month(month: &str) -> bool {
    let b = month.as_bytes();
    if b.len() != 7 || b[4] != b'-' {
        return false;
    }
    if !b[0].is_ascii_digit() || !b[1].is_ascii_digit() || !b[2].is_ascii_digit() || !b[3].is_ascii_digit() || !b[5].is_ascii_digit() || !b[6].is_ascii_digit() {
        return false;
    }
    let year = (b[0] - b'0') as u16 * 1000 + (b[1] - b'0') as u16 * 100 + (b[2] - b'0') as u16 * 10 + (b[3] - b'0') as u16;
    let m = (b[5] - b'0') * 10 + (b[6] - b'0');
    (1900..=2100).contains(&year) && (1..=12).contains(&m)
}

impl IndexImport {
    /// Refused before writing: nothing to import, a code or name Metra can't keep, a value out of
    /// its month, area or range.
    pub fn check(&self) -> Result<(), Rule> {
        if self.names.is_empty() && self.values.is_empty() {
            return Err(Rule::NoIndices);
        }
        for name in &self.names {
            if !is_normalized_index_code(&name.code) || name.name.trim().is_empty() || name.name.chars().count() > 120 {
                return Err(Rule::IndexName(name.code.clone()));
            }
        }
        for value in &self.values {
            let valid = is_normalized_index_code(&value.code) && is_normalized_month(&value.month) && (1..=AREAS).contains(&value.area) && value.value.is_finite() && value.value > 0.;
            if !valid {
                return Err(Rule::IndexValue { code: value.code.clone(), area: value.area, month: value.month.clone() });
            }
        }
        Ok(())
    }

    /// How many indices it brings, by code (named or only valued).
    pub fn codes(&self) -> usize {
        let mut codes: Vec<&str> = self.names.iter().map(|name| name.code.as_str()).chain(self.values.iter().map(|value| value.code.as_str())).collect();
        codes.sort_unstable();
        codes.dedup();
        codes.len()
    }

    /// The months it brings values for, without repeats.
    pub fn months(&self) -> Vec<String> {
        let mut months: Vec<String> = self.values.iter().map(|value| value.month.clone()).collect();
        months.sort();
        months.dedup();
        months
    }
}

/// The database's list of indices for a spreadsheet: what an inputs file's IU column refers to,
/// and the template of a file to import. Month and areas go empty: filled with a month's values
/// (the month in its column, or asked when importing), `parse_indices` reads it back; as it is,
/// it only brings the names.
pub fn indices_table(indices: &[UnifiedIndex], words: metra_comun::Words) -> metra_documento::excel::Sheet {
    use metra_documento::excel::{Sheet, Value};
    let mut header: Vec<std::borrow::Cow<'static, str>> = ["report.code", "report.description", "report.month"].map(words).to_vec();
    let area = words("report.area_column");
    header.extend((1..=AREAS).map(|at| format!("{area} {at}").into()));
    let mut widths = vec![10., 50., 10.];
    widths.extend([9.; AREAS as usize]);
    let rows = indices
        .iter()
        .map(|index| {
            let mut row = vec![Value::Text(index.code.clone()), Value::Text(index.name.clone())];
            row.extend((0..=AREAS).map(|_| Value::Empty));
            row
        })
        .collect();
    Sheet { name: words("report.sheet_indices"), header, widths, rows }
}

/// A file read: its values may still need the month (`needs_month`), when it had no column for it.
#[derive(Clone, Debug, PartialEq)]
pub struct IndexFile {
    pub import: IndexImport,
    pub needs_month: bool,
    /// Rows with a name and no code Metra reads (row number, name): left out, and said so.
    pub skipped: Vec<(usize, String)>,
}

impl IndexFile {
    /// The values of a file without months, all in `month` (`2025-03`, `03/2025`, `marzo 2025`…).
    pub fn in_month(mut self, month: &str) -> Result<IndexImport, Rule> {
        if self.needs_month {
            let month = parse_month(month).ok_or_else(|| Rule::BadMonth(month.trim().to_owned()))?;
            for value in &mut self.import.values {
                value.month = month.clone();
            }
        }
        Ok(self.import)
    }
}

/// What a column holds.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Column {
    Code,
    Name,
    Month,
    /// One area's values.
    Area(i64),
    /// The area of a row-per-area file.
    AreaNumber,
    Value,
    Other,
}

fn column(header: &str) -> Column {
    let text = fold(header).replace(['.', '°', 'º', ':'], "");
    let text = text.trim();
    let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    if compact.starts_with("cod") || matches!(compact.as_str(), "iu" | "n" | "no" | "nro" | "num") {
        return Column::Code;
    }
    if ["descrip", "nombre", "name", "elemento", "insumo"].iter().any(|word| compact.contains(word)) {
        return Column::Name;
    }
    if ["mes", "periodo", "fecha", "month", "period", "date"].iter().any(|word| compact.starts_with(word)) {
        return Column::Month;
    }
    if ["valor", "indice", "value"].iter().any(|word| compact.starts_with(word)) && !compact.chars().any(|c| c.is_ascii_digit()) {
        return Column::Value;
    }
    let number = compact.trim_start_matches("area").trim_start_matches("zona").trim_start_matches('a');
    if number.is_empty() && compact != "a" && (compact.starts_with("area") || compact.starts_with("zona")) {
        return Column::AreaNumber;
    }
    match number.parse::<i64>() {
        Ok(area) if (1..=AREAS).contains(&area) && number.len() == 1 => Column::Area(area),
        _ => Column::Other,
    }
}

/// A month as stored, `2025-03`: from `2025-03`, `2025/3`, `03/2025`, `01/03/2025`,
/// `2025-03-01 00:00:00`, `marzo 2025`, `Mar-25`, `setiembre del 2024`…
pub fn parse_month(text: &str) -> Option<String> {
    let folded = fold(text);
    let tokens: Vec<&str> = folded.split(|c: char| !c.is_alphanumeric()).filter(|token| !token.is_empty()).collect();
    let year = |token: &str| -> Option<i64> {
        let number: i64 = token.parse().ok()?;
        match token.len() {
            2 => Some(2000 + number),
            4 => Some(number),
            _ => None,
        }
    };
    let named = tokens.iter().find_map(|token| month_name(token));
    let (year, month) = match named {
        Some(month) => (tokens.iter().filter(|token| token.bytes().all(|b| b.is_ascii_digit())).find_map(|token| year(token))?, month),
        None => {
            let numbers: Vec<&str> = tokens.iter().copied().take_while(|token| token.bytes().all(|b| b.is_ascii_digit())).collect();
            match numbers.as_slice() {
                // 2025-03, 2025-03-01 (and a time after it).
                [y, m, ..] if y.len() == 4 => (year(y)?, m.parse().ok()?),
                // 01/03/2025: day, month, year.
                [_, m, y] => (year(y)?, m.parse().ok()?),
                // 03/2025.
                [m, y] => (year(y)?, m.parse().ok()?),
                _ => return None,
            }
        }
    };
    ((1979..=2100).contains(&year) && (1..=12).contains(&month)).then(|| format!("{year:04}-{month:02}"))
}

fn month_name(token: &str) -> Option<i64> {
    const NAMES: [&[&str]; 12] = [
        &["ene", "enero", "jan", "january"],
        &["feb", "febrero", "february"],
        &["mar", "marzo", "march"],
        &["abr", "abril", "apr", "april"],
        &["may", "mayo"],
        &["jun", "junio", "june"],
        &["jul", "julio", "july"],
        &["ago", "agosto", "aug", "august"],
        &["set", "sep", "sept", "setiembre", "septiembre", "september"],
        &["oct", "octubre", "october"],
        &["nov", "noviembre", "november"],
        &["dic", "diciembre", "dec", "december"],
    ];
    NAMES.iter().position(|names| names.contains(&token)).map(|at| at as i64 + 1)
}

/// A cell's value: a positive number, the INEI's marks (`*`, `(*)`) aside; none for an empty
/// cell, a dash or text.
fn value(text: &str, delimiter: char) -> Option<f64> {
    let text = text.trim().trim_end_matches("(*)").trim_end_matches('*').trim();
    parse_number(text, delimiter).filter(|value| *value > 0.)
}

/// A block of columns: a code and what hangs from it until the next code.
struct Block {
    code: usize,
    name: Option<usize>,
    areas: Vec<(usize, i64)>,
}

/// Reads an index file (see the module's comment).
pub fn parse_indices(text: &str) -> Result<IndexFile, Rule> {
    let text = text.trim_start_matches('\u{feff}');
    let lines: Vec<&str> = text.lines().filter(|line| !line.trim().is_empty()).collect();
    if lines.is_empty() {
        return Err(Rule::EmptyFile);
    }
    // The separator the opening lines use most (a title line above the table has none).
    let opening = &lines[..lines.len().min(20)];
    let delimiter = [',', '\t', ';'].into_iter().max_by_key(|d| opening.iter().map(|line| line.matches(*d).count()).sum::<usize>()).unwrap_or(',');
    // The header: the first of the opening lines that names a code column.
    let header = lines.iter().take(20).position(|line| split_line(line, delimiter).iter().any(|cell| column(cell) == Column::Code));
    let columns: Vec<Column> = match header {
        Some(at) => split_line(lines[at], delimiter).iter().map(|cell| column(cell)).collect(),
        // No header: code, name, then the six areas.
        None => {
            let mut columns = vec![Column::Code, Column::Name];
            columns.extend((1..=AREAS).map(Column::Area));
            columns
        }
    };
    let month_column = columns.iter().position(|column| *column == Column::Month);
    let area_column = columns.iter().position(|column| *column == Column::AreaNumber);
    let value_column = columns.iter().position(|column| *column == Column::Value);
    let long = area_column.is_some() && value_column.is_some();
    let mut blocks: Vec<Block> = Vec::new();
    for (at, column) in columns.iter().enumerate() {
        match column {
            Column::Code => blocks.push(Block { code: at, name: None, areas: Vec::new() }),
            Column::Name => {
                if let Some(block) = blocks.last_mut().filter(|block| block.name.is_none()) {
                    block.name = Some(at);
                } else if blocks.is_empty() {
                    // A name before the code: it belongs to the first block.
                    blocks.push(Block { code: usize::MAX, name: Some(at), areas: Vec::new() });
                }
            }
            Column::Area(area) => {
                if let Some(block) = blocks.last_mut() {
                    block.areas.push((at, *area));
                }
            }
            _ => {}
        }
    }
    // A name column written before the code column.
    if let Some(name) = blocks.first().filter(|block| block.code == usize::MAX).and_then(|block| block.name) {
        blocks.remove(0);
        if let Some(block) = blocks.first_mut() {
            block.name.get_or_insert(name);
        }
    }
    if blocks.is_empty() {
        return Err(Rule::IndexCodeColumn);
    }
    let mut import = IndexImport::default();
    let mut skipped = Vec::new();
    // Where each code's name is, and the values already read: a long file has tens of thousands.
    let mut named: rustc_hash::FxHashMap<String, usize> = rustc_hash::FxHashMap::default();
    let mut seen: rustc_hash::FxHashSet<(String, i64, String)> = rustc_hash::FxHashSet::default();
    let start = header.map_or(0, |at| at + 1);
    let mut codes: Vec<Option<String>> = Vec::with_capacity(blocks.len());
    for (offset, line) in lines[start..].iter().enumerate() {
        let number = start + offset + 1;
        let cells = split_line(line, delimiter);
        let cell = |at: usize| cells.get(at).map(String::as_str).unwrap_or("");
        // Parse each block's code once per row (instead of twice: once for `coded`, once in the loop).
        codes.clear();
        codes.extend(blocks.iter().map(|block| index_code(cell(block.code))));
        // A row without any code (a title, a «Fuente: INEI» note) never stops on its month.
        let coded = codes.iter().any(Option::is_some);
        let month = match month_column {
            Some(at) if coded && !cell(at).is_empty() => Some(parse_month(cell(at)).ok_or_else(|| Rule::BadMonth(cell(at).to_owned()).at_row(number))?),
            _ => None,
        };
        let month_str = month.as_deref().unwrap_or("");
        for (block, code) in blocks.iter().zip(codes.drain(..)) {
            let Some(code) = code else {
                // A title or a note has no name beside it; a named row without a code is a gap.
                if let Some(name) = block.name.map(|at| cell(at).trim()).filter(|name| !name.is_empty()) {
                    skipped.push((number, name.to_owned()));
                }
                continue;
            };
            if let Some(name) = block.name.map(|at| cell(at).trim()).filter(|name| !name.is_empty()) {
                if name.chars().count() > 120 {
                    return Err(Rule::TooLong { field: Field::IndexName, max: 120 }.at_row(number));
                }
                match named.get(&code) {
                    Some(&at) => import.names[at].name = name.to_owned(),
                    None => {
                        named.insert(code.clone(), import.names.len());
                        import.names.push(UnifiedIndex { code: code.clone(), name: name.to_owned() });
                    }
                }
            }
            let mut push_value = |area: i64, value: f64| -> Result<(), Rule> {
                if !seen.insert((code.clone(), area, month_str.to_owned())) {
                    return Err(Rule::IndexRepeated { code: code.clone(), area, month: month_str.to_owned() }.at_row(number));
                }
                import.values.push(ImportedValue { code: code.clone(), month: month_str.to_owned(), area, value });
                Ok(())
            };
            for &(at, area) in &block.areas {
                if let Some(value) = value(cell(at), delimiter) {
                    push_value(area, value)?;
                }
            }
            if long && blocks.len() == 1 {
                let area = cell(area_column.unwrap_or_default()).trim().trim_start_matches(|c: char| !c.is_ascii_digit()).parse::<i64>().ok();
                match (area, value(cell(value_column.unwrap_or_default()), delimiter)) {
                    (Some(area), Some(value)) if (1..=AREAS).contains(&area) => push_value(area, value)?,
                    (None, Some(_)) | (Some(_), Some(_)) => return Err(Rule::Area.at_row(number)),
                    _ => {}
                }
            }
        }
    }
    if import.names.is_empty() && import.values.is_empty() {
        return Err(Rule::NoIndices);
    }
    let needs_month = import.values.iter().any(|value| value.month.is_empty());
    if needs_month && import.values.iter().any(|value| !value.month.is_empty()) {
        return Err(Rule::MonthsMixed);
    }
    import.names.sort_by(|a, b| a.code.cmp(&b.code));
    Ok(IndexFile { import, needs_month, skipped })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn months_are_read_as_people_write_them() {
        for (text, month) in [
            ("2025-03", "2025-03"),
            ("2025/3", "2025-03"),
            ("03/2025", "2025-03"),
            ("3-2025", "2025-03"),
            ("01/03/2025", "2025-03"),
            ("2025-03-01 00:00:00", "2025-03"),
            ("Marzo 2025", "2025-03"),
            ("mar-25", "2025-03"),
            ("SETIEMBRE DEL 2024", "2024-09"),
            ("Agosto-2024", "2024-08"),
        ] {
            assert_eq!(parse_month(text).as_deref(), Some(month), "{text}");
        }
        for bad in ["", "2025", "13/2025", "marzo", "2025-00", "1900-01"] {
            assert_eq!(parse_month(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_month_of_the_inei_table_with_names() {
        let text = "\u{feff}ÍNDICES UNIFICADOS DE PRECIOS DE LA CONSTRUCCIÓN\n\
                    Código;Descripción;Área 1;Área 2;Área 3;Área 4;Área 5;Área 6\n\
                    21;Cemento Portland tipo I;455,12;455,12;455,12;455,12;455,12;455,12\n\
                    47;Mano de obra inc. leyes sociales;800,50;800,50;800,50;800,50;800,50;800,50\n\
                    49;Maquinaria y equipo importado;350,10;;-;350,10(*);350,10;350,10\n\
                    Fuente: INEI;;;;;;;\n";
        let file = parse_indices(text).unwrap();
        assert!(file.needs_month, "the month is asked");
        assert_eq!(file.import.names.len(), 3);
        assert_eq!(file.import.names[0], UnifiedIndex { code: "21".into(), name: "Cemento Portland tipo I".into() });
        assert_eq!(file.import.values.len(), 6 + 6 + 4, "empty cells and dashes are skipped, marks kept");
        let import = file.in_month("marzo 2025").unwrap();
        assert!(import.values.iter().all(|value| value.month == "2025-03"));
        assert!(import.values.contains(&ImportedValue { code: "49".into(), month: "2025-03".into(), area: 4, value: 350.1 }));
        assert_eq!(import.months(), ["2025-03"]);
    }

    #[test]
    fn the_el_peruano_layout_side_by_side_and_months_by_row() {
        let text = "Cód.,1,2,3,4,5,6,Cód.,1,2,3,4,5,6\n\
                    01,10,11,12,13,14,15,40,20,21,22,23,24,25\n\
                    02,30,,,,,,41,50,,,,,\n";
        let file = parse_indices(text).unwrap();
        assert_eq!(file.import.values.len(), 6 + 6 + 1 + 1);
        assert!(file.import.values.iter().any(|value| value.code == "40" && value.area == 6 && value.value == 25.));
        let rows = parse_indices("Mes;IU;Área;Valor\n2025-01;47;2;800\n2025-02;47;2;805,5\n").unwrap();
        assert!(!rows.needs_month);
        assert_eq!(rows.import.months(), ["2025-01", "2025-02"]);
        assert_eq!(rows.import.values[1], ImportedValue { code: "47".into(), month: "2025-02".into(), area: 2, value: 805.5 });
    }

    #[test]
    fn the_exported_list_reads_back() {
        let indices = vec![UnifiedIndex { code: "02".into(), name: "Acero de construcción liso".into() }, UnifiedIndex { code: "47".into(), name: "Mano de obra inc. leyes sociales".into() }];
        // The header as the app words it, in Spanish or English: read back by what it names.
        fn spanish(key: &'static str) -> std::borrow::Cow<'static, str> {
            match key {
                "report.code" => "Código",
                "report.description" => "Descripción",
                "report.month" => "Mes",
                "report.area_column" => "Área",
                other => other,
            }
            .into()
        }
        fn english(key: &'static str) -> std::borrow::Cow<'static, str> {
            match key {
                "report.code" => "Code",
                "report.description" => "Description",
                "report.month" => "Month",
                "report.area_column" => "Area",
                other => other,
            }
            .into()
        }
        let english_template = metra_documento::excel::to_csv(&indices_table(&indices, english));
        assert_eq!(parse_indices(&english_template).unwrap().import.names, indices);
        let template = metra_documento::excel::to_csv(&indices_table(&indices, spanish));
        let read = parse_indices(&template).unwrap();
        assert_eq!(read.import.names, indices);
        assert!(read.import.values.is_empty());

        // The template with a month's values typed in.
        let filled = template.replace("liso,,", "liso,2025-03,410.5").replace("sociales,,", "sociales,2025-03,520");
        let read = parse_indices(&filled).unwrap();
        assert!(!read.needs_month);
        assert_eq!(read.import.values.len(), 2);
        assert_eq!(read.import.values[0], ImportedValue { code: "02".into(), month: "2025-03".into(), area: 1, value: 410.5 });
    }

    #[test]
    fn a_list_of_codes_and_names_as_people_save_it() {
        let text = "CODIGO,DESCRIPCION\n01,\"Aceite y lubricante (b)\"\n07,\"Alambre y cable tipo TW, THW, LSOH (b)\"\n\
                    47-1,\"Mano de obra de alta especialización (incluye leyes sociales) (c)\"\n\
                    ,\"Ducto telefónico de PVC (a)\"\n21,\"Cemento Portland e hidráulico (b)\"\n";
        let read = parse_indices(text).unwrap();
        let names: Vec<(&str, &str)> = read.import.names.iter().map(|index| (index.code.as_str(), &index.name[..10])).collect();
        assert_eq!(names, [("01", "Aceite y l"), ("07", "Alambre y "), ("21", "Cemento Po"), ("47-1", "Mano de ob")]);
        assert!(read.import.values.is_empty() && !read.needs_month);
        assert_eq!(read.skipped, [(5, "Ducto telefónico de PVC (a)".to_owned())], "a named row without its code is said");
    }

    #[test]
    fn names_alone_or_without_a_header_and_what_is_refused() {
        let names = parse_indices("Código,Nombre\n1,Aceite\n47,Mano de obra\n").unwrap();
        assert!(names.import.values.is_empty() && !names.needs_month);
        assert_eq!(names.import.names[0].code, "01");
        let bare = parse_indices("47;Mano de obra;800;801;802;803;804;805\n").unwrap();
        assert_eq!(bare.import.values.len(), 6);
        assert!(parse_indices("").is_err());
        assert!(matches!(parse_indices("Código;Área 1\n21;10\n21;11\n").unwrap_err(), Rule::AtRow { rule, .. } if matches!(*rule, Rule::IndexRepeated { .. })));
        assert!(matches!(parse_indices("Mes;Código;Área 1\nhoy;21;10\n").unwrap_err(), Rule::AtRow { rule, .. } if matches!(*rule, Rule::BadMonth(_))));
        assert_eq!(parse_indices("Mes;Código;Área 1\n2025-01;21;10\n;47;5\n").unwrap_err(), Rule::MonthsMixed);
        assert!(parse_indices("Nombre;Valor\nx;1\n").is_err(), "no code column");
        assert!(parse_indices("Código;Área 1\n21;10\n").unwrap().in_month("ayer").is_err());
    }
}
