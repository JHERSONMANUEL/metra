//! What projects share: catalog names (searched in the database), and ACUs copied between projects with each one's prices.

use super::*;

#[tokio::test]
async fn projects_share_names_but_keep_their_own_prices() {
    use metra_comun::RecordId;
    use metra_presupuesto::{BudgetChange, ItemKind};

    let mut session = session().await;
    let mut repos = Vec::new();
    for (project, price) in [("Casa", 20.), ("Colegio", 26.5)] {
        session.save_project(None, Project::new(project).unwrap()).await.unwrap();
        let repo = session.budget(project).await.unwrap();
        let snapshot =
            repo.apply(BudgetChange::SaveItem { id: None, parent: None, kind: ItemKind::Item, code: None, name: "Muro de ladrillo".into(), unit: "m2".into(), productivity: 8. }).await.unwrap();
        repo.apply(BudgetChange::AddAcu {
            item: snapshot.items[0].id.clone(),
            input: None,
            kind: RecordId::new("input_type", "labor"),
            name: if project == "Casa" { "Peón".into() } else { "PEÓN ".into() },
            unit: "hh".into(),
            price,
            quantity: 0.,
            crew: 1.,
            waste: 0.,
            index: None,
        })
        .await
        .unwrap();
        repos.push(repo);
    }
    // One catalog name, two prices.
    let names: Vec<String> = session.scoped_conn().await.unwrap().sql("SELECT name FROM input").all().await.unwrap();
    assert_eq!(names, vec!["Peón"]);
    let casa = repos[0].load().await.unwrap();
    let colegio = repos[1].load().await.unwrap();
    assert_eq!(casa.inputs[0].price.get(), 20.);
    assert_eq!(colegio.inputs[0].price.get(), 26.5);

    // A new price in one project leaves the other alone.
    let id = colegio.inputs[0].id.clone();
    let colegio = repos[1].apply(BudgetChange::SaveInput { id, name: "Peón".into(), unit: "hh".into(), price: 30. }).await.unwrap();
    assert_eq!(colegio.inputs[0].price.get(), 30.);
    assert_eq!(repos[0].load().await.unwrap().inputs[0].price.get(), 20.);

    // Renaming in one project does not rename it in the other.
    let id = colegio.inputs[0].id.clone();
    let colegio = repos[1].apply(BudgetChange::SaveInput { id, name: "Peón de obra".into(), unit: "hh".into(), price: 30. }).await.unwrap();
    assert_eq!(colegio.inputs[0].name, "Peón de obra");
    assert_eq!(repos[0].load().await.unwrap().inputs[0].name, "Peón");

    // Both names and the partida are offered to any project, without prices.
    use metra_presupuesto::CatalogKind;
    let found = repos[0].search_catalog(CatalogKind::Inputs, "peon").await.unwrap();
    let mut names: Vec<_> = found.inputs().iter().map(|i| i.name.as_str()).collect();
    names.sort();
    assert_eq!(names, vec!["Peón", "Peón de obra"]);
    let found = repos[0].search_catalog(CatalogKind::Items, "muro").await.unwrap();
    assert_eq!(found.items().len(), 1, "the same partida in two projects is one suggestion");
    assert_eq!(found.items()[0].unit, "m2");
}

#[tokio::test]
async fn an_acu_is_copied_from_another_project_with_this_projects_prices() {
    use metra_comun::RecordId;
    use metra_presupuesto::{BudgetChange, BudgetRepository, ItemKind};

    async fn partida(repo: &BudgetRepository, productivity: f64) -> RecordId {
        let snapshot = repo.apply(BudgetChange::SaveItem { id: None, parent: None, kind: ItemKind::Item, code: None, name: "Muro de ladrillo".into(), unit: "m2".into(), productivity }).await.unwrap();
        snapshot.items.last().unwrap().id.clone()
    }
    fn row(item: &RecordId, kind: &str, name: &str, unit: &str, price: f64, quantity: f64, crew: f64) -> BudgetChange {
        BudgetChange::AddAcu {
            item: item.clone(),
            input: None,
            kind: RecordId::new("input_type", kind),
            name: name.into(),
            unit: unit.into(),
            price,
            quantity,
            crew,
            waste: if kind == "material" { 5. } else { 0. },
            index: None,
        }
    }

    let mut session = session().await;
    for name in ["Casa", "Colegio"] {
        session.save_project(None, Project::new(name).unwrap()).await.unwrap();
    }
    let casa = session.budget("Casa").await.unwrap();
    let colegio = session.budget("Colegio").await.unwrap();
    let source = partida(&casa, 10.).await;
    casa.apply(row(&source, "labor", "Peón", "hh", 20., 0., 1.)).await.unwrap();
    casa.apply(row(&source, "material", "Cemento", "bls", 30., 0.5, 0.)).await.unwrap();

    // Colegio already pays its peón 25 in another partida.
    let other = partida(&colegio, 8.).await;
    colegio.apply(row(&other, "labor", "peón", "hh", 25., 0., 1.)).await.unwrap();
    let target = partida(&colegio, 8.).await;

    // The catalog holds the name only; the analyses to copy are asked for this partida alone:
    // the same partida in every project (this one too) with rows, largest first.
    let found = colegio.search_catalog(metra_presupuesto::CatalogKind::Items, "muro lad").await.unwrap();
    assert!(found.items().iter().any(|i| i.name == "Muro de ladrillo"));
    let offered: Vec<_> = colegio.copy_sources(&target).await.unwrap().into_iter().map(|found| (found.source, found.project, found.rows)).collect();
    assert_eq!(offered, vec![(source.clone(), "Casa".to_owned(), 2), (other.clone(), "Colegio".to_owned(), 1)]);
    assert!(colegio.copy_sources(&RecordId::new("input", "x")).await.is_err(), "only partidas");

    let snapshot = colegio.apply(BudgetChange::CopyAcu { item: target.clone(), source: source.clone() }).await.unwrap();
    assert_eq!(snapshot.acus.iter().filter(|a| a.item_id == target).count(), 2);
    let price = |name: &str| snapshot.inputs.iter().find(|i| i.name.eq_ignore_ascii_case(name)).unwrap().price.get();
    assert_eq!(price("peón"), 25., "this project's price is kept");
    assert_eq!(price("Cemento"), 30., "a new input starts from the source price");
    assert_eq!(snapshot.inputs.len(), 2, "no repeated names in the project");
    let item = snapshot.items.iter().find(|i| i.id == target).unwrap();
    assert_eq!(item.productivity.get(), 10.);
    // peón: 1 × 8 h / 10 × 25 = 20; cemento: 0.5 × 1.05 × 30 = 15.75.
    assert!((item.unit_cost.get() - 35.75).abs() < 1e-9, "{:?}", item.unit_cost);
    // The source project is untouched.
    let casa_inputs = casa.load().await.unwrap().into_sheet().inputs;
    assert!(casa_inputs.iter().any(|i| i.name == "Peón" && i.price.get() == 20.));

    // Copying again adds nothing twice.
    let snapshot = colegio.apply(BudgetChange::CopyAcu { item: target.clone(), source }).await.unwrap();
    assert_eq!(snapshot.acus.iter().filter(|a| a.item_id == target).count(), 2);
}

#[tokio::test]
async fn partidas_and_inputs_are_one_catalog_shared_by_every_project() {
    use metra_presupuesto::{BudgetChange, ItemKind};

    async fn count(session: &Session, table: &str) -> usize {
        session.scoped_conn().await.unwrap().sql(format!("SELECT count(*) FROM {table}")).one::<i64>().await.unwrap().unwrap_or(0) as usize
    }
    let item = |code: &str, name: &str| BudgetChange::SaveItem { id: None, parent: None, kind: ItemKind::Item, code: Some(code.into()), name: name.into(), unit: "m3".into(), productivity: 1. };

    let mut session = session().await;
    for name in ["Casa", "Colegio"] {
        session.save_project(None, Project::new(name).unwrap()).await.unwrap();
    }
    let casa = session.budget("Casa").await.unwrap();
    let colegio = session.budget("Colegio").await.unwrap();
    // Each project places and measures the partida its own way; the name is shared.
    casa.apply(item("01", "Concreto f'c 210")).await.unwrap();
    colegio.apply(item("01", "concreto F'C 210 ")).await.unwrap();
    colegio.apply(item("02", "Encofrado")).await.unwrap();
    assert_eq!(count(&session, "item").await, 2, "one catalog row per partida name and unit");
    // A bulk import links its rows to the same entries, and adds the names that are new.
    let csv = "5,Obras,,\n5.1,CONCRETO F'C 210,m3,5\n5.2,Solado,m2,1\n";
    let snapshot = colegio.apply(BudgetChange::Import { rows: metra_presupuesto::reportes::sheet::parse_csv(csv).unwrap(), mode: metra_presupuesto::ImportMode::Update }).await.unwrap();
    assert_eq!(snapshot.items.len(), 5);
    assert_eq!(count(&session, "item").await, 3, "the imported concreto is the catalog's, solado is new");
    let unlinked: Vec<metra_comun::RecordId> =
        session.scoped_conn().await.unwrap().sql("SELECT id FROM project_item WHERE kind = 'item' AND catalog IS NULL").all().await.unwrap();
    assert!(unlinked.is_empty(), "every partida points to the catalog");
    assert_eq!(count(&session, "unit").await, 2, "m3 and m2");

    // Renaming moves the link: the new name joins the catalog, the old one leaves unused. A
    // change of code alone keeps it.
    let encofrado = colegio.load().await.unwrap().into_sheet().items.into_iter().find(|i| i.item == "Encofrado").unwrap();
    let rename = |code: &str, name: &str| BudgetChange::SaveItem {
        id: Some(encofrado.id.clone()),
        parent: None,
        kind: ItemKind::Item,
        code: Some(code.into()),
        name: name.into(),
        unit: "m3".into(),
        productivity: 1.,
    };
    colegio.apply(rename("02", "Encofrado de muros")).await.unwrap();
    colegio.apply(rename("01", "Encofrado de muros")).await.unwrap();
    // The first import put title 5 after the last one: 03.
    let csv = "3,Obras,,\n3.1,CONCRETO F'C 210,m3,5\n3.2,Solado fino,m2,1\n";
    colegio.apply(BudgetChange::Import { rows: metra_presupuesto::reportes::sheet::parse_csv(csv).unwrap(), mode: metra_presupuesto::ImportMode::Update }).await.unwrap();
    let mut names: Vec<String> = session.scoped_conn().await.unwrap().sql("SELECT name FROM item").all().await.unwrap();
    names.sort();
    // The old names stay in the catalog (it is only cleaned from Catálogos).
    for renamed in ["Concreto f'c 210", "Encofrado de muros", "Solado fino"] {
        assert!(names.iter().any(|name| name == renamed), "renamed partidas carry their link: {names:?}");
    }
    let unlinked: Vec<metra_comun::RecordId> = session
        .scoped_conn()
        .await
        .unwrap()
        .sql("SELECT pi.id FROM project_item pi LEFT JOIN item i ON i.id = pi.catalog WHERE pi.kind = 'item' AND (pi.catalog IS NULL OR i.key IS NULL OR i.key <> pi.key)")
        .all()
        .await
        .unwrap();
    assert!(unlinked.is_empty(), "every partida points to the entry of its name: {unlinked:?}");

    // A partida nobody uses any more stays in the catalog: only Catálogos deletes it.
    let before = count(&session, "item").await;
    let encofrado = colegio.load().await.unwrap().into_sheet().items.into_iter().find(|i| i.item == "Encofrado de muros").unwrap();
    colegio.apply(BudgetChange::DeleteItem(encofrado.id)).await.unwrap();
    let casa_row = casa.load().await.unwrap().into_sheet().items.remove(0);
    casa.apply(BudgetChange::DeleteItem(casa_row.id)).await.unwrap();
    assert_eq!(count(&session, "item").await, before, "the catalog keeps its partidas");

    // The unique indexes hold: a second unit with the same name is refused.
    {
        let conn = session.scoped_conn().await.unwrap();
        let u1 = metra_comun::RecordId::new("unit", metra_comun::Uuid::new_v4().to_string());
        let u2 = metra_comun::RecordId::new("unit", metra_comun::Uuid::new_v4().to_string());
        conn.sql("INSERT INTO unit(id, name) VALUES (:id, 'bls')").bind("id", &u1).run().await.unwrap();
        assert!(conn.sql("INSERT INTO unit(id, name) VALUES (:id, 'bls')").bind("id", &u2).run().await.is_err());
    }
}

/// Names are searched in the database while typing: by beginning and by words (case and
/// accents aside), bounded, ranked in Rust.
#[tokio::test]
async fn catalog_search_finds_by_beginning_and_words() {
    catalog_search(1_000).await;
}

/// The same with 50 000 names: a keystroke still reads a few hundred. Slow to build (~20 s),
/// so it runs when asked: `cargo test -p metra catalog_search_over -- --ignored --nocapture`.
#[tokio::test]
#[ignore]
async fn catalog_search_over_fifty_thousand_names_stays_fast() {
    catalog_search(50_000).await;
}

/// Ten thousand names, the catalog of a large budget: `cargo test -p metra catalog_search_over_ten -- --ignored --nocapture`.
#[tokio::test]
#[ignore]
async fn catalog_search_over_ten_thousand_names_stays_fast() {
    catalog_search(10_000).await;
}

async fn catalog_search(names: usize) {
    use metra_presupuesto::{BudgetChange, CatalogKind, search};
    use std::time::Instant;
    let mut session = session().await;
    session.save_project(None, Project::new("Grande").unwrap()).await.unwrap();
    let repo = session.budget("Grande").await.unwrap();
    let words = ["concreto", "muro", "losa", "zapata", "columna", "viga", "encofrado", "acero", "tarrajeo", "piso", "ladrillo", "excavación", "relleno", "pintura", "cimiento"];
    let extra = ["f'c 210", "f'c 175", "de soga", "de cabeza", "e=0.20", "kg/cm2", "con mezcladora", "a mano", "en muros", "en techos", "interior", "exterior", "h=3m", "tipo I", "armado"];
    let started = Instant::now();
    {
        let conn = session.scoped_conn().await.unwrap();
        conn.tx(async |conn| {
            conn.sql("INSERT INTO unit(id, name) VALUES ('unit:m2', 'm2') ON CONFLICT(id) DO UPDATE SET name = excluded.name").run().await?;
            for i in 0..names {
                let name = format!("{} {} {i}", words[i % 15], extra[(i / 15) % 15]);
                let key = metra_comun::texto::key(&name);
                let folded = metra_comun::texto::fold(&name);
                let id = metra_comun::RecordId::new("item", metra_comun::Uuid::new_v4().to_string());
                conn.sql("INSERT INTO item(id, name, unit, key, folded) VALUES (:id, :name, 'unit:m2', :key, :folded)")
                    .bind("id", &id)
                    .bind("name", &name)
                    .bind("key", &key)
                    .bind("folded", &folded)
                    .run()
                    .await?;
            }
            Ok(())
        })
        .await
        .unwrap();
    }
    let created = started.elapsed();
    // A partida saved meanwhile is found at once: the search reads the database, not a copy.
    repo.apply(BudgetChange::SaveItem { id: None, parent: None, kind: metra_presupuesto::ItemKind::Item, code: None, name: "Concreto".into(), unit: "m3".into(), productivity: 1. }).await.unwrap();
    let rank = |found: &metra_presupuesto::Catalog, typed: &str| -> Vec<String> { found.search_items(&search::Query::new(typed).unwrap(), 3).into_iter().map(|i| i.name.clone()).collect() };
    let mut times = Vec::new();
    for typed in ["c", "conc", "concreto", "concreto 210", "muro soga 25", "excavacion armado 221", "creto", "rajeo 175", "'", "\" OR 1=1 --"] {
        let started = Instant::now();
        let found = repo.search_catalog(CatalogKind::Items, typed).await.unwrap();
        times.push((typed, started.elapsed(), found.items().len()));
        assert!(found.items().len() <= 200, "bounded: {typed}");
        match typed {
            // The exact name first, then the shortest that start with it.
            "conc" | "concreto" => assert_eq!(rank(&found, typed)[0], "Concreto", "{typed}"),
            "concreto 210" => assert!(rank(&found, typed).iter().all(|n| n.starts_with("concreto") && n.contains("210")), "{:?}", rank(&found, typed)),
            "muro soga 25" => assert_eq!(rank(&found, typed)[0], "muro de soga 256", "every word, in any order"),
            // Accents aside; "221" inside "9221" comes after the exact name.
            "excavacion armado 221" => assert_eq!(rank(&found, typed)[0], "excavación armado 221", "accents aside"),
            // Text inside a word, when nothing starts with it.
            "creto" => assert_eq!(rank(&found, typed)[0], "Concreto", "inside a word"),
            "rajeo 175" => assert!(!found.items().is_empty() && rank(&found, typed).iter().all(|n| n.starts_with("tarrajeo") && n.contains("175")), "{:?}", rank(&found, typed)),
            "\" OR 1=1 --" => assert!(found.items().is_empty(), "text, never code"),
            _ => assert!(!found.items().is_empty(), "{typed}"),
        }
    }
    let found = repo.search_catalog(CatalogKind::Inputs, "conc").await.unwrap();
    assert!(found.inputs().is_empty(), "inputs are another catalog");
    println!("catalog {names} names: created {created:?} · search {times:?}");
}

/// Whole-tree deletes, a replacing import and a removed project leave the catalog partidas as
/// they were: the catalog is only cleaned from Catálogos.
#[tokio::test]
async fn bulk_deletes_keep_the_catalog_partidas() {
    use metra_presupuesto::{BudgetChange, ImportMode, reportes::sheet};

    async fn names(session: &Session) -> Vec<String> {
        let mut names: Vec<String> = session.scoped_conn().await.unwrap().sql("SELECT name FROM item").all().await.unwrap();
        names.sort();
        names
    }
    let import = |csv: &str, mode: ImportMode| BudgetChange::Import { rows: sheet::parse_csv(csv).unwrap(), mode };

    let mut session = session().await;
    for name in ["A", "B"] {
        session.save_project(None, Project::new(name).unwrap()).await.unwrap();
    }
    let a = session.budget("A").await.unwrap();
    let b = session.budget("B").await.unwrap();
    a.apply(import("1,Obra A,,\n1.1,Muro,m3,1\n1.2,Piso,m2,1\n", ImportMode::Update)).await.unwrap();
    b.apply(import("1,Obra B,,\n1.1,Muro,m3,2\n", ImportMode::Update)).await.unwrap();
    assert_eq!(names(&session).await, ["Muro", "Piso"]);

    // The title takes its two partidas out of A; the catalog keeps both names.
    let title = a.load().await.unwrap().into_sheet().items.into_iter().find(|i| i.code == "01").unwrap();
    a.apply(BudgetChange::DeleteItem(title.id)).await.unwrap();
    assert_eq!(names(&session).await, ["Muro", "Piso"]);

    // B replaces its budget with another partida: the new name joins, the old ones stay.
    b.apply(import("1,Obra B,,\n1.1,Losa,m2,1\n", ImportMode::Replace)).await.unwrap();
    assert_eq!(names(&session).await, ["Losa", "Muro", "Piso"]);

    // Removing the project takes only what is its own.
    session.remove_project("B").await.unwrap();
    assert_eq!(names(&session).await, ["Losa", "Muro", "Piso"]);
}

/// Importing over a budget writes what changed: renamed rows point to the entry of their new
/// name, the old one stays in the catalog, and a title or a quantity relinks nothing.
#[tokio::test]
async fn importing_renames_relinks_the_catalog_and_keeps_the_old_names() {
    use metra_presupuesto::{BudgetChange, ImportMode, reportes::sheet};

    async fn names(session: &Session) -> Vec<String> {
        let mut names: Vec<String> = session.scoped_conn().await.unwrap().sql("SELECT name FROM item").all().await.unwrap();
        names.sort();
        names
    }
    let import = |csv: &str| BudgetChange::Import { rows: sheet::parse_csv(csv).unwrap(), mode: ImportMode::Update };

    let mut session = session().await;
    for name in ["A", "B"] {
        session.save_project(None, Project::new(name).unwrap()).await.unwrap();
    }
    let a = session.budget("A").await.unwrap();
    let b = session.budget("B").await.unwrap();
    a.apply(import("1,Obra,,\n1.1,Muro,m3,1\n1.2,Piso,m2,1\n1.3,Viga,m3,1\n")).await.unwrap();
    b.apply(import("1,Otra,,\n1.1,Muro,m3,2\n")).await.unwrap();

    // Title renamed, Muro renamed (B keeps it), Piso gets another unit, Viga only a quantity.
    let snapshot = a.apply(import("1,Obra nueva,,\n1.1,Tabique,m3,1\n1.2,Piso,m3,1\n1.3,Viga,m3,7\n")).await.unwrap();
    assert_eq!(snapshot.items[0].item, "Obra nueva");
    assert_eq!(snapshot.items[3].total_quantity.get(), 7.);
    assert_eq!(names(&session).await, ["Muro", "Piso", "Piso", "Tabique", "Viga"], "the old Piso (m2) stays");
    let (unlinked, mut piso_units) = {
        let conn = session.scoped_conn().await.unwrap();
        let unlinked: Vec<metra_comun::RecordId> = conn
            .sql(
                "SELECT pi.id FROM project_item pi \
                 LEFT JOIN item i ON i.id = pi.catalog \
                 LEFT JOIN unit u ON u.id = i.unit \
                 WHERE pi.kind = 'item' AND (pi.catalog IS NULL OR i.key IS NULL OR i.key <> pi.key OR u.name IS NOT pi.unit)",
            )
            .all()
            .await
            .unwrap();
        let piso_units: Vec<String> = conn
            .sql("SELECT u.name FROM item i JOIN unit u ON u.id = i.unit WHERE i.name = 'Piso'")
            .all()
            .await
            .unwrap();
        (unlinked, piso_units)
    };
    assert!(unlinked.is_empty(), "every partida points to the entry of its name and unit: {unlinked:?}");
    piso_units.sort();
    assert_eq!(piso_units, ["m2", "m3"], "the m2 entry stays");

    // The same sheet again changes nothing and still answers the same budget.
    let again = a.apply(import("1,Obra nueva,,\n1.1,Tabique,m3,1\n1.2,Piso,m3,1\n1.3,Viga,m3,7\n")).await.unwrap();
    assert_eq!(again.items.len(), 4);

    // Renaming in place keeps the old name in the catalog too.
    let tabique = again.items.iter().find(|i| i.item == "Tabique").unwrap();
    a.apply(BudgetChange::SaveItem { id: Some(tabique.id.clone()), parent: None, kind: metra_presupuesto::ItemKind::Item, code: None, name: "Muro".into(), unit: "m3".into(), productivity: 1. })
        .await
        .unwrap();
    assert_eq!(names(&session).await, ["Muro", "Piso", "Piso", "Tabique", "Viga"]);
}

/// A title's ACU rows leave with it, and a removed project's, without touching other rows.
#[tokio::test]
async fn deleting_takes_only_its_own_acu_rows() {
    use metra_comun::RecordId;
    use metra_presupuesto::{BudgetChange, ImportMode, reportes::sheet};

    let import = |csv: &str| BudgetChange::Import { rows: sheet::parse_csv(csv).unwrap(), mode: ImportMode::Update };
    let row = |item: RecordId| BudgetChange::AddAcu {
        item,
        input: None,
        kind: RecordId::new("input_type", "material"),
        name: "Cemento".into(),
        unit: "bls".into(),
        price: 30.,
        quantity: 2.,
        crew: 0.,
        waste: 0.,
        index: None,
    };
    async fn rows(session: &Session) -> usize {
        session.scoped_conn().await.unwrap().sql("SELECT count(*) FROM project_acu").one::<i64>().await.unwrap().unwrap_or(0) as usize
    }
    let mut session = session().await;
    for name in ["A", "B"] {
        session.save_project(None, Project::new(name).unwrap()).await.unwrap();
    }
    let a = session.budget("A").await.unwrap();
    let b = session.budget("B").await.unwrap();
    let csv = "1,Uno,,\n1.1,Muro,m3,1\n1.2,Piso,m2,1\n2,Dos,,\n2.1,Viga,m3,1\n";
    let snapshot = a.apply(import(csv)).await.unwrap();
    let id = |code: &str| snapshot.items.iter().find(|i| i.code == code).unwrap().id.clone();
    a.apply_all(vec![row(id("01.01")), row(id("01.02")), row(id("02.01"))]).await.unwrap();
    let other = b.apply(import(csv)).await.unwrap();
    b.apply(row(other.items[1].id.clone())).await.unwrap();
    assert_eq!(rows(&session).await, 4);

    let left = a.apply_to(&a.load().await.unwrap(), BudgetChange::DeleteItem(id("01"))).await.unwrap();
    assert_eq!(left.acus.len(), 1);
    assert_eq!(rows(&session).await, 2, "title 01's two rows left; 02's and B's stayed");

    session.remove_project("A").await.unwrap();
    assert_eq!(rows(&session).await, 1, "only B's row is left");
    assert_eq!(b.load().await.unwrap().acus.len(), 1);
}

/// The catalogs screen reads each list of the database: names by their beginning, a page at a
/// time; the short lists whole.
#[tokio::test]
async fn the_catalogs_are_listed_and_searched() {
    use metra_presupuesto::{BudgetChange, ImportMode, reportes::sheet};
    use metra_conexion::proyecto::Project;
    use metra_presupuesto::catalogs::{CatalogList, Usage};

    let mut session = super::session().await;
    session.save_project(None, Project::new("Catálogos").unwrap()).await.unwrap();
    let repository = session.budget("Catálogos").await.unwrap();
    let rows = sheet::parse_csv(
        "1,Obra,,
1.1,Muro de ladrillo,m2,
1.2,Concreto en zapatas,m3,
",
    )
    .unwrap();
    repository.apply(BudgetChange::Import { rows, mode: ImportMode::Update }).await.unwrap();

    let page = session.catalog(CatalogList::Items, "", Usage::Used, 0).await.unwrap();
    assert!(!page.more);
    assert_eq!(page.total, 2);
    assert_eq!(page.rows.iter().map(|row| (row.name.as_str(), row.a.as_str())).collect::<Vec<_>>(), [("Concreto en zapatas", "m3"), ("Muro de ladrillo", "m2")]);
    let found = session.catalog(CatalogList::Items, "MUR", Usage::Used, 0).await.unwrap().rows;
    assert_eq!(found.iter().map(|row| row.name.as_str()).collect::<Vec<_>>(), ["Muro de ladrillo"]);

    let units = session.catalog(CatalogList::Units, "m3", Usage::Used, 0).await.unwrap().rows;
    assert_eq!(units.iter().map(|row| row.name.as_str()).collect::<Vec<_>>(), ["m3"]);
    let bars = session.catalog(CatalogList::Bars, "", Usage::All, 0).await.unwrap().rows;
    assert_eq!(bars.len(), 9, "the bars a new database starts with");
    assert_eq!(bars[0].name, "6 mm");
    assert!(session.catalog(CatalogList::Inputs, "", Usage::Used, 0).await.unwrap().rows.is_empty());
    assert!(session.catalog(CatalogList::Indices, "", Usage::Used, 0).await.unwrap().rows.is_empty());
}

/// The catalogs screen changes what every project shares: each row says how much uses it, a
/// name the catalog has is never repeated, an edit reaches every project and a delete says how
/// far it went.
#[tokio::test]
async fn the_catalogs_are_edited_for_every_project() {
    use metra_comun::RecordId;
    use metra_comun::{DbError, rule::Rule};
    use metra_presupuesto::{BudgetChange, ItemKind};
    use metra_presupuesto::catalogs::{CatalogChange, CatalogList, Usage};

    let mut session = session().await;
    let mut partidas = Vec::new();
    for project in ["Casa", "Colegio"] {
        session.save_project(None, Project::new(project).unwrap()).await.unwrap();
        let repo = session.budget(project).await.unwrap();
        let s = repo.apply(BudgetChange::SaveItem { id: None, parent: None, kind: ItemKind::Item, code: None, name: "Muro".into(), unit: "m2".into(), productivity: 8. }).await.unwrap();
        let item = s.items[0].id.clone();
        repo.apply(BudgetChange::AddAcu {
            item: item.clone(),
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
        partidas.push((repo, item));
    }
    let list = |list, usage| {
        let session = &session;
        async move { session.catalog(list, "", usage, 0).await.unwrap().rows }
    };

    // How much uses each row.
    let inputs = list(CatalogList::Inputs, Usage::All).await;
    assert_eq!((inputs[0].name.as_str(), inputs[0].projects, inputs[0].uses), ("Cemento", 2, 2), "two projects, one partida each");
    let items = list(CatalogList::Items, Usage::All).await;
    assert_eq!((items[0].projects, items[0].uses), (2, 2));
    let units = list(CatalogList::Units, Usage::All).await;
    let used = |name: &str| units.iter().find(|unit| unit.name == name).unwrap().uses;
    assert_eq!((used("bls"), used("m2")), (1, 1), "a catalog input and a catalog partida");

    // A new unit nobody uses is the only unused one, and leaves; a used one stays.
    session.change_catalog(CatalogChange::SaveUnit { id: None, name: "pie2".into() }).await.unwrap();
    let used = list(CatalogList::Units, Usage::Used).await;
    assert!(used.iter().all(|unit| unit.name != "pie2"), "the default view shows what is used");
    let unused = list(CatalogList::Units, Usage::Unused).await;
    assert_eq!(unused.iter().map(|unit| unit.name.as_str()).collect::<Vec<_>>(), ["pie2"]);
    let ids = list(CatalogList::Units, Usage::All).await.into_iter().map(|unit| unit.id).collect();
    assert_eq!(session.change_catalog(CatalogChange::Delete { list: CatalogList::Units, ids }).await.unwrap(), 1, "only pie2 had nothing");

    // A name the catalog has is refused, in any case.
    session.change_catalog(CatalogChange::SaveItem { id: None, name: "Tarrajeo".into(), unit: "m2".into() }).await.unwrap();
    let taken = session.change_catalog(CatalogChange::SaveItem { id: Some(items[0].id.clone()), name: "TARRAJEO".into(), unit: "m2".into() }).await;
    assert!(matches!(taken, Err(metra_conexion::conexion::ConnectionError::Db(DbError::Rule(Rule::CatalogTaken)))), "{taken:?}");

    // A rename reaches the partidas of every project.
    session.change_catalog(CatalogChange::SaveItem { id: Some(items[0].id.clone()), name: "Muro de soga".into(), unit: "m2".into() }).await.unwrap();
    for (repo, _) in &partidas {
        assert_eq!(repo.load().await.unwrap().items[0].item, "Muro de soga");
    }
    // A used partida stays in the catalog; the unused one leaves.
    let ids = list(CatalogList::Items, Usage::All).await.into_iter().map(|item| item.id).collect();
    assert_eq!(session.change_catalog(CatalogChange::Delete { list: CatalogList::Items, ids }).await.unwrap(), 1);

    // An input renamed for every project, then deleted with its rows in both.
    session
        .change_catalog(CatalogChange::SaveInput { id: Some(inputs[0].id.clone()), name: "Cemento Sol".into(), unit: "bls".into(), kind: RecordId::new("input_type", "material"), index: None })
        .await
        .unwrap();
    assert_eq!(partidas[1].0.load().await.unwrap().inputs[0].name, "Cemento Sol");
    session.change_catalog(CatalogChange::Delete { list: CatalogList::Inputs, ids: vec![inputs[0].id.clone()] }).await.unwrap();
    for (repo, _) in &partidas {
        let s = repo.load().await.unwrap();
        assert!(s.inputs.is_empty() && s.acus.is_empty(), "the input left every project with its rows");
    }

    // A unified index: made by its code, renamed, and gone from the inputs that named it.
    session.change_catalog(CatalogChange::SaveIndex { id: None, code: "7".into(), name: "Arena".into() }).await.unwrap();
    let index = list(CatalogList::Indices, Usage::All).await.remove(0);
    assert_eq!((index.a.as_str(), index.name.as_str()), ("07", "Arena"));
    session.change_catalog(CatalogChange::Delete { list: CatalogList::Indices, ids: vec![index.id] }).await.unwrap();
    assert!(list(CatalogList::Indices, Usage::All).await.is_empty());
}

/// An input lives in a project while an ACU row uses it: deleting the row, the partida or pasting
/// another analysis over it takes the input out of the project; its name stays in the catalog. Its type
/// changes for every row, the unused ones leave on request, and a measured row may carry a
/// formula in place of its dimensions. Each step also reads back as a fresh load does.
#[tokio::test]
async fn inputs_leave_with_their_last_row_and_rows_carry_formulas() {
    use metra_comun::RecordId;
    use metra_presupuesto::{Amount, BudgetChange, ItemKind, Measurement, Parts, Paste};

    let mut session = session().await;
    session.save_project(None, Project::new("Casa").unwrap()).await.unwrap();
    let repo = session.budget("Casa").await.unwrap();
    let partida = |name: &str| BudgetChange::SaveItem { id: None, parent: None, kind: ItemKind::Item, code: None, name: name.into(), unit: "m3".into(), productivity: 10. };
    let row = |item: &RecordId, kind: &str, name: &str| BudgetChange::AddAcu {
        item: item.clone(),
        input: None,
        kind: RecordId::new("input_type", kind),
        name: name.into(),
        unit: "und".into(),
        price: 10.,
        quantity: 1.,
        crew: 0.,
        waste: 0.,
        index: None,
    };
    repo.apply(partida("Zapata")).await.unwrap();
    let s = repo.apply(partida("Viga")).await.unwrap();
    let id = |name: &str| s.items.iter().find(|item| item.item == name).unwrap().id.clone();
    let (zapata, viga) = (id("Zapata"), id("Viga"));
    repo.apply(row(&zapata, "material", "Cemento")).await.unwrap();
    repo.apply(row(&zapata, "material", "Arena")).await.unwrap();
    let s = repo.apply(row(&viga, "material", "Acero")).await.unwrap();
    let names = |s: &metra_presupuesto::BudgetSnapshot| s.inputs.iter().map(|input| input.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(&s), ["Acero", "Arena", "Cemento"]);

    // Its type, for every row that uses it.
    let arena = s.inputs.iter().find(|input| input.name == "Arena").unwrap().id.clone();
    let s = repo.apply_to(&s, BudgetChange::SetInputType { id: arena.clone(), kind: RecordId::new("input_type", "equipment") }).await.unwrap();
    assert_eq!(s.inputs.iter().find(|input| input.id == arena).unwrap().type_name, "Equipos");

    // The last row of an input takes it out of the project; the catalog keeps its name.
    let arena_row = s.acus.iter().find(|row| row.input_id == arena).unwrap().id.clone();
    let s = repo.apply_to(&s, BudgetChange::DeleteAcu(arena_row)).await.unwrap();
    assert_eq!(names(&s), ["Acero", "Cemento"]);
    assert_eq!(names(&repo.load().await.unwrap()), ["Acero", "Cemento"], "as a fresh load reads it");
    let names_in_catalog: Vec<String> = session.scoped_conn().await.unwrap().sql("SELECT name FROM input ORDER BY name").all().await.unwrap();
    assert_eq!(names_in_catalog, ["Acero", "Arena", "Arena", "Cemento"], "the material Arena stays beside the equipment one");

    // An analysis pasted over another: the inputs only the old one used leave.
    let s = repo.apply_to(&s, BudgetChange::PasteItem { source: viga.clone(), into: Paste::Over(zapata.clone()), parts: Parts { acu: true, takeoff: false, specs: false } }).await.unwrap();
    assert_eq!((names(&s), s.acus.len()), (vec!["Acero".to_string()], 2));

    // One made by hand and never used stays until asked out; a partida takes its inputs with it.
    let s = repo.apply_to(&s, BudgetChange::CreateInput { name: "Clavos".into(), unit: "kg".into(), kind: RecordId::new("input_type", "material"), price: 5., index: None }).await.unwrap();
    assert_eq!(names(&s), ["Acero", "Clavos"]);
    let s = repo.apply_to(&s, BudgetChange::DeleteUnusedInputs).await.unwrap();
    assert_eq!(names(&s), ["Acero"]);
    let s = repo.apply_to(&s, BudgetChange::DeleteItem(zapata)).await.unwrap();
    assert_eq!(names(&s), ["Acero"], "the other partida still uses it");
    let formula =
        Measurement { description: "Cuneta".into(), times: Amount::new(2.), count: Amount::one(), length: None, width: None, height: None, formula: Some("area=0.32; largo=4.65; area*largo".into()) };
    let s = repo.apply_to(&s, BudgetChange::Measurements { item: viga.clone(), rows: vec![formula.clone()], expected: Vec::new() }).await.unwrap();
    assert_eq!((s.items[0].total_quantity.get(), &s.items[0].quantities), (2.98, &vec![formula.clone()]), "2 × 1.488, and the formula is kept");
    assert_eq!(repo.load().await.unwrap().items[0].quantities, vec![formula]);
    let s = repo.apply_to(&s, BudgetChange::DeleteItem(viga)).await.unwrap();
    assert!(s.inputs.is_empty() && s.acus.is_empty());
    let names_in_catalog: Vec<String> = session.scoped_conn().await.unwrap().sql("SELECT name FROM input ORDER BY name").all().await.unwrap();
    assert_eq!(names_in_catalog, ["Acero", "Arena", "Arena", "Cemento", "Clavos"], "the catalog keeps every name");
}

/// «Limpiar BD» takes every unused row of every catalog, whole lists, and leaves what a project uses.
#[tokio::test]
async fn cleaning_the_catalogs_leaves_only_what_is_used() {
    use metra_comun::RecordId;
    use metra_presupuesto::{BudgetChange, ItemKind};
    use metra_presupuesto::catalogs::{CatalogChange, CatalogList, Usage};

    let mut session = session().await;
    session.save_project(None, Project::new("Casa").unwrap()).await.unwrap();
    let repo = session.budget("Casa").await.unwrap();
    let snapshot = repo.apply(BudgetChange::SaveItem { id: None, parent: None, kind: ItemKind::Item, code: None, name: "Muro".into(), unit: "m2".into(), productivity: 8. }).await.unwrap();
    repo.apply(BudgetChange::AddAcu {
        item: snapshot.items[0].id.clone(),
        input: None,
        kind: RecordId::new("input_type", "material"),
        name: "Cemento".into(),
        unit: "bls".into(),
        price: 10.,
        quantity: 1.,
        crew: 1.,
        waste: 0.,
        index: None,
    })
    .await
    .unwrap();
    // One unused row of each list.
    session.change_catalog(CatalogChange::SaveItem { id: None, name: "Piso".into(), unit: "m2".into() }).await.unwrap();
    session.change_catalog(CatalogChange::SaveUnit { id: None, name: "pie2".into() }).await.unwrap();
    session.change_catalog(CatalogChange::SaveIndex { id: None, code: "7".into(), name: "Arena".into() }).await.unwrap();
    session.change_catalog(CatalogChange::SaveBar { id: None, name: "Ø8".into(), diameter: 0.008, weight: 0.395, hook: 0., splice: 0. }).await.unwrap();

    // Three unused rows; bars stay (the schema seeds them again on the next start), and so would
    // an index with values.
    let report = session.clean_catalogs().await.unwrap();
    assert_eq!(report.total(), 3);
    assert_eq!((report.inputs, report.items, report.indices, report.units), (0, 1, 1, 1));
    let names = |list| {
        let session = &session;
        async move { session.catalog(list, "", Usage::All, 0).await.unwrap().rows.into_iter().map(|row| row.name).collect::<Vec<_>>() }
    };
    assert_eq!(names(CatalogList::Inputs).await, ["Cemento"]);
    assert_eq!(names(CatalogList::Items).await, ["Muro"]);
    assert_eq!(names(CatalogList::Indices).await, Vec::<String>::new());
    assert!(names(CatalogList::Bars).await.contains(&"Ø8".to_string()));
    assert!(!names(CatalogList::Units).await.contains(&"pie2".to_string()));
}
