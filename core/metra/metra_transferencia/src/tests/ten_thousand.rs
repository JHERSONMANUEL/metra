//! Benchmarks at about ten thousand partidas, in three levels: 10 titles, 10 subtitles each,
//! 98 partidas each (9 910 rows). Codes have two digits per level, so 99 siblings is the most a
//! level holds; 98 leaves one code free for the temporary code of a swap.
//! `cargo test -p metra ten_thousand -- --ignored --nocapture` prints the times.

use super::*;
use metra_comun::RecordId;
use metra_presupuesto::BudgetSnapshot;
use std::time::{Duration, Instant};

const TITLES: usize = 10;
const SUBTITLES: usize = 10;
const ITEMS: usize = 98;
const ROWS: usize = TITLES + TITLES * SUBTITLES + TITLES * SUBTITLES * ITEMS;

fn csv() -> String {
    let mut csv = String::from("Item,Partida,Unidad,Metrado\n");
    for t in 1..=TITLES {
        csv.push_str(&format!("{t:02},Título {t},,\n"));
        for s in 1..=SUBTITLES {
            csv.push_str(&format!("{t:02}.{s:02},Subtítulo {t}.{s},,\n"));
            for i in 1..=ITEMS {
                csv.push_str(&format!("{t:02}.{s:02}.{i:02},Partida {t}.{s}.{i},m2,{i}.5\n"));
            }
        }
    }
    csv
}

fn id_of(snapshot: &BudgetSnapshot, code: &str) -> RecordId {
    snapshot.items.iter().find(|i| i.code == code).unwrap().id.clone()
}

fn ms(time: Duration) -> String {
    format!("{:.1} ms", time.as_secs_f64() * 1000.)
}

#[tokio::test]
#[ignore]
async fn ten_thousand_partidas_structure() {
    use metra_presupuesto::{BudgetChange, ImportMode, ItemKind, reportes::sheet};

    let mut session = session().await;
    session.save_project(None, Project::new("Diez mil").unwrap()).await.unwrap();
    let repo = session.budget("Diez mil").await.unwrap();
    let text = csv();
    let started = Instant::now();
    let rows = sheet::parse_csv(&text).unwrap();
    let parse = started.elapsed();
    let started = Instant::now();
    let snapshot = repo.apply(BudgetChange::Import { rows, mode: ImportMode::Update }).await.unwrap();
    let import = started.elapsed();
    assert_eq!(snapshot.items.len(), ROWS);

    let mut loads = Vec::new();
    for _ in 0..3 {
        let started = Instant::now();
        repo.load().await.unwrap();
        loads.push(started.elapsed());
    }

    // Insert at the top of subtitle 01.01 (its 98 partidas move down one code).
    let parent = id_of(&snapshot, "01.01");
    let started = Instant::now();
    let snapshot = repo
        .apply(BudgetChange::SaveItem { id: None, parent: Some(parent), kind: ItemKind::Item, code: Some("01.01.01".into()), name: "Nueva".into(), unit: "m2".into(), productivity: 1. })
        .await
        .unwrap();
    let insert = started.elapsed();
    assert_eq!(snapshot.items.iter().find(|i| i.code == "01.01.99").unwrap().item, "Partida 1.1.98");

    // The same as the view makes it: only the partidas are read back and patched in.
    let parent = id_of(&snapshot, "07.05");
    let started = Instant::now();
    let snapshot = repo
        .apply_to(
            &snapshot,
            BudgetChange::SaveItem { id: None, parent: Some(parent), kind: ItemKind::Item, code: Some("07.05.01".into()), name: "Nueva 7".into(), unit: "m2".into(), productivity: 1. },
        )
        .await
        .unwrap();
    let insert_patched = started.elapsed();
    assert_eq!(snapshot.items.iter().find(|i| i.code == "07.05.99").unwrap().item, "Partida 7.5.98");

    // Two subtitles of 98 partidas trade places (temporary code 01.99).
    let first = id_of(&snapshot, "01.02");
    let second = id_of(&snapshot, "01.03");
    let started = Instant::now();
    let snapshot = repo.apply(BudgetChange::SwapItems { first, second, temp: "01.99".into() }).await.unwrap();
    let swap = started.elapsed();
    assert_eq!(snapshot.items.iter().find(|i| i.code == "01.03.01").unwrap().item, "Partida 1.2.1");

    // Two partidas of one subtitle swap (temporary code 05.05.99), patched.
    let first = id_of(&snapshot, "05.05.01");
    let second = id_of(&snapshot, "05.05.02");
    let started = Instant::now();
    let snapshot = repo.apply_to(&snapshot, BudgetChange::SwapItems { first, second, temp: "05.05.99".into() }).await.unwrap();
    let swap_patched = started.elapsed();
    assert_eq!(snapshot.items.iter().find(|i| i.code == "05.05.01").unwrap().item, "Partida 5.5.2");

    // A subtitle with its 98 partidas goes.
    let target = id_of(&snapshot, "01.04");
    let gone = target.clone();
    let started = Instant::now();
    let snapshot = repo.apply(BudgetChange::DeleteItem(target)).await.unwrap();
    let delete = started.elapsed();
    // Two partidas were inserted before; the subtitle and its 98 partidas go.
    assert_eq!(snapshot.items.len(), ROWS + 2 - (1 + ITEMS));
    // The codes close up: the next subtitle takes 01.04, so the record is what must be gone.
    assert!(snapshot.items.iter().all(|i| i.id != gone));

    // A whole title (10 subtitles, 980 partidas) through the view's path.
    let target = id_of(&snapshot, "10");
    let before = snapshot.items.len();
    let started = Instant::now();
    let snapshot = repo.apply_to(&snapshot, BudgetChange::DeleteItem(target)).await.unwrap();
    let delete_title_patched = started.elapsed();
    assert_eq!(snapshot.items.len(), before - (1 + SUBTITLES + SUBTITLES * ITEMS));

    println!("BENCH structure rows={ROWS}");
    println!("  parse csv            {}", ms(parse));
    println!("  import (apply)       {}", ms(import));
    println!("  load (x3)            {} · {} · {}", ms(loads[0]), ms(loads[1]), ms(loads[2]));
    println!("  insert (apply)       {}", ms(insert));
    println!("  insert (apply_to)    {}", ms(insert_patched));
    println!("  swap subtitles       {}", ms(swap));
    println!("  swap partidas (p)    {}", ms(swap_patched));
    println!("  delete subtitle      {}", ms(delete));
    println!("  delete title (p)     {}", ms(delete_title_patched));
}

/// What walks many rows on a budget with ACU rows: a delete used to read all of them once per
/// partida, unseen by the benchmark above, whose budget has none.
#[tokio::test]
#[ignore]
async fn ten_thousand_partidas_bulk_changes() {
    use metra_presupuesto::{BudgetChange, ImportMode, InputMerge, ItemKind, reportes::sheet};

    let mut session = session().await;
    session.save_project(None, Project::new("Diez mil masivo").unwrap()).await.unwrap();
    let repo = session.budget("Diez mil masivo").await.unwrap();
    let import = |text: &str| BudgetChange::Import { rows: sheet::parse_csv(text).unwrap(), mode: ImportMode::Update };
    let snapshot = repo.apply(import(&csv())).await.unwrap();
    let first = id_of(&snapshot, "01.01.01");
    let row = |kind: &str, name: &str, unit: &str, quantity: f64| BudgetChange::AddAcu {
        item: first.clone(),
        input: None,
        kind: RecordId::new("input_type", kind.to_owned()),
        name: name.into(),
        unit: unit.into(),
        price: 20.,
        quantity,
        crew: 0.,
        waste: 0.,
        index: None,
    };
    let snapshot = repo.apply_all(vec![row("labor", "Peón", "hh", 1.), row("material", "Cemento", "bls", 2.), row("material", "Arena", "m3", 1.)]).await.unwrap();
    let input = |name: &str| snapshot.inputs.iter().find(|i| i.name == name).unwrap().id.clone();
    let (labor, cement, sand) = (input("Peón"), input("Cemento"), input("Arena"));
    {
        let conn = session.scoped_conn().await.unwrap();
        conn.tx(async |conn| {
            let items: Vec<RecordId> = conn
                .sql("SELECT id FROM project_item WHERE project = :project AND kind = 'item' AND id <> :first")
                .bind("project", &snapshot.project)
                .bind("first", &first)
                .all()
                .await?;
            for item in items {
                let id1 = RecordId::new("project_acu", metra_comun::Uuid::new_v4().to_string());
                conn.sql("INSERT INTO project_acu(id, src, dst, project, quantity) VALUES (:id, :src, :dst, :project, 1)")
                    .bind("id", &id1)
                    .bind("src", &item)
                    .bind("dst", &labor)
                    .bind("project", &snapshot.project)
                    .run()
                    .await?;
                let id2 = RecordId::new("project_acu", metra_comun::Uuid::new_v4().to_string());
                conn.sql("INSERT INTO project_acu(id, src, dst, project, quantity) VALUES (:id, :src, :dst, :project, 2)")
                    .bind("id", &id2)
                    .bind("src", &item)
                    .bind("dst", &cement)
                    .bind("project", &snapshot.project)
                    .run()
                    .await?;
            }
            let some: Vec<RecordId> = conn
                .sql("SELECT id FROM project_item WHERE project = :project AND code >= '02.01.' AND code < '02.02.' AND kind = 'item'")
                .bind("project", &snapshot.project)
                .all()
                .await?;
            for item in some {
                let id = RecordId::new("project_acu", metra_comun::Uuid::new_v4().to_string());
                conn.sql("INSERT INTO project_acu(id, src, dst, project, quantity) VALUES (:id, :src, :dst, :project, 1)")
                    .bind("id", &id)
                    .bind("src", &item)
                    .bind("dst", &sand)
                    .bind("project", &snapshot.project)
                    .run()
                    .await?;
            }
            Ok(())
        })
        .await
        .unwrap();
    }
    let snapshot = repo.load().await.unwrap();

    let started = Instant::now();
    let snapshot = repo.apply_to(&snapshot, BudgetChange::SwapItems { first: id_of(&snapshot, "06.06.01"), second: id_of(&snapshot, "06.06.02"), temp: "06.06.99".into() }).await.unwrap();
    let swap = started.elapsed();
    let started = Instant::now();
    let snapshot = repo.apply_to(&snapshot, BudgetChange::DeleteItem(id_of(&snapshot, "03.03.05"))).await.unwrap();
    let delete_one = started.elapsed();

    let parent = Some(id_of(&snapshot, "03.03"));
    let snapshot = repo.apply_to(&snapshot, BudgetChange::SaveItem { id: None, parent, kind: ItemKind::Item, code: None, name: "Copia".into(), unit: "m2".into(), productivity: 1. }).await.unwrap();
    let item = snapshot.items.iter().find(|i| i.item == "Copia").unwrap().id.clone();
    let source = id_of(&snapshot, "04.04.04");
    let started = Instant::now();
    let snapshot = repo.apply_to(&snapshot, BudgetChange::CopyAcu { item: item.clone(), source }).await.unwrap();
    let copy = started.elapsed();
    assert_eq!(snapshot.acus.iter().filter(|row| row.item_id == item).count(), 2);

    // 98 rows of Arena join the Cemento their partidas already have.
    let started = Instant::now();
    let snapshot = repo.apply(BudgetChange::MergeInputs(vec![InputMerge { keep: cement, drop: sand }])).await.unwrap();
    let merge = started.elapsed();

    let subtitle = id_of(&snapshot, "03.04");
    let started = Instant::now();
    let snapshot = repo.apply_to(&snapshot, BudgetChange::DeleteItem(subtitle.clone())).await.unwrap();
    let delete_subtitle = started.elapsed();
    // The codes close up: the next subtitle takes 03.04, so the record is what must be gone.
    assert!(snapshot.items.iter().all(|i| i.id != subtitle));

    let started = Instant::now();
    repo.apply(import(&csv())).await.unwrap();
    let same_sheet = started.elapsed();

    let renamed = csv().replace("Partida 5.", "Renombrada 5.");
    let started = Instant::now();
    let snapshot = repo.apply(import(&renamed)).await.unwrap();
    let rename = started.elapsed();
    assert_eq!(snapshot.items.iter().find(|i| i.code == "05.01.01").unwrap().item, "Renombrada 5.1.1");

    let started = Instant::now();
    let snapshot = repo.apply_to(&snapshot, BudgetChange::DeleteItem(id_of(&snapshot, "10"))).await.unwrap();
    let delete_title = started.elapsed();
    assert!(snapshot.items.iter().all(|i| !i.code.starts_with("10")));

    let started = Instant::now();
    session.remove_project("Diez mil masivo").await.unwrap();
    let remove = started.elapsed();
    let left: Vec<RecordId> = session.scoped_conn().await.unwrap().sql("SELECT id FROM project_acu").all().await.unwrap();
    assert!(left.is_empty());

    println!("BENCH bulk (with ACU rows)");
    println!("  swap partidas (p)        {}", ms(swap));
    println!("  delete partida (p)       {}", ms(delete_one));
    println!("  copy ACU (p)             {}", ms(copy));
    println!("  merge inputs, 98 rows    {}", ms(merge));
    println!("  delete subtitle (p)      {}", ms(delete_subtitle));
    println!("  import same sheet        {}", ms(same_sheet));
    println!("  import 980 renamed       {}", ms(rename));
    println!("  delete title, 980 (p)    {}", ms(delete_title));
    println!("  remove project           {}", ms(remove));
}

#[tokio::test]
#[ignore]
async fn ten_thousand_partidas_with_acu() {
    use metra_presupuesto::{BudgetChange, ImportMode, reportes::sheet};

    let mut session = session().await;
    session.save_project(None, Project::new("Diez mil ACU").unwrap()).await.unwrap();
    let repo = session.budget("Diez mil ACU").await.unwrap();
    let snapshot = repo.apply(BudgetChange::Import { rows: sheet::parse_csv(&csv()).unwrap(), mode: ImportMode::Update }).await.unwrap();
    let first = id_of(&snapshot, "01.01.01");
    let rows = [("labor", "Peón", "hh", 20., 0., 1., 0.), ("material", "Cemento", "bls", 30., 2., 0., 5.), ("equipment", "Herramientas", "%mo", 0., 5., 0., 0.)];
    let changes = rows
        .iter()
        .map(|&(kind, name, unit, price, quantity, crew, waste)| BudgetChange::AddAcu {
            item: first.clone(),
            input: None,
            kind: RecordId::new("input_type", kind),
            name: name.into(),
            unit: unit.into(),
            price,
            quantity,
            crew,
            waste,
            index: None,
        })
        .collect();
    let snapshot = repo.apply_all(changes).await.unwrap();
    let input = |name: &str| snapshot.inputs.iter().find(|i| i.name == name).unwrap().id.clone();
    let (labor, material, tools) = (input("Peón"), input("Cemento"), input("Herramientas"));

    // The other 9 799 partidas get the same three rows, in one statement.
    let started = Instant::now();
    {
        let conn = session.scoped_conn().await.unwrap();
        conn.tx(async |conn| {
            let items: Vec<RecordId> = conn
                .sql("SELECT id FROM project_item WHERE project = :project AND kind = 'item' AND id <> :first")
                .bind("project", &snapshot.project)
                .bind("first", &first)
                .all()
                .await?;
            for item in items {
                let id1 = RecordId::new("project_acu", metra_comun::Uuid::new_v4().to_string());
                conn.sql("INSERT INTO project_acu(id, src, dst, project, crew_size, quantity) VALUES (:id, :src, :dst, :project, 1, 0)")
                    .bind("id", &id1)
                    .bind("src", &item)
                    .bind("dst", &labor)
                    .bind("project", &snapshot.project)
                    .run()
                    .await?;
                let id2 = RecordId::new("project_acu", metra_comun::Uuid::new_v4().to_string());
                conn.sql("INSERT INTO project_acu(id, src, dst, project, quantity, waste) VALUES (:id, :src, :dst, :project, 2, 5)")
                    .bind("id", &id2)
                    .bind("src", &item)
                    .bind("dst", &material)
                    .bind("project", &snapshot.project)
                    .run()
                    .await?;
                let id3 = RecordId::new("project_acu", metra_comun::Uuid::new_v4().to_string());
                conn.sql("INSERT INTO project_acu(id, src, dst, project, quantity) VALUES (:id, :src, :dst, :project, 5)")
                    .bind("id", &id3)
                    .bind("src", &item)
                    .bind("dst", &tools)
                    .bind("project", &snapshot.project)
                    .run()
                    .await?;
            }
            Ok(())
        })
        .await
        .unwrap();
    }
    let relate = started.elapsed();

    let partidas = TITLES * SUBTITLES * ITEMS;
    let started = Instant::now();
    let snapshot = repo.load().await.unwrap();
    let load = started.elapsed();
    assert_eq!(snapshot.acus.len(), 3 * partidas);
    let cost = |s: &BudgetSnapshot, code: &str| s.items.iter().find(|i| i.code == code).unwrap().unit_cost.get();
    let (last_code, other_code) = ("10.10.98", "10.10.97");
    // 1 crew × 8 h / 1 × 20 = 160 labor; 2 × 1.05 × 30 = 63 cement; 5 % of 160 = 8 tools.
    assert!((cost(&snapshot, last_code) - 231.).abs() < 1e-6, "{}", cost(&snapshot, last_code));

    let price = |id: &RecordId, name: &str, unit: &str, price: f64| BudgetChange::SaveInput { id: id.clone(), name: name.into(), unit: unit.into(), price };
    let started = Instant::now();
    let snapshot = repo.apply(price(&material, "Cemento", "bls", 40.)).await.unwrap();
    let material_price = started.elapsed();
    assert!((cost(&snapshot, last_code) - 252.).abs() < 1e-6, "{}", cost(&snapshot, last_code));

    let started = Instant::now();
    let snapshot = repo.apply(price(&labor, "Peón", "hh", 25.)).await.unwrap();
    let labor_price = started.elapsed();
    assert!((cost(&snapshot, last_code) - 294.).abs() < 1e-6, "{}", cost(&snapshot, last_code));

    let last = id_of(&snapshot, last_code);
    let started = Instant::now();
    let snapshot = repo.apply(BudgetChange::SaveYield { item: last.clone(), productivity: 2., hours: 8. }).await.unwrap();
    let yield_change = started.elapsed();
    assert!((cost(&snapshot, last_code) - 189.).abs() < 1e-6, "{}", cost(&snapshot, last_code));
    assert!((cost(&snapshot, other_code) - 294.).abs() < 1e-6, "{}", cost(&snapshot, other_code));

    // The view's path: only what each change alters is read back and patched in.
    let started = Instant::now();
    let snapshot = repo.apply_to(&snapshot, price(&material, "Cemento", "bls", 50.)).await.unwrap();
    let material_patched = started.elapsed();
    assert!((cost(&snapshot, last_code) - 210.).abs() < 1e-6, "{}", cost(&snapshot, last_code));
    assert!((cost(&snapshot, other_code) - 315.).abs() < 1e-6, "{}", cost(&snapshot, other_code));

    let started = Instant::now();
    let snapshot = repo.apply_to(&snapshot, price(&labor, "Peón", "hh", 30.)).await.unwrap();
    let labor_patched = started.elapsed();
    assert!((cost(&snapshot, last_code) - 231.).abs() < 1e-6, "{}", cost(&snapshot, last_code));
    assert!((cost(&snapshot, other_code) - 357.).abs() < 1e-6, "{}", cost(&snapshot, other_code));

    let started = Instant::now();
    let snapshot = repo.apply_to(&snapshot, BudgetChange::SaveYield { item: last.clone(), productivity: 4., hours: 8. }).await.unwrap();
    let yield_patched = started.elapsed();
    assert!((cost(&snapshot, last_code) - 168.).abs() < 1e-6, "{}", cost(&snapshot, last_code));

    let started = Instant::now();
    let snapshot = repo
        .apply_to(
            &snapshot,
            BudgetChange::AddAcu {
                item: last,
                input: None,
                kind: RecordId::new("input_type", "subcontract"),
                name: "Encofrado".into(),
                unit: "m2".into(),
                price: 10.,
                quantity: 1.,
                crew: 0.,
                waste: 0.,
                index: None,
            },
        )
        .await
        .unwrap();
    let add_patched = started.elapsed();
    assert!((cost(&snapshot, last_code) - 178.).abs() < 1e-6, "{}", cost(&snapshot, last_code));

    println!("BENCH acu partidas={partidas} acu_rows={}", 3 * partidas);
    println!("  relate 29 397 rows   {}", ms(relate));
    println!("  load                 {}", ms(load));
    println!("  material price (apply)     {}", ms(material_price));
    println!("  labor price (apply)        {}", ms(labor_price));
    println!("  yield (apply)              {}", ms(yield_change));
    println!("  material price (apply_to)  {}", ms(material_patched));
    println!("  labor price (apply_to)     {}", ms(labor_patched));
    println!("  yield (apply_to)           {}", ms(yield_patched));
    println!("  add ACU row (apply_to)     {}", ms(add_patched));
}
