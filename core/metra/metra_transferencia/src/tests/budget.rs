//! One project's budget: the sheet, ACU rows, inputs, imports, and the AI context and memory.

use super::*;
use metra_presupuesto::Amount;

#[tokio::test]
async fn budget_tree_codes_follow_titles_and_renumber_safely() {
    use metra_comun::RecordId;
    use metra_presupuesto::{BudgetChange, BudgetItem, BudgetRepository, ItemKind, Measurement};

    async fn add(repo: &BudgetRepository, parent: Option<&RecordId>, kind: ItemKind, name: &str) -> Result<(), String> {
        repo.apply(BudgetChange::SaveItem { id: None, parent: parent.cloned(), kind, code: None, name: name.into(), unit: "m2".into(), productivity: 1. }).await.map(|_| ()).map_err(|e| e.to_string())
    }
    async fn recode(repo: &BudgetRepository, item: &BudgetItem, code: &str) -> Result<(), String> {
        repo.apply(BudgetChange::SaveItem {
            id: Some(item.id.clone()),
            parent: item.parent.clone(),
            kind: if item.is_title() { ItemKind::Title } else { ItemKind::Item },
            code: Some(code.into()),
            name: item.item.clone(),
            unit: item.unit.clone(),
            productivity: 1.,
        })
        .await
        .map(|_| ())
        .map_err(|e| e.to_string())
    }
    async fn rows(repo: &BudgetRepository) -> Vec<BudgetItem> {
        repo.load().await.unwrap().into_sheet().items
    }
    fn by_code<'a>(items: &'a [BudgetItem], code: &str) -> &'a BudgetItem {
        items.iter().find(|i| i.code == code).unwrap_or_else(|| panic!("missing {code}"))
    }
    fn codes(items: &[BudgetItem]) -> Vec<&str> {
        items.iter().map(|i| i.code.as_str()).collect()
    }

    let mut session = session().await;
    session.save_project(None, Project::new("Obra").unwrap()).await.unwrap();
    let repo = session.budget("Obra").await.unwrap();

    // Codes are assigned by level, in creation order.
    add(&repo, None, ItemKind::Title, "OBRAS PROVISIONALES").await.unwrap();
    let title = by_code(&rows(&repo).await, "01").id.clone();
    add(&repo, Some(&title), ItemKind::Item, "Cartel").await.unwrap();
    add(&repo, Some(&title), ItemKind::Item, "Caseta").await.unwrap();
    add(&repo, Some(&title), ItemKind::Title, "Instalaciones").await.unwrap();
    let subtitle = by_code(&rows(&repo).await, "01.03").id.clone();
    add(&repo, Some(&subtitle), ItemKind::Item, "Agua").await.unwrap();
    add(&repo, None, ItemKind::Item, "Limpieza").await.unwrap();
    assert_eq!(codes(&rows(&repo).await), ["01", "01.01", "01.02", "01.03", "01.03.01", "02"]);

    // Only titles contain rows.
    let item = by_code(&rows(&repo).await, "01.01").id.clone();
    assert!(add(&repo, Some(&item), ItemKind::Item, "Dentro de partida").await.is_err());

    // A new code moves a row with what it holds, and never leaves a gap: the place it left
    // closes (Limpieza 02 → 01) and it lands after it.
    let items = rows(&repo).await;
    let gap = |next: &str, result: Result<(), metra_comun::DbError>| matches!(result, Err(metra_comun::DbError::Rule(metra_comun::Rule::CodeGap(code))) if code == next);
    let move_to = |item: &BudgetItem, code: &str| BudgetChange::SaveItem {
        id: Some(item.id.clone()),
        parent: item.parent.clone(),
        kind: if item.is_title() { ItemKind::Title } else { ItemKind::Item },
        code: Some(code.into()),
        name: item.item.clone(),
        unit: item.unit.clone(),
        productivity: 1.,
    };
    assert!(gap("02", repo.apply(move_to(by_code(&items, "01"), "05")).await.map(|_| ())), "05 would leave 03 and 04 empty");
    recode(&repo, by_code(&items, "01"), "02").await.unwrap();
    let names = |items: &[BudgetItem]| items.iter().map(|i| (i.code.clone(), i.item.clone())).collect::<Vec<_>>();
    let pairs = |rows: &[(&str, &str)]| rows.iter().map(|(c, n)| (c.to_string(), n.to_string())).collect::<Vec<_>>();
    assert_eq!(names(&rows(&repo).await), pairs(&[("01", "Limpieza"), ("02", "OBRAS PROVISIONALES"), ("02.01", "Cartel"), ("02.02", "Caseta"), ("02.03", "Instalaciones"), ("02.03.01", "Agua")]));

    // Onto a row in use: that one and the ones after it move down.
    let items = rows(&repo).await;
    let cartel = by_code(&items, "02.01");
    recode(&repo, cartel, "02.02").await.unwrap();
    assert_eq!(names(&rows(&repo).await), pairs(&[("01", "Limpieza"), ("02", "OBRAS PROVISIONALES"), ("02.01", "Caseta"), ("02.02", "Cartel"), ("02.03", "Instalaciones"), ("02.03.01", "Agua")]));

    // Past the next free code, under no title, inside itself or badly written: nothing changes.
    let items = rows(&repo).await;
    let cartel = by_code(&items, "02.02");
    assert!(gap("02.03", repo.apply(move_to(cartel, "02.09")).await.map(|_| ())));
    assert!(recode(&repo, cartel, "04.01").await.is_err());
    assert!(recode(&repo, by_code(&items, "02"), "02.04.01").await.is_err());
    assert!(recode(&repo, cartel, "5.1").await.is_err());
    assert_eq!(names(&rows(&repo).await), names(&items));

    // Titles have no ACU or measurements; items do.
    repo.apply(BudgetChange::CreateInput { name: "Peón".into(), unit: "hh".into(), kind: RecordId::new("input_type", "labor"), price: 13., index: None }).await.unwrap();
    let snapshot = repo.load().await.unwrap();
    let input = snapshot.inputs[0].id.clone();
    let title = by_code(&snapshot.items, "02").id.clone();
    let caseta = by_code(&snapshot.items, "02.01").id.clone();
    let acu = |item: RecordId| BudgetChange::SaveAcu { id: None, item, input: input.clone(), quantity: 2., crew: 0., waste: 0. };
    assert!(repo.apply(acu(title.clone())).await.is_err());
    repo.apply(acu(caseta.clone())).await.unwrap();
    let measurement =
        Measurement { description: "Área".into(), times: Amount::one(), count: Amount::new(1.), length: Some(Amount::new(10.)), width: Some(Amount::new(5.)), height: None, formula: None };
    assert!(repo.apply(BudgetChange::Measurements { item: title.clone(), rows: vec![measurement.clone()], expected: Vec::new() }).await.is_err());
    repo.apply(BudgetChange::Measurements { item: caseta.clone(), rows: vec![measurement], expected: Vec::new() }).await.unwrap();
    let caseta_row = rows(&repo).await.into_iter().find(|i| i.id == caseta).unwrap();
    assert_eq!(caseta_row.total_cost.get(), 50. * 2. * 13.);

    // Deleting a title removes its subtree and their ACU rows.
    repo.apply(BudgetChange::DeleteItem(title)).await.unwrap();
    let snapshot = repo.load().await.unwrap();
    assert_eq!(codes(&snapshot.items), ["01"]);
    assert!(snapshot.acus.is_empty());
}

#[tokio::test]
async fn acu_rows_use_inputs_of_their_own_project() {
    use metra_comun::RecordId;
    use metra_presupuesto::{BudgetChange, BudgetRepository, ItemKind};

    let kind = |key: &str| RecordId::new("input_type", key);
    let add_row = |item: &RecordId, input: Option<RecordId>, kind: RecordId, name: &str, unit: &str, price: f64, quantity: f64, crew: f64| BudgetChange::AddAcu {
        item: item.clone(),
        input,
        kind,
        name: name.into(),
        unit: unit.into(),
        price,
        quantity,
        crew,
        waste: 0.,
        index: None,
    };
    async fn item(repo: &BudgetRepository, kind: ItemKind, name: &str) -> RecordId {
        repo.apply(BudgetChange::SaveItem { id: None, parent: None, kind, code: None, name: name.into(), unit: "m2".into(), productivity: 10. }).await.unwrap();
        repo.load().await.unwrap().into_sheet().items.into_iter().find(|i| i.item == name).unwrap().id
    }
    async fn unit_cost(repo: &BudgetRepository, id: &RecordId) -> f64 {
        let items = repo.load().await.unwrap().into_sheet().items;
        items.iter().find(|i| &i.id == id).unwrap().unit_cost.get()
    }
    fn close(actual: f64, expected: f64) {
        assert!((actual - expected).abs() < 1e-9, "{actual} != {expected}");
    }

    let mut session = session().await;
    for name in ["Obra A", "Obra B"] {
        session.save_project(None, Project::new(name).unwrap()).await.unwrap();
    }
    let a = session.budget("Obra A").await.unwrap();
    let b = session.budget("Obra B").await.unwrap();
    let wall = item(&a, ItemKind::Item, "Muro").await;

    // A new name creates the input of this project: 1 × 8 h / 10 × 20 = 16.
    a.apply(add_row(&wall, None, kind("labor"), "Peón", "hh", 20., 0., 1.)).await.unwrap();
    // The same name is the same input, already in this ACU: refused with its reason, and
    // neither a second input nor a second price appears.
    let error = a.apply(add_row(&wall, None, kind("labor"), "peón", "hh", 999., 0., 2.)).await.err().expect("refused");
    assert!(matches!(error, metra_comun::DbError::Rule(metra_comun::Rule::InputInAcu)), "{error:?}");
    let snapshot = a.load().await.unwrap();
    assert_eq!(snapshot.inputs.len(), 1);
    close(snapshot.inputs[0].price.get(), 20.);
    close(unit_cost(&a, &wall).await, 16.);
    // Tools at 5 % of labor: 0.8.
    a.apply(add_row(&wall, None, kind("equipment"), "Herramientas", "%mo", 0., 5., 0.)).await.unwrap();
    close(unit_cost(&a, &wall).await, 16.8);
    // Half the hours halve the labor and its %mo share.
    a.apply(BudgetChange::SaveYield { item: wall.clone(), productivity: 10., hours: 4. }).await.unwrap();
    close(unit_cost(&a, &wall).await, 8.4);
    assert!(a.apply(BudgetChange::CreateInput { name: "PEÓN".into(), unit: "hh".into(), kind: kind("labor"), price: 1., index: None }).await.is_err());
    let title = item(&a, ItemKind::Title, "OBRAS").await;
    // The reason reaches the user, not "the transaction failed".
    let error = a.apply(add_row(&title, None, kind("material"), "Cemento", "bol", 28., 1., 0.)).await.err().expect("refused");
    assert!(matches!(error, metra_comun::DbError::Rule(metra_comun::Rule::TitleNoAcu)), "{error:?}");

    // Project B cannot use A's inputs and does not see them.
    let peon_a = a.load().await.unwrap().into_sheet().inputs.into_iter().find(|i| i.name == "Peón").unwrap().id;
    let slab = item(&b, ItemKind::Item, "Losa").await;
    assert!(b.apply(add_row(&slab, Some(peon_a.clone()), kind("labor"), "Peón", "hh", 20., 0., 1.)).await.is_err());
    assert!(b.load().await.unwrap().inputs.is_empty());
    b.apply(add_row(&slab, None, kind("labor"), "Peón", "hh", 15., 0., 1.)).await.unwrap();
    let inputs_b = b.load().await.unwrap().into_sheet().inputs;
    assert_eq!(inputs_b.len(), 1);
    assert_ne!(inputs_b[0].id, peon_a);
    assert_eq!(a.load().await.unwrap().inputs.len(), 2);
}

/// Several inputs leave in one change with their ACU rows in every partida; a refused one
/// (another project's among them) leaves everything as it was.
#[tokio::test]
async fn inputs_deleted_together_leave_with_their_acu_rows_or_not_at_all() {
    use metra_comun::RecordId;
    use metra_comun::{DbError, Rule};
    use metra_presupuesto::{BudgetChange, BudgetSnapshot, ItemKind};

    let item = |name: &str| BudgetChange::SaveItem { id: None, parent: None, kind: ItemKind::Item, code: None, name: name.into(), unit: "m2".into(), productivity: 10. };
    let add = |item: &RecordId, name: &str| BudgetChange::AddAcu {
        item: item.clone(),
        input: None,
        kind: RecordId::new("input_type", "material"),
        name: name.into(),
        unit: "bls".into(),
        price: 10.,
        quantity: 1.,
        crew: 0.,
        waste: 0.,
        index: None,
    };
    let input = |s: &BudgetSnapshot, name: &str| s.inputs.iter().find(|i| i.name == name).unwrap().id.clone();
    let names = |s: &BudgetSnapshot| s.inputs.iter().map(|i| i.name.clone()).collect::<Vec<_>>();

    let mut session = session().await;
    for name in ["Obra A", "Obra B"] {
        session.save_project(None, Project::new(name).unwrap()).await.unwrap();
    }
    let a = session.budget("Obra A").await.unwrap();
    let b = session.budget("Obra B").await.unwrap();
    let s = a.apply_all(vec![item("Muro"), item("Piso")]).await.unwrap();
    let (muro, piso) = (s.items[0].id.clone(), s.items[1].id.clone());
    let unused = BudgetChange::CreateInput { name: "Yeso".into(), unit: "bls".into(), kind: RecordId::new("input_type", "material"), price: 5., index: None };
    let before = a.apply_all(vec![add(&muro, "Cemento"), add(&piso, "Cemento"), add(&muro, "Arena"), add(&piso, "Arena"), add(&muro, "Cal"), unused]).await.unwrap();
    assert_eq!((before.inputs.len(), before.acus.len()), (4, 5));
    let slab = b.apply(item("Losa")).await.unwrap().items[0].id.clone();
    let other = input(&b.apply(add(&slab, "Cemento")).await.unwrap(), "Cemento");
    let (cemento, arena, yeso) = (input(&before, "Cemento"), input(&before, "Arena"), input(&before, "Yeso"));

    // One of them is another project's: nothing leaves, neither here nor there.
    let error = a.apply_to(&before, BudgetChange::DeleteInputs(vec![cemento.clone(), other, arena.clone()])).await.err().expect("refused");
    assert!(matches!(error, DbError::Rule(Rule::InputOtherProject)), "{error:?}");
    let after = a.load().await.unwrap();
    assert_eq!((names(&after), format!("{:?}", after.acus)), (names(&before), format!("{:?}", before.acus)));
    assert_eq!((b.load().await.unwrap().inputs.len(), b.load().await.unwrap().acus.len()), (1, 1));
    // One alone is still refused while an ACU uses it.
    let error = a.apply(BudgetChange::DeleteInput(cemento.clone())).await.err().expect("refused");
    assert!(matches!(error, DbError::Rule(Rule::InputInUse)), "{error:?}");

    // Two used in both partidas and one never used, named twice: one change takes them all.
    let patched = a.apply_to(&before, BudgetChange::DeleteInputs(vec![cemento, arena, yeso.clone(), yeso])).await.unwrap();
    let loaded = a.load().await.unwrap();
    assert_eq!(names(&loaded), ["Cal"]);
    assert_eq!(loaded.acus.iter().map(|row| &row.item_id).collect::<Vec<_>>(), [&muro]);
    assert_eq!((names(&patched), format!("{:?}", patched.acus), format!("{:?}", patched.items)), (names(&loaded), format!("{:?}", loaded.acus), format!("{:?}", loaded.items)));
    // The other project keeps its Cemento, and the catalog the name it still uses.
    assert_eq!(names(&b.load().await.unwrap()), ["Cemento"]);
}

#[tokio::test]
async fn inputs_and_specs_support_editing_without_touching_other_projects() {
    use metra_presupuesto::{BudgetChange, ItemKind};

    let mut session = session().await;
    for name in ["Obra A", "Obra B"] {
        session.save_project(None, Project::new(name).unwrap()).await.unwrap();
    }
    // One catalog input shared by both projects.
    {
        let conn = session.scoped_conn().await.unwrap();
        conn.tx(async |conn| {
            conn.sql("INSERT INTO unit(id, name) VALUES ('unit:kg', 'kg')").run().await?;
            conn.sql("INSERT INTO input(id, name, unit, input_type, key, folded) VALUES ('input:shared', 'Acero', 'unit:kg', 'input_type:material', 'acero', 'acero')")
                .run()
                .await?;
            for name in ["Obra A", "Obra B"] {
                let project: metra_comun::RecordId = conn.sql("SELECT id FROM projects WHERE reference_name = :name").bind("name", name).one().await?.unwrap();
                let id = metra_comun::RecordId::new("project_input", metra_comun::Uuid::new_v4().to_string());
                conn.sql("INSERT INTO project_input(id, project, input, price) VALUES (:id, :project, 'input:shared', 8)")
                    .bind("id", &id)
                    .bind("project", &project)
                    .run()
                    .await?;
            }
            Ok(())
        })
        .await
        .unwrap();
    }
    let a = session.budget("Obra A").await.unwrap();
    let b = session.budget("Obra B").await.unwrap();
    let steel_a = a.load().await.unwrap().inputs[0].id.clone();
    a.apply(BudgetChange::SaveInput { id: steel_a.clone(), name: "Acero corrugado".into(), unit: "kg".into(), price: 8.3 }).await.unwrap();
    let input_a = a.load().await.unwrap().into_sheet().inputs.into_iter().next().unwrap();
    assert_eq!(input_a.name, "Acero corrugado");
    assert_eq!(input_a.price.get(), 8.3);
    let input_b = b.load().await.unwrap().into_sheet().inputs.into_iter().next().unwrap();
    assert_eq!(input_b.name, "Acero", "project B keeps its own name");
    assert_eq!(input_b.price.get(), 8.);
    assert_ne!(input_a.input, input_b.input);

    // Names stay unique per project and type.
    a.apply(BudgetChange::CreateInput { name: "Alambre".into(), unit: "kg".into(), kind: metra_comun::RecordId::new("input_type", "material"), price: 7.2, index: None }).await.unwrap();
    assert!(a.apply(BudgetChange::SaveInput { id: steel_a, name: "alambre".into(), unit: "kg".into(), price: 1. }).await.is_err());

    // Specifications: save, then clear.
    a.apply(BudgetChange::SaveItem { id: None, parent: None, kind: ItemKind::Title, code: None, name: "OBRAS".into(), unit: String::new(), productivity: 1. }).await.unwrap();
    let title = a.load().await.unwrap().items[0].id.clone();
    a.apply(BudgetChange::SaveSpecs { item: title.clone(), text: "  Medición por global.  ".into() }).await.unwrap();
    assert_eq!(a.load().await.unwrap().items[0].specs, "Medición por global.");
    a.apply(BudgetChange::SaveSpecs { item: title, text: "   ".into() }).await.unwrap();
    assert_eq!(a.load().await.unwrap().items[0].specs, "");
}

#[tokio::test]
async fn rows_are_inserted_moved_and_swapped_by_code() {
    use metra_presupuesto::{BudgetChange, BudgetItem, BudgetRepository, ItemKind};

    async fn save(repo: &BudgetRepository, id: Option<&BudgetItem>, kind: ItemKind, code: &str, name: &str) -> Result<(), String> {
        repo.apply(BudgetChange::SaveItem { id: id.map(|i| i.id.clone()), parent: None, kind, code: Some(code.into()), name: name.into(), unit: String::new(), productivity: 1. })
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
    async fn tree(repo: &BudgetRepository) -> Vec<(String, String)> {
        repo.load().await.unwrap().into_sheet().items.into_iter().map(|i| (i.code, i.item)).collect()
    }
    fn find<'a>(items: &'a [BudgetItem], name: &str) -> &'a BudgetItem {
        items.iter().find(|i| i.item == name).unwrap()
    }
    let pairs = |rows: &[(&str, &str)]| rows.iter().map(|(c, n)| (c.to_string(), n.to_string())).collect::<Vec<_>>();

    let mut session = session().await;
    session.save_project(None, Project::new("Obra").unwrap()).await.unwrap();
    let repo = session.budget("Obra").await.unwrap();
    save(&repo, None, ItemKind::Title, "01", "A").await.unwrap();
    save(&repo, None, ItemKind::Item, "01.01", "a1").await.unwrap();
    save(&repo, None, ItemKind::Title, "02", "B").await.unwrap();
    save(&repo, None, ItemKind::Item, "02.01", "b1").await.unwrap();

    // The code picks the title: 02.02 goes inside B.
    save(&repo, None, ItemKind::Item, "02.02", "b2").await.unwrap();
    let items = repo.load().await.unwrap().into_sheet().items;
    assert_eq!(find(&items, "b2").parent.as_ref(), Some(&find(&items, "B").id));
    // No title 03 to contain 03.01.
    assert!(save(&repo, None, ItemKind::Item, "03.01", "x").await.is_err());

    // Inserting a title before B moves B and everything inside it one place down.
    save(&repo, None, ItemKind::Title, "02", "Nuevo").await.unwrap();
    assert_eq!(tree(&repo).await, pairs(&[("01", "A"), ("01.01", "a1"), ("02", "Nuevo"), ("03", "B"), ("03.01", "b1"), ("03.02", "b2")]));

    // Changing the code moves a row to another title.
    let items = repo.load().await.unwrap().into_sheet().items;
    save(&repo, Some(find(&items, "a1")), ItemKind::Item, "03.03", "a1").await.unwrap();
    let items = repo.load().await.unwrap().into_sheet().items;
    assert_eq!(find(&items, "a1").parent.as_ref(), Some(&find(&items, "B").id));
    // A title cannot go inside itself.
    assert!(save(&repo, Some(find(&items, "B")), ItemKind::Title, "03.04", "B").await.is_err());

    // Swapping siblings swaps what they contain too.
    repo.apply(BudgetChange::SwapItems { first: find(&items, "Nuevo").id.clone(), second: find(&items, "B").id.clone(), temp: "04".into() }).await.unwrap();
    assert_eq!(tree(&repo).await, pairs(&[("01", "A"), ("02", "B"), ("02.01", "b1"), ("02.02", "b2"), ("02.03", "a1"), ("03", "Nuevo")]));

    // Deleting leaves no gap: the later siblings move one place up, with what they contain.
    let items = repo.load().await.unwrap().into_sheet().items;
    repo.apply(BudgetChange::DeleteItem(find(&items, "b1").id.clone())).await.unwrap();
    repo.apply(BudgetChange::DeleteItem(find(&items, "A").id.clone())).await.unwrap();
    assert_eq!(tree(&repo).await, pairs(&[("01", "B"), ("01.01", "b2"), ("01.02", "a1"), ("02", "Nuevo")]));
}

#[tokio::test]
async fn csv_import_builds_the_tree_and_keeps_other_measurements() {
    use metra_presupuesto::{BudgetChange, ImportMode, reportes::sheet};

    let mut session = session().await;
    session.save_project(None, Project::new("Obra").unwrap()).await.unwrap();
    let repo = session.budget("Obra").await.unwrap();
    let csv = "Item,Partida,Unidad,Metrado\n1,OBRAS PROVISIONALES,,\n1.1,Cartel de obra,und,1\n1.2,Trazo y replanteo,m2,\"1,250.50\"\n2,LIMPIEZA,,\n";
    repo.apply(BudgetChange::Import { rows: sheet::parse_csv(csv).unwrap(), mode: ImportMode::Update }).await.unwrap();
    let items = repo.load().await.unwrap().into_sheet().items;
    let codes: Vec<_> = items.iter().map(|i| (i.code.as_str(), i.is_title())).collect();
    assert_eq!(codes, [("01", true), ("01.01", false), ("01.02", false), ("02", true)]);
    let trazo = &items[2];
    assert_eq!(trazo.quantities.len(), 1);
    assert_eq!(trazo.quantities[0].description, "trazo y replanteo");
    assert_eq!(trazo.total_quantity.get(), 1250.5);

    // Importing again renames in place and replaces only the imported quantity.
    let mut rows = trazo.quantities.clone();
    rows.push(metra_presupuesto::Measurement {
        description: "Ampliación".into(),
        times: metra_presupuesto::Amount::one(),
        count: metra_presupuesto::Amount::new(2.),
        length: Some(metra_presupuesto::Amount::new(5.)),
        width: None,
        height: None,
        formula: None,
    });
    repo.apply(BudgetChange::Measurements { item: trazo.id.clone(), rows, expected: trazo.quantities.clone() }).await.unwrap();
    let again = "1,OBRAS PROVISIONALES,,\n1.2,Trazo y replanteo final,m2,100\n";
    repo.apply(BudgetChange::Import { rows: sheet::parse_csv(again).unwrap(), mode: ImportMode::Update }).await.unwrap();
    let items = repo.load().await.unwrap().into_sheet().items;
    assert_eq!(items.len(), 4);
    let trazo = items.iter().find(|i| i.code == "01.02").unwrap();
    assert_eq!(trazo.item, "Trazo y replanteo final");
    assert_eq!(trazo.total_quantity.get(), 110.);

    // A row whose title is missing changes nothing.
    assert!(repo.apply(BudgetChange::Import { rows: sheet::parse_csv("3.1,Huérfana,m,1").unwrap(), mode: ImportMode::Update }).await.is_err());
    assert_eq!(repo.load().await.unwrap().items.len(), 4);

    // Export reads back as the same tree.
    // The same path as the export button: the sheet's table, as CSV.
    let exported = metra_documento::excel::to_csv(&sheet::sheet_table(&repo.load().await.unwrap(), metra_comun::keys));
    let back = sheet::parse_csv(&exported).unwrap();
    assert_eq!(back.len(), 4);
    assert_eq!(back[2].quantity, Some(110.));

    // The sample sheet would clash with 1.1 here; appended, it goes after title 2.
    let sample = sheet::parse_csv("1,ESTRUCTURAS,,\n1.1,OBRAS PROVISIONALES,,\n1.1.1,Cartel,und,1\n").unwrap();
    assert!(repo.apply(BudgetChange::Import { rows: sample.clone(), mode: ImportMode::Update }).await.is_err());
    let items = repo.apply(BudgetChange::Import { rows: sample.clone(), mode: ImportMode::Append }).await.unwrap().into_sheet().items;
    let codes: Vec<_> = items.iter().map(|i| i.code.as_str()).collect();
    assert_eq!(codes, ["01", "01.01", "01.02", "02", "03", "03.01", "03.01.01"]);

    // Skipping adds only new codes: 3.1.2 joins title 3.1, while 1 and 1.1 (a partida here)
    // stay as they are and what would hang from 1.1 is left out.
    let more = sheet::parse_csv("1,OTRO NOMBRE,,\n1.1,OTRO TÍTULO,,\n1.1.9,Huérfana,m,1\n3,ESTRUCTURAS,,\n3.1,OBRAS PROVISIONALES,,\n3.1.2,Trazo,m2,5\n").unwrap();
    let items = repo.apply(BudgetChange::Import { rows: more, mode: ImportMode::Skip }).await.unwrap().into_sheet().items;
    let codes: Vec<_> = items.iter().map(|i| i.code.as_str()).collect();
    assert_eq!(codes, ["01", "01.01", "01.02", "02", "03", "03.01", "03.01.01", "03.01.02"]);
    assert_eq!(items[0].item, "OBRAS PROVISIONALES", "existing rows are not renamed");

    // Codes run in sequence: a file's holes close, keeping its order.
    let holes = sheet::parse_csv("2.7,Desbroce,m2,3\n7,EXTERIORES,,\n7.4,Vereda,m2,8\n").unwrap();
    let items = repo.apply(BudgetChange::Import { rows: holes, mode: ImportMode::Update }).await.unwrap().into_sheet().items;
    let codes: Vec<_> = items.iter().map(|i| (i.code.as_str(), i.item.as_str())).collect();
    assert_eq!(
        codes[3..],
        [("02", "LIMPIEZA"), ("02.01", "Desbroce"), ("03", "ESTRUCTURAS"), ("03.01", "OBRAS PROVISIONALES"), ("03.01.01", "Cartel"), ("03.01.02", "Trazo"), ("04", "EXTERIORES"), ("04.01", "Vereda"),]
    );

    // Replacing leaves only the file.
    let items = repo.apply(BudgetChange::Import { rows: sample, mode: ImportMode::Replace }).await.unwrap().into_sheet().items;
    let names: Vec<_> = items.iter().map(|i| (i.code.as_str(), i.item.as_str())).collect();
    assert_eq!(names, [("01", "ESTRUCTURAS"), ("01.01", "OBRAS PROVISIONALES"), ("01.01.01", "Cartel")]);
}

#[tokio::test]
async fn metrado_import_replaces_only_quantities_and_adds_new_partidas_when_asked() {
    use metra_presupuesto::{BudgetChange, ImportMode, Measurement, reportes::sheet};

    let mut session = session().await;
    session.save_project(None, Project::new("Obra").unwrap()).await.unwrap();
    let repo = session.budget("Obra").await.unwrap();
    repo.apply(BudgetChange::Import { rows: sheet::parse_csv("1,OBRAS,,\n1.1,Muro,m2,10\n1.2,Losa,m3,5\n").unwrap(), mode: ImportMode::Update }).await.unwrap();
    let items = repo.load().await.unwrap().into_sheet().items;
    let muro = items.iter().find(|item| item.code == "01.01").unwrap().clone();
    // A metrado with a row of its own, as one typed by hand or brought from Delphin.
    let detailed = vec![
        Measurement { description: "Muro".into(), times: metra_presupuesto::Amount::one(), count: metra_presupuesto::Amount::new(10.), length: None, width: None, height: None, formula: None },
        Measurement { description: "Ampliación".into(), times: metra_presupuesto::Amount::one(), count: metra_presupuesto::Amount::new(2.), length: None, width: None, height: None, formula: None },
    ];
    repo.apply(BudgetChange::Measurements { item: muro.id.clone(), rows: detailed, expected: muro.quantities.clone() }).await.unwrap();

    // Strict: the whole metrado is replaced, the partida keeps its name and unit.
    let file = sheet::parse_csv("1,OBRAS,,\n1.1,OTRO NOMBRE,m2,7\n1.2,Losa,m3,3\n").unwrap();
    repo.apply(BudgetChange::Import { rows: file, mode: ImportMode::Metrado }).await.unwrap();
    let items = repo.load().await.unwrap().into_sheet().items;
    let muro = items.iter().find(|item| item.code == "01.01").unwrap();
    assert_eq!((muro.item.as_str(), muro.unit.as_str()), ("Muro", "m2"));
    assert_eq!(muro.quantities.len(), 1, "the old metrado rows are replaced by the imported one");
    assert_eq!((muro.quantities[0].description.as_str(), muro.total_quantity.get()), ("muro", 7.));
    assert_eq!(items.iter().find(|item| item.code == "01.02").unwrap().total_quantity.get(), 3.);

    // A code missing from the file (or an extra one) refuses the whole import: nothing is written.
    let missing = sheet::parse_csv("1,OBRAS,,\n1.1,Muro,m2,99\n").unwrap();
    assert!(repo.apply(BudgetChange::Import { rows: missing, mode: ImportMode::Metrado }).await.is_err());
    let extra = sheet::parse_csv("1,OBRAS,,\n1.1,Muro,m2,99\n1.2,Losa,m3,3\n1.3,Columna,m3,4\n").unwrap();
    assert!(repo.apply(BudgetChange::Import { rows: extra, mode: ImportMode::Metrado }).await.is_err());
    let items = repo.load().await.unwrap().into_sheet().items;
    assert_eq!(items.iter().find(|item| item.code == "01.01").unwrap().total_quantity.get(), 7., "a refused import writes nothing");

    // An empty metrado is a zero.
    let empty = sheet::parse_csv("1,OBRAS,,\n1.1,Muro,m2,\n1.2,Losa,m3,3\n").unwrap();
    repo.apply(BudgetChange::Import { rows: empty, mode: ImportMode::Metrado }).await.unwrap();
    let items = repo.load().await.unwrap().into_sheet().items;
    assert_eq!(items.iter().find(|item| item.code == "01.01").unwrap().total_quantity.get(), 0.);

    // «And add new» updates what is there and adds only the missing partidas; 1.2 stays as it is.
    let add = sheet::parse_csv("1,OBRAS,,\n1.1,Muro,m2,8\n1.3,Columna,m3,4\n").unwrap();
    repo.apply(BudgetChange::Import { rows: add, mode: ImportMode::MetradoAdd }).await.unwrap();
    let items = repo.load().await.unwrap().into_sheet().items;
    let codes: Vec<_> = items.iter().map(|item| item.code.as_str()).collect();
    assert_eq!(codes, ["01", "01.01", "01.02", "01.03"]);
    assert_eq!(items.iter().find(|item| item.code == "01.01").unwrap().total_quantity.get(), 8.);
    assert_eq!(items.iter().find(|item| item.code == "01.02").unwrap().total_quantity.get(), 3.);
    assert_eq!(items.iter().find(|item| item.code == "01.03").unwrap().total_quantity.get(), 4.);
}

#[tokio::test]
async fn one_name_one_price_and_repeated_inputs_merge() {
    use metra_comun::RecordId;
    use metra_presupuesto::{BudgetChange, InputMerge, ItemKind};

    let mut session = session().await;
    session.save_project(None, Project::new("Obra").unwrap()).await.unwrap();
    let repo = session.budget("Obra").await.unwrap();
    for name in ["Muro", "Losa"] {
        repo.apply(BudgetChange::SaveItem { id: None, parent: None, kind: ItemKind::Item, code: None, name: name.into(), unit: "m2".into(), productivity: 8. }).await.unwrap();
    }
    let items = repo.load().await.unwrap().into_sheet().items;
    let row = |item: &RecordId, kind: &str, price: f64| BudgetChange::AddAcu {
        item: item.clone(),
        input: None,
        kind: RecordId::new("input_type", kind),
        name: " PEON ".trim().into(),
        unit: "hh".into(),
        price,
        quantity: 0.,
        crew: 1.,
        waste: 0.,
        index: None,
    };
    // A second "peon", even under another type, is the same input with the same price.
    repo.apply(row(&items[0].id, "labor", 20.)).await.unwrap();
    repo.apply(row(&items[1].id, "equipment", 35.)).await.unwrap();
    let snapshot = repo.load().await.unwrap();
    assert_eq!(snapshot.inputs.len(), 1);
    assert!(snapshot.items.iter().all(|i| (i.unit_cost.get() - 20.).abs() < 1e-9));

    // An input appears once per partida: by name, by row or straight into the table.
    let error = repo.apply(row(&items[0].id, "labor", 20.)).await.err().expect("a repeated row is refused");
    assert!(matches!(error, metra_comun::DbError::Rule(metra_comun::Rule::InputInAcu)), "{error:?}");
    let error = repo
        .apply(BudgetChange::SaveAcu { id: None, item: items[0].id.clone(), input: snapshot.inputs[0].id.clone(), quantity: 0., crew: 2., waste: 0. })
        .await
        .err()
        .expect("a repeated row is refused");
    assert!(matches!(error, metra_comun::DbError::Rule(metra_comun::Rule::InputInAcu)), "{error:?}");
    let raw = {
        let conn = session.scoped_conn().await.unwrap();
        let (item_id, input_id): (RecordId, RecordId) = conn.sql("SELECT src, dst FROM project_acu LIMIT 1").one().await.unwrap().unwrap();
        let dup = RecordId::new("project_acu", metra_comun::Uuid::new_v4().to_string());
        conn.sql("INSERT INTO project_acu(id, src, dst, quantity) VALUES (:id, :src, :dst, 1)")
            .bind("id", &dup)
            .bind("src", &item_id)
            .bind("dst", &input_id)
            .run()
            .await
    };
    assert!(raw.is_err(), "the unique index lets a repeated row in");
    assert_eq!(repo.load().await.unwrap().acus.len(), 2);

    // Older data with two peones at different prices: merging keeps one price.
    {
        let conn = session.scoped_conn().await.unwrap();
        conn.tx(async |conn| {
            let project: RecordId = conn.sql("SELECT id FROM projects WHERE reference_name = 'Obra'").one().await?.unwrap();
            let unit: RecordId = conn.sql("SELECT id FROM unit LIMIT 1").one().await?.unwrap();
            let input_id = RecordId::new("input", metra_comun::Uuid::new_v4().to_string());
            conn.sql("INSERT INTO input(id, name, unit, input_type, key, folded) VALUES (:id, 'Peón', :unit, 'input_type:labor', 'peón', 'peon')")
                .bind("id", &input_id)
                .bind("unit", &unit)
                .run()
                .await?;
            let old = RecordId::new("project_input", metra_comun::Uuid::new_v4().to_string());
            conn.sql("INSERT INTO project_input(id, project, input, price) VALUES (:id, :project, :input, 18)")
                .bind("id", &old)
                .bind("project", &project)
                .bind("input", &input_id)
                .run()
                .await?;
            let losa: RecordId = conn.sql("SELECT id FROM project_item WHERE item = 'Losa'").one().await?.unwrap();
            let acu_id = RecordId::new("project_acu", metra_comun::Uuid::new_v4().to_string());
            conn.sql("INSERT INTO project_acu(id, src, dst, project, quantity, crew_size, waste) VALUES (:id, :src, :dst, :project, 0, 2, 0)")
                .bind("id", &acu_id)
                .bind("src", &losa)
                .bind("dst", &old)
                .bind("project", &project)
                .run()
                .await?;
            Ok(())
        })
        .await
        .unwrap();
    }
    let snapshot = repo.load().await.unwrap();
    let keep = snapshot.inputs.iter().find(|i| i.name == "PEON").unwrap().id.clone();
    let drop = snapshot.inputs.iter().find(|i| i.name == "Peón").unwrap().id.clone();
    repo.apply(BudgetChange::MergeInputs(vec![InputMerge { keep, drop }])).await.unwrap();
    let snapshot = repo.load().await.unwrap();
    assert_eq!(snapshot.inputs.len(), 1);
    // Losa used both peones: one row now, with both crews (1 + 2).
    assert_eq!(snapshot.acus.len(), 2);
    let losa = snapshot.items.iter().find(|i| i.item == "Losa").unwrap();
    let losa_row = snapshot.acus.iter().find(|row| row.item_id == losa.id).unwrap();
    assert_eq!(losa_row.crew_size.get(), 3.);
    // 1 × 20 + 2 × 20 per 8 h / 8 m2 per day.
    assert!((losa.unit_cost.get() - 60.).abs() < 1e-9, "{:?}", losa.unit_cost);
}

/// The fórmula polinómica's data: indices imported once for the database, the project's area,
/// base month and grouping, the values of another month, and the inputs' indices feeding it.
#[tokio::test]
async fn the_formula_reads_its_indices_and_keeps_the_projects_grouping() {
    use metra_presupuesto::{
        BudgetChange, IndexedSnapshot,
        formula::indices::parse_indices,
        formula::{MonomialRow, Polynomial},
    };

    let mut session = session().await;
    session.save_project(None, Project::new("Formula").unwrap()).await.unwrap();
    let repo = session.budget("Formula").await.unwrap();
    let empty = repo.formula().await.unwrap();
    assert!(empty.indices.is_empty() && empty.months.is_empty() && empty.monomials.is_empty());

    // Two months of the INEI table, the second without names (they are kept).
    let march = parse_indices("Código,Descripción,Área 1,Área 2\n21,Cemento portland tipo I,400,410\n47,Mano de obra,500,520\n47-1,Mano de obra de alta especialización,600,\n").unwrap();
    let data = repo.import_indices(march.in_month("2025-03").unwrap()).await.unwrap();
    assert_eq!(data.indices.iter().map(|index| index.code.as_str()).collect::<Vec<_>>(), ["21", "47", "47-1"]);
    assert_eq!(data.months, ["2025-03"]);
    let april = parse_indices("Mes,Código,1,2\n2025-04,21,440,450\n2025-04,47,550,560\n").unwrap();
    assert!(!april.needs_month);
    let data = repo.import_indices(april.import).await.unwrap();
    assert_eq!(data.months, ["2025-04", "2025-03"], "newest first");
    assert_eq!(data.index_name("21"), Some("Cemento portland tipo I"), "names stay when a file brings none");

    let data = repo.save_formula_settings(Some(1), Some("2025-03".into())).await.unwrap();
    assert_eq!(data.base_value("47"), Some(500.));
    assert!(repo.save_formula_settings(Some(7), None).await.is_err(), "areas go from 1 to 6");

    // A partida with labor and cement, each with its index.
    let title = repo
        .apply(BudgetChange::SaveItem { id: None, parent: None, kind: metra_presupuesto::ItemKind::Title, code: None, name: "Obras".into(), unit: String::new(), productivity: 1. })
        .await
        .unwrap();
    let title = title.items[0].id.clone();
    let s = repo
        .apply(BudgetChange::SaveItem { id: None, parent: Some(title), kind: metra_presupuesto::ItemKind::Item, code: None, name: "Muro".into(), unit: "m2".into(), productivity: 8. })
        .await
        .unwrap();
    let muro = s.items.iter().find(|i| i.item == "Muro").unwrap().id.clone();
    let add = |kind: &str, name: &str, unit: &str, price: f64, quantity: f64, crew: f64| BudgetChange::AddAcu {
        item: muro.clone(),
        input: None,
        kind: metra_comun::RecordId::new("input_type", kind),
        name: name.into(),
        unit: unit.into(),
        price,
        quantity,
        crew,
        waste: 0.,
        index: None,
    };
    repo.apply(add("labor", "Operario", "hh", 25., 0., 1.)).await.unwrap();
    let s = repo.apply(add("material", "Cemento", "bls", 30., 2., 0.)).await.unwrap();
    let measurement = metra_presupuesto::Measurement {
        description: String::new(),
        times: metra_presupuesto::Amount::one(),
        count: metra_presupuesto::Amount::new(10.),
        length: None,
        width: None,
        height: None,
        formula: None,
    };
    repo.apply(BudgetChange::Measurements { item: muro.clone(), rows: vec![measurement], expected: Vec::new() }).await.unwrap();
    let ids: Vec<_> = s.inputs.iter().map(|input| (input.name.clone(), input.id.clone())).collect();
    let indices = ids.iter().map(|(name, id)| metra_presupuesto::formula::InputIndex { input: id.clone(), index: Some(if name == "Operario" { "47" } else { "21" }.into()) }).collect();
    let s = IndexedSnapshot::new(repo.apply(BudgetChange::SetInputIndices(indices)).await.unwrap());
    let formula = Polynomial::of(&s, &data);
    // 10 m2 × (25 × 8 / 8 = 25 of labor, 60 of cement): 250 and 600.
    assert_eq!(formula.monomials.len(), 2, "{formula:?}");
    let coefficients: Vec<f64> = formula.monomials.iter().map(|m| m.coefficient).collect();
    assert_eq!(coefficients, [0.706, 0.294]);
    assert!(formula.warnings.is_empty(), "{:?}", formula.warnings);
    let april = repo.index_values("2025-04", 1).await.unwrap();
    // 0.706 × 440/400 + 0.294 × 550/500 = 1.1
    assert_eq!(formula.k_of(&data.base, &april), Ok(1.1));

    // A grouping of its own stays with the project; an index in two monomials is refused.
    let grouping = vec![MonomialRow { symbol: "M".into(), codes: vec!["21".into(), "47".into()] }];
    let data = repo.save_formula(grouping.clone()).await.unwrap();
    assert_eq!(data.monomials, grouping);
    let twice = vec![MonomialRow { symbol: "A".into(), codes: vec!["21".into()] }, MonomialRow { symbol: "B".into(), codes: vec!["21".into()] }];
    assert!(repo.save_formula(twice).await.is_err());
    let again = session.budget("Formula").await.unwrap().formula().await.unwrap();
    assert_eq!(again.monomials, grouping);
    assert_eq!(again.settings.month.as_deref(), Some("2025-03"));

    session.remove_project("Formula").await.unwrap();
    let (monomials, indices) = {
        let conn = session.scoped_conn().await.unwrap();
        let monomials: i64 = conn.sql("SELECT count(*) FROM project_monomial").one().await.unwrap().unwrap_or(0);
        let indices: i64 = conn.sql("SELECT count(*) FROM unified_index").one().await.unwrap().unwrap_or(0);
        (monomials, indices)
    };
    assert_eq!(monomials, 0, "the grouping goes with its project");
    assert_eq!(indices, 3, "the indices are the database's");
}
