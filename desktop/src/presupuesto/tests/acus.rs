//! The ACU tab: what its menu does to an input in several partidas at once. The window and its
//! helpers are the ones of `tests.rs`.

use super::*;
use crate::presupuesto::pick_items::Pick;

/// «Cambiar el insumo ▸ En partidas seleccionadas»: another input takes its place in each
/// partida picked, which keeps its own quantity; the one it started from takes what was typed,
/// and the input nobody uses any more leaves the project.
#[gpui_kit::test]
fn an_input_is_changed_in_the_partidas_picked(cx: &mut TestAppContext) {
    let window = open_with(cx, "Vista cambio", "Item,Partida,Unidad,Metrado\n1,Obra,,\n1.1,Muro,m3,2\n1.2,Piso,m2,3\n");
    let material = RecordId::new("input_type", "material");
    let add = |item: RecordId, name: &str, price: f64, quantity: f64| BudgetChange::AddAcu {
        item,
        input: None,
        kind: material.clone(),
        name: name.to_owned(),
        unit: "bls".to_owned(),
        price,
        quantity,
        crew: 0.,
        waste: 0.,
        index: None,
    };
    let (muro, piso) = (select_code(cx, window, "01.01"), select_code(cx, window, "01.02"));
    update(cx, window, |budget, _, cx| budget.run_all(vec![add(muro.clone(), "Cemento", 30., 2.), add(piso.clone(), "Cemento", 30., 5.)], cx));
    wait(cx, window);
    assert_eq!((item_named(cx, window, "Muro").1, item_named(cx, window, "Piso").1), (60., 150.));

    // Cal at 10 takes Cemento's place, typed with 3 in Muro's add row.
    let changes = window
        .read_with(cx, |budget, _| {
            let snapshot = &budget.snapshot;
            let row = snapshot.acu_rows(&muro).next().unwrap().id.clone();
            let pick = Pick::Swap { row, with: Box::new(add(muro.clone(), "Cal", 10., 3.)) };
            [&muro, &piso].into_iter().flat_map(|id| pick.changes(snapshot, snapshot.item(id).unwrap(), 0., false)).collect::<Vec<_>>()
        })
        .unwrap();
    assert_eq!(changes.len(), 4, "a new row and the old one out, in each partida");
    update(cx, window, |budget, _, cx| budget.run_all(changes, cx));
    wait(cx, window);
    assert_eq!((item_named(cx, window, "Muro").1, item_named(cx, window, "Piso").1), (30., 50.));
    let names = window.read_with(cx, |budget, _| budget.snapshot.inputs.iter().map(|input| input.name.clone()).collect::<Vec<_>>()).unwrap();
    assert_eq!(names, ["Cal"], "Cemento left with its last row");
    draw(cx, window);
}
