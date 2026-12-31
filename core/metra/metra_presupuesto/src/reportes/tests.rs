use metra_comun::{RecordId, keys};
use metra_documento::{Block, RowStyle};

use super::*;
use crate::{BudgetItem, BudgetSnapshot, FooterMethod, IndexedSnapshot, ItemKind, Sheet};

/// The style of the row whose cells are `cells`.
fn style_of(document: &Document, cells: &[&str]) -> Option<RowStyle> {
    document.tables().flat_map(|table| &table.rows).find(|row| row.texts() == cells).map(|row| row.style)
}

fn words(document: &Document) -> Option<&str> {
    document.blocks.iter().find_map(|block| match block {
        Block::Words { text } => Some(text.as_str()),
        _ => None,
    })
}

#[test]
fn the_printed_sheet_colours_titles_by_level_and_adds_up() {
    let row = |code: &str, name: &str, kind: ItemKind, quantity: f64, price: f64| BudgetItem {
        id: RecordId::new("project_item", code),
        item: name.into(),
        code: code.into(),
        kind: if kind == ItemKind::Title { "title" } else { "item" }.into(),
        parent: None,
        unit: if kind == ItemKind::Title { String::new() } else { "m²".into() },
        specs: String::new(),
        productivity: Amount::new(1.),
        hours_per_day: Amount::new(8.),
        total_quantity: Amount::new(quantity),
        unit_cost: Amount::new(price),
        total_cost: Amount::new(quantity * price),
        quantities: Vec::new(),
        steel: Vec::new(),
    };
    let snapshot = BudgetSnapshot {
        project: RecordId::new("projects", "p"),
        sheet: std::sync::Arc::new(Sheet {
            items: vec![
                row("01", "OBRAS PROVISIONALES", ItemKind::Title, 0., 0.),
                row("01.01", "TRABAJOS PRELIMINARES", ItemKind::Title, 0., 0.),
                row("01.01.01", "LIMPIEZA DE TERRENO <MANUAL>", ItemKind::Item, 398.75, 1.8),
            ],
            ..Default::default()
        }),
        overhead: Default::default(),
        footer: Default::default(),
        footer_templates: Default::default(),
        overhead_templates: Default::default(),
        steel_bars: Default::default(),
    };
    let header = ReportHeader { name: "Cerco & puesto".into(), client: "UEI".into(), department: "AMAZONAS".into(), date: "28/10/2026".into(), ..Default::default() };
    let report = budget(&header, &PageSetup::default(), keys, &IndexedSnapshot::new(snapshot.clone()));
    assert_eq!(report.title, "report.budget");
    assert_eq!(report.project, "Cerco & puesto", "at the foot of every page");
    assert_eq!(
        report.head,
        vec![("report.project".into(), "Cerco & puesto".into()), ("report.owner".into(), "UEI".into()), ("report.date".into(), "28/10/2026".into())]
    );
    assert_eq!(style_of(&report, &["1", "OBRAS PROVISIONALES", "", "", "", "717.75"]), Some(RowStyle::Level1));
    assert_eq!(style_of(&report, &["1.1", "TRABAJOS PRELIMINARES", "", "", "", "717.75"]), Some(RowStyle::Level2));
    assert!(report.has_row(&["1.1.1", "LIMPIEZA DE TERRENO <MANUAL>", "m²", "398.75", "1.80", "717.75"]), "texts as they are: the layout never reads them as markup");
    assert_eq!(style_of(&report, &["", "report.direct_cost", "", "", "", "717.75"]), Some(RowStyle::Total));
    assert_eq!(words(&report), Some("SON: SETECIENTOS DIECISIETE CON 75/100 SOLES"), "no pie: the direct cost in words");

    // The typical pie under the direct cost, highlighted lines as totals.
    let mut priced = snapshot;
    let usual = [
        ("GG", "Gastos generales", FooterMethod::Overhead, 0., "", false),
        ("UT", "Utilidad", FooterMethod::Percent, 10., "CD", false),
        ("ST", "Subtotal", FooterMethod::Formula, 0., "CD + GG + UT", true),
        ("IGV", "IGV", FooterMethod::Percent, 18., "ST", false),
        ("TOTAL", "Presupuesto total", FooterMethod::Formula, 0., "ST + IGV", true),
    ];
    priced.footer = usual
        .iter()
        .enumerate()
        .map(|(at, (alias, name, method, value, formula, highlight))| crate::FooterRow {
            id: RecordId::new("project_footer", *alias),
            position: at as i64,
            alias: (*alias).into(),
            name: (*name).into(),
            method: method.as_str().into(),
            value: Amount::new(*value),
            formula: (*formula).into(),
            highlight: *highlight,
            index: None,
        })
        .collect::<Vec<_>>()
        .into();
    let report = budget(&header, &PageSetup::default(), keys, &IndexedSnapshot::new(priced.clone()));
    assert_eq!(style_of(&report, &["UTILIDAD", "UT", "10.00 % × (CD)", "71.78", "0.1000"]), Some(RowStyle::Pie), "10 % of 717.75");
    assert_eq!(style_of(&report, &["PRESUPUESTO TOTAL", "TOTAL", "ST + IGV", "931.65", "1.2980"]), Some(RowStyle::Total));
    assert_eq!(words(&report), Some("SON: NOVECIENTOS TREINTA Y UNO CON 65/100 SOLES"));
    // Exported as data (Excel or CSV), the pie follows the partidas as printed; importing that
    // file again reads only the partidas.
    let csv = metra_documento::excel::to_csv(&crate::reportes::sheet::sheet_table(&priced, keys));
    assert!(csv.contains(",report.direct_cost,,,,717.75\r\n"), "{csv}");
    assert!(csv.contains(",UTILIDAD (10.00 %),,,,71.78\r\n") && csv.contains(",PRESUPUESTO TOTAL,,,,931.65\r\n"));
    assert!(csv.contains("SON: NOVECIENTOS TREINTA Y UNO CON 65/100 SOLES"));
    let rows = crate::reportes::sheet::parse_csv(&csv).unwrap();
    assert_eq!(rows.len(), 3, "the partidas, not the pie");
    // And the whole report lays out as a PDF, and as a formatted Excel sheet.
    assert!(metra_impresion_core::pdf::pdf(&report).unwrap().starts_with(b"%PDF"));
    assert!(metra_impresion_core::excel::document_xlsx(&report, "Presupuesto").unwrap().starts_with(b"PK"));
}

#[test]
fn analyses_print_by_partida_and_inputs_by_type() {
    use crate::{AcuRow, InputType, ProjectInput};
    let number = Amount::new;
    let kind = |key: &str, name: &str| InputType { id: RecordId::new("input_type", key), name: name.into() };
    let input = |key: &str, name: &str, kind: &str, kind_name: &str, unit: &str, price: f64| ProjectInput {
        id: RecordId::new("project_input", key),
        input: RecordId::new("input", key),
        name: name.into(),
        price: number(price),
        unit_name: unit.into(),
        type_id: RecordId::new("input_type", kind),
        type_name: kind_name.into(),
        index: None,
    };
    let row = |input: &str, quantity: f64, crew: f64| AcuRow {
        id: RecordId::new("project_acu", input),
        item_id: RecordId::new("project_item", "muro"),
        input_id: RecordId::new("project_input", input),
        quantity: number(quantity),
        crew_size: number(crew),
        waste: number(0.),
        labor_base: number(0.),
        applied_price: number(0.),
        partial_cost: number(0.),
    };
    let partida = |key: &str, code: &str, name: &str, kind: ItemKind| BudgetItem {
        id: RecordId::new("project_item", key),
        item: name.into(),
        code: code.into(),
        kind: kind.as_str().into(),
        parent: None,
        unit: "m2".into(),
        specs: String::new(),
        productivity: number(10.),
        hours_per_day: number(8.),
        total_quantity: number(5.),
        unit_cost: number(0.),
        total_cost: number(0.),
        quantities: Vec::new(),
        steel: Vec::new(),
    };
    let mut snapshot = BudgetSnapshot {
        project: RecordId::new("projects", "p"),
        sheet: std::sync::Arc::new(Sheet {
            items: vec![partida("t", "01", "Muros", ItemKind::Title), partida("muro", "01.01", "Muro de ladrillo", ItemKind::Item), partida("vacia", "01.02", "Sin análisis", ItemKind::Item)],
            inputs: vec![input("cemento", "Cemento", "material", "Materiales", "bls", 30.), input("peon", "Peón", "labor", "Mano de obra", "hh", 20.)],
            input_types: vec![kind("labor", "Mano de obra"), kind("material", "Materiales")],
            acus: vec![row("cemento", 0.5, 0.), row("peon", 0., 1.)],
            ..Default::default()
        }),
        overhead: Default::default(),
        footer: Default::default(),
        footer_templates: Default::default(),
        overhead_templates: Default::default(),
        steel_bars: Default::default(),
    };
    crate::costs::calculate(&mut snapshot);
    let header = ReportHeader { name: "Obra".into(), ..Default::default() };
    let snapshot = IndexedSnapshot::new(snapshot);
    let report = acus(&header, &PageSetup::default(), keys, &snapshot);
    assert_eq!(report.title, "report.acus");
    let tables: Vec<_> = report.tables().collect();
    assert_eq!(tables.len(), 1, "a partida without an analysis is not printed");
    let block = tables[0];
    assert!(block.together, "an analysis is never split across pages");
    assert_eq!((block.intro[0].value.as_str(), block.intro[0].text.as_str()), ("1.1", "MURO DE LADRILLO"));
    assert_eq!(block.intro[1].value, "10.00 m2/report.day");
    let texts: Vec<Vec<&str>> = block.rows.iter().map(|row| row.texts()).collect();
    assert_eq!(texts[0], ["MANO DE OBRA", "16.00"], "types in their order, labor first, with its subtotal");
    assert_eq!(block.rows[0].cells[0].span, 5);
    assert_eq!(texts[1], ["PEÓN", "hh", "1.0000", "0.8000", "20.00", "16.00"], "1 × 8 h / 10 m2");
    assert_eq!(texts[2], ["MATERIALES", "15.00"]);
    assert_eq!(texts.last().unwrap(), &["report.unit_cost", "31.00"], "16 + 0.5 × 30");

    let report = inputs(&header, &PageSetup::default(), keys, &snapshot);
    assert_eq!(report.title, "report.inputs");
    let rows: Vec<Vec<&str>> = report.tables().flat_map(|table| &table.rows).map(|row| row.texts()).collect();
    let names: Vec<&str> = rows.iter().map(|row| row[0]).collect();
    assert_eq!(names, ["MANO DE OBRA", "PEÓN", "MATERIALES", "CEMENTO", "report.total_upper"], "by type, each with its subtotal, then the total");
    assert_eq!((rows[1][1], rows[1][3], rows[1].len()), ("hh", "20.00", 5), "unit, quantity, price and what it costs in the budget");
}

#[test]
fn the_gastos_generales_print_apart_with_their_share_of_the_direct_cost() {
    use crate::{Overhead, OverheadKind, OverheadRow, OverheadSection};
    let line = |at: i64, section: OverheadSection, kind: OverheadKind, name: &str, price: f64| OverheadRow {
        id: RecordId::new("project_overhead", name),
        section: section.as_str().into(),
        position: at,
        kind: kind.as_str().into(),
        name: name.into(),
        unit: if kind == OverheadKind::Row { "mes".into() } else { String::new() },
        quantity: Amount::new(1.),
        months: None,
        share: Amount::new(50.),
        price: Amount::new(price),
    };
    let item = BudgetItem {
        id: RecordId::new("project_item", "x"),
        code: "01".into(),
        item: "Muro".into(),
        unit: "m2".into(),
        kind: ItemKind::Item.as_str().into(),
        parent: None,
        specs: String::new(),
        productivity: Amount::new(1.),
        hours_per_day: Amount::new(8.),
        total_quantity: Amount::new(1.),
        unit_cost: Amount::new(100_000.),
        total_cost: Amount::new(100_000.),
        quantities: Vec::new(),
        steel: Vec::new(),
    };
    let snapshot = BudgetSnapshot {
        project: RecordId::new("projects", "p"),
        sheet: std::sync::Arc::new(Sheet { items: vec![item], ..Default::default() }),
        overhead: std::sync::Arc::new(Overhead {
            term_days: Some(180),
            rows: vec![
                line(0, OverheadSection::Fixed, OverheadKind::Row, "Licitación <bases>", 1000.),
                line(0, OverheadSection::Variable, OverheadKind::Title, "Personal", 0.),
                line(1, OverheadSection::Variable, OverheadKind::Row, "Residente", 9000.),
            ],
        }),
        footer: Default::default(),
        footer_templates: Default::default(),
        overhead_templates: Default::default(),
        steel_bars: Default::default(),
    };
    let header = ReportHeader { name: "Obra".into(), ..Default::default() };
    let report = overheads(&header, &PageSetup::default(), keys, &IndexedSnapshot::new(snapshot.clone()));
    assert_eq!(report.title, "report.overheads");
    assert!(report.head.contains(&("report.term".into(), "180 report.calendar_days (6.00 report.months)".into())));
    fn with<'a>(code: &'a str, name: &'a str, amount: &'a str) -> [&'a str; 8] {
        [code, name, "", "", "", "", "", amount]
    }
    assert_eq!(style_of(&report, &with("1", "report.overheads_fixed", "500.00")), Some(RowStyle::Level1));
    assert!(report.has_row(&["1.1", "Licitación <bases>", "mes", "1.00", "", "50.00", "1,000.00", "500.00"]));
    assert_eq!(style_of(&report, &with("2.1", "Personal", "27,000.00")), Some(RowStyle::Level2));
    assert!(report.has_row(&["2.1.1", "Residente", "mes", "1.00", "6.00", "50.00", "9,000.00", "27,000.00"]));
    assert_eq!(style_of(&report, &with("", "report.overheads_total", "27,500.00")), Some(RowStyle::Total));
    assert!(report.has_row(&with("", "report.overheads_share", "27.50 %")), "of a direct cost of 100 000");
    let table = crate::reportes::sheet::overhead_table(&snapshot, keys);
    assert_eq!(table.name, "report.sheet_overheads");
    assert_eq!(table.rows.len(), 2 + 3 + 1, "two sections, three lines, the total");
}

/// Writes the sample budget (`ejemplos/presupuesto_vivienda.csv`) as a PDF to `METRA_REPORT_OUT`
/// to look at it, and says how long it took.
#[test]
#[ignore]
fn sample_report_to_look_at() {
    let csv = include_str!("../../../../../ejemplos/presupuesto_vivienda.csv");
    let rows = crate::reportes::sheet::parse_csv(csv).unwrap();
    let items = rows
        .iter()
        .enumerate()
        .map(|(n, row)| {
            let price = if row.title { 0. } else { 10. + (n as f64 * 37.3) % 400. };
            let quantity = row.quantity.unwrap_or(0.);
            BudgetItem {
                id: RecordId::new("project_item", row.code.as_str()),
                item: row.name.to_uppercase(),
                code: row.code.clone(),
                kind: if row.title { "title" } else { "item" }.into(),
                parent: None,
                unit: row.unit.clone(),
                specs: String::new(),
                productivity: Amount::new(1.),
                hours_per_day: Amount::new(8.),
                total_quantity: Amount::new(quantity),
                unit_cost: Amount::new(price),
                total_cost: Amount::new(quantity * price),
                quantities: Vec::new(),
                steel: Vec::new(),
            }
        })
        .collect();
    let snapshot = BudgetSnapshot {
        project: RecordId::new("projects", "p"),
        sheet: std::sync::Arc::new(Sheet { items, ..Default::default() }),
        overhead: Default::default(),
        footer: Default::default(),
        footer_templates: Default::default(),
        overhead_templates: Default::default(),
        steel_bars: Default::default(),
    };
    let header = ReportHeader {
        name: "\"CONSTRUCCIÓN DE VIVIENDA UNIFAMILIAR DE DOS PISOS EN LA LOCALIDAD DE SAN JOSÉ\"".into(),
        client: "MUNICIPALIDAD DISTRITAL DE YAMBRASBAMBA".into(),
        department: "AMAZONAS".into(),
        province: "BONGARA".into(),
        district: "YAMBRASBAMBA".into(),
        date: "28/10/2026".into(),
    };
    let started = std::time::Instant::now();
    let snapshot = IndexedSnapshot::new(snapshot);
    let report = budget(&header, &PageSetup::default(), keys, &snapshot);
    let pdf = metra_impresion_core::pdf::pdf(&report).unwrap();
    eprintln!("{} partidas → PDF of {} KB in {} ms", snapshot.items.len(), pdf.len() / 1024, started.elapsed().as_millis());
    let out = std::path::PathBuf::from(std::env::var("METRA_REPORT_OUT").unwrap());
    std::fs::write(&out, pdf).unwrap();
    // Its HTML preview beside it, for a quick visual check without a PDF reader.
    let html = metra_impresion_core::html::render(&report);
    std::fs::write(out.with_extension("html"), html).unwrap();
}
