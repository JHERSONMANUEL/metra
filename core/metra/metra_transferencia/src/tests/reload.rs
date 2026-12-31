//! Every change, applied and patched onto the budget as last read (`apply_to`), against a full
//! load: what `Reach` reads back must be all the change can alter.

use super::*;
use metra_presupuesto::Amount;

/// Every kind of change, read back only as far as it reaches and patched onto the budget held
/// before it, gives the same budget as reading it whole: rows, inputs, ACU rows and costs.
#[tokio::test]
async fn incremental_reads_match_a_full_load() {
    use metra_comun::RecordId;
    use metra_presupuesto::{BudgetChange, BudgetRepository, BudgetSnapshot, ItemKind, Measurement, Parts, Paste};

    fn same(patched: &BudgetSnapshot, loaded: &BudgetSnapshot, step: &str) {
        assert_eq!(format!("{:?}", patched.items), format!("{:?}", loaded.items), "items after {step}");
        assert_eq!(format!("{:?}", patched.inputs), format!("{:?}", loaded.inputs), "inputs after {step}");
        let acus = |snapshot: &BudgetSnapshot| {
            let mut rows = snapshot.acus.clone();
            rows.sort_by_key(|row| format!("{:?}", row.id));
            format!("{rows:?}")
        };
        assert_eq!(acus(patched), acus(loaded), "ACU rows after {step}");
        assert_eq!(format!("{:?}", patched.subitems), format!("{:?}", loaded.subitems), "subitems after {step}");
        let subs = |snapshot: &BudgetSnapshot| {
            let mut rows = snapshot.subs.clone();
            rows.sort_by_key(|row| format!("{:?}", row.id));
            format!("{rows:?}")
        };
        assert_eq!(subs(patched), subs(loaded), "subpartida rows after {step}");
        assert_eq!(format!("{:?}", patched.overhead), format!("{:?}", loaded.overhead), "gastos generales after {step}");
        assert_eq!(format!("{:?}", patched.footer), format!("{:?}", loaded.footer), "pie de presupuesto after {step}");
        assert_eq!(format!("{:?}", patched.footer_templates), format!("{:?}", loaded.footer_templates), "templates after {step}");
        assert_eq!(format!("{:?}", patched.overhead_templates), format!("{:?}", loaded.overhead_templates), "overhead templates after {step}");
        assert_eq!(patched.steel_bars, loaded.steel_bars, "steel bars after {step}");
    }
    async fn step(repo: &BudgetRepository, base: BudgetSnapshot, change: BudgetChange, name: &str) -> BudgetSnapshot {
        let patched = repo.apply_to(&base, change).await.unwrap_or_else(|error| panic!("{name}: {error}"));
        same(&patched, &repo.load().await.unwrap(), name);
        patched
    }
    let find = |snapshot: &BudgetSnapshot, name: &str| snapshot.items.iter().find(|i| i.item == name).unwrap().id.clone();
    let input = |snapshot: &BudgetSnapshot, name: &str| snapshot.inputs.iter().find(|i| i.name == name).unwrap().id.clone();
    let row_of = |snapshot: &BudgetSnapshot, item: &RecordId, input: &RecordId| snapshot.acus.iter().find(|row| row.item_id == *item && row.input_id == *input).unwrap().id.clone();
    let item = |parent: Option<RecordId>, code: Option<String>, kind: ItemKind, name: &str| BudgetChange::SaveItem {
        id: None,
        parent,
        kind,
        code,
        name: name.into(),
        unit: if kind == ItemKind::Title { String::new() } else { "m2".into() },
        productivity: 8.,
    };
    let add = |item: &RecordId, input: Option<RecordId>, kind: &str, name: &str, unit: &str, price: f64, quantity: f64, crew: f64, waste: f64| BudgetChange::AddAcu {
        item: item.clone(),
        input,
        kind: RecordId::new("input_type", kind),
        name: name.into(),
        unit: unit.into(),
        price,
        quantity,
        crew,
        waste,
        index: None,
    };

    let mut session = session().await;
    session.save_project(None, Project::new("Parcial").unwrap()).await.unwrap();
    let repo = session.budget("Parcial").await.unwrap();
    let s = repo.load().await.unwrap();
    let s = step(&repo, s, item(None, None, ItemKind::Title, "Obras"), "new title").await;
    let title = find(&s, "Obras");
    let s = step(&repo, s, item(Some(title.clone()), None, ItemKind::Item, "Muro"), "new item").await;
    let s = step(&repo, s, item(Some(title.clone()), None, ItemKind::Item, "Losa"), "second item").await;
    let (muro, losa) = (find(&s, "Muro"), find(&s, "Losa"));
    let s = step(&repo, s, add(&muro, None, "labor", "Peón", "hh", 20., 0., 1., 0.), "ACU row with a new input").await;
    let s = step(&repo, s, add(&muro, None, "material", "Cemento", "bls", 30., 2., 0., 5.), "material with waste").await;
    let peon = input(&s, "Peón");
    let s = step(&repo, s, add(&losa, Some(peon.clone()), "labor", "", "", 0., 0., 2., 0.), "ACU row of a known input").await;
    let s = step(&repo, s, add(&muro, None, "equipment", "Herramientas", "%mo", 0., 5., 0., 0.), "%mo row").await;
    let s = step(&repo, s, BudgetChange::SaveInput { id: peon.clone(), name: "Peón".into(), unit: "hh".into(), price: 25. }, "labor price").await;
    let s = step(&repo, s, BudgetChange::SaveYield { item: muro.clone(), productivity: 4., hours: 8. }, "yield").await;
    let measurement = Measurement { description: "Paño".into(), times: Amount::one(), count: Amount::new(3.), length: Some(Amount::new(2.)), width: None, height: None, formula: None };
    let s = step(&repo, s, BudgetChange::Measurements { item: muro.clone(), rows: vec![measurement], expected: Vec::new() }, "measurements").await;
    let s = step(&repo, s, BudgetChange::SaveSpecs { item: muro.clone(), text: "Ladrillo KK".into() }, "specs").await;
    let cemento = input(&s, "Cemento");
    let row = row_of(&s, &muro, &cemento);
    let s = step(&repo, s, BudgetChange::SaveAcu { id: Some(row), item: muro.clone(), input: cemento.clone(), quantity: 3., crew: 0., waste: 10. }, "edited ACU row").await;
    let tools = row_of(&s, &muro, &input(&s, "Herramientas"));
    let s = step(&repo, s, BudgetChange::DeleteAcu(tools), "deleted ACU row").await;
    let s = step(
        &repo,
        s,
        BudgetChange::CreateInput { name: "Arena".into(), unit: "m3".into(), kind: RecordId::new("input_type", "material"), price: 50., index: Some("04".into()) },
        "new input with its index",
    )
    .await;
    let arena = input(&s, "Arena");
    assert_eq!(s.inputs.iter().find(|i| i.id == arena).unwrap().index.as_deref(), Some("04"));
    let indices = |index: Option<&str>| BudgetChange::SetInputIndices(vec![metra_presupuesto::formula::InputIndex { input: arena.clone(), index: index.map(Into::into) }]);
    let s = step(&repo, s, indices(Some("05")), "input index changed").await;
    assert_eq!(s.inputs.iter().find(|i| i.id == arena).unwrap().index.as_deref(), Some("05"));
    let s = step(&repo, s, indices(None), "input index removed").await;
    assert_eq!(s.inputs.iter().find(|i| i.id == arena).unwrap().index, None);
    let s = step(&repo, s, BudgetChange::DeleteInput(arena), "deleted input").await;
    let muro_code = s.items.iter().find(|i| i.id == muro).unwrap().code.clone();
    let s = step(&repo, s, item(None, Some(muro_code), ItemKind::Item, "Zanja"), "insert that moves codes").await;
    let zanja = find(&s, "Zanja");
    let s = step(&repo, s, BudgetChange::SwapItems { first: zanja.clone(), second: losa.clone(), temp: "01.99".into() }, "swap").await;
    let s = step(&repo, s, BudgetChange::CopyAcu { item: zanja.clone(), source: muro.clone() }, "copied ACU").await;
    let s = step(&repo, s, BudgetChange::DeleteItem(losa), "deleted item with ACU").await;
    let s = step(&repo, s, BudgetChange::SaveInput { id: cemento.clone(), name: "Cemento Sol".into(), unit: "bls".into(), price: 40. }, "renamed input").await;
    // Copy and paste: all of Muro as a new partida after it, then only its metrado over Zanja.
    let original = s.items.iter().find(|i| i.id == muro).unwrap().clone();
    let next = |code: &str| {
        let (head, last) = code.split_at(code.len() - 2);
        format!("{head}{:02}", last.parse::<u8>().unwrap() + 1)
    };
    let new_row = |source: &metra_presupuesto::BudgetItem, kind: ItemKind| {
        let into = Paste::new_row(source.parent.clone(), next(&source.code), kind, source.item.clone(), source.unit.clone());
        let Paste::New { key, .. } = &into else { unreachable!() };
        (RecordId::new("project_item", key.clone()), into)
    };
    let (pasted, into) = new_row(&original, ItemKind::Item);
    let s = step(&repo, s, BudgetChange::PasteItem { source: muro.clone(), into, parts: Parts::ALL }, "pasted as a new partida").await;
    let copy = s.items.iter().find(|i| i.id == pasted).unwrap();
    assert_eq!((copy.total_quantity.get(), copy.specs.as_str()), (original.total_quantity.get(), "Ladrillo KK"));
    let rows_of = |s: &BudgetSnapshot, item: &RecordId| s.acus.iter().filter(|row| row.item_id == *item).count();
    assert_eq!(rows_of(&s, &pasted), rows_of(&s, &muro), "its analysis came along");
    let takeoff = Parts { acu: false, takeoff: true, specs: false };
    let s = step(&repo, s, BudgetChange::PasteItem { source: muro.clone(), into: Paste::Over(zanja.clone()), parts: takeoff }, "pasted metrado over another").await;
    assert_eq!(s.items.iter().find(|i| i.id == zanja).unwrap().total_quantity.get(), original.total_quantity.get());
    let s = step(&repo, s, BudgetChange::DeleteItem(pasted), "pasted partida deleted").await;
    // A title pastes whole, right after itself: what it holds, with metrados and analyses.
    let holder = s.items.iter().find(|i| Some(&i.id) == original.parent.as_ref()).unwrap().clone();
    let inside = |s: &BudgetSnapshot, code: &str| s.items.iter().filter(|i| i.code.starts_with(&format!("{code}."))).count();
    let (pasted, into) = new_row(&holder, ItemKind::Title);
    let s = step(&repo, s, BudgetChange::PasteItem { source: holder.id.clone(), into, parts: Parts::ALL }, "pasted a title with all it holds").await;
    let copy = s.items.iter().find(|i| i.id == pasted).unwrap().code.clone();
    assert_eq!(inside(&s, &copy), inside(&s, &holder.code), "every row inside came along");
    let acus_inside = |s: &BudgetSnapshot, code: &str| s.acus.iter().filter(|row| s.items.iter().any(|i| i.id == row.item_id && i.code.starts_with(&format!("{code}.")))).count();
    assert_eq!(acus_inside(&s, &copy), acus_inside(&s, &holder.code), "and their analyses");
    let s = step(&repo, s, BudgetChange::DeleteItem(pasted), "pasted title deleted").await;
    // Several changes read once, as far as all of them reach.
    let changes = vec![
        BudgetChange::SaveInput { id: peon, name: "Peón".into(), unit: "hh".into(), price: 30. },
        BudgetChange::SaveYield { item: zanja.clone(), productivity: 2., hours: 8. },
        add(&zanja, None, "subcontract", "Encofrado", "m2", 12., 1., 0., 0.),
    ];
    let patched = repo.apply_all_to(&s, changes).await.unwrap();
    let loaded = repo.load().await.unwrap();
    same(&patched, &loaded, "several changes");
    assert!(loaded.items.iter().any(|i| i.unit_cost.get() > 0.), "the budget has costs");
    // Rows read by code range: renames, inserts that shift a level, moves between titles.
    let edit = |s: &BudgetSnapshot, id: &RecordId, code: Option<&str>, name: &str| {
        let row = s.items.iter().find(|i| i.id == *id).unwrap();
        BudgetChange::SaveItem {
            id: Some(id.clone()),
            parent: row.parent.clone(),
            kind: ItemKind::Item,
            code: code.map(str::to_owned),
            name: name.into(),
            unit: row.unit.clone(),
            productivity: row.productivity.get(),
        }
    };
    let code = patched.items.iter().find(|i| i.id == zanja).unwrap().code.clone();
    let change = edit(&patched, &zanja, Some(&code), "Zanja corrida");
    let s = step(&repo, patched, change, "renamed item").await;
    let change = edit(&s, &zanja, None, "Zanja");
    let s = step(&repo, s, change, "renamed item without a code").await;
    let s = step(&repo, s, item(None, Some("01".into()), ItemKind::Title, "Previos"), "title that moves the others down").await;
    let previos = find(&s, "Previos");
    assert_ne!(s.items.iter().find(|i| i.id == title).unwrap().code, "01", "the old title moved down");
    let change = edit(&s, &zanja, Some("01.01"), "Zanja");
    let s = step(&repo, s, change, "item moved to another title").await;
    let s = step(&repo, s, item(Some(previos.clone()), None, ItemKind::Item, "Trazo"), "item at the end of a title").await;
    // Subpartidas: a new one created from the row, its own ACU, reused, a sheet partida as one.
    let sub = |item: &RecordId, sub: Option<RecordId>, name: &str, quantity: f64, waste: f64| BudgetChange::AddSub {
        item: item.clone(),
        sub,
        source: None,
        name: name.into(),
        unit: "m3".into(),
        quantity,
        waste,
    };
    let sub_row = |s: &BudgetSnapshot, item: &RecordId, used: &RecordId| s.subs.iter().find(|row| row.item_id == *item && row.sub_id == *used).unwrap().id.clone();
    let s = step(&repo, s, sub(&zanja, None, "Concreto f'c 175", 0.5, 5.), "new subpartida").await;
    let concreto = s.subitems.iter().find(|i| i.item == "Concreto f'c 175").unwrap().id.clone();
    assert!(s.items.iter().all(|i| i.id != concreto), "a subpartida stays out of the sheet");
    let s = step(&repo, s, add(&concreto, Some(cemento.clone()), "material", "", "", 0., 9., 0., 0.), "subpartida ACU").await;
    let s = step(&repo, s, sub(&muro, None, "concreto F'C 175 ", 1., 0.), "subpartida reused by name").await;
    assert_eq!(s.subitems.len(), 1, "the same name and unit is the same subpartida");
    let s = step(&repo, s, sub(&zanja, Some(muro.clone()), "", 2., 0.), "sheet partida as subpartida").await;
    let cycle = repo.apply_to(&s, sub(&concreto, Some(zanja.clone()), "", 1., 0.)).await.err().unwrap();
    assert!(matches!(cycle, metra_comun::DbError::Rule(metra_comun::Rule::Cycle(_))), "{cycle:?}");
    let deep = repo.apply_to(&s, sub(&concreto, Some(muro.clone()), "", 1., 0.)).await;
    assert!(matches!(deep.err(), Some(metra_comun::DbError::Rule(metra_comun::Rule::Cycle(_)))), "muro already uses concreto");
    let used = repo.apply_to(&s, BudgetChange::DeleteItem(muro.clone())).await.err().unwrap();
    assert!(matches!(used, metra_comun::DbError::Rule(metra_comun::Rule::UsedAsSub(_))), "{used:?}");
    // Costs: each row adds quantity × (1 + waste) × the unit cost of what it uses, nested.
    let unit = |s: &BudgetSnapshot, id: &RecordId| s.items.iter().chain(&s.subitems).find(|i| i.id == *id).unwrap().unit_cost.get();
    let own = |s: &BudgetSnapshot, id: &RecordId| s.acus.iter().filter(|row| row.item_id == *id).map(|row| row.partial_cost.get()).sum::<f64>();
    let close = |a: f64, b: f64| assert!((a - b).abs() < 1e-6, "{a} != {b}");
    close(unit(&s, &concreto), 9. * 40.);
    close(unit(&s, &muro), own(&s, &muro) + unit(&s, &concreto));
    close(unit(&s, &zanja), own(&s, &zanja) + 0.5 * 1.05 * unit(&s, &concreto) + 2. * unit(&s, &muro));
    let row = sub_row(&s, &zanja, &muro);
    let s = step(&repo, s, BudgetChange::SaveSub { id: row.clone(), item: zanja.clone(), quantity: 3., waste: 10. }, "edited subpartida row").await;
    let rename = BudgetChange::SaveItem { id: Some(concreto.clone()), parent: None, kind: ItemKind::Subitem, code: None, name: "Concreto f'c 210".into(), unit: "m3".into(), productivity: 1. };
    let s = step(&repo, s, rename, "renamed subpartida").await;
    let s = step(&repo, s, item(None, None, ItemKind::Subitem, "Mortero"), "new subpartida from the list").await;
    let mortero = s.subitems.iter().find(|i| i.item == "Mortero").unwrap().id.clone();
    assert!(s.items.iter().all(|i| !i.code.is_empty()), "no row of the sheet lost its code");
    let s = step(&repo, s, BudgetChange::DeleteSub(row), "deleted subpartida row").await;
    let row = sub_row(&s, &zanja, &concreto);
    let s = step(&repo, s, BudgetChange::DeleteSub(row), "second deleted row").await;
    let row = sub_row(&s, &muro, &concreto);
    let s = step(&repo, s, BudgetChange::DeleteSub(row), "last caller gone: the subpartida with it").await;
    assert!(s.subitems.iter().all(|i| i.id != concreto), "its last use took it along");
    assert!(s.acus.iter().all(|row| row.item_id != concreto), "with its analysis");
    let s = step(&repo, s, sub(&zanja, Some(mortero.clone()), "", 1., 0.), "subpartida kept for the end").await;
    // Another project's ACU copied with its subpartidas at any depth: the copy is this
    // project's own, priced with this project's inputs, and the source stays as it was.
    session.save_project(None, Project::new("Origen").unwrap()).await.unwrap();
    let origin = session.budget("Origen").await.unwrap();
    let new_sub = |item: &RecordId, sub: Option<RecordId>, name: &str, unit: &str, quantity: f64| BudgetChange::AddSub {
        item: item.clone(),
        sub,
        source: None,
        name: name.into(),
        unit: unit.into(),
        quantity,
        waste: 0.,
    };
    let o = origin.apply(item(None, None, ItemKind::Item, "Vereda")).await.unwrap();
    let vereda = find(&o, "Vereda");
    let o = origin.apply(item(None, None, ItemKind::Item, "Losa maciza")).await.unwrap();
    let losa_origen = find(&o, "Losa maciza");
    origin.apply(add(&losa_origen, None, "material", "Fierro", "kg", 4., 10., 0., 0.)).await.unwrap();
    origin.apply(add(&vereda, None, "labor", "Peón", "hh", 5., 0., 1., 0.)).await.unwrap();
    // Mortero (m2) exists in this project; Concreto 140 and the Arena it uses do not.
    origin.apply(new_sub(&vereda, None, "Mortero", "m2", 0.2)).await.unwrap();
    let o = origin.apply(new_sub(&vereda, None, "Concreto 140", "m3", 0.1)).await.unwrap();
    let concreto_origen = o.subitems.iter().find(|i| i.item == "Concreto 140").unwrap().id.clone();
    origin.apply(add(&concreto_origen, Some(o.inputs.iter().find(|i| i.name == "Peón").unwrap().id.clone()), "labor", "", "", 0., 0., 2., 0.)).await.unwrap();
    origin.apply(add(&concreto_origen, None, "material", "Piedra chancada", "m3", 50., 0.8, 0., 5.)).await.unwrap();
    let o = origin.apply(new_sub(&concreto_origen, None, "Arena gruesa mezcla", "m3", 0.5)).await.unwrap();
    let arena_origen = o.subitems.iter().find(|i| i.item == "Arena gruesa mezcla").unwrap().id.clone();
    let o = origin.apply(add(&arena_origen, None, "material", "Arena gruesa", "m3", 40., 1., 0., 0.)).await.unwrap();
    // Piedra chancada, new to this project, is used by two of the partidas copied below.
    let piedra_origen = o.inputs.iter().find(|i| i.name == "Piedra chancada").unwrap().id.clone();
    let o = origin.apply(add(&arena_origen, Some(piedra_origen), "material", "", "", 0., 0.3, 0., 0.)).await.unwrap();
    let origin_before = (format!("{:?}", o.acus), format!("{:?}", o.subs), format!("{:?}", o.inputs));

    let peon_price = |s: &BudgetSnapshot| s.inputs.iter().find(|i| i.name == "Peón").unwrap().price.get();
    let my_peon = peon_price(&s);
    let s = step(&repo, s, BudgetChange::CopyAcu { item: zanja.clone(), source: vereda.clone() }, "copied ACU with subpartidas").await;
    assert_eq!(peon_price(&s), my_peon, "an input this project has keeps its price");
    let named = |s: &BudgetSnapshot, name: &str| s.subitems.iter().find(|i| i.item == name).map(|i| i.id.clone());
    let concreto = named(&s, "Concreto 140").expect("the subpartida it lacked is copied");
    let arena = named(&s, "Arena gruesa mezcla").expect("and the one that one uses, at any depth");
    assert_eq!(s.subitems.iter().filter(|i| i.item == "Mortero").count(), 1, "the one it had is used as it is");
    assert!(s.subs.iter().any(|row| row.item_id == zanja && row.sub_id == mortero));
    assert!(s.subs.iter().any(|row| row.item_id == zanja && row.sub_id == concreto));
    assert!(s.subs.iter().any(|row| row.item_id == concreto && row.sub_id == arena));
    assert_eq!(s.acus.iter().filter(|row| row.item_id == concreto).count(), 2, "its analysis came along");
    assert_eq!(s.acus.iter().filter(|row| row.item_id == arena).count(), 2);
    assert_eq!(s.inputs.iter().filter(|i| i.name == "Piedra chancada").count(), 1, "one new input for both partidas");
    let piedra = s.inputs.iter().find(|i| i.name == "Piedra chancada").expect("a new input of this project");
    assert_eq!(piedra.price.get(), 50., "starting from the source's price");
    let piedra = piedra.id.clone();
    // The copy is ours: changing it leaves the other project as it was.
    let row = row_of(&s, &concreto, &piedra);
    let s = step(&repo, s, BudgetChange::SaveAcu { id: Some(row), item: concreto.clone(), input: piedra, quantity: 2., crew: 0., waste: 0. }, "copied ACU edited").await;
    let o = origin.load().await.unwrap();
    assert_eq!((format!("{:?}", o.acus), format!("{:?}", o.subs), format!("{:?}", o.inputs)), origin_before, "the source is intact");
    // Copying it into the Mortero it uses would close a cycle.
    let cycle = repo.apply_to(&s, BudgetChange::CopyAcu { item: mortero.clone(), source: vereda.clone() }).await.err().unwrap();
    assert!(matches!(cycle, metra_comun::DbError::Rule(metra_comun::Rule::CycleCopy { .. })), "{cycle:?}");
    // A subpartida created from another project's partida starts as a copy of its analysis.
    let from_catalog = BudgetChange::AddSub { item: muro.clone(), sub: None, source: Some(losa_origen.clone()), name: "Losa maciza".into(), unit: "m2".into(), quantity: 0.5, waste: 0. };
    let s = step(&repo, s, from_catalog, "subpartida copied from another project").await;
    let losa_copy = named(&s, "Losa maciza").unwrap();
    assert_eq!(s.acus.iter().filter(|row| row.item_id == losa_copy).count(), 1);
    assert!(s.subs.iter().any(|row| row.item_id == muro && row.sub_id == losa_copy));
    // Renamed in place, while a row still uses it.
    let rename = BudgetChange::SaveItem { id: Some(losa_copy.clone()), parent: None, kind: ItemKind::Subitem, code: None, name: "Losa maciza e=0.20".into(), unit: "m2".into(), productivity: 1. };
    let s = step(&repo, s, rename, "copied subpartida renamed").await;
    // Its only row deleted: nothing else uses it, so it leaves the project.
    let row = sub_row(&s, &muro, &losa_copy);
    let s = step(&repo, s, BudgetChange::DeleteSub(row), "copied subpartida row deleted").await;
    assert!(s.subitems.iter().all(|item| item.id != losa_copy), "an unused subpartida leaves with its last row");
    // Picked by its catalog name (no analysis read for the list): the largest analysis of that
    // partida in any project is copied when it is added.
    let catalog: Option<RecordId> = {
        let conn = session.scoped_conn().await.unwrap();
        conn.sql("SELECT catalog FROM project_item WHERE id = :id").bind("id", &losa_origen).one::<Option<RecordId>>().await.unwrap().flatten()
    };
    let by_name = BudgetChange::AddSub { item: muro.clone(), sub: None, source: catalog, name: "Losa maciza".into(), unit: "m2".into(), quantity: 0.5, waste: 0. };
    let s = step(&repo, s, by_name, "subpartida copied from a catalog name").await;
    let losa = named(&s, "Losa maciza").unwrap();
    assert_ne!(losa, losa_copy, "the renamed copy is another partida now");
    assert_eq!(s.acus.iter().filter(|row| row.item_id == losa).count(), 1, "the origin's analysis");
    let row = sub_row(&s, &muro, &losa);
    let s = step(&repo, s, BudgetChange::DeleteSub(row), "catalog subpartida row deleted").await;
    // Two code moves in one batch: the second one's rows may have moved, so all are read.
    let changes = vec![BudgetChange::DeleteItem(find(&s, "Trazo")), item(None, Some("01.01".into()), ItemKind::Item, "Limpieza")];
    let patched = repo.apply_all_to(&s, changes).await.unwrap();
    same(&patched, &repo.load().await.unwrap(), "two code moves");
    // A deleted title takes its partidas and their ACU rows.
    let s = step(&repo, patched, BudgetChange::DeleteItem(title), "deleted title").await;
    let s = step(&repo, s, BudgetChange::DeleteItem(previos), "deleted first title").await;
    assert!(s.items.is_empty());
    assert!(s.acus.iter().all(|row| s.subitems.iter().any(|i| i.id == row.item_id)), "only subpartidas keep an ACU");
    // The partidas that used them left; subpartidas stay to be used again, with their own rows.
    assert!(!s.subitems.is_empty());
    assert!(s.subs.iter().all(|row| s.subitems.iter().any(|i| i.id == row.item_id)));

    // Gastos generales: their changes read back only them, and the project's term (saved with
    // the project) reaches the budget's next read.
    use metra_presupuesto::{OverheadKind::*, OverheadPlace, OverheadSection::*};
    let line = |id: Option<RecordId>, section, at: Option<i64>, kind, name: &str, months: Option<f64>| BudgetChange::SaveOverhead {
        id,
        section,
        at,
        kind,
        name: name.into(),
        unit: "mes".into(),
        quantity: 1.,
        months,
        share: 100.,
        price: 9000.,
    };
    let names = |s: &BudgetSnapshot| s.overhead.rows.iter().map(|row| row.name.clone()).collect::<Vec<_>>();
    let overhead = |s: &BudgetSnapshot, name: &str| s.overhead.rows.iter().find(|row| row.name == name).unwrap().id.clone();
    assert_eq!(format!("{:?}", s.overhead.rows), "[]");
    let s = step(&repo, s, line(None, Variable, None, Title, "Personal", None), "overhead title").await;
    let s = step(&repo, s, line(None, Variable, None, Row, "Residente", None), "overhead row last").await;
    let s = step(&repo, s, line(None, Variable, Some(1), Row, "Asistente", Some(2.)), "overhead row inserted").await;
    assert_eq!(names(&s), ["Personal", "Asistente", "Residente"], "the insert moved the rest down");
    let residente = overhead(&s, "Residente");
    let s = step(&repo, s, line(Some(residente.clone()), Variable, None, Row, "Residente de obra", Some(3.)), "overhead row edited").await;
    let up = s.overhead.sheet().moved(&residente, true).unwrap();
    let s = step(&repo, s, BudgetChange::MoveOverheads(up), "overhead row moved up").await;
    assert_eq!(names(&s), ["Personal", "Residente de obra", "Asistente"]);
    let s = step(&repo, s, line(None, Variable, None, Row, "Guardián", None), "overhead row on the term").await;
    let s = step(&repo, s, line(None, Fixed, None, Row, "Licitación", None), "fixed overhead").await;
    assert_eq!(names(&s), ["Licitación", "Personal", "Residente de obra", "Asistente", "Guardián"], "fixed first");
    assert_eq!(s.overhead.sheet().total, 9000. + 27000. + 18000., "no term yet: the guard waits for one");
    let mut project = Project::new("Parcial").unwrap();
    project.term_days = Some(180);
    session.save_project(Some("Parcial".into()), project).await.unwrap();
    let s = repo.load().await.unwrap();
    assert_eq!(s.overhead.term_days, Some(180));
    assert_eq!(s.overhead.sheet().total, 9000. + 27000. + 18000. + 6. * 9000., "180 days: 6 months");
    // A title moves with its rows, past the whole title before it.
    let s = step(&repo, s, line(None, Variable, None, Title, "Oficina", None), "second overhead title").await;
    let s = step(&repo, s, line(None, Variable, None, Row, "Alquiler", Some(1.)), "its row").await;
    let up = s.overhead.sheet().moved(&overhead(&s, "Oficina"), true).unwrap();
    let s = step(&repo, s, BudgetChange::MoveOverheads(up), "overhead title moved with its rows").await;
    assert_eq!(names(&s), ["Licitación", "Oficina", "Alquiler", "Personal", "Residente de obra", "Asistente", "Guardián"]);
    let stale = BudgetChange::MoveOverheads(vec![OverheadPlace { id: overhead(&s, "Licitación"), position: 5 }, OverheadPlace { id: overhead(&s, "Alquiler"), position: 0 }]);
    let error = repo.apply_to(&s, stale).await.err().expect("refused");
    assert!(matches!(error, metra_comun::DbError::Rule(metra_comun::Rule::Changed(metra_comun::rule::Edited::OverheadRows))), "lines of two sections never trade: {error:?}");
    let title = s.overhead.block(&overhead(&s, "Personal"));
    assert_eq!(title.len(), 4, "the title holds its rows");
    let s = step(&repo, s, BudgetChange::DeleteOverheads(title), "overhead title deleted").await;
    assert_eq!(names(&s), ["Licitación", "Oficina", "Alquiler"]);
    let refused = repo.apply_to(&s, line(None, Fixed, None, Row, "Seguro", Some(-1.))).await.err().unwrap();
    assert!(matches!(refused, metra_comun::DbError::Rule(metra_comun::Rule::Negative)), "{refused:?}");
    // Pie de presupuesto: lines read back alone; amounts computed from CD, GG and the lines above.
    use metra_presupuesto::FooterMethod;
    let pie = |id: Option<RecordId>, at: Option<i64>, alias: &str, method, value: f64, formula: &str| BudgetChange::SaveFooter {
        id,
        at,
        alias: alias.into(),
        name: alias.into(),
        method,
        value,
        formula: formula.into(),
        highlight: alias == "TOTAL",
        index: None,
    };
    let s = step(&repo, s, pie(None, None, "gg", FooterMethod::Overhead, 0., ""), "footer from the overheads").await;
    let s = step(&repo, s, pie(None, None, "TOTAL", FooterMethod::Formula, 0., "CD + GG + UT"), "footer formula").await;
    let s = step(&repo, s, pie(None, Some(1), "UT", FooterMethod::Percent, 10., "CD"), "footer line inserted").await;
    let aliases = |s: &BudgetSnapshot| s.footer.iter().map(|row| row.alias.clone()).collect::<Vec<_>>();
    assert_eq!(aliases(&s), ["GG", "UT", "TOTAL"], "stored upper case, the insert moved TOTAL down");
    let direct = s.totals().1;
    let total = s.footer().total();
    assert_eq!(s.overhead.total(), 9000. + 9000., "Licitación and a month of Alquiler");
    assert!((total - (direct + s.overhead.total() + direct * 0.1)).abs() < 0.011, "{total}: CD + GG + 10 % CD");
    let ut = s.footer.iter().find(|row| row.alias == "UT").unwrap().id.clone();
    let s = step(&repo, s, pie(Some(ut.clone()), None, "UT", FooterMethod::Manual, 500., "ignored"), "footer line edited").await;
    let edited = s.footer.iter().find(|row| row.id == ut).unwrap();
    assert_eq!((edited.method(), edited.formula.as_str()), (FooterMethod::Manual, ""), "a manual line keeps no formula");
    let gg = s.footer[0].id.clone();
    let s = step(&repo, s, BudgetChange::SwapFooter { first: gg, second: ut.clone() }, "footer lines swapped").await;
    assert_eq!(aliases(&s), ["UT", "GG", "TOTAL"]);
    let s = step(&repo, s, pie(None, None, "IGV", FooterMethod::Percent, 18., "TOTAL"), "a repeated variable later").await;
    let bad = repo.apply_to(&s, pie(None, None, "X", FooterMethod::Formula, 0., "CD +")).await.err().unwrap();
    assert!(matches!(bad, metra_comun::DbError::Rule(metra_comun::Rule::FormulaMissingValue)), "{bad:?}");
    let bad = repo.apply_to(&s, pie(None, None, "CD", FooterMethod::Manual, 1., "")).await.err().unwrap();
    assert!(matches!(bad, metra_comun::DbError::Rule(metra_comun::Rule::AliasDirectCost)), "{bad:?}");
    // Several lines leave in one change.
    let s = step(&repo, s, pie(None, None, "DSC", FooterMethod::Manual, -100., ""), "a discount").await;
    let gone: Vec<_> = s.footer.iter().filter(|row| ["IGV", "DSC"].contains(&row.alias.as_str())).map(|row| row.id.clone()).collect();
    assert_eq!(gone.len(), 2);
    let s = step(&repo, s, BudgetChange::DeleteFooters(gone), "footer lines deleted together").await;
    assert_eq!(aliases(&s), ["UT", "GG", "TOTAL"]);
    // Templates: this pie saved for every project, used by another one that changes its copy.
    let save = |name: &str| BudgetChange::SaveFooterTemplate { name: name.into() };
    let s = step(&repo, s, save("Contrata"), "pie saved as a template").await;
    assert_eq!(s.footer_templates.iter().map(|t| (t.name.as_str(), t.lines)).collect::<Vec<_>>(), [("Contrata", 3)]);
    let s = step(&repo, s, save(" Contrata "), "template saved again under its name").await;
    assert_eq!(s.footer_templates.len(), 1, "the same name replaces it");
    assert_eq!(s.footer_templates[0].aliases, ["UT", "GG", "TOTAL"]);
    assert_eq!(s.footer_templates[0].preview(), "CD · UT · GG · TOTAL");
    let rename = BudgetChange::RenameFooterTemplate { template: s.footer_templates[0].id.clone(), name: " Contrata 2026 ".into() };
    let s = step(&repo, s, rename, "template renamed").await;
    assert_eq!(s.footer_templates[0].name, "Contrata 2026");
    session.save_project(None, Project::new("Directa").unwrap()).await.unwrap();
    let other = session.budget("Directa").await.unwrap();
    let o = other.load().await.unwrap();
    assert!(o.footer.is_empty(), "a new project has only CD");
    let empty = other.apply_to(&o, save("Vacía")).await.err().unwrap();
    assert!(matches!(empty, metra_comun::DbError::Rule(metra_comun::Rule::FooterHasNoLines)), "{empty:?}");
    let template = o.footer_templates[0].id.clone();
    let o = other.apply_to(&o, BudgetChange::ApplyFooterTemplate { template: template.clone(), replace: false }).await.unwrap();
    same(&o, &other.load().await.unwrap(), "template applied");
    assert_eq!(aliases(&o), aliases(&s), "the template's lines, in order");
    let line = o.footer[0].clone();
    let o = other.apply_to(&o, pie(Some(line.id.clone()), None, &line.alias, FooterMethod::Manual, 1., "")).await.unwrap();
    let stored: Vec<f64> = {
        let conn = session.scoped_conn().await.unwrap();
        let raw: String = conn.sql("SELECT lines FROM footer_template WHERE id = :id").bind("id", &template).one().await.unwrap().unwrap_or_default();
        let lines: Vec<serde_json::Value> = serde_json::from_str(&raw).unwrap();
        lines.into_iter().map(|line| line["value"].as_f64().unwrap()).collect()
    };
    assert_eq!(stored, [500., 0., 0.], "the template stays as it was saved");
    assert_eq!(repo.load().await.unwrap().footer[0].value(), 500., "and so does the first project");
    let o = other.apply_to(&o, BudgetChange::ApplyFooterTemplate { template: template.clone(), replace: true }).await.unwrap();
    assert_eq!((o.footer.len(), o.footer[0].value()), (3, 500.), "replaced by the template again");
    let s = step(&repo, s, BudgetChange::DeleteFooterTemplate(template), "template deleted").await;
    assert!(s.footer_templates.is_empty());
    assert_eq!(other.load().await.unwrap().footer.len(), 3, "pies it was applied to stay");
    // The other project's view still held the template list: reload it, as the view does on its next read.
    let o = other.load().await.unwrap();
    // Gastos generales copied from another project: listed with their line count, appended a
    // gap after this project's lines or in their place; never from the project itself.
    let sources = other.overhead_sources().await.unwrap();
    assert_eq!(sources.iter().map(|source| (source.name.as_str(), source.lines)).collect::<Vec<_>>(), [("Parcial", 3)]);
    let copy = |replace| BudgetChange::CopyOverheads { from: s.project.clone(), replace };
    let o = other.apply_to(&o, copy(false)).await.unwrap();
    same(&o, &other.load().await.unwrap(), "overheads copied");
    assert_eq!(names(&o), names(&s), "in their order");
    let o = other.apply_to(&o, copy(false)).await.unwrap();
    assert_eq!(o.overhead.rows.len(), 6, "appended after the first copy");
    let o = other.apply_to(&o, copy(true)).await.unwrap();
    same(&o, &other.load().await.unwrap(), "overheads replaced");
    assert_eq!(names(&o), names(&s), "replaced");
    let itself = repo.apply_to(&s, copy(false)).await.err().unwrap();
    assert!(matches!(itself, metra_comun::DbError::Rule(metra_comun::Rule::CopySameProject)), "{itself:?}");
    // Overhead templates: saved once for every project, renamed, applied, and deleted.
    let save_ov = |name: &str| BudgetChange::SaveOverheadTemplate { name: name.into() };
    let s = step(&repo, s, save_ov("Obra Pública"), "overheads saved as a template").await;
    assert_eq!(s.overhead_templates.iter().map(|t| (t.name.as_str(), t.lines)).collect::<Vec<_>>(), [("Obra Pública", 3)]);
    let s = step(&repo, s, save_ov(" Obra Pública "), "overhead template saved again under its name").await;
    assert_eq!(s.overhead_templates.len(), 1, "the same name replaces it");
    let ov_template = s.overhead_templates[0].id.clone();
    let s = step(&repo, s, BudgetChange::RenameOverheadTemplate { template: ov_template.clone(), name: " Obra 2026 ".into() }, "overhead template renamed").await;
    assert_eq!(s.overhead_templates[0].name, "Obra 2026");
    let o = other.load().await.unwrap();
    let o = other.apply_to(&o, BudgetChange::ApplyOverheadTemplate { template: ov_template.clone(), replace: true }).await.unwrap();
    same(&o, &other.load().await.unwrap(), "overhead template applied");
    assert_eq!(names(&o), names(&s));
    let s = step(&repo, s, BudgetChange::DeleteOverheadTemplate(ov_template), "overhead template deleted").await;
    assert!(s.overhead_templates.is_empty());
    assert_eq!(other.load().await.unwrap().overhead.rows.len(), 3, "overheads applied from template stay");
    session.remove_project("Directa").await.unwrap();
    // A deleted project takes them along.
    session.remove_project("Parcial").await.unwrap();
    let conn = session.scoped_conn().await.unwrap();
    for table in ["project_overhead", "project_footer"] {
        let left: Vec<RecordId> = conn.sql(format!("SELECT id FROM {table}")).all().await.unwrap();
        assert!(left.is_empty(), "{table}: {left:?}");
    }
}
