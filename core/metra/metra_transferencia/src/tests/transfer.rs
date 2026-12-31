//! A project leaves as a `.metra` file and comes back the same: every price, quantity, analysis,
//! gastos generales line, pie line, the fórmula's settings and the cronograma, in a project of
//! its own.

use metra_comun::DbError;
use metra_comun::RecordId;
use metra_comun::rule::Rule;
use metra_cronograma::ScheduleStore;
use metra_cronograma::{Calendar, Date, Limits, Link, LinkKind, TaskSettings};
use metra_presupuesto::reportes::sheet;
use metra_presupuesto::{Amount, BudgetChange, FooterMethod, ImportMode, Measurement, OverheadKind, OverheadSection};
use metra_conexion::proyecto::Project;
use metra_backup::metra_files::MAGIC;

use super::*;
use metra_conexion::conexion::{ConnectionError, Session};

/// A project with each kind of row the file carries.
async fn rich(session: &mut Session, name: &str) {
    session.save_project(None, Project::new(name).unwrap()).await.unwrap();
    let repository = session.budget(name).await.unwrap();
    let rows = sheet::parse_csv("1,OBRAS,,\n1.1,Muro de ladrillo,m2,10\n1.2,Losa,m3,5\n").unwrap();
    let snapshot = repository.apply(BudgetChange::Import { rows, mode: ImportMode::Update }).await.unwrap();
    let wall_row = snapshot.items.iter().find(|item| item.code == "01.01").unwrap();
    let wall = wall_row.id.clone();
    // The sheet's quantity came in as a measurement row: the new rows replace it.
    let wall_measured = wall_row.quantities.clone();
    let slab = snapshot.items.iter().find(|item| item.code == "01.02").unwrap().id.clone();
    let labor = RecordId::new("input_type", "labor");
    let material = RecordId::new("input_type", "material");
    let line = |change: BudgetChange| change;
    repository
        .apply_all(vec![
            line(BudgetChange::AddAcu {
                item: wall.clone(),
                input: None,
                kind: labor,
                name: "Operario".into(),
                unit: "hh".into(),
                price: 20.,
                quantity: 0.,
                crew: 1.,
                waste: 0.,
                index: Some("47".into()),
            }),
            line(BudgetChange::AddAcu { item: wall.clone(), input: None, kind: material, name: "Ladrillo".into(), unit: "und".into(), price: 0.6, quantity: 40., crew: 0., waste: 5., index: None }),
            line(BudgetChange::SaveYield { item: wall.clone(), productivity: 2.5, hours: 9. }),
            line(BudgetChange::SaveSpecs { item: wall.clone(), text: "Ladrillo King Kong, mezcla 1:5".into() }),
            line(BudgetChange::Measurements {
                item: wall.clone(),
                rows: vec![Measurement {
                    description: "Muro eje A".into(),
                    times: Amount::one(),
                    count: Amount::new(2.),
                    length: Some(Amount::new(5.)),
                    width: Some(Amount::new(1.)),
                    height: None,
                    formula: None,
                }],
                expected: wall_measured,
            }),
            line(BudgetChange::AddSub { item: slab.clone(), sub: None, source: None, name: "Concreto".into(), unit: "m3".into(), quantity: 1., waste: 2. }),
            line(BudgetChange::SaveOverhead {
                id: None,
                section: OverheadSection::Variable,
                at: None,
                kind: OverheadKind::Title,
                name: "Personal".into(),
                unit: String::new(),
                quantity: 0.,
                months: None,
                share: 100.,
                price: 0.,
            }),
            line(BudgetChange::SaveOverhead {
                id: None,
                section: OverheadSection::Variable,
                at: None,
                kind: OverheadKind::Row,
                name: "Residente".into(),
                unit: "mes".into(),
                quantity: 1.,
                months: Some(6.),
                share: 50.,
                price: 9000.,
            }),
            line(BudgetChange::SaveFooter {
                id: None,
                at: None,
                alias: "UT".into(),
                name: "Utilidad".into(),
                method: FooterMethod::Percent,
                value: 10.,
                formula: String::new(),
                highlight: true,
                index: Some("39".into()),
            }),
        ])
        .await
        .unwrap();
    repository.save_formula_settings(Some(2), Some("2025-03".into())).await.unwrap();
}

#[tokio::test]
async fn a_project_leaves_as_a_file_and_comes_back_the_same() {
    let mut session = session().await;
    rich(&mut session, "Casa").await;
    let casa = session.budget("Casa").await.unwrap();
    let original = casa.load().await.unwrap();
    // A cronograma: six working days a week, a holiday, one partida's days, avance and a link.
    let id_of = |code: &str| original.items.iter().find(|item| item.code == code).unwrap().id.clone();
    let partidas: Vec<&str> = original.items.iter().filter(|item| !item.is_title()).map(|item| item.code.as_str()).collect();
    let (first, last) = (partidas[0], partidas[partidas.len() - 1]);
    casa.save_calendar(&Calendar::new(0b11_1111, vec![Date::parse("2026-07-28").unwrap()]).unwrap()).await.unwrap();
    casa.save_limits(Limits { crews: Some(4), workers: Some(30.), machines: Some(2.), least: Some(6.) }).await.unwrap();
    let links = if first == last { Vec::new() } else { vec![Link { from: id_of(first), kind: LinkKind::StartStart, lag: 2, calendar: false }] };
    casa.save_task(&id_of(last), &TaskSettings { days: Some(5), progress: 40., links, ..Default::default() }).await.unwrap();
    let bytes = session.export_project("Casa").await.unwrap();
    assert!(bytes.starts_with(MAGIC));

    // The name is taken: the copy takes the first free one after it.
    let name = session.import_project(&bytes).await.unwrap();
    assert_eq!(name, "Casa (2)");
    let copy = session.budget(&name).await.unwrap();
    let back = copy.load().await.unwrap();

    assert_eq!(back.items.len(), original.items.len());
    assert_eq!(back.subitems.len(), original.subitems.len());
    assert_eq!(back.inputs.len(), original.inputs.len());
    assert_eq!(back.acus.len(), original.acus.len());
    assert_eq!(back.subs.len(), original.subs.len());
    let same = |a: f64, b: f64| assert!((a - b).abs() < 1e-9, "{a} != {b}");
    same(back.totals().1, original.totals().1);
    same(back.overhead.total(), original.overhead.total());
    same(back.footer().total(), original.footer().total());
    let wall = back.items.iter().find(|item| item.code == "01.01").unwrap();
    assert_eq!(wall.specs, "Ladrillo King Kong, mezcla 1:5");
    assert_eq!((wall.productivity.get(), wall.hours_per_day.get()), (2.5, 9.));
    assert_eq!(wall.quantities.len(), 1);
    assert_eq!(wall.quantities[0].description, "Muro eje A");
    let index = back.inputs.iter().find(|input| input.name == "Operario").unwrap().index.clone();
    assert_eq!(index.as_deref(), Some("47"));
    let footer = back.footer.iter().find(|line| line.alias == "UT").unwrap();
    assert_eq!(footer.method(), FooterMethod::Percent);
    assert!(footer.highlight);
    assert_eq!(footer.index.as_deref(), Some("39"));
    let formula = copy.formula().await.unwrap().settings;
    assert_eq!((formula.area, formula.month.as_deref()), (Some(2), Some("2025-03")));
    let schedule = copy.schedule_data().await.unwrap();
    assert_eq!((schedule.calendar.week(), schedule.calendar.holidays()), (0b11_1111, &[Date::parse("2026-07-28").unwrap()][..]));
    assert_eq!(schedule.limits, Limits { crews: Some(4), workers: Some(30.), machines: Some(2.), least: Some(6.) });
    let copied = |code: &str| back.items.iter().find(|item| item.code == code).unwrap().id.clone();
    let task = &schedule.tasks[&copied(last)];
    assert_eq!((task.days, task.progress), (Some(5), 40.));
    if first != last {
        assert_eq!(task.links, vec![Link { from: copied(first), kind: LinkKind::StartStart, lag: 2, calendar: false }]);
    }
    // The original is untouched.
    assert_eq!(session.budget("Casa").await.unwrap().load().await.unwrap().acus.len(), original.acus.len());
}

#[tokio::test]
async fn a_file_that_is_not_metra_or_is_damaged_is_refused_and_nothing_is_written() {
    let mut session = session().await;
    let refused = |error: &ConnectionError| matches!(error, ConnectionError::Db(DbError::Rule(Rule::NotProjectFile | Rule::ProjectFileBroken)));
    let error = session.import_project(b"no soy un proyecto").await.unwrap_err();
    assert!(refused(&error));

    rich(&mut session, "Casa").await;
    let mut bytes = session.export_project("Casa").await.unwrap();
    let last = bytes.len() - 3;
    bytes[last] ^= 0xff;
    let error = session.import_project(&bytes).await.unwrap_err();
    assert!(refused(&error));
    assert!(session.budget("Casa (2)").await.is_err(), "no project was left behind");
}

#[tokio::test]
async fn an_input_the_catalog_spells_otherwise_still_finds_its_rows() {
    let mut session = session().await;
    rich(&mut session, "Casa").await;
    // The file says «LADRILLO»; the catalog already has «Ladrillo», and the project's input takes
    // that spelling.
    let mut file = metra_backup::metra_files::ProjectFile::decode(&session.export_project("Casa").await.unwrap()).unwrap();
    for input in file.inputs.iter_mut().filter(|input| input.name == "Ladrillo") {
        input.name = "LADRILLO".into();
    }
    for row in file.acus.iter_mut().filter(|row| row.input == "Ladrillo") {
        row.input = "LADRILLO".into();
    }
    let name = session.import_project(&file.encode().unwrap()).await.unwrap();
    let back = session.budget(&name).await.unwrap().load().await.unwrap();
    assert_eq!(back.acus.len(), file.acus.len());
    assert!(back.inputs.iter().any(|input| input.name == "Ladrillo"));
}

/// On request, a file another program wrote (`METRA_FILE`, for example one of `delphin_metra`), into
/// a database whose catalog already spells one of its inputs in another case (`METRA_INPUT`, its
/// name in the file, with its unit and type): every row the file carries comes in.
/// `METRA_FILE=ruta METRA_INPUT=nombre cargo test --workspace an_outside_file -- --ignored`
#[tokio::test]
#[ignore]
async fn an_outside_file_imports_whole_over_a_catalog_spelled_otherwise() {
    let bytes = std::fs::read(std::env::var("METRA_FILE").expect("METRA_FILE")).unwrap();
    let file = metra_backup::metra_files::ProjectFile::decode(&bytes).unwrap();
    let mut session = session().await;
    let wanted = std::env::var("METRA_INPUT").expect("METRA_INPUT");
    let input = file.inputs.iter().find(|input| input.name == wanted).expect("METRA_INPUT is an input of the file");
    session.save_project(None, Project::new("Otro").unwrap()).await.unwrap();
    session
        .budget("Otro")
        .await
        .unwrap()
        .apply(BudgetChange::CreateInput { name: input.name.to_lowercase(), unit: input.unit.clone(), kind: RecordId::new("input_type", input.kind.as_str()), price: 1., index: None })
        .await
        .unwrap();

    let name = session.import_project(&bytes).await.unwrap();
    let back = session.budget(&name).await.unwrap().load().await.unwrap();
    assert_eq!(back.items.len(), file.items.len());
    assert_eq!(back.subitems.len(), file.subitems.len());
    assert_eq!(back.inputs.len(), file.inputs.len());
    assert_eq!(back.acus.len(), file.acus.len());
    assert_eq!(back.subs.len(), file.subs.len());
    assert_eq!(back.footer.len(), file.footer.len());
    println!("{name}: costo directo {:.2}, total {:.2}", back.totals().1, back.footer().total());
}

#[tokio::test]
async fn export_project_from_external_metra_file_round_trips() {
    let mut origin = session().await;
    rich(&mut origin, "Obra Externa").await;
    let dir = metra_comun::test_path("transfer_external_db");
    std::fs::create_dir_all(&dir).unwrap();
    let exported_db = dir.join("fuente.db");
    origin.export_database_copy("test", &exported_db).await.unwrap();

    let file = crate::export_project_from_file(&exported_db, "Obra Externa").await.unwrap();
    assert_eq!(file.project.name, "Obra Externa");
    assert_eq!(file.items.len(), 3);

    let mut dest = session().await;
    let imported_name = dest.import_project_file(file).await.unwrap();
    assert_eq!(imported_name, "Obra Externa");
    let loaded = dest.budget("Obra Externa").await.unwrap().load().await.unwrap();
    assert_eq!(loaded.items.len(), 3);
}
