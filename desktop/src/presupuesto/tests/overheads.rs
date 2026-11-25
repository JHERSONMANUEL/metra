//! Gastos generales: several lines picked with the mouse and deleted together. The window and
//! its helpers are the ones of `tests.rs`.

use super::*;

/// A click picks a line and a double click edits it; Ctrl+click and a drag pick several, and
/// deleting one of them deletes them all in one change: a heading takes what it holds.
#[gpui_kit::test]
fn picked_overhead_lines_are_deleted_together(cx: &mut TestAppContext) {
    let window = open(cx, "Vista GG marcas");
    let line = |kind, name: &str| BudgetChange::SaveOverhead {
        id: None,
        section: OverheadSection::Variable,
        at: None,
        kind,
        name: name.to_owned(),
        unit: "mes".to_owned(),
        quantity: 1.,
        months: None,
        share: 100.,
        price: 100.,
    };
    let (title, row) = (OverheadKind::Title, OverheadKind::Row);
    let lines = vec![line(title, "Personal"), line(row, "Residente"), line(row, "Asistente"), line(title, "Oficina"), line(row, "Alquiler"), line(row, "Internet")];
    update(cx, window, |budget, _, cx| budget.run_all(lines, cx));
    wait(cx, window);
    show(cx, window, Module::Overheads);
    let names = |cx: &mut TestAppContext| window.read_with(cx, |budget, _| budget.snapshot.overhead.rows.iter().map(|row| row.name.clone()).collect::<Vec<_>>()).unwrap();
    let picked = |cx: &mut TestAppContext| {
        window
            .read_with(cx, |budget, _| {
                let name = |id: &RecordId| budget.snapshot.overhead.row(id).map(|row| row.name.clone());
                budget.overheads.marks.rows.iter().filter_map(name).collect::<Vec<_>>()
            })
            .unwrap()
    };

    // 2.1 Personal holds 2.1.1 and 2.1.2; 2.2 Oficina holds 2.2.1 and 2.2.2.
    click(cx, window, "overhead-2.1.1", 1);
    assert_eq!(picked(cx), ["Residente"]);
    assert!(window.read_with(cx, |budget, _| budget.editor.is_none()).unwrap(), "a click only picks");
    click(cx, window, "overhead-2.1.1", 2);
    assert_eq!(fields(cx, window).len(), 6, "a double click edits the row");
    update(cx, window, |budget, _, cx| budget.cancel_edit(cx));

    ctrl_click(cx, window, "overhead-2.2.2");
    assert_eq!(picked(cx), ["Residente", "Internet"]);
    ctrl_click(cx, window, "overhead-2.2.2");
    assert_eq!(picked(cx), ["Residente"]);

    // Dragging down to the next title picks the rows on the way; back up, fewer.
    drag(cx, window, "overhead-2.1.1", &["overhead-2.1.2", "overhead-2.2", "overhead-2.1.2"]);
    assert_eq!(picked(cx), ["Residente", "Asistente"]);
    drag(cx, window, "overhead-2.1.1", &["overhead-2.1.2", "overhead-2.2"]);
    assert_eq!(picked(cx), ["Residente", "Asistente", "Oficina"]);

    // One of the three: the two rows and the title with its two rows leave, behind one dialog.
    let asistente = window.read_with(cx, |budget, _| budget.overheads.marks.rows[1].clone()).unwrap();
    update(cx, window, |budget, window, cx| budget.delete_overhead(&asistente, window, cx));
    keys(cx, window, "escape");
    cx.run_until_parked();
    assert_eq!(names(cx).len(), 6, "cancelled");
    update(cx, window, |budget, window, cx| budget.delete_overhead(&asistente, window, cx));
    keys(cx, window, "enter");
    wait(cx, window);
    assert_eq!(names(cx), ["Personal"]);
    assert!(picked(cx).is_empty());
    draw(cx, window);
}
