//! Pie de presupuesto: several lines picked with the mouse and deleted together. The window and
//! its helpers are the ones of `tests.rs`.

use super::*;

/// Lines picked with Ctrl+click or a drag leave in one change, unless a line that stays uses
/// the variable of one of them.
#[gpui_kit::test]
fn picked_footer_lines_are_deleted_together(cx: &mut TestAppContext) {
    let window = open(cx, "Vista pie marcas");
    let line = |alias: &str, method, value, formula: &str| BudgetChange::SaveFooter {
        id: None,
        at: None,
        alias: alias.to_owned(),
        name: alias.to_owned(),
        method,
        value,
        formula: formula.to_owned(),
        highlight: false,
        index: None,
    };
    let lines = vec![
        line("UT", FooterMethod::Percent, 10., "CD"),
        line("IGV", FooterMethod::Percent, 18., "CD + UT"),
        line("DSC", FooterMethod::Manual, -50., ""),
        line("TOTAL", FooterMethod::Formula, 0., "CD + UT + IGV"),
    ];
    update(cx, window, |budget, _, cx| budget.run_all(lines, cx));
    wait(cx, window);
    show(cx, window, Module::Items);
    let aliases = |cx: &mut TestAppContext| window.read_with(cx, |budget, _| budget.snapshot.footer.iter().map(|row| row.alias.clone()).collect::<Vec<_>>()).unwrap();
    let picked = |cx: &mut TestAppContext| {
        window
            .read_with(cx, |budget, _| {
                let alias = |id: &RecordId| budget.snapshot.footer.iter().find(|row| row.id == *id).map(|row| row.alias.clone());
                budget.footer.marks.rows.iter().filter_map(alias).collect::<Vec<_>>()
            })
            .unwrap()
    };
    let delete = |cx: &mut TestAppContext, alias: &str| {
        update(cx, window, |budget, window, cx| {
            let id = budget.snapshot.footer.iter().find(|row| row.alias == alias).unwrap().id.clone();
            budget.delete_footer(&id, window, cx)
        });
    };

    click(cx, window, "footer-UT", 1);
    assert_eq!(picked(cx), ["UT"]);
    assert!(window.read_with(cx, |budget, _| budget.editor.is_none()).unwrap(), "a click only picks");

    // UT and IGV: TOTAL stays and uses them, so nothing is asked and nothing leaves.
    ctrl_click(cx, window, "footer-IGV");
    assert_eq!(picked(cx), ["UT", "IGV"]);
    delete(cx, "IGV");
    assert!(window.read_with(cx, |budget, _| budget.status.error && !budget.status.busy).unwrap(), "refused");
    keys(cx, window, "enter");
    cx.run_until_parked();
    assert_eq!(aliases(cx).len(), 4);

    // The discount is not one of the picked lines: its button deletes it alone.
    delete(cx, "DSC");
    keys(cx, window, "enter");
    wait(cx, window);
    assert_eq!(aliases(cx), ["UT", "IGV", "TOTAL"]);

    // The three by dragging: IGV uses UT and TOTAL uses both, and all of them leave.
    drag(cx, window, "footer-UT", &["footer-IGV", "footer-TOTAL"]);
    assert_eq!(picked(cx), ["UT", "IGV", "TOTAL"]);
    delete(cx, "UT");
    keys(cx, window, "enter");
    wait(cx, window);
    assert!(aliases(cx).is_empty());
    assert!(picked(cx).is_empty());
    draw(cx, window);
}
