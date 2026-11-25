//! Insumos: several inputs picked with the mouse and deleted together. The window and its
//! helpers are the ones of `tests.rs`.

use super::*;

/// Inputs picked with Ctrl+click or a drag leave together behind one dialog: the ACU rows that
/// use them go with them, in every partida, and the one never used too.
#[gpui_kit::test]
fn picked_inputs_are_deleted_with_their_acu_rows(cx: &mut TestAppContext) {
    let window = open_with(cx, "Vista insumos marcas", "Item,Partida,Unidad,Metrado\n1,Obra,,\n1.1,Muro,m3,2\n1.2,Piso,m2,3\n");
    let material = RecordId::new("input_type", "material");
    let add = |item: RecordId, name: &str, price: f64| BudgetChange::AddAcu {
        item,
        input: None,
        kind: material.clone(),
        name: name.to_owned(),
        unit: "bls".to_owned(),
        price,
        quantity: 1.,
        crew: 0.,
        waste: 0.,
        index: None,
    };
    let (muro, piso) = (select_code(cx, window, "01.01"), select_code(cx, window, "01.02"));
    let unused = BudgetChange::CreateInput { name: "Yeso".to_owned(), unit: "bls".to_owned(), kind: material.clone(), price: 5., index: None };
    let changes = vec![add(muro.clone(), "Cemento", 30.), add(piso, "Cemento", 30.), add(muro, "Arena", 10.), unused];
    update(cx, window, |budget, _, cx| budget.run_all(changes, cx));
    wait(cx, window);
    assert_eq!((item_named(cx, window, "Muro").1, item_named(cx, window, "Piso").1), (40., 30.));
    show(cx, window, Module::Inputs);
    let picked = |cx: &mut TestAppContext| {
        window
            .read_with(cx, |budget, _| {
                let mut names: Vec<String> = budget.inputs_page.marks.rows.iter().filter_map(|id| budget.snapshot.input(id)).map(|input| input.name.clone()).collect();
                names.sort();
                names
            })
            .unwrap()
    };

    click(cx, window, "input-Arena", 1);
    assert_eq!(picked(cx), ["Arena"]);
    assert!(window.read_with(cx, |budget, _| budget.editor.is_none()).unwrap(), "a click only picks");
    // Ctrl adds the other two; a drag between two of them picks those on the way.
    ctrl_click(cx, window, "input-Cemento");
    ctrl_click(cx, window, "input-Yeso");
    assert_eq!(picked(cx), ["Arena", "Cemento", "Yeso"]);
    ctrl_click(cx, window, "input-Arena");
    assert_eq!(picked(cx), ["Cemento", "Yeso"]);
    drag(cx, window, "input-Cemento", &["input-Yeso"]);
    assert!(picked(cx).contains(&"Cemento".to_owned()) && picked(cx).contains(&"Yeso".to_owned()));
    update(cx, window, |budget, _, _| budget.inputs_page.marks.clear());
    ctrl_click(cx, window, "input-Cemento");
    ctrl_click(cx, window, "input-Yeso");

    let yeso = window.read_with(cx, |budget, _| budget.inputs_page.marks.rows[1].clone()).unwrap();
    update(cx, window, |budget, window, cx| budget.delete_inputs(&yeso, window, cx));
    keys(cx, window, "enter");
    wait(cx, window);
    let (names, rows) = window.read_with(cx, |budget, _| (budget.snapshot.inputs.iter().map(|input| input.name.clone()).collect::<Vec<_>>(), budget.snapshot.acus.len())).unwrap();
    assert_eq!((names, rows), (vec!["Arena".to_owned()], 1), "Cemento left both partidas, Yeso the project");
    assert_eq!((item_named(cx, window, "Muro").1, item_named(cx, window, "Piso").1), (10., 0.));
    assert!(picked(cx).is_empty());
    draw(cx, window);
}
