//! The budget as CSV. The sheet: item, partida, unit, quantity, unit cost and partial (import
//! reads the first four; the rest are calculated). The inputs: name, type, unit, price and index.
//! Column titles come in the user's language (`Words`); import reads by position, whatever the
//! language of the file's header.

use std::borrow::Cow;

use metra_comun::texto::{parse_number, split_line};
use metra_comun::{
    Words,
    rule::{Field, Rule},
};
use metra_documento::excel::{Sheet, Value};
use rustc_hash::FxHashSet;

pub(crate) use crate::format::display_code;
use crate::{BudgetSnapshot, normalize_code};

/// Description of the measurement row an imported quantity becomes: the partida's name in lower
/// case, as Delphin writes it. A re-import finds the row by the partida's name and replaces it.
pub fn imported_measurement(name: &str) -> String {
    name.trim().to_lowercase()
}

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
    let number = |value: crate::Amount| Value::Number(value.get());
    let (titles, _) = snapshot.totals();
    let mut rows = snapshot
        .items
        .iter()
        .map(|item| {
            if item.is_title() {
                let total = titles.get(item.code.as_str()).copied().unwrap_or_default();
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
            crate::FooterMethod::Percent => format!("{} ({} %)", row.name, crate::format::money(row.value(), 2)),
            _ => row.name.clone(),
        };
        rows.push(line(name.to_uppercase(), footer_line.amount));
    }
    rows.push(vec![Value::Empty, Value::Text(crate::in_words(pie.total()))]);
    rows
}

/// The gastos generales as shown: each section with its titles, subtitles and rows (code,
/// unit, quantity, months, share, price, partial), the section totals and the whole.
pub fn overhead_table(snapshot: &BudgetSnapshot, words: Words) -> Sheet {
    let sheet = snapshot.overhead.sheet();
    let mut rows = Vec::new();
    for part in &sheet.parts {
        let (code, name) = match part.section {
            crate::OverheadSection::Fixed => ("1", "report.overheads_fixed"),
            crate::OverheadSection::Variable => ("2", "report.overheads_variable"),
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
    crate::formula::leading_index_code(text).map(Some)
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
    let order = |input: &crate::ProjectInput| snapshot.input_types.iter().position(|t| t.id == input.type_id).unwrap_or(usize::MAX);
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
                Value::Number(crate::format::rounded(input.price.get(), crate::format::MONEY)),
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
    pub changes: Vec<crate::BudgetChange>,
    pub updated: usize,
    pub created: usize,
    pub unchanged: usize,
}

pub fn plan_input_import(rows: Vec<InputSheetRow>, snapshot: &BudgetSnapshot) -> Result<InputImport, Rule> {
    let mut plan = InputImport { changes: Vec::new(), updated: 0, created: 0, unchanged: 0 };
    // New indices of inputs the project has: one change for all of them, after the prices.
    let mut indices: Vec<crate::formula::InputIndex> = Vec::new();
    // The project's inputs by name in lower case (the first of a name wins, as a search would).
    let mut by_name: rustc_hash::FxHashMap<String, &crate::ProjectInput> = rustc_hash::FxHashMap::default();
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
                    indices.push(crate::formula::InputIndex { input: input.id.clone(), index: Some(index) });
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
                plan.changes.push(crate::BudgetChange::SaveInput { id: input.id.clone(), name: input.name.clone(), unit, price: row.price });
            }
            None => {
                if row.kind.is_empty() || row.unit.is_empty() {
                    return Err(Rule::NewInput(row.name));
                }
                plan.created += 1;
                plan.changes.push(crate::BudgetChange::CreateInput {
                    name: row.name,
                    unit: row.unit,
                    kind: metra_comun::RecordId::new("input_type", row.kind.as_str()),
                    price: row.price,
                    index: row.index,
                });
            }
        }
    }
    if !indices.is_empty() {
        plan.changes.push(crate::BudgetChange::SetInputIndices(indices));
    }
    Ok(plan)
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

/// A sheet read from a file: its rows, and the codes that came more than once (the first row of
/// each code is the one kept; the caller tells the user to review the file).
pub struct ParsedSheet {
    pub rows: Vec<SheetRow>,
    pub repeated: Vec<String>,
}

/// Codes said in a message: the first few and how many more, so a sheet from another budget
/// (thousands of codes) does not become a message nobody can read.
pub fn some_codes(codes: &[String]) -> String {
    const SHOWN: usize = 15;
    let mut said = codes.iter().take(SHOWN).map(String::as_str).collect::<Vec<_>>().join(", ");
    if codes.len() > SHOWN {
        said.push_str(&format!(" … (+{})", codes.len() - SHOWN));
    }
    said
}

/// Reads `Item, Partida, Unidad, Metrado` (comma or semicolon separated, header optional).
/// A row is a title when other rows hang from its code, or when it has no unit or quantity.
pub fn parse_csv(text: &str) -> Result<Vec<SheetRow>, Rule> {
    parse_sheet(text).map(|sheet| sheet.rows)
}

/// As `parse_csv`, and says which codes the file repeats.
pub fn parse_sheet(text: &str) -> Result<ParsedSheet, Rule> {
    let text = text.trim_start_matches('\u{feff}');
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let Some(first) = lines.first() else {
        return Err(Rule::EmptyFile);
    };
    let delimiter = if first.matches(';').count() > first.matches(',').count() { ';' } else { ',' };
    let mut rows = Vec::with_capacity(lines.len());
    let mut seen = FxHashSet::default();
    let mut repeated = Vec::new();
    let mut repeated_set = FxHashSet::default();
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
            // The first row of a code is the one that counts; the file is left as it is.
            let code = display_code(&code);
            if repeated_set.insert(code.clone()) {
                repeated.push(code);
            }
            continue;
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
    Ok(ParsedSheet { rows, repeated })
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
        let rows = parse_csv(include_str!("../../../../../ejemplos/presupuesto_vivienda.csv")).unwrap();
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
        // A repeated code keeps its first row and is reported, instead of stopping the import.
        let repeated = parse_sheet("1,A,m,1\n1,B,m,2").unwrap();
        assert_eq!(repeated.rows.len(), 1);
        assert_eq!((repeated.rows[0].name.as_str(), repeated.repeated.as_slice()), ("A", &["1".to_owned()][..]));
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
