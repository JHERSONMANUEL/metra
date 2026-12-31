//! Benchmarks with a thousand partidas: `cargo test -p metra <name> -- --nocapture` prints the times.

use super::*;

#[tokio::test]
async fn a_thousand_rows_stay_fast() {
    use metra_presupuesto::{BudgetChange, ImportMode, ItemKind, reportes::sheet};
    use std::time::Instant;

    let mut session = session().await;
    session.save_project(None, Project::new("Grande").unwrap()).await.unwrap();
    let repo = session.budget("Grande").await.unwrap();
    let mut csv = String::from("Item,Partida,Unidad,Metrado\n");
    for title in 1..=20 {
        csv.push_str(&format!("{title},Título {title},,\n"));
        for item in 1..=50 {
            csv.push_str(&format!("{title}.{item},Partida {title}.{item},m2,{item}.5\n"));
        }
    }
    let rows = sheet::parse_csv(&csv).unwrap();
    let started = Instant::now();
    let snapshot = repo.apply(BudgetChange::Import { rows, mode: ImportMode::Update }).await.unwrap();
    let import = started.elapsed();
    assert_eq!(snapshot.items.len(), 1020);

    let started = Instant::now();
    repo.load().await.unwrap();
    let load = started.elapsed();

    // Inserting at the top of a title moves its 50 rows down one code.
    let parent = snapshot.items.iter().find(|i| i.code == "01").unwrap().id.clone();
    let started = Instant::now();
    let snapshot = repo
        .apply(BudgetChange::SaveItem { id: None, parent: Some(parent), kind: ItemKind::Item, code: Some("01.01".into()), name: "Nueva".into(), unit: "m2".into(), productivity: 1. })
        .await
        .unwrap();
    let insert = started.elapsed();
    assert_eq!(snapshot.items.iter().find(|i| i.code == "01.51").unwrap().item, "Partida 1.50");
    // Two titles of 50 rows trade places; then one is deleted with everything inside.
    let first = snapshot.items.iter().find(|i| i.code == "03").unwrap().id.clone();
    let second = snapshot.items.iter().find(|i| i.code == "04").unwrap().id.clone();
    let started = Instant::now();
    let snapshot = repo.apply(BudgetChange::SwapItems { first, second: second.clone(), temp: "21".into() }).await.unwrap();
    let swap = started.elapsed();
    assert_eq!(snapshot.items.iter().find(|i| i.code == "03.01").unwrap().item, "Partida 4.1");
    let started = Instant::now();
    let snapshot = repo.apply(BudgetChange::DeleteItem(second)).await.unwrap();
    let delete = started.elapsed();
    assert_eq!(snapshot.items.len(), 1021 - 51);
    // The title after it and its 50 rows move one place up: no gap.
    assert_eq!(snapshot.items.iter().find(|i| i.code == "03.01").unwrap().item, "Partida 3.1");
    println!("import {import:?} · load {load:?} · insert {insert:?} · swap {swap:?} · delete {delete:?}");

    // The same edits as the view makes them: only the partidas are read back (codes move),
    // patched onto the budget it holds. Titles 04 on moved up when 03 left: 05 holds Partida 6.
    let parent = snapshot.items.iter().find(|i| i.code == "05").unwrap().id.clone();
    let started = Instant::now();
    let snapshot = repo
        .apply_to(&snapshot, BudgetChange::SaveItem { id: None, parent: Some(parent), kind: ItemKind::Item, code: Some("05.01".into()), name: "Nueva 5".into(), unit: "m2".into(), productivity: 1. })
        .await
        .unwrap();
    let insert_patched = started.elapsed();
    assert_eq!(snapshot.items.iter().find(|i| i.code == "05.51").unwrap().item, "Partida 6.50");
    let first = snapshot.items.iter().find(|i| i.code == "06").unwrap().id.clone();
    let second = snapshot.items.iter().find(|i| i.code == "07").unwrap().id.clone();
    let started = Instant::now();
    let snapshot = repo.apply_to(&snapshot, BudgetChange::SwapItems { first, second: second.clone(), temp: "21".into() }).await.unwrap();
    let swap_patched = started.elapsed();
    assert_eq!(snapshot.items.iter().find(|i| i.code == "06.01").unwrap().item, "Partida 8.1");
    let started = Instant::now();
    let snapshot = repo.apply_to(&snapshot, BudgetChange::DeleteItem(second)).await.unwrap();
    let delete_patched = started.elapsed();
    assert_eq!(snapshot.items.iter().find(|i| i.code == "06.01").unwrap().item, "Partida 7.1", "no gap");
    // A title at the very top: every row of the budget moves one code down, as patched.
    let started = Instant::now();
    let snapshot = repo
        .apply_to(&snapshot, BudgetChange::SaveItem { id: None, parent: None, kind: ItemKind::Title, code: Some("01".into()), name: "Primero".into(), unit: String::new(), productivity: 1. })
        .await
        .unwrap();
    let insert_top = started.elapsed();
    assert_eq!(snapshot.items.iter().find(|i| i.code == "07.01").unwrap().item, "Partida 7.1", "all moved down");
    println!("patched: insert {insert_patched:?} · swap {swap_patched:?} · delete {delete_patched:?} · title on top {insert_top:?}");
    assert!(swap.as_secs_f64() < 5., "swap took {swap:?}");
    assert!(delete.as_secs_f64() < 5., "delete took {delete:?}");
    // Generous bounds for debug builds; they catch a query that starts scanning.
    assert!(load.as_secs_f64() < 2., "load took {load:?}");
    assert!(insert.as_secs_f64() < 5., "insert took {insert:?}");
}

/// The everyday edits of an analysis program on 1 000 partidas with three ACU rows each
/// (labor with a crew, a material with waste, tools at 5 % of labor): a shared price moves
/// every partida, a yield moves one. `--nocapture` prints the timings.
/// 1 000 partidas that all use one subpartida (which uses another): load, and a price of the
/// innermost one moving every partida. `--nocapture` prints the times.
#[tokio::test]
async fn subpartida_cascades_over_a_thousand_items_stay_fast() {
    use metra_comun::RecordId;
    use metra_presupuesto::{BudgetChange, ImportMode, reportes::sheet};
    use std::time::Instant;

    let mut session = session().await;
    session.save_project(None, Project::new("Subpartidas").unwrap()).await.unwrap();
    let repo = session.budget("Subpartidas").await.unwrap();
    let mut csv = String::from("Item,Partida,Unidad,Metrado\n");
    for title in 1..=20 {
        csv.push_str(&format!("{title},Título {title},,\n"));
        for item in 1..=50 {
            csv.push_str(&format!("{title}.{item},Partida {title}.{item},m2,2\n"));
        }
    }
    let snapshot = repo.apply(BudgetChange::Import { rows: sheet::parse_csv(&csv).unwrap(), mode: ImportMode::Update }).await.unwrap();
    let first = snapshot.items.iter().find(|i| i.code == "01.01").unwrap().id.clone();
    let add_sub =
        |item: &RecordId, sub: Option<RecordId>, name: &str, quantity: f64| BudgetChange::AddSub { item: item.clone(), sub, source: None, name: name.into(), unit: "m3".into(), quantity, waste: 0. };
    let snapshot = repo.apply(add_sub(&first, None, "Concreto", 0.5)).await.unwrap();
    let concreto = snapshot.subitems[0].id.clone();
    let snapshot = repo.apply(add_sub(&concreto, None, "Mortero", 2.)).await.unwrap();
    let mortero = snapshot.subitems.iter().find(|i| i.item == "Mortero").unwrap().id.clone();
    let snapshot = repo
        .apply(BudgetChange::AddAcu {
            item: mortero.clone(),
            input: None,
            kind: RecordId::new("input_type", "material"),
            name: "Cemento".into(),
            unit: "bls".into(),
            price: 30.,
            quantity: 1.,
            crew: 0.,
            waste: 0.,
            index: None,
        })
        .await
        .unwrap();
    let cemento = snapshot.inputs[0].id.clone();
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
                let id = RecordId::new("project_sub", metra_comun::Uuid::new_v4().to_string());
                conn.sql("INSERT INTO project_sub(id, src, dst, project, quantity) VALUES (:id, :src, :dst, :project, 0.5)")
                    .bind("id", &id)
                    .bind("src", &item)
                    .bind("dst", &concreto)
                    .bind("project", &snapshot.project)
                    .run()
                    .await?;
            }
            Ok(())
        })
        .await
        .unwrap();
    }

    let started = Instant::now();
    let snapshot = repo.load().await.unwrap();
    let load = started.elapsed();
    assert_eq!(snapshot.subs.len(), 1001);
    // 0.5 × (2 × 30) = 30 per partida, × 2 measured.
    let total = |s: &metra_presupuesto::BudgetSnapshot| s.items.iter().map(|i| i.total_cost.get()).sum::<f64>();
    assert!((total(&snapshot) - 1000. * 60.).abs() < 1e-6, "{}", total(&snapshot));
    let price = BudgetChange::SaveInput { id: cemento, name: "Cemento".into(), unit: "bls".into(), price: 40. };
    let started = Instant::now();
    let patched = repo.apply_to(&snapshot, price).await.unwrap();
    let price_patched = started.elapsed();
    assert!((total(&patched) - 1000. * 80.).abs() < 1e-6, "{}", total(&patched));
    let last = patched.items.iter().find(|i| i.code == "20.50").unwrap().id.clone();
    let started = Instant::now();
    let row = patched.subs.iter().find(|row| row.item_id == last).unwrap().id.clone();
    let edited = repo.apply_to(&patched, BudgetChange::SaveSub { id: row, item: last.clone(), quantity: 1., waste: 0. }).await.unwrap();
    let sub_patched = started.elapsed();
    assert!((total(&edited) - 1001. * 80.).abs() < 1e-6, "{}", total(&edited));
    // Read only when asked: the names for what is typed, and one empty ACU's sources.
    let started = Instant::now();
    let found = repo.search_catalog(metra_presupuesto::CatalogKind::Items, "part").await.unwrap();
    let catalog_read = started.elapsed();
    assert!(!found.items().is_empty());
    let started = Instant::now();
    let sources = repo.copy_sources(&last).await.unwrap();
    let sources_read = started.elapsed();
    assert!(sources.is_empty(), "no other partida with that name");
    println!("subpartidas: load {load:?} · patched: price {price_patched:?} · row {sub_patched:?} · catalog {catalog_read:?} · sources {sources_read:?}");
}

#[tokio::test]
async fn acu_cascades_over_a_thousand_items_stay_fast() {
    use metra_comun::RecordId;
    use metra_presupuesto::{BudgetChange, ImportMode, ItemKind, Parts, Paste, reportes::sheet};
    use std::time::Instant;

    let mut session = session().await;
    session.save_project(None, Project::new("Grande").unwrap()).await.unwrap();
    let repo = session.budget("Grande").await.unwrap();
    const TITLES: usize = 20;
    const ITEMS: usize = 50;
    let (last_code, other_code) = (format!("{TITLES:02}.{ITEMS:02}"), format!("{TITLES:02}.{:02}", ITEMS - 1));
    let mut csv = String::from("Item,Partida,Unidad,Metrado\n");
    for title in 1..=TITLES {
        csv.push_str(&format!("{title},Título {title},,\n"));
        for item in 1..=ITEMS {
            csv.push_str(&format!("{title}.{item},Partida {title}.{item},m2,{item}.5\n"));
        }
    }
    let snapshot = repo.apply(BudgetChange::Import { rows: sheet::parse_csv(&csv).unwrap(), mode: ImportMode::Update }).await.unwrap();
    let first = snapshot.items.iter().find(|i| i.code == "01.01").unwrap().id.clone();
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

    // The other 999 partidas get the same three rows in one statement each.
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

    let started = Instant::now();
    let snapshot = repo.load().await.unwrap();
    let load = started.elapsed();
    assert_eq!(snapshot.acus.len(), 3 * TITLES * ITEMS);
    // 1 crew × 8 h / 1 × 20 = 160 labor; 2 × 1.05 × 30 = 63 cement; 5 % of 160 = 8 tools.
    let cost = |snapshot: &metra_presupuesto::BudgetSnapshot, code: &String| snapshot.items.iter().find(|i| i.code == *code).unwrap().unit_cost.get();
    assert!((cost(&snapshot, &last_code) - 231.).abs() < 1e-6, "{}", cost(&snapshot, &last_code));

    let price = |id: &RecordId, name: &str, unit: &str, price: f64| BudgetChange::SaveInput { id: id.clone(), name: name.into(), unit: unit.into(), price };
    let started = Instant::now();
    let snapshot = repo.apply(price(&material, "Cemento", "bls", 40.)).await.unwrap();
    let material_price = started.elapsed();
    // 2 × 1.05 × 40 = 84.
    assert!((cost(&snapshot, &last_code) - 252.).abs() < 1e-6, "{}", cost(&snapshot, &last_code));

    let started = Instant::now();
    let snapshot = repo.apply(price(&labor, "Peón", "hh", 25.)).await.unwrap();
    let labor_price = started.elapsed();
    // 200 labor, 84 cement, 10 tools.
    assert!((cost(&snapshot, &last_code) - 294.).abs() < 1e-6, "{}", cost(&snapshot, &last_code));

    let last = snapshot.items.iter().find(|i| i.code == last_code).unwrap().id.clone();
    let started = Instant::now();
    let snapshot = repo.apply(BudgetChange::SaveYield { item: last, productivity: 2., hours: 8. }).await.unwrap();
    let yield_change = started.elapsed();
    // 100 labor, 84 cement, 5 tools.
    assert!((cost(&snapshot, &last_code) - 189.).abs() < 1e-6, "{}", cost(&snapshot, &last_code));
    assert!((cost(&snapshot, &other_code) - 294.).abs() < 1e-6, "{}", cost(&snapshot, &other_code));
    let total: f64 = snapshot.items.iter().map(|i| i.total_cost.get()).sum();
    println!("relate {} {relate:?} · load {load:?} · material price {material_price:?} · labor price {labor_price:?} · yield {yield_change:?} · total {total:.2}", 3 * TITLES * ITEMS - 3);
    // Costs are computed on read: a shared price is one write plus the reload (~160 ms
    // measured), however many partidas use it. Generous bounds catch a write that cascades.
    assert!(material_price.as_secs_f64() < 1.5, "material price took {material_price:?}");
    assert!(labor_price.as_secs_f64() < 1.5, "labor price took {labor_price:?}");
    assert!(yield_change.as_secs_f64() < 1.5, "yield took {yield_change:?}");

    // The same edits as the view makes them: only what each one alters is read back and
    // patched onto the budget it holds, and every partida is costed again.
    let last = snapshot.items.iter().find(|i| i.code == last_code).unwrap().id.clone();
    let started = Instant::now();
    let snapshot = repo.apply_to(&snapshot, price(&material, "Cemento", "bls", 50.)).await.unwrap();
    let material_patched = started.elapsed();
    // Last: 100 labor, 2 × 1.05 × 50 = 105 cement, 5 tools. Others: 200, 105, 10.
    assert!((cost(&snapshot, &last_code) - 210.).abs() < 1e-6, "{}", cost(&snapshot, &last_code));
    assert!((cost(&snapshot, &other_code) - 315.).abs() < 1e-6, "{}", cost(&snapshot, &other_code));
    let started = Instant::now();
    let snapshot = repo.apply_to(&snapshot, price(&labor, "Peón", "hh", 30.)).await.unwrap();
    let labor_patched = started.elapsed();
    assert!((cost(&snapshot, &last_code) - 231.).abs() < 1e-6, "{}", cost(&snapshot, &last_code));
    assert!((cost(&snapshot, &other_code) - 357.).abs() < 1e-6, "{}", cost(&snapshot, &other_code));
    let started = Instant::now();
    let snapshot = repo.apply_to(&snapshot, BudgetChange::SaveYield { item: last.clone(), productivity: 4., hours: 8. }).await.unwrap();
    let yield_patched = started.elapsed();
    // 60 labor, 105 cement, 3 tools.
    assert!((cost(&snapshot, &last_code) - 168.).abs() < 1e-6, "{}", cost(&snapshot, &last_code));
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
    assert!((cost(&snapshot, &last_code) - 178.).abs() < 1e-6, "{}", cost(&snapshot, &last_code));
    let total: f64 = snapshot.items.iter().map(|i| i.total_cost.get()).sum();
    println!("patched: material price {material_patched:?} · labor price {labor_patched:?} · yield {yield_patched:?} · add row {add_patched:?} · total {total:.2}");

    // A title pasted whole right after itself (its partidas with metrados and ACU rows), then
    // deleted, as the view does both: the rows after it move down and back up.
    let title = snapshot.items.iter().find(|i| i.code == "01").unwrap().clone();
    let into = Paste::new_row(None, "02".into(), ItemKind::Title, title.item.clone(), String::new());
    let started = Instant::now();
    let snapshot = repo.apply_to(&snapshot, BudgetChange::PasteItem { source: title.id, into, parts: Parts::ALL }).await.unwrap();
    let paste = started.elapsed();
    assert_eq!(snapshot.items.len(), (TITLES + 1) * (ITEMS + 1));
    assert_eq!(snapshot.acus.len(), 3 * (TITLES + 1) * ITEMS + 1, "every ACU row came along");
    assert!((cost(&snapshot, &"02.01".into()) - cost(&snapshot, &"01.01".into())).abs() < 1e-9);
    let copy = snapshot.items.iter().find(|i| i.code == "02").unwrap().id.clone();
    let started = Instant::now();
    let snapshot = repo.apply_to(&snapshot, BudgetChange::DeleteItem(copy)).await.unwrap();
    let delete = started.elapsed();
    assert_eq!(snapshot.items.len(), TITLES * (ITEMS + 1));
    println!("title of {ITEMS} partidas: paste {paste:?} · delete {delete:?}");
}

/// Gastos generales and pie de presupuesto far past real sizes (300 GG lines in 30 titles, 40
/// pie lines, templates applied), on top of the thousand partidas: every change reads back
/// only its own rows, so it costs about the same with or without the budget around it.
#[tokio::test]
async fn overheads_and_footer_stay_fast() {
    use metra_presupuesto::{BudgetChange, FooterMethod, ImportMode, OverheadKind, OverheadSection, footer, reportes::sheet};
    use std::time::{Duration, Instant};

    let mut session = session().await;
    session.save_project(None, Project::new("Grande").unwrap()).await.unwrap();
    let repo = session.budget("Grande").await.unwrap();
    let mut csv = String::from("Item,Partida,Unidad,Metrado\n");
    for title in 1..=20 {
        csv.push_str(&format!("{title},Título {title},,\n"));
        for item in 1..=50 {
            csv.push_str(&format!("{title}.{item},Partida {title}.{item},m2,{item}.5\n"));
        }
    }
    repo.apply(BudgetChange::Import { rows: sheet::parse_csv(&csv).unwrap(), mode: ImportMode::Update }).await.unwrap();
    // 30 titles of 9 rows each in the variable section, with the gaps new lines leave; 30 rows
    // one after the other in the fixed one, as lines saved without gaps: 300 lines.
    {
        let conn = session.scoped_conn().await.unwrap();
        conn.tx(async |conn| {
            let project: metra_comun::RecordId = conn.sql("SELECT id FROM projects WHERE reference_name = 'Grande'").one().await?.unwrap();
            for i in 0..270i64 {
                let id = metra_comun::RecordId::new("project_overhead", metra_comun::Uuid::new_v4().to_string());
                let kind = if i % 9 == 0 { "title" } else { "row" };
                conn.sql(
                    "INSERT INTO project_overhead(id, project, section, position, kind, name, unit, quantity, share, price) \
                     VALUES (:id, :project, 'variable', :pos, :kind, :name, 'mes', 1, 100, :price)",
                )
                .bind("id", &id)
                .bind("project", &project)
                .bind("pos", i * 1024)
                .bind("kind", kind)
                .bind("name", format!("Línea {i}"))
                .bind("price", (1000 + i) as f64)
                .run()
                .await?;
            }
            for i in 0..30i64 {
                let id = metra_comun::RecordId::new("project_overhead", metra_comun::Uuid::new_v4().to_string());
                conn.sql(
                    "INSERT INTO project_overhead(id, project, section, position, kind, name, unit, quantity, share, price) \
                     VALUES (:id, :project, 'fixed', :pos, 'row', :name, 'glb', 1, 100, 500)",
                )
                .bind("id", &id)
                .bind("project", &project)
                .bind("pos", i)
                .bind("name", format!("Fijo {i}"))
                .run()
                .await?;
            }
            conn.sql("UPDATE projects SET term_days = 540 WHERE id = :project").bind("project", &project).run().await?;
            for i in 0..40i64 {
                let id = metra_comun::RecordId::new("project_footer", metra_comun::Uuid::new_v4().to_string());
                let method = if i == 0 { "overhead" } else { "formula" };
                let formula = if i == 0 { String::new() } else { format!("L{} * 1.01 + CD * 0.001", i - 1) };
                conn.sql(
                    "INSERT INTO project_footer(id, project, position, alias, name, method, value, formula, highlight) \
                     VALUES (:id, :project, :pos, :alias, :name, :method, 0, :formula, :highlight)",
                )
                .bind("id", &id)
                .bind("project", &project)
                .bind("pos", i * 1024)
                .bind("alias", format!("L{i}"))
                .bind("name", format!("Línea {i}"))
                .bind("method", method)
                .bind("formula", &formula)
                .bind("highlight", i == 39)
                .run()
                .await?;
            }
            Ok(())
        })
        .await
        .unwrap();
    }

    let started = Instant::now();
    let s = repo.load().await.unwrap();
    let load = started.elapsed();
    assert_eq!((s.overhead.rows.len(), s.footer.len()), (300, 40));

    let started = Instant::now();
    let mut sheet_total = 0.;
    for _ in 0..100 {
        sheet_total = s.overhead.sheet().total;
    }
    let sheet_time = started.elapsed() / 100;
    let direct = s.totals().1;
    let started = Instant::now();
    let mut pie_total = 0.;
    for _ in 0..100 {
        pie_total = footer(&s.footer, direct, sheet_total).total();
    }
    let pie_time = started.elapsed() / 100;
    assert!(pie_total > direct, "every line computed");

    let timed = |change: BudgetChange, base| {
        let repo = &repo;
        async move {
            let started = Instant::now();
            let s = repo.apply_to(&base, change).await.unwrap();
            (s, started.elapsed())
        }
    };
    let line = |id, at, kind, name: &str| BudgetChange::SaveOverhead {
        id,
        section: OverheadSection::Variable,
        at,
        kind,
        name: name.into(),
        unit: "mes".into(),
        quantity: 2.,
        months: None,
        share: 50.,
        price: 9000.,
    };
    // After the first of 270 lines (the view always inserts after the selected line): the new
    // one takes the middle of the gap, nothing else moves.
    let (s, insert) = timed(line(None, Some(1), OverheadKind::Row, "Residente"), s).await;
    // A used-up gap (lines saved one after the other): the 29 after it move by a whole gap.
    let fixed = BudgetChange::SaveOverhead {
        id: None,
        section: OverheadSection::Fixed,
        at: Some(1),
        kind: OverheadKind::Row,
        name: "Licitación".into(),
        unit: "glb".into(),
        quantity: 1.,
        months: None,
        share: 100.,
        price: 1.,
    };
    let (s, shift) = timed(fixed, s).await;
    assert_eq!(s.overhead.section(OverheadSection::Fixed).nth(1).unwrap().name, "Licitación");
    assert_eq!(s.overhead.section(OverheadSection::Variable).nth(1).unwrap().name, "Residente");
    let residente = s.overhead.rows.iter().find(|r| r.name == "Residente").unwrap().id.clone();
    let (s, edit) = timed(line(Some(residente.clone()), None, OverheadKind::Row, "Residente de obra"), s).await;
    let down = s.overhead.sheet().moved(&residente, false).unwrap();
    let (s, swap) = timed(BudgetChange::MoveOverheads(down), s).await;
    // The first title (8 rows and Residente: 10 lines) past the next one (9): 19 lines written.
    let first = s.overhead.rows.iter().find(|r| r.kind() == OverheadKind::Title).unwrap().id.clone();
    let places = s.overhead.sheet().moved(&first, false).unwrap();
    assert_eq!(places.len(), 19);
    let (s, move_title) = timed(BudgetChange::MoveOverheads(places), s).await;
    let title = s.overhead.rows.iter().find(|r| r.kind() == OverheadKind::Title).unwrap();
    assert_eq!(title.name, "Línea 9", "the second title is first now");
    let block = s.overhead.block(&title.id.clone());
    assert_eq!(block.len(), 9, "a title with its rows");
    assert_eq!(s.overhead.block(&first).len(), 10, "the moved one kept its rows");
    let (s, delete) = timed(BudgetChange::DeleteOverheads(block), s).await;
    let pie_line = BudgetChange::SaveFooter {
        id: None,
        at: Some(1),
        alias: "SUP".into(),
        name: "Supervisión".into(),
        method: FooterMethod::Manual,
        value: 1.,
        formula: String::new(),
        highlight: false,
        index: None,
    };
    let (s, footer_insert) = timed(pie_line, s).await;
    let (s, save_template) = timed(BudgetChange::SaveFooterTemplate { name: "Grande".into() }, s).await;
    let template = s.footer_templates[0].id.clone();
    let (s, apply_template) = timed(BudgetChange::ApplyFooterTemplate { template, replace: true }, s).await;
    assert_eq!(s.footer.len(), 41);

    // What the view does with an answer: a change to the partidas builds the lookups and title
    // totals over every partida again; one to the gastos generales or the pie shares them.
    use metra_presupuesto::{BudgetSnapshot, IndexedSnapshot};
    let started = Instant::now();
    let before = IndexedSnapshot::new(s.clone());
    let index = started.elapsed();
    let renamed = s.overhead.rows.iter().find(|r| !r.kind().is_heading()).unwrap().id.clone();
    let change = line(Some(renamed), None, OverheadKind::Row, "Ingeniero residente");
    let answer = repo.apply_to(&before, change).await.unwrap();
    let started = Instant::now();
    let after = IndexedSnapshot::after(&before, answer);
    let shared = started.elapsed();
    assert!(after.shares_sheet_with(&before), "a GG change copies no partida");
    assert_eq!(after.direct_cost(), before.direct_cost());
    // A change to the partidas alone: new lookups, the GG sheet kept.
    let partidas = BudgetSnapshot { sheet: std::sync::Arc::new((*s.sheet).clone()), ..s.clone() };
    let started = Instant::now();
    let renewed = IndexedSnapshot::after(&before, partidas);
    let partida_change = started.elapsed();
    assert_eq!(renewed.overhead_sheet().total, before.overhead_sheet().total);
    println!("view after a change: loaded {index:?} · to the partidas {partida_change:?} · to the GG {shared:?} ({} partidas)", s.items.len());
    println!(
        "load {load:?} · GG sheet {sheet_time:?} (300 lines) · pie {pie_time:?} (40 lines)\n\
         GG: insert after the first {insert:?} · into a used-up gap {shift:?} · edit {edit:?} · move a row {swap:?} · move a title {move_title:?} · delete a title {delete:?}\n\
         pie: insert {footer_insert:?} · save template {save_template:?} · apply template {apply_template:?}"
    );
    // Debug build: loose bounds that only a regression (a full read, a scan) would break.
    for (what, time) in [("insert", insert), ("shift", shift), ("edit", edit), ("swap", swap), ("move title", move_title), ("delete", delete), ("pie", footer_insert), ("apply", apply_template)] {
        assert!(time < Duration::from_millis(400), "{what}: {time:?}");
    }
    assert!(sheet_time < Duration::from_millis(5) && pie_time < Duration::from_millis(5), "{sheet_time:?} {pie_time:?}");
}
