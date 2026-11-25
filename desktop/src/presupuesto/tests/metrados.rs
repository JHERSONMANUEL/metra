//! The Metrados tab: the steel sheet, the bars catalog and the template that switches a partida
//! between rows and bars. The window and its helpers are the ones of `tests.rs`.

use super::*;

/// The metrado de acero of a partida: chosen while it has no rows, a group of bars typed with
/// the catalog's values, hooks checked and another bar picked, the catalog edited, and the row
/// removed through its dialog. The partida's metrado is the kilos of its bars at every step.
#[gpui_kit::test]
fn a_partida_is_measured_as_steel(cx: &mut TestAppContext) {
    let window = open_with(cx, "Vista acero", "Item,Partida,Unidad,Metrado\n1,Obra,,\n1.1,Acero fy=4200,kg,\n");
    click(cx, window, "row-01.01", 1);
    update(cx, window, |budget, _, cx| {
        budget.detail.tab = Tab::Measurements;
        cx.notify();
    });
    draw(cx, window);
    // «Metrar como acero»: the sheet of bars takes the place of the measurement rows.
    update(cx, window, |budget, _, cx| {
        budget.metrados.steel = true;
        cx.notify();
    });
    draw(cx, window);

    // A new row starts with the catalog's 1/2": its weight, hook and splice are filled in.
    update(cx, window, |budget, window, cx| budget.edit(Edit::Steel(None), window, cx));
    draw(cx, window);
    assert_eq!(fields(cx, window), crate::presupuesto::metrados::steel::ROW_FIELDS);
    let typed_in = |cx: &mut TestAppContext, label: &str| window.read_with(cx, |budget, cx| budget.editor.as_ref().unwrap().field(label).unwrap().read(cx).value().to_string()).unwrap();
    assert_eq!((typed_in(cx, "steel.weight"), typed_in(cx, "steel.hook_length"), typed_in(cx, "steel.splice_length")), ("0.994".into(), "0.15".into(), "0.51".into()));
    type_in(cx, window, "budget.description", "Zapata Z-1");
    type_in(cx, window, "steel.similar", "3");
    type_in(cx, window, "steel.count", "8");
    type_in(cx, window, "steel.length", "2.4");
    draw(cx, window);
    keys(cx, window, "enter");
    wait(cx, window);
    // 3 × 8 × 2.40 m × 0.994 kg/m.
    assert_eq!(quantity(cx, window, "01.01"), 57.25);

    // The row again: another bar brings its own values, and its two hooks now count.
    update(cx, window, |budget, window, cx| budget.edit(Edit::Steel(Some(0)), window, cx));
    update(cx, window, |budget, window, cx| {
        let bar = budget.snapshot.steel_bars.iter().find(|bar| bar.name == "3/8\"").unwrap().id.clone();
        budget.pick_bar(&bar, window, cx);
        budget.editor.as_mut().unwrap().steel.as_mut().unwrap().hooks = true;
    });
    draw(cx, window);
    assert_eq!(typed_in(cx, "steel.weight"), "0.56");
    save(cx, window);
    // 3 × 8 × (2.40 + 2 × 0.11) m × 0.56 kg/m.
    assert_eq!(quantity(cx, window, "01.01"), 35.21);
    draw(cx, window);

    // The catalog, in place of the metrado: a bar without a weight takes its nominal one.
    update(cx, window, |budget, window, cx| {
        budget.metrados.bars = true;
        budget.edit(Edit::Bar(None), window, cx);
    });
    draw(cx, window);
    assert_eq!(fields(cx, window), crate::presupuesto::metrados::steel::BAR_FIELDS);
    type_in(cx, window, "steel.bar_name", "16 mm");
    type_in(cx, window, "steel.diameter", "16");
    keys(cx, window, "enter");
    wait(cx, window);
    let weight = window.read_with(cx, |budget, _| budget.snapshot.steel_bars.iter().find(|bar| bar.name == "16 mm").map(|bar| bar.weight.get())).unwrap();
    assert_eq!(weight, Some(1.58));
    // The metrado made with the catalog as it was stays as it is.
    assert_eq!(quantity(cx, window, "01.01"), 35.21);
    update(cx, window, |budget, _, cx| {
        budget.metrados.bars = false;
        cx.notify();
    });
    draw(cx, window);
}

/// Choosing the steel template on a partida with rows asks once: accepting clears the rows and
/// leaves the steel sheet open, without choosing it a second time.
#[gpui_kit::test]
fn the_steel_template_opens_after_clearing_the_rows(cx: &mut TestAppContext) {
    let window = open_with(
        cx,
        "Vista acero plantilla",
        "Item,Partida,Unidad,Metrado
1,Obra,,
1.1,Acero fy=4200,kg,
",
    );
    click(cx, window, "row-01.01", 1);
    update(cx, window, |budget, window, cx| {
        budget.detail.tab = Tab::Measurements;
        budget.edit(Edit::Measurement(None), window, cx);
    });
    type_in(cx, window, "budget.count", "4");
    save(cx, window);
    assert_eq!(quantity(cx, window, "01.01"), 4.);

    update(cx, window, |budget, window, cx| budget.start_steel(window, cx));
    assert!(!window.read_with(cx, |budget, _| budget.metrados.steel).unwrap(), "nothing changes until the dialog is accepted");
    keys(cx, window, "enter");
    wait(cx, window);
    assert_eq!(quantity(cx, window, "01.01"), 0.);
    assert!(window.read_with(cx, |budget, _| budget.metrados.steel).unwrap(), "the steel sheet is open");
    draw(cx, window);
}

/// Removing the bars asks first; the partida, empty again, can be measured by rows.
#[gpui_kit::test]
fn removing_the_bars_frees_the_partida(cx: &mut TestAppContext) {
    let window = open_with(cx, "Vista acero vacío", "Item,Partida,Unidad,Metrado\n1,Obra,,\n1.1,Acero fy=4200,kg,\n");
    click(cx, window, "row-01.01", 1);
    update(cx, window, |budget, window, cx| {
        budget.detail.tab = Tab::Measurements;
        budget.metrados.steel = true;
        budget.edit(Edit::Steel(None), window, cx);
    });
    type_in(cx, window, "steel.length", "6");
    save(cx, window);
    assert_eq!(quantity(cx, window, "01.01"), 5.96);

    update(cx, window, |budget, window, cx| budget.remove_steel(0, window, cx));
    keys(cx, window, "enter");
    wait(cx, window);
    assert_eq!(quantity(cx, window, "01.01"), 0.);
    // «Metrar por medidas» is offered again, and a measurement row is taken.
    draw(cx, window);
    update(cx, window, |budget, window, cx| {
        budget.metrados.steel = false;
        budget.edit(Edit::Measurement(None), window, cx);
    });
    type_in(cx, window, "budget.count", "4");
    save(cx, window);
    assert_eq!(quantity(cx, window, "01.01"), 4.);
}

/// Rows of a metrado picked with the mouse leave in one change, by rows and as steel.
#[gpui_kit::test]
fn picked_rows_of_a_metrado_are_removed_together(cx: &mut TestAppContext) {
    let window = open_with(cx, "Vista metrado marcas", "Item,Partida,Unidad,Metrado\n1,Obra,,\n1.1,Muro,m3,2\n1.2,Acero,kg,\n");
    let picked = |cx: &mut TestAppContext| window.read_with(cx, |budget, _| budget.metrados.marks.rows.clone()).unwrap();

    // Muro: the imported 2 and rows of 3, 4 and 5.
    click(cx, window, "row-01.01", 1);
    update(cx, window, |budget, _, cx| {
        budget.detail.tab = Tab::Measurements;
        cx.notify();
    });
    for count in ["3", "4", "5"] {
        update(cx, window, |budget, window, cx| budget.edit(Edit::Measurement(None), window, cx));
        type_in(cx, window, "budget.count", count);
        save(cx, window);
    }
    assert_eq!(quantity(cx, window, "01.01"), 14.);
    click(cx, window, "measure-0", 1);
    assert_eq!(picked(cx), [0]);
    assert!(window.read_with(cx, |budget, _| budget.editor.is_none()).unwrap(), "a click only picks");
    ctrl_click(cx, window, "measure-2");
    assert_eq!(picked(cx), [0, 2]);
    // A row that is not picked leaves alone; the picked ones, together.
    update(cx, window, |budget, window, cx| budget.remove_measurement(3, window, cx));
    keys(cx, window, "enter");
    wait(cx, window);
    assert_eq!(quantity(cx, window, "01.01"), 9.);
    assert!(picked(cx).is_empty(), "the places changed");
    drag(cx, window, "measure-1", &["measure-2"]);
    assert_eq!(picked(cx), [1, 2]);
    update(cx, window, |budget, window, cx| budget.remove_measurement(1, window, cx));
    keys(cx, window, "enter");
    wait(cx, window);
    assert_eq!(quantity(cx, window, "01.01"), 2.);

    // Acero: three groups of one 6 m bar of 1/2", 5.96 kg each.
    click(cx, window, "row-01.02", 1);
    for _ in 0..3 {
        update(cx, window, |budget, window, cx| {
            budget.metrados.steel = true;
            budget.edit(Edit::Steel(None), window, cx);
        });
        type_in(cx, window, "steel.length", "6");
        save(cx, window);
    }
    assert_eq!(quantity(cx, window, "01.02"), 17.88);
    drag(cx, window, "steel-2", &["steel-1"]);
    assert_eq!(picked(cx), [1, 2], "upwards too, in the order drawn");
    update(cx, window, |budget, window, cx| budget.remove_steel(2, window, cx));
    keys(cx, window, "enter");
    wait(cx, window);
    assert_eq!(quantity(cx, window, "01.02"), 5.96);
    draw(cx, window);
}
