//! Metrado de acero: a partida measured in kilos from its bars, and the bars catalog of the
//! database.

use crate::comun::DbError;
use crate::comun::RecordId;
use crate::comun::rule::{Edited, Rule};
use crate::menu_proyecto::Project;
use crate::presupuesto::reportes::sheet;
use crate::presupuesto::{Amount, BudgetChange, BudgetSnapshot, ImportMode, Measurement, SteelRow};

use super::session;

fn bars(description: &str, similar: f64, count: f64, weight: f64, length: f64) -> SteelRow {
    SteelRow {
        description: description.into(),
        similar: Amount::new(similar),
        count: Amount::new(count),
        bar: "1/2\"".into(),
        weight: Amount::new(weight),
        length: Amount::new(length),
        hooks: false,
        hook_count: Amount::new(2.),
        hook_length: Amount::new(0.15),
        splices: false,
        splice_count: Amount::new(1.),
        splice_length: Amount::new(0.51),
    }
}

fn item(snapshot: &BudgetSnapshot, code: &str) -> RecordId {
    snapshot.items.iter().find(|item| item.code == code).unwrap().id.clone()
}

fn steel(item: &RecordId, rows: Vec<SteelRow>, expected: Vec<SteelRow>) -> BudgetChange {
    BudgetChange::Steel { item: item.clone(), rows, expected }
}

/// Columns, with a price per kilo: the partida costs its kilos × that price.
async fn budget(session: &mut crate::conexion::server::Session, name: &str) -> (crate::presupuesto::BudgetRepository, BudgetSnapshot) {
    session.save_project(None, Project::new(name).unwrap()).await.unwrap();
    let repository = session.budget(name).await.unwrap();
    let rows = sheet::parse_csv("1,ESTRUCTURAS,,\n1.1,Acero fy=4200 kg/cm2,kg,\n1.2,Concreto,m3,\n").unwrap();
    let snapshot = repository.apply(BudgetChange::Import { rows, mode: ImportMode::Update }).await.unwrap();
    let acero = item(&snapshot, "01.01");
    let snapshot = repository
        .apply_to(
            &snapshot,
            BudgetChange::AddAcu {
                item: acero,
                input: None,
                kind: RecordId::new("input_type", "material"),
                name: "Acero corrugado".into(),
                unit: "kg".into(),
                price: 4.,
                quantity: 1.,
                crew: 0.,
                waste: 3.,
                index: None,
            },
        )
        .await
        .unwrap();
    (repository, snapshot)
}

#[tokio::test]
async fn a_partida_measured_as_steel_costs_its_kilos() {
    let mut session = session().await;
    let (repository, base) = budget(&mut session, "Acero").await;
    let acero = item(&base, "01.01");

    // 3 footings × 8 bars × 2.40 m × 0.994 kg/m = 57.25 kg; with hooks, 4 × (6 + 2 × 0.15) × 0.994 = 25.05.
    let mut hooked = bars("Columna C-1", 1., 4., 0.994, 6.);
    hooked.hooks = true;
    let rows = vec![bars("Zapata Z-1", 3., 8., 0.994, 2.4), hooked];
    let patched = repository.apply_to(&base, steel(&acero, rows.clone(), Vec::new())).await.unwrap();
    let loaded = repository.load().await.unwrap();
    assert_eq!(format!("{:?}", patched.items), format!("{:?}", loaded.items), "what is read back is the partida");

    let partida = loaded.items.iter().find(|item| item.id == acero).unwrap();
    assert_eq!(partida.steel, rows);
    assert_eq!(partida.total_quantity.get(), 82.3);
    // The waste is the ACU's: 1 kg × 1.03 × 4.00 = 4.12 per kilo.
    assert_eq!(partida.unit_cost.get(), 4.12);
    assert_eq!(partida.total_cost.get(), 339.08);

    // Editing a row writes the list again, against what the view read.
    let mut fewer = rows.clone();
    fewer.pop();
    let after = repository.apply_to(&patched, steel(&acero, fewer.clone(), rows.clone())).await.unwrap();
    assert_eq!(after.items.iter().find(|item| item.id == acero).unwrap().total_quantity.get(), 57.25);
    // Another session wrote meanwhile: the stale view is told, nothing is written.
    let error = repository.apply_to(&after, steel(&acero, Vec::new(), rows)).await.err().unwrap();
    assert!(matches!(error, DbError::Rule(Rule::Changed(Edited::Steel))), "{error:?}");
    assert_eq!(repository.load().await.unwrap().items.iter().find(|item| item.id == acero).unwrap().steel, fewer);
}

#[tokio::test]
async fn a_partida_is_measured_one_way() {
    let mut session = session().await;
    let (repository, base) = budget(&mut session, "Un modo").await;
    let (acero, concreto) = (item(&base, "01.01"), item(&base, "01.02"));
    let measured = vec![Measurement { description: "Zapata".into(), times: Amount::one(), count: Amount::new(2.), length: Some(Amount::new(1.5)), width: None, height: None, formula: None }];

    let base = repository.apply_to(&base, steel(&acero, vec![bars("Zapata", 1., 8., 0.994, 2.4)], Vec::new())).await.unwrap();
    let error = repository.apply_to(&base, BudgetChange::Measurements { item: acero.clone(), rows: measured.clone(), expected: Vec::new() }).await.err().unwrap();
    assert!(matches!(error, DbError::Rule(Rule::MeasuredAsSteel)), "{error:?}");

    let base = repository.apply_to(&base, BudgetChange::Measurements { item: concreto.clone(), rows: measured, expected: Vec::new() }).await.unwrap();
    let error = repository.apply_to(&base, steel(&concreto, vec![bars("Zapata", 1., 8., 0.994, 2.4)], Vec::new())).await.err().unwrap();
    assert!(matches!(error, DbError::Rule(Rule::MeasuredByRows)), "{error:?}");

    // A title has no metrado of either kind.
    let title = item(&base, "01");
    let error = repository.apply_to(&base, steel(&title, vec![bars("Zapata", 1., 8., 0.994, 2.4)], Vec::new())).await.err().unwrap();
    assert!(matches!(error, DbError::Rule(Rule::TitleNoMeasurements)), "{error:?}");

    // Emptied, the partida can be measured the other way.
    let rows = base.items.iter().find(|item| item.id == acero).unwrap().steel.clone();
    let base = repository.apply_to(&base, steel(&acero, Vec::new(), rows)).await.unwrap();
    assert_eq!(base.items.iter().find(|item| item.id == acero).unwrap().total_quantity.get(), 0.);
}

#[tokio::test]
async fn importing_a_sheet_keeps_the_bars() {
    let mut session = session().await;
    let (repository, base) = budget(&mut session, "Importa").await;
    let acero = item(&base, "01.01");
    let rows = vec![bars("Zapata", 1., 8., 0.994, 2.4)];
    repository.apply_to(&base, steel(&acero, rows.clone(), Vec::new())).await.unwrap();

    // The sheet brings a quantity for the partida measured as steel: its bars stay.
    let sheet = sheet::parse_csv("1,ESTRUCTURAS,,\n1.1,Acero fy=4200 kg/cm2,kg,500\n1.2,Concreto,m3,12\n").unwrap();
    let after = repository.apply(BudgetChange::Import { rows: sheet, mode: ImportMode::Update }).await.unwrap();
    let partida = after.items.iter().find(|item| item.id == acero).unwrap();
    assert_eq!(partida.steel, rows);
    assert!(partida.quantities.is_empty());
    assert_eq!(partida.total_quantity.get(), 19.08);
    assert_eq!(after.items.iter().find(|item| item.code == "01.02").unwrap().total_quantity.get(), 12.);
}

#[tokio::test]
async fn the_bars_catalog_starts_filled_and_is_edited() {
    let mut session = session().await;
    let (repository, base) = budget(&mut session, "Barras").await;
    let names: Vec<&str> = base.steel_bars.iter().map(|bar| bar.name.as_str()).collect();
    assert_eq!(names, ["6 mm", "8 mm", "3/8\"", "12 mm", "1/2\"", "5/8\"", "3/4\"", "1\"", "1 3/8\""], "thinnest first");
    let half = base.steel_bars.iter().find(|bar| bar.name == "1/2\"").unwrap();
    assert_eq!((half.weight.get(), half.hook.get(), half.splice.get()), (0.994, 0.15, 0.51));

    let bar = |id: Option<RecordId>, name: &str, diameter: f64, weight: f64| BudgetChange::SaveBar { id, name: name.into(), diameter, weight, hook: 0.2, splice: 0.7 };
    let same = |patched: &BudgetSnapshot, loaded: &BudgetSnapshot| assert_eq!(patched.steel_bars, loaded.steel_bars);

    // A new bar takes its place by diameter; only the catalog is read back.
    let added = repository.apply_to(&base, bar(None, "  16 mm ", 16., 1.578)).await.unwrap();
    same(&added, &repository.load().await.unwrap());
    let position = added.steel_bars.iter().position(|bar| bar.name == "16 mm").unwrap();
    assert_eq!(added.steel_bars[position - 1].name, "5/8\"");
    assert!(std::sync::Arc::ptr_eq(&added.sheet, &base.sheet), "the sheet is shared, not read again");

    let id = added.steel_bars[position].id.clone();
    let edited = repository.apply_to(&added, bar(Some(id.clone()), "16 mm", 16., 1.58)).await.unwrap();
    assert_eq!(edited.steel_bars[position].weight.get(), 1.58);
    same(&edited, &repository.load().await.unwrap());

    // A bar needs a name, a diameter and a weight, and its name is one in the catalog.
    for refused in [bar(None, " ", 16., 1.5), bar(None, "20 mm", 0., 2.47), bar(None, "20 mm", 20., 0.)] {
        assert!(matches!(repository.apply_to(&edited, refused).await, Err(DbError::Rule(_))));
    }
    assert!(repository.apply_to(&edited, bar(None, "16 mm", 16., 1.58)).await.is_err(), "the name is taken");
    same(&edited, &repository.load().await.unwrap());

    // A row written with a bar keeps its values when the bar leaves the catalog.
    let acero = item(&edited, "01.01");
    let mut row = bars("Viga", 1., 2., 1.58, 5.);
    row.bar = "16 mm".into();
    let measured = repository.apply_to(&edited, steel(&acero, vec![row.clone()], Vec::new())).await.unwrap();
    let removed = repository.apply_to(&measured, BudgetChange::DeleteBar(id.clone())).await.unwrap();
    assert!(removed.steel_bars.iter().all(|bar| bar.name != "16 mm"));
    same(&removed, &repository.load().await.unwrap());
    assert_eq!(removed.items.iter().find(|item| item.id == acero).unwrap().steel, vec![row]);
    // Editing a bar that is gone is told, not written as a new one.
    let error = repository.apply_to(&removed, bar(Some(id), "16 mm", 16., 1.58)).await.err().unwrap();
    assert!(matches!(error, DbError::Rule(Rule::Gone(crate::comun::rule::Thing::Bar))), "{error:?}");
}

#[tokio::test]
async fn the_project_file_carries_the_bars() {
    let mut session = session().await;
    let (repository, base) = budget(&mut session, "Lleva").await;
    let acero = item(&base, "01.01");
    let mut hooked = bars("Columna C-1", 2., 4., 0.994, 6.);
    hooked.hooks = true;
    hooked.splices = true;
    let rows = vec![bars("Zapata Z-1", 3., 8., 0.994, 2.4), hooked];
    repository.apply_to(&base, steel(&acero, rows.clone(), Vec::new())).await.unwrap();
    let original = repository.load().await.unwrap();

    let bytes = session.export_project("Lleva").await.unwrap();
    let name = session.import_project(&bytes).await.unwrap();
    let back = session.budget(&name).await.unwrap().load().await.unwrap();
    let partida = back.items.iter().find(|item| item.code == "01.01").unwrap();
    assert_eq!(partida.steel, rows);
    assert_eq!(back.totals().1, original.totals().1);
}
