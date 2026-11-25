//! The budget as CSV. The sheet: item, partida, unit, quantity, unit cost and partial (import
//! reads the first four; the rest are calculated). The inputs: name, type, unit, price and index.
//! Column titles come in the user's language (`Words`); import reads by position, whatever the
//! language of the file's header.

use std::borrow::Cow;

use crate::comun::{
    Words,
    rule::{Field, Rule},
};
use bix_reports::excel::{Sheet, Value};
use rustc_hash::FxHashSet;

pub(in crate::presupuesto) use crate::presupuesto::format::display_code;
use crate::presupuesto::{BudgetSnapshot, normalize_code};

/// Description of the measurement row an imported quantity becomes: a stored marker (a re-import
/// finds the row by it and replaces its quantity), not a word shown in the user's language.
pub const IMPORTED_MEASUREMENT: &str = "Metrado";

/// The sheet's column titles: the first four are what import reads.
pub fn sheet_header(words: Words) -> Vec<Cow<'static, str>> {
    ["report.item", "report.item_label", "report.unit_name", "report.takeoff_column", "report.unit_cost_short", "report.partial"].map(words).to_vec()
}

/// The price list's column titles.
pub fn inputs_header(words: Words) -> Vec<Cow<'static, str>> {
    ["report.input", "report.type", "report.unit_name", "report.price"].into_iter().map(words).chain([Cow::Borrowed("IU")]).collect()
}

/// One row read from a CSV, ready to save.
#[derive(Clone, Debug, PartialEq)]
pub struct SheetRow {
    /// Stored form, `01.02`.
    pub code: String,
    pub name: String,
    pub unit: String,
    pub quantity: Option<f64>,
    pub title: bool,
}

/// The sheet as shown: titles with their total, items with quantity, unit cost and total.
pub fn sheet_table(snapshot: &BudgetSnapshot, words: Words) -> Sheet {
    let number = |value: crate::presupuesto::Amount| Value::Number(value.get());
    let (titles, _) = snapshot.totals();
    let mut rows = snapshot
        .items
        .iter()
        .map(|item| {
            if item.is_title() {
                let total = titles.get(&item.code).copied().unwrap_or_default();
                vec![Value::Text(display_code(&item.code)), Value::Text(item.item.clone()), Value::Empty, Value::Empty, Value::Empty, Value::Number(total)]
            } else {
                vec![
                    Value::Text(display_code(&item.code)),
                    Value::Text(item.item.clone()),
                    Value::Text(item.unit.clone()),
                    number(item.total_quantity),
                    number(item.unit_cost),
                    number(item.total_cost),
                ]
            }
        })
        .collect::<Vec<_>>();
    rows.extend(pie_rows(snapshot, words));
    Sheet { name: words("report.sheet_budget"), header: sheet_header(words), widths: vec![10., 50., 8., 12., 12., 14.], rows }
}

/// The pie de presupuesto under the partidas, as printed: the direct cost, each line (a
/// percentage with its rate), and the total in words. Rows without a code, to the end of the
/// sheet: importing stops at the first of them.
fn pie_rows(snapshot: &BudgetSnapshot, words: Words) -> Vec<Vec<Value>> {
    let pie = snapshot.footer();
    let line = |name: String, amount: f64| vec![Value::Empty, Value::Text(name), Value::Empty, Value::Empty, Value::Empty, Value::Number(amount)];
    let mut rows = Vec::with_capacity(pie.lines.len() + 2);
    rows.push(line(words("report.direct_cost").into_owned(), pie.direct));
    for footer_line in &pie.lines {
        let row = &footer_line.row;
        let name = match row.method() {
            crate::presupuesto::FooterMethod::Percent => format!("{} ({} %)", row.name, crate::presupuesto::format::money(row.value(), 2)),
            _ => row.name.clone(),
        };
        rows.push(line(name.to_uppercase(), footer_line.amount));
    }
    rows.push(vec![Value::Empty, Value::Text(crate::presupuesto::in_words(pie.total()))]);
    rows
}

/// The gastos generales as shown: each section with its titles, subtitles and rows (code,
/// unit, quantity, months, share, price, partial), the section totals and the whole.
pub fn overhead_table(snapshot: &BudgetSnapshot, words: Words) -> Sheet {
    let sheet = snapshot.overhead.sheet();
    let mut rows = Vec::new();
    for part in &sheet.parts {
        let (code, name) = match part.section {
            crate::presupuesto::OverheadSection::Fixed => ("1", "report.overheads_fixed"),
            crate::presupuesto::OverheadSection::Variable => ("2", "report.overheads_variable"),
        };
        rows.push(vec![Value::Text(code.into()), Value::Text(words(name).into_owned()), Value::Empty, Value::Empty, Value::Empty, Value::Empty, Value::Empty, Value::Number(part.total)]);
        for line in &part.lines {
            let row = &line.row;
            rows.push(if row.kind().is_heading() {
                vec![Value::Text(line.code.clone()), Value::Text(row.name.clone()), Value::Empty, Value::Empty, Value::Empty, Value::Empty, Value::Empty, Value::Number(line.amount)]
            } else {
                vec![
                    Value::Text(line.code.clone()),
                    Value::Text(row.name.clone()),
                    Value::Text(row.unit.clone()),
                    Value::Number(row.quantity()),
                    line.months.map_or(Value::Empty, Value::Number),
                    Value::Number(row.share()),
                    Value::Number(row.price()),
                    Value::Number(line.amount),
                ]
            });
        }
    }
    rows.push(vec![Value::Empty, Value::Text(words("report.overheads_total").into_owned()), Value::Empty, Value::Empty, Value::Empty, Value::Empty, Value::Empty, Value::Number(sheet.total)]);
    let header = ["report.item", "report.description", "report.unit_name", "report.quantity", "report.months_column", "report.share", "report.price", "report.partial"].map(words).to_vec();
    Sheet { name: words("report.sheet_overheads"), header, widths: vec![10., 44., 8., 10., 8., 8., 12., 14.], rows }
}

/// One input read from a price list CSV: `Insumo, Tipo, Unidad, Precio, IU`.
#[derive(Clone, Debug, PartialEq)]
pub struct InputSheetRow {
    pub name: String,
    /// `labor`, `material`, `equipment`, `subcontract` or `subitem`; empty if not given.
    pub kind: String,
    pub unit: String,
    pub price: f64,
    /// Its unified index (`21`), when the file has the column; none leaves it as it is.
    pub index: Option<String>,
}

/// The index code at the start of a cell: `21`, `7`, `21 Cemento Portland tipo I`, `IU 47`, `47-1`.
fn index_cell(text: &str) -> Option<Option<String>> {
    let text = text.trim();
    if text.is_empty() {
        return Some(None);
    }
    crate::presupuesto::formula::leading_index_code(text).map(Some)
}

/// The type key of a written type: "Mano de obra", "MO" or "labor" are all `labor`.
pub fn input_type_key(text: &str) -> Option<&'static str> {
    match text.trim().to_lowercase().as_str() {
        "mano de obra" | "mo" | "labor" => Some("labor"),
        "materiales" | "material" | "mt" => Some("material"),
        "equipos" | "equipo" | "eq" | "equipment" => Some("equipment"),
        "subcontratos" | "subcontrato" | "sc" | "subcontract" => Some("subcontract"),
        "subpartidas" | "subpartida" | "sp" | "subitem" => Some("subitem"),
        _ => None,
    }
}

/// The project's inputs and prices, by type then name.
pub fn inputs_table(snapshot: &BudgetSnapshot, words: Words) -> Sheet {
    let order = |input: &crate::presupuesto::ProjectInput| snapshot.input_types.iter().position(|t| t.id == input.type_id).unwrap_or(usize::MAX);
    let mut inputs: Vec<_> = snapshot.inputs.iter().collect();
    // Each key once (type position and lower-case name), not two allocations per comparison.
    inputs.sort_by_cached_key(|input| (order(input), input.name.to_lowercase()));
    let rows = inputs
        .into_iter()
        .map(|input| {
            vec![
                Value::Text(input.name.clone()),
                Value::Text(input.type_name.clone()),
                Value::Text(input.unit_name.clone()),
                Value::Number(crate::presupuesto::format::rounded(input.price.get(), crate::presupuesto::format::MONEY)),
                input.index.clone().map_or(Value::Empty, Value::Text),
            ]
        })
        .collect();
    Sheet { name: words("report.sheet_inputs"), header: inputs_header(words), widths: vec![40., 16., 8., 12., 6.], rows }
}
/// Reads `Insumo, Tipo, Unidad, Precio[, IU]` (comma or semicolon separated, header optional).
/// The IU column takes the index code, alone or followed by its name (`21 Cemento Portland`).
pub fn parse_inputs_csv(text: &str) -> Result<Vec<InputSheetRow>, Rule> {
    let text = text.trim_start_matches('\u{feff}');
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let Some(first) = lines.first() else {
        return Err(Rule::EmptyFile);
    };
    let delimiter = if first.matches(';').count() > first.matches(',').count() { ';' } else { ',' };
    let mut rows: Vec<InputSheetRow> = Vec::new();
    // The names read so far, in lower case: one look per row, not a pass over the rows before.
    let mut names: rustc_hash::FxHashSet<String> = rustc_hash::FxHashSet::default();
    for (index, line) in lines.iter().enumerate() {
        let fields = split_line(line, delimiter);
        let field = |i: usize| fields.get(i).map(String::as_str).unwrap_or("");
        // A header, in any language: neither a type nor a price where they go.
        if index == 0 && input_type_key(field(1)).is_none() && !field(3).is_empty() && parse_number(field(3), delimiter).is_none() {
            continue;
        }
        let number = index + 1;
        let name = field(0).to_owned();
        if name.is_empty() {
            continue;
        }
        if name.chars().count() > 255 {
            return Err(Rule::TooLong { field: Field::InputName, max: 255 }.at_row(number));
        }
        let kind = match field(1) {
            "" => String::new(),
            written => input_type_key(written).ok_or_else(|| Rule::NotAType(written.to_owned()).at_row(number))?.to_owned(),
        };
        let unit = field(2).to_owned();
        if unit.chars().count() > 32 {
            return Err(Rule::TooLong { field: Field::Unit, max: 32 }.at_row(number));
        }
        let price = parse_number(field(3), delimiter).ok_or_else(|| Rule::BadNumber(field(3).to_owned()).at_row(number))?;
        let index = index_cell(field(4)).ok_or_else(|| Rule::BadIndex(field(4).to_owned()).at_row(number))?;
        if !names.insert(name.to_lowercase()) {
            return Err(Rule::InputRepeated(name).at_row(number));
        }
        rows.push(InputSheetRow { name, kind, unit, price, index });
    }
    if rows.is_empty() {
        return Err(Rule::NoRows);
    }
    Ok(rows)
}

/// What importing a price list does: new prices (and units) for the inputs the project has,
/// matched by name whatever its case, and new inputs for the rest (those need a type and unit).
pub struct InputImport {
    pub changes: Vec<crate::presupuesto::BudgetChange>,
    pub updated: usize,
    pub created: usize,
    pub unchanged: usize,
}

pub fn plan_input_import(rows: Vec<InputSheetRow>, snapshot: &BudgetSnapshot) -> Result<InputImport, Rule> {
    let mut plan = InputImport { changes: Vec::new(), updated: 0, created: 0, unchanged: 0 };
    // New indices of inputs the project has: one change for all of them, after the prices.
    let mut indices: Vec<crate::presupuesto::formula::InputIndex> = Vec::new();
    // The project's inputs by name in lower case (the first of a name wins, as a search would).
    let mut by_name: rustc_hash::FxHashMap<String, &crate::presupuesto::ProjectInput> = rustc_hash::FxHashMap::default();
    for input in &snapshot.inputs {
        by_name.entry(input.name.trim().to_lowercase()).or_insert(input);
    }
    for row in rows {
        let known = by_name.get(&row.name.trim().to_lowercase()).copied();
        match known {
            Some(input) => {
                let unit = if row.unit.is_empty() { input.unit_name.clone() } else { row.unit };
                let same = unit == input.unit_name && (input.price.get() - row.price).abs() < 1e-9;
                let new_index = row.index.filter(|index| input.index.as_ref() != Some(index));
                if let Some(index) = new_index.clone() {
                    indices.push(crate::presupuesto::formula::InputIndex { input: input.id.clone(), index: Some(index) });
                }
                if same {
                    if new_index.is_some() {
                        plan.updated += 1;
                    } else {
                        plan.unchanged += 1;
                    }
                    continue;
                }
                plan.updated += 1;
                plan.changes.push(crate::presupuesto::BudgetChange::SaveInput { id: input.id.clone(), name: input.name.clone(), unit, price: row.price });
            }
            None => {
                if row.kind.is_empty() || row.unit.is_empty() {
                    return Err(Rule::NewInput(row.name));
                }
                plan.created += 1;
                plan.changes.push(crate::presupuesto::BudgetChange::CreateInput {
                    name: row.name,
                    unit: row.unit,
                    kind: crate::comun::RecordId::new("input_type", row.kind.as_str()),
                    price: row.price,
                    index: row.index,
                });
            }
        }
    }
    if !indices.is_empty() {
        plan.changes.push(crate::presupuesto::BudgetChange::SetInputIndices(indices));
    }
    Ok(plan)
}
/// Splits one line, honoring quotes; `"` inside a quoted field is written `""`.
pub(in crate::presupuesto) fn split_line(line: &str, delimiter: char) -> Vec<String> {
    let mut fields = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                field.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            c if c == delimiter && !quoted => fields.push(std::mem::take(&mut field)),
            c => field.push(c),
        }
    }
    fields.push(field);
    // The apostrophe `to_csv` puts before a text Excel would run as a formula is not data.
    fields
        .into_iter()
        .map(|f| {
            let f = f.trim();
            match f.strip_prefix('\'') {
                Some(rest) if rest.starts_with(['=', '@', '+', '-', '\t', '\r']) => rest.to_owned(),
                _ => f.to_owned(),
            }
        })
        .collect()
}

/// `1,234.50`, `1234,5` or `64`. The last separator is the decimal one, unless a comma
/// is the only one in a file separated by commas (then it groups thousands).
pub(in crate::presupuesto) fn parse_number(text: &str, delimiter: char) -> Option<f64> {
    let text: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    if text.is_empty() {
        return None;
    }
    let normalized = match (text.rfind(','), text.rfind('.')) {
        (Some(comma), Some(dot)) if comma > dot => text.replace('.', "").replace(',', "."),
        (Some(_), Some(_)) => text.replace(',', ""),
        (Some(_), None) if delimiter == ',' => text.replace(',', ""),
        (Some(_), None) => text.replace(',', "."),
        _ => text,
    };
    normalized.parse::<f64>().ok().filter(|n| n.is_finite() && *n >= 0.)
}

/// Moves a sheet after `last`, the highest first-level number in use: with `last` = 3 the
/// file's 1 becomes 4 and 1.2 becomes 4.2.
pub fn shift_first_level(rows: Vec<SheetRow>, last: usize) -> Result<Vec<SheetRow>, Rule> {
    rows.into_iter()
        .map(|mut row| {
            let (first, rest) = row.code.split_once('.').map_or((row.code.as_str(), ""), |(f, r)| (f, r));
            let number = first.parse::<usize>().unwrap_or(0) + last;
            if number > 99 {
                return Err(Rule::NoRoomFor { last, number });
            }
            row.code = if rest.is_empty() { format!("{number:02}") } else { format!("{number:02}.{rest}") };
            Ok(row)
        })
        .collect()
}

/// Reads `Item, Partida, Unidad, Metrado` (comma or semicolon separated, header optional).
/// A row is a title when other rows hang from its code, or when it has no unit or quantity.
pub fn parse_csv(text: &str) -> Result<Vec<SheetRow>, Rule> {
    let text = text.trim_start_matches('\u{feff}');
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let Some(first) = lines.first() else {
        return Err(Rule::EmptyFile);
    };
    let delimiter = if first.matches(';').count() > first.matches(',').count() { ';' } else { ',' };
    let mut rows = Vec::with_capacity(lines.len());
    let mut seen = FxHashSet::default();
    for (index, line) in lines.iter().enumerate() {
        let fields = split_line(line, delimiter);
        let field = |i: usize| fields.get(i).map(String::as_str).unwrap_or("");
        // A header, in any language: neither a code nor a quantity where they go.
        if index == 0 && normalize_code(field(0)).is_none() && parse_number(field(3), delimiter).is_none() {
            continue;
        }
        let number = index + 1;
        if field(0).is_empty() && field(1).is_empty() {
            continue;
        }
        // The pie de presupuesto of an exported sheet (rows without a code, to the end): not
        // partidas. A row without a code among partidas is still an error.
        if field(0).is_empty() && lines[index..].iter().all(|line| split_line(line, delimiter).first().is_none_or(String::is_empty)) {
            break;
        }
        let code = normalize_code(field(0)).ok_or_else(|| Rule::BadCode(field(0).to_owned()).at_row(number))?;
        let name = field(1).to_owned();
        if name.is_empty() {
            return Err(Rule::Empty(Field::Description).at_row(number));
        }
        if name.chars().count() > 255 {
            return Err(Rule::TooLong { field: Field::Description, max: 255 }.at_row(number));
        }
        let unit = field(2).to_owned();
        if unit.chars().count() > 32 {
            return Err(Rule::TooLong { field: Field::Unit, max: 32 }.at_row(number));
        }
        let quantity = match field(3) {
            "" => None,
            text => Some(parse_number(text, delimiter).ok_or_else(|| Rule::BadNumber(text.to_owned()).at_row(number))?),
        };
        if !seen.insert(code.clone()) {
            return Err(Rule::ItemRepeated(field(0).to_owned()).at_row(number));
        }
        rows.push(SheetRow { code, name, unit, quantity, title: false });
    }
    if rows.is_empty() {
        return Err(Rule::NoRows);
    }
    // Every code that something hangs from: each row names all the levels above it.
    let containers: FxHashSet<&str> = seen.iter().flat_map(|code| code.match_indices('.').map(|(dot, _)| &code[..dot])).collect();
    for row in &mut rows {
        let has_children = containers.contains(row.code.as_str());
        row.title = has_children || (row.unit.is_empty() && row.quantity.is_none());
        if has_children && row.quantity.is_some() {
            return Err(Rule::TitleWithQuantity(display_code(&row.code)));
        }
    }
    // Parents before children.
    rows.sort_by(|a, b| a.code.cmp(&b.code));
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_sheet_as_exported_or_typed_by_hand() {
        let text = "\u{feff}Item,Partida,Unidad,Metrado,CU,Parcial\r\n\
                    1,jeson,,,,\"267,264.00\"\r\n\
                    1.2,hola,und,64.00,\"4,176.00\",\"267,264.00\"\r\n\
                    1.1,\"Muro, tipo \"\"A\"\"\",m2,\"1,250.5\"\r\n\
                    2,Limpieza final,glb,1\r\n";
        let rows = parse_csv(text).unwrap();
        assert_eq!(rows.iter().map(|r| r.code.as_str()).collect::<Vec<_>>(), ["01", "01.01", "01.02", "02"]);
        assert!(rows[0].title);
        assert_eq!(rows[1].name, "Muro, tipo \"A\"");
        assert_eq!(rows[1].quantity, Some(1250.5));
        assert!(!rows[3].title, "a row with unit and quantity is an item");

        let semicolons = parse_csv("Item;Partida;Unidad;Metrado\n1;Obras;;\n1.1;Zanja;m3;12,5\n").unwrap();
        assert_eq!(semicolons[1].quantity, Some(12.5));
    }

    #[test]
    fn an_exported_sheet_reads_back_without_its_pie_in_any_language() {
        let text = "Item,Partida,Unidad,Metrado\n1,Obras,,\n1.1,Muro,m2,3\n,DIRECT COST,,,,3\n,SON: TRES CON 00/100 SOLES\n";
        assert_eq!(parse_csv(text).unwrap().len(), 2, "the rows without a code at the end are the pie");
        assert!(parse_csv("1,Obras,,\n,Sin código,m,1\n1.1,Muro,m2,3\n").is_err(), "a row without a code among partidas");
        let english = parse_inputs_csv("Input;Type;Unit;Price\nCemento;MT;bls;32\n").unwrap();
        assert_eq!(english.len(), 1, "the header is read by what it is, not by its words");
    }

    #[test]
    fn the_sample_budget_imports() {
        let rows = parse_csv(include_str!("../../../../ejemplos/presupuesto_vivienda.csv")).unwrap();
        assert_eq!(rows.len(), 90);
        assert_eq!(rows.iter().filter(|row| !row.title).count(), 64);
        let solado = rows.iter().find(|row| row.code == "01.04.01").unwrap();
        assert_eq!(solado.name, "Solado e=4\" mezcla 1:12 C:H");
        assert_eq!(solado.quantity, Some(16.8));
    }

    #[test]
    fn rejects_rows_it_cannot_place() {
        assert!(parse_csv("").is_err());
        assert!(parse_csv("x,Partida,m,1").is_err());
        assert!(parse_csv("1,A,m,1\n1,B,m,2").is_err());
        assert!(parse_csv("1,A,m,abc").is_err());
        assert!(parse_csv("1,Obras,m,5\n1.1,Zanja,m3,2").is_err());
    }

    #[test]
    fn price_lists_read_types_and_numbers_as_written() {
        let rows = parse_inputs_csv("\u{feff}Insumo;Tipo;Unidad;Precio\nCemento Sol;Materiales;bls;32,50\nPeón;MO;hh;\"1.250,00\"\nArena;;m3;60\n").unwrap();
        assert_eq!(rows[0], InputSheetRow { name: "Cemento Sol".into(), kind: "material".into(), unit: "bls".into(), price: 32.5, index: None });
        assert_eq!((rows[1].kind.as_str(), rows[1].price), ("labor", 1250.));
        assert_eq!(rows[2].kind, "", "a type may be left out for inputs the project has");
        assert_eq!(parse_inputs_csv("Yeso,Pintura,bls,10").unwrap_err(), Rule::NotAType("Pintura".into()).at_row(1));
        assert_eq!(parse_inputs_csv("Yeso,Materiales,bls,diez").unwrap_err(), Rule::BadNumber("diez".into()).at_row(1));
        assert_eq!(parse_inputs_csv("Yeso,MT,bls,1\nyeso,MT,bls,2").unwrap_err(), Rule::InputRepeated("yeso".into()).at_row(2));
    }

    #[test]
    fn price_lists_may_bring_each_inputs_unified_index() {
        let rows = parse_inputs_csv("Insumo;Tipo;Unidad;Precio;IU\nCemento;MT;bls;32;21 Cemento Portland tipo I\nPeón;MO;hh;20;47\nYeso;MT;bls;9;7\nArena;MT;m3;60;\n").unwrap();
        let indices: Vec<Option<&str>> = rows.iter().map(|row| row.index.as_deref()).collect();
        assert_eq!(indices, [Some("21"), Some("47"), Some("07"), None]);
        assert_eq!(parse_inputs_csv("Yeso;MT;bls;9;cemento").unwrap_err(), Rule::BadIndex("cemento".into()).at_row(1));
        assert!(parse_inputs_csv("Yeso;MT;bls;9;100").is_err());
    }
}
