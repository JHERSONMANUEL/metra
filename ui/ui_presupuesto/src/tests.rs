//! The budget view in a headless window (GPUI's test platform: nothing reaches the screen),
//! on a temporary database: what the gastos generales and the pie let edit, and that what is
//! typed is saved. The sheets' rules are tested in `bix_core`; this checks the view's wiring.

use std::{sync::Arc, time::Duration};

use bix_core::comun::RecordId;
use bix_core::presupuesto::reportes::sheet;
use bix_core::presupuesto::{BudgetChange, FooterMethod, ImportMode, ItemKind, OverheadKind, OverheadSection};
use bix_core::proyecto::Project;
use gpui_kit::{AnyWindowHandle, App, AppContext, Context, Entity, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Window, WindowOptions, base::Root};
use gpui_kit::{TestAppContext, VisualTestContext, WindowHandle};

use super::{Budget, Edit, Module, Tab, hoja::actions::Move, overheads::SheetRow};
use bix_core::conexion::Session;

/// A budget of a new project, open in a test window.
fn open(cx: &mut TestAppContext, name: &str) -> View {
    open_with(cx, name, "")
}

/// The same with the rows of a CSV sheet.
fn open_with(cx: &mut TestAppContext, name: &str, csv: &str) -> View {
    // The view's changes run on tokio and come back to GPUI: let its executor wait for them.
    cx.executor().allow_parking();
    let runtime = Arc::new(tokio::runtime::Runtime::new().unwrap());
    let (repository, snapshot) = runtime.block_on(async {
        let path = bix_core::comun::test_path("view.server");
        let mut session = Session::local(path, true).await.unwrap();
        session.create_namespace("test".into()).await.unwrap();
        session.create_database("test".into()).await.unwrap();
        let mut project = Project::new(name).unwrap();
        project.term_days = Some(180);
        session.save_project(None, project).await.unwrap();
        let repository = session.budget(name).await.unwrap();
        let snapshot = match csv {
            "" => repository.load().await.unwrap(),
            csv => {
                let rows = sheet::parse_csv(csv).unwrap();
                repository.apply(BudgetChange::Import { rows, mode: ImportMode::Update }).await.unwrap()
            }
        };
        // The session holds the connection the repository uses.
        std::mem::forget(session);
        (repository, snapshot)
    });
    cx.update(gpui_kit::init);
    let name = name.to_owned();
    // As the app opens it: inside gpui-kit's Root, which holds dialogs and the keyboard.
    let (window, _) = cx.update(|cx| gpui_kit::open_window(WindowOptions::default(), cx, move |_, cx| cx.new(|cx| Budget::new(repository, None, snapshot, runtime, name, cx)))).unwrap();
    View(window.downcast::<Root>().unwrap())
}

/// The test window: gpui-kit's Root with the budget inside.
#[derive(Clone, Copy)]
struct View(WindowHandle<Root>);

impl View {
    fn any(self) -> AnyWindowHandle {
        self.0.into()
    }

    fn budget(self, cx: &mut TestAppContext) -> Entity<Budget> {
        self.0.read_with(cx, |root, _| root.view().clone().downcast::<Budget>().unwrap()).unwrap()
    }

    fn update<R>(self, cx: &mut TestAppContext, f: impl FnOnce(&mut Budget, &mut Window, &mut Context<Budget>) -> R) -> Result<R, ()> {
        let budget = self.budget(cx);
        cx.update_window(self.any(), |_, window, cx| budget.update(cx, |budget, cx| f(budget, window, cx))).map_err(|_| ())
    }

    fn read_with<R>(self, cx: &mut TestAppContext, f: impl FnOnce(&Budget, &App) -> R) -> Result<R, ()> {
        let budget = self.budget(cx);
        Ok(budget.read_with(cx, f))
    }
}

fn update<R>(cx: &mut TestAppContext, window: View, f: impl FnOnce(&mut Budget, &mut Window, &mut Context<Budget>) -> R) -> R {
    window.update(cx, f).unwrap()
}

/// Real keystrokes to whatever has the focus, then a frame.
fn keys(cx: &mut TestAppContext, window: View, keys: &str) {
    cx.simulate_keystrokes(window.any(), keys);
    draw(cx, window);
}

/// Text typed key by key into the focused field.
fn typed(cx: &mut TestAppContext, window: View, text: &str) {
    cx.simulate_input(window.any(), text);
}

/// A click (two for a double click) in the middle of the element tagged `selector`, as drawn.
fn click(cx: &mut TestAppContext, window: View, selector: &'static str, clicks: usize) {
    click_holding(cx, window, selector, clicks, Modifiers::default());
}

/// A click with Ctrl held: what marks a row, or takes its mark away.
fn ctrl_click(cx: &mut TestAppContext, window: View, selector: &'static str) {
    click_holding(cx, window, selector, 1, Modifiers { control: true, ..Default::default() });
}

fn click_holding(cx: &mut TestAppContext, window: View, selector: &'static str, clicks: usize, modifiers: Modifiers) {
    draw(cx, window);
    let mut visual = VisualTestContext::from_window(window.any(), cx);
    let position = visual.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} is not on screen")).center();
    for click_count in 1..=clicks {
        visual.simulate_event(MouseDownEvent { position, modifiers, button: MouseButton::Left, click_count, first_mouse: false });
        visual.simulate_event(MouseUpEvent { position, modifiers, button: MouseButton::Left, click_count });
        // The screen draws between two clicks.
        visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    visual.run_until_parked();
    draw(cx, window);
}

/// The left button goes down on `from`, the pointer passes over each of `over` with it held,
/// and it is let go on the last one.
fn drag(cx: &mut TestAppContext, window: View, from: &'static str, over: &[&'static str]) {
    draw(cx, window);
    let mut visual = VisualTestContext::from_window(window.any(), cx);
    let middle = |visual: &mut VisualTestContext, selector: &'static str| visual.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} is not on screen")).center();
    let modifiers = Modifiers::default();
    let mut position = middle(&mut visual, from);
    visual.simulate_event(MouseDownEvent { position, modifiers, button: MouseButton::Left, click_count: 1, first_mouse: false });
    for selector in over {
        position = middle(&mut visual, selector);
        visual.simulate_event(MouseMoveEvent { position, pressed_button: Some(MouseButton::Left), modifiers });
    }
    visual.simulate_event(MouseUpEvent { position, modifiers, button: MouseButton::Left, click_count: 1 });
    visual.run_until_parked();
    draw(cx, window);
}

fn selected_code(cx: &mut TestAppContext, window: View) -> Option<String> {
    window.read_with(cx, |budget, _| budget.sheet.selected.as_ref().and_then(|id| budget.snapshot.item(id)).map(|item| item.code.clone())).unwrap()
}

/// Draws a frame, as the screen would: a view that cannot render panics here.
fn draw(cx: &mut TestAppContext, window: View) {
    cx.update_window(window.any(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    })
    .unwrap();
}

/// Types `text` into the editor's field `label`.
fn type_in(cx: &mut TestAppContext, window: View, label: &str, text: &str) {
    update(cx, window, |budget, window, cx| {
        let field = budget.editor.as_ref().and_then(|editor| editor.field(label)).unwrap_or_else(|| panic!("no field {label}")).clone();
        field.update(cx, |state, cx| state.set_value(text.to_owned(), window, cx));
    });
}

/// Saves the editor and waits for the database's answer.
fn save(cx: &mut TestAppContext, window: View) {
    update(cx, window, |budget, _, cx| budget.save(cx));
    wait(cx, window);
}

/// Waits for the change under way to come back.
fn wait(cx: &mut TestAppContext, window: View) {
    for _ in 0..6000 {
        cx.run_until_parked();
        let (busy, error, message) = window.read_with(cx, |budget, _| (budget.status.busy, budget.status.error, budget.status.message.clone())).unwrap();
        if !busy {
            assert!(!error, "saving failed: {message}");
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("the change never came back");
}

fn fields(cx: &mut TestAppContext, window: View) -> Vec<&'static str> {
    window.read_with(cx, |budget, _| budget.editor.as_ref().map(|editor| editor.fields.iter().map(|(label, _)| *label).collect()).unwrap_or_default()).unwrap()
}

#[gpui_kit::test]
fn a_new_gastos_generales_row_has_every_value_and_a_heading_only_its_name(cx: &mut TestAppContext) {
    let window = open(cx, "Vista GG");
    update(cx, window, |budget, _, cx| {
        budget.module = Module::Overheads;
        cx.notify();
    });
    draw(cx, window);

    // «+ Fila»: the line being created is a row, with all it is costed with.
    update(cx, window, |budget, window, cx| budget.add_overhead(OverheadSection::Variable, OverheadKind::Row, window, cx));
    assert_eq!(fields(cx, window), ["budget.description", "budget.unit", "overhead.quantity", "overhead.months", "overhead.share", "overhead.price"]);
    let rows = window.read_with(cx, |budget, _| budget.overhead_rows()).unwrap();
    assert!(rows.iter().any(|row| matches!(row, SheetRow::New { heading: false })), "the new row is drawn as a row, not a heading");
    draw(cx, window);
    type_in(cx, window, "budget.description", "Residente");
    type_in(cx, window, "overhead.quantity", "1");
    type_in(cx, window, "overhead.share", "50");
    type_in(cx, window, "overhead.price", "9000");
    save(cx, window);
    let (name, total) = window.read_with(cx, |budget, _| (budget.snapshot.overhead.rows[0].name.clone(), budget.snapshot.overhead_sheet().total)).unwrap();
    assert_eq!((name.as_str(), total), ("Residente", 27000.), "1 × 6 months (180 days) × 50 % × 9 000");

    // «+ Título»: only its name.
    update(cx, window, |budget, window, cx| budget.add_overhead(OverheadSection::Variable, OverheadKind::Title, window, cx));
    assert_eq!(fields(cx, window), ["budget.description"]);
    let rows = window.read_with(cx, |budget, _| budget.overhead_rows()).unwrap();
    assert!(rows.iter().any(|row| matches!(row, SheetRow::New { heading: true })));
    draw(cx, window);
    type_in(cx, window, "budget.description", "Personal");
    save(cx, window);
    draw(cx, window);

    // Editing a saved row brings its values back.
    let id = window.read_with(cx, |budget, _| budget.snapshot.overhead.rows[0].id.clone()).unwrap();
    update(cx, window, |budget, window, cx| budget.edit_overhead(id, window, cx));
    let price = window.read_with(cx, |budget, cx| budget.editor.as_ref().unwrap().field("overhead.price").unwrap().read(cx).value().to_string()).unwrap();
    assert_eq!(price, "9000");
    draw(cx, window);
}

fn select_code(cx: &mut TestAppContext, window: View, code: &str) -> RecordId {
    let id = window.read_with(cx, |budget, _| budget.snapshot.items.iter().find(|item| item.code == code).unwrap().id.clone()).unwrap();
    update(cx, window, |budget, _, cx| budget.select(id.clone(), cx));
    id
}

fn item_named(cx: &mut TestAppContext, window: View, name: &str) -> (String, f64) {
    window
        .read_with(cx, |budget, _| {
            let item = budget.snapshot.items.iter().find(|item| item.item == name).unwrap_or_else(|| panic!("no row {name}"));
            (item.code.clone(), item.unit_cost.get())
        })
        .unwrap()
}

fn show(cx: &mut TestAppContext, window: View, module: Module) {
    update(cx, window, |budget, _, cx| {
        budget.module = module;
        cx.notify();
    });
    draw(cx, window);
}

/// The sheet from end to end, as the buttons do it: a row is created and named, costed by an
/// ACU row typed in the form, renamed, moved and deleted, and every tab draws what results.
#[gpui_kit::test]
fn a_partida_goes_through_the_sheet_and_its_acu(cx: &mut TestAppContext) {
    let window = open_with(cx, "Vista hoja", "Item,Partida,Unidad,Metrado\n1,Obra,,\n1.1,Muro,m3,2\n1.2,Piso,m2,3\n");
    draw(cx, window);

    // New partida inside the title, at the next free code.
    select_code(cx, window, "01");
    update(cx, window, |budget, window, cx| budget.add(ItemKind::Item, window, cx));
    assert_eq!(fields(cx, window), ["budget.description", "budget.item_unit"], "BIX gives the code");
    draw(cx, window);
    type_in(cx, window, "budget.description", "Viga");
    type_in(cx, window, "budget.item_unit", "m3");
    draw(cx, window);
    save(cx, window);
    assert_eq!(item_named(cx, window, "Viga").0, "01.03");

    // An ACU row through the form below the table: 2 × 30 per m3.
    select_code(cx, window, "01.01");
    draw(cx, window);
    update(cx, window, |budget, window, cx| budget.open_acu_add(Some(RecordId::new("input_type", "material")), window, cx));
    draw(cx, window);
    update(cx, window, |budget, window, cx| {
        let form = budget.acu.form.as_ref().expect("the add row is open");
        let (name, unit, quantity, price) = (form.name.clone(), form.unit.clone(), form.quantity.clone(), form.price.clone());
        for (input, text) in [(name, "Cemento"), (unit, "bls"), (quantity, "2"), (price, "30")] {
            input.update(cx, |state, cx| state.set_value(text.to_owned(), window, cx));
        }
    });
    draw(cx, window);
    update(cx, window, |budget, window, cx| budget.add_acu_row(window, cx));
    wait(cx, window);
    assert_eq!(item_named(cx, window, "Muro").1, 60.);
    draw(cx, window);

    // Editing the row: its cost follows, the code stays.
    let muro = select_code(cx, window, "01.01");
    update(cx, window, |budget, window, cx| budget.edit_item(muro.clone(), false, window, cx));
    draw(cx, window);
    type_in(cx, window, "budget.description", "Muro de soga");
    save(cx, window);
    assert_eq!(item_named(cx, window, "Muro de soga"), ("01.01".to_owned(), 60.));

    // The detail tabs of a partida and of a title.
    for tab in [Tab::Measurements, Tab::Specs, Tab::Acu] {
        update(cx, window, |budget, _, cx| {
            budget.detail.tab = tab;
            cx.notify();
        });
        draw(cx, window);
    }
    select_code(cx, window, "01");
    draw(cx, window);

    // Moving swaps two neighbours, and the ACU goes with its row.
    select_code(cx, window, "01.01");
    update(cx, window, |budget, _, cx| budget.move_selected(Move::Down, cx));
    wait(cx, window);
    assert_eq!(item_named(cx, window, "Muro de soga"), ("01.02".to_owned(), 60.));
    assert_eq!(item_named(cx, window, "Piso").0, "01.01");
    draw(cx, window);

    // Every page with data.
    for module in [Module::Subitems, Module::Inputs, Module::Overheads, Module::Items] {
        show(cx, window, module);
    }

    // Folding the title hides what it holds; opening it brings it back.
    let title = select_code(cx, window, "01");
    update(cx, window, |budget, _, cx| budget.toggle_collapse(title.clone(), cx));
    draw(cx, window);
    assert_eq!(window.read_with(cx, |budget, _| budget.visible_rows().len()).unwrap(), 1);
    update(cx, window, |budget, _, cx| budget.toggle_collapse(title.clone(), cx));
    draw(cx, window);

    // Deleting a row takes it off the sheet and the selection.
    let viga = select_code(cx, window, "01.03");
    update(cx, window, |budget, _, cx| budget.run(Some(BudgetChange::DeleteItem(viga)), cx));
    wait(cx, window);
    let (rows, selected) = window.read_with(cx, |budget, _| (budget.snapshot.items.len(), budget.sheet.selected.clone())).unwrap();
    assert_eq!((rows, selected), (3, None));
    draw(cx, window);
}

/// The sheet as a person uses it: clicks on rows, the keys that select (arrows, Home, End) and
/// what the toolbar and the menu do (new rows, moving, deleting behind its dialog).
#[gpui_kit::test]
fn the_sheet_works_with_the_mouse_and_the_keyboard(cx: &mut TestAppContext) {
    let window = open_with(cx, "Vista teclado", "Item,Partida,Unidad,Metrado\n1,Obra,,\n1.1,Muro,m3,2\n1.2,Piso,m2,3\n2,Otra,,\n2.1,Losa,m2,1\n");
    draw(cx, window);

    // A click selects; arrows, Home and End walk the visible rows.
    click(cx, window, "row-01.01", 1);
    assert_eq!(selected_code(cx, window).as_deref(), Some("01.01"));
    keys(cx, window, "down");
    assert_eq!(selected_code(cx, window).as_deref(), Some("01.02"));
    keys(cx, window, "end");
    assert_eq!(selected_code(cx, window).as_deref(), Some("02.01"));
    keys(cx, window, "home");
    assert_eq!(selected_code(cx, window).as_deref(), Some("01"));
    keys(cx, window, "up");
    assert_eq!(selected_code(cx, window).as_deref(), Some("01"), "the first row stays first");

    // Enter and F2 edit the selected row, as in a spreadsheet; Escape gives the keys back.
    click(cx, window, "row-01.01", 1);
    keys(cx, window, "enter");
    assert_eq!(fields(cx, window), ["budget.description", "budget.item_unit"], "Enter edits");
    keys(cx, window, "escape");
    keys(cx, window, "f2");
    assert_eq!(fields(cx, window), ["budget.description", "budget.item_unit"], "F2 edits");
    keys(cx, window, "escape");
    // A key nothing is bound to leaves the row alone.
    keys(cx, window, "ctrl-n");
    assert!(window.read_with(cx, |budget, _| budget.editor.is_none() && !budget.status.busy).unwrap());

    // ← goes up to the title, folds it; → unfolds it, then goes into it.
    let folded = |cx: &mut TestAppContext, code: &str| {
        window
            .read_with(cx, |budget, _| {
                let id = &budget.snapshot.items.iter().find(|item| item.code == code).unwrap().id;
                budget.sheet.is_folded(id)
            })
            .unwrap()
    };
    keys(cx, window, "left");
    assert_eq!(selected_code(cx, window).as_deref(), Some("01"), "← on a partida: its title");
    keys(cx, window, "left");
    assert!(folded(cx, "01"), "← on an open title folds it");
    keys(cx, window, "right");
    assert!(!folded(cx, "01"), "→ on a folded title unfolds it");
    keys(cx, window, "right");
    assert_eq!(selected_code(cx, window).as_deref(), Some("01.01"), "→ on an open title: its first row");

    // Alt+↓ and Alt+↑ move the row among its siblings.
    keys(cx, window, "alt-down");
    wait(cx, window);
    assert_eq!(item_named(cx, window, "Muro").0, "01.02");
    keys(cx, window, "alt-up");
    wait(cx, window);
    assert_eq!(item_named(cx, window, "Muro").0, "01.01");

    // A double click edits; Escape leaves it as it was.
    click(cx, window, "row-01.01", 2);
    assert_eq!(fields(cx, window), ["budget.description", "budget.item_unit"]);
    typed(cx, window, " roto");
    keys(cx, window, "escape");
    assert!(window.read_with(cx, |budget, _| budget.editor.is_none()).unwrap(), "Escape closes the editor");
    assert!(update(cx, window, |budget, window, _| budget.focus.is_focused(window)), "the sheet takes the keys back");
    assert_eq!(item_named(cx, window, "Muro").0, "01.01");

    // In the field, Enter saves what was typed.
    click(cx, window, "row-01.01", 2);
    keys(cx, window, "end backspace backspace backspace backspace");
    typed(cx, window, "Muro de soga");
    keys(cx, window, "enter");
    wait(cx, window);
    assert_eq!(item_named(cx, window, "Muro de soga").0, "01.01");

    // «Partida» in the toolbar: a new one after the last of the title.
    draw(cx, window);
    update(cx, window, |budget, window, cx| budget.add(ItemKind::Item, window, cx));
    draw(cx, window);
    assert_eq!(fields(cx, window).len(), 2, "the new row's editor opens");
    typed(cx, window, "Viga");
    type_in(cx, window, "budget.item_unit", "m3");
    keys(cx, window, "enter");
    wait(cx, window);
    assert_eq!(item_named(cx, window, "Viga").0, "01.03");

    // Moving the selected row: up one place, out right after its title (what follows moves
    // down) and back at the end of the title above, where the place it left closes.
    let moved = |cx: &mut TestAppContext, direction: Move| {
        update(cx, window, |budget, _, cx| budget.move_selected(direction, cx));
        wait(cx, window);
    };
    click(cx, window, "row-01.03", 1);
    moved(cx, Move::Up);
    assert_eq!(item_named(cx, window, "Viga").0, "01.02");
    assert_eq!(item_named(cx, window, "Piso").0, "01.03");
    let second = window.read_with(cx, |budget, _| budget.snapshot.items.iter().find(|item| item.code == "02").unwrap().id.clone()).unwrap();
    moved(cx, Move::Out);
    assert_eq!(item_named(cx, window, "Viga").0, "02");
    assert_eq!(item_named(cx, window, "Piso").0, "01.02", "the title it left closes up");
    let code_of = |cx: &mut TestAppContext, id: &RecordId| window.read_with(cx, |budget, _| budget.snapshot.item(id).unwrap().code.clone()).unwrap();
    assert_eq!(code_of(cx, &second), "03");
    moved(cx, Move::In);
    assert_eq!(item_named(cx, window, "Viga").0, "01.03");
    assert_eq!(code_of(cx, &second), "02");
    moved(cx, Move::Up);
    assert_eq!(item_named(cx, window, "Viga").0, "01.02");

    // Deleting asks first: Escape keeps the row, Enter on the dialog removes it.
    click(cx, window, "row-01.02", 1);
    update(cx, window, |budget, window, cx| budget.delete_selected(window, cx));
    keys(cx, window, "escape");
    cx.run_until_parked();
    assert_eq!(item_named(cx, window, "Viga").0, "01.02", "cancelled");
    click(cx, window, "row-01.02", 1);
    update(cx, window, |budget, window, cx| budget.delete_selected(window, cx));
    keys(cx, window, "enter");
    wait(cx, window);
    let names = window.read_with(cx, |budget, _| budget.snapshot.items.iter().map(|item| item.item.clone()).collect::<Vec<_>>()).unwrap();
    assert!(!names.contains(&"Viga".to_owned()), "{names:?}");
    assert_eq!(item_named(cx, window, "Piso").0, "01.02", "the next one takes its place: no gap");

    // «Título» on a title: a subtitle inside it, after what it holds.
    click(cx, window, "row-02", 1);
    update(cx, window, |budget, window, cx| budget.add(ItemKind::Title, window, cx));
    draw(cx, window);
    typed(cx, window, "Tercero");
    keys(cx, window, "enter");
    wait(cx, window);
    let title = window.read_with(cx, |budget, _| budget.snapshot.items.iter().find(|item| item.item == "Tercero").map(|item| (item.code.clone(), item.is_title()))).unwrap();
    assert_eq!(title, Some(("02.02".to_owned(), true)));
}

/// Ctrl+C and Ctrl+V copy a row and paste it below; Supr deletes it, once the dialog accepts.
#[gpui_kit::test]
fn the_sheet_copies_pastes_and_deletes_with_the_keys(cx: &mut TestAppContext) {
    let window = open_with(cx, "Vista atajos", "Item,Partida,Unidad,Metrado\n1,Obra,,\n1.1,Muro,m3,2\n1.2,Piso,m2,3\n");
    draw(cx, window);
    let muros = |cx: &mut TestAppContext| window.read_with(cx, |budget, _| budget.snapshot.items.iter().filter(|item| item.item == "Muro").map(|item| item.code.clone()).collect::<Vec<_>>()).unwrap();

    click(cx, window, "row-01.01", 1);
    keys(cx, window, "ctrl-c ctrl-v");
    wait(cx, window);
    assert_eq!(muros(cx), ["01.01", "01.02"], "pasted right below");
    assert_eq!(item_named(cx, window, "Piso").0, "01.03");

    click(cx, window, "row-01.02", 1);
    keys(cx, window, "delete");
    keys(cx, window, "escape");
    cx.run_until_parked();
    assert_eq!(muros(cx).len(), 2, "Escape on the dialog keeps it");
    click(cx, window, "row-01.02", 1);
    keys(cx, window, "delete");
    keys(cx, window, "enter");
    wait(cx, window);
    assert_eq!(muros(cx), ["01.01"]);
    assert_eq!(item_named(cx, window, "Piso").0, "01.02");
}

/// Several rows marked with Ctrl and Shift, and deleted together: a marked title takes all it
/// holds, so what it holds is counted and never deleted on its own.
#[gpui_kit::test]
fn marked_rows_are_deleted_together(cx: &mut TestAppContext) {
    let window =
        open_with(cx, "Vista marcas", "Item,Partida,Unidad,Metrado\n1,Obra,,\n1.1,Muro,m3,2\n1.2,Piso,m2,3\n1.3,Techo,m2,1\n2,Otra,,\n2.1,Losa,m2,1\n2.2,Viga,m3,1\n3,Fin,,\n3.1,Pintura,m2,1\n");
    let marked = |cx: &mut TestAppContext| {
        window
            .read_with(cx, |budget, _| {
                let mut codes: Vec<String> = budget.sheet.marked.iter().filter_map(|id| budget.snapshot.item(id)).map(|item| item.code.clone()).collect();
                codes.sort();
                codes
            })
            .unwrap()
    };
    let id_of = |cx: &mut TestAppContext, code: &str| window.read_with(cx, |budget, _| budget.snapshot.items.iter().find(|item| item.code == code).unwrap().id.clone()).unwrap();

    // Shift+↓ marks the rows on the way; a plain click goes back to one row.
    click(cx, window, "row-01.01", 1);
    keys(cx, window, "shift-down shift-down");
    assert_eq!(marked(cx), ["01.01", "01.02", "01.03"]);
    assert_eq!(selected_code(cx, window).as_deref(), Some("01.03"), "the detail follows");
    click(cx, window, "row-01.01", 1);
    assert!(marked(cx).is_empty());

    // Ctrl+click adds a row and takes it out again; Ctrl+A marks all in sight.
    let (piso, otra, losa) = (id_of(cx, "01.02"), id_of(cx, "02"), id_of(cx, "02.01"));
    update(cx, window, |budget, _, cx| budget.mark(piso.clone(), false, cx));
    assert_eq!(marked(cx), ["01.01", "01.02"]);
    update(cx, window, |budget, _, cx| budget.mark(piso.clone(), false, cx));
    assert!(marked(cx).is_empty(), "one row alone is just the selected one");
    assert_eq!(selected_code(cx, window).as_deref(), Some("01.01"));
    keys(cx, window, "ctrl-a");
    assert_eq!(marked(cx).len(), 9);

    // Dragging from Muro down to Techo marks the three; back up to Piso leaves two, and back on
    // Muro none. The detail stays on the row it began on.
    let (muro, techo) = (id_of(cx, "01.01"), id_of(cx, "01.03"));
    update(cx, window, |budget, _, cx| {
        budget.sheet.drag = Some((muro.clone(), muro.clone()));
        budget.drag_to(&techo, cx);
    });
    assert_eq!(marked(cx), ["01.01", "01.02", "01.03"]);
    update(cx, window, |budget, _, cx| budget.drag_to(&piso, cx));
    assert_eq!(marked(cx), ["01.01", "01.02"]);
    assert_eq!(selected_code(cx, window).as_deref(), Some("01.01"));
    update(cx, window, |budget, _, cx| budget.drag_to(&muro, cx));
    assert!(marked(cx).is_empty());

    // Muro, the title Otra and Losa inside it: two deletes, and Viga leaves with its title.
    click(cx, window, "row-01.01", 1);
    update(cx, window, |budget, _, cx| {
        budget.mark(otra.clone(), false, cx);
        budget.mark(losa.clone(), false, cx);
    });
    assert_eq!(marked(cx), ["01.01", "02", "02.01"]);
    draw(cx, window);
    update(cx, window, |budget, window, cx| budget.delete_rows(&losa, window, cx));
    keys(cx, window, "enter");
    wait(cx, window);
    let left = window.read_with(cx, |budget, _| budget.snapshot.items.iter().map(|item| format!("{} {}", item.code, item.item)).collect::<Vec<_>>()).unwrap();
    assert_eq!(left, ["01 Obra", "01.01 Piso", "01.02 Techo", "02 Fin", "02.01 Pintura"], "codes close up");
    assert!(marked(cx).is_empty());
    draw(cx, window);
}

/// A change made while the previous one is still saving waits its turn instead of being refused.
#[gpui_kit::test]
fn a_change_made_while_saving_is_queued_not_lost(cx: &mut TestAppContext) {
    let window = open_with(cx, "Vista cola", "Item,Partida,Unidad,Metrado\n1,Obra,,\n1.1,Muro,m3,2\n1.2,Piso,m2,3\n1.3,Techo,m2,1\n");
    let id_of = |cx: &mut TestAppContext, code: &str| window.read_with(cx, |budget, _| budget.snapshot.items.iter().find(|item| item.code == code).unwrap().id.clone()).unwrap();
    let (muro, techo) = (id_of(cx, "01.01"), id_of(cx, "01.03"));
    update(cx, window, |budget, _, cx| {
        budget.run(Some(BudgetChange::DeleteItem(muro)), cx);
        assert!(budget.status.busy);
        budget.run(Some(BudgetChange::DeleteItem(techo)), cx);
        assert!(!budget.status.error, "the second change is queued, not refused");
    });
    wait(cx, window);
    let left = window.read_with(cx, |budget, _| budget.snapshot.items.iter().map(|item| item.item.clone()).collect::<Vec<_>>()).unwrap();
    assert_eq!(left, ["Obra", "Piso"]);
}

/// Page Up and Page Down walk a screen of rows, and the sheet has the keys again after another
/// page was open.
#[gpui_kit::test]
fn a_screen_of_rows_at_a_time(cx: &mut TestAppContext) {
    let mut csv = String::from("Item,Partida,Unidad,Metrado\n1,Obra,,\n");
    for n in 1..=40 {
        csv.push_str(&format!("1.{n},Partida {n},m2,1\n"));
    }
    let window = open_with(cx, "Vista páginas", &csv);

    click(cx, window, "row-01", 1);
    keys(cx, window, "pagedown");
    assert_eq!(selected_code(cx, window).as_deref(), Some("01.20"), "a screen down");
    keys(cx, window, "pagedown pagedown");
    assert_eq!(selected_code(cx, window).as_deref(), Some("01.40"), "the last row stops it");
    keys(cx, window, "pageup");
    assert_eq!(selected_code(cx, window).as_deref(), Some("01.20"));

    show(cx, window, Module::Inputs);
    show(cx, window, Module::Items);
    click(cx, window, "row-01.20", 1);
    keys(cx, window, "down");
    assert_eq!(selected_code(cx, window).as_deref(), Some("01.21"), "back on the sheet, the arrows work again");
}

fn quantity(cx: &mut TestAppContext, window: View, code: &str) -> f64 {
    window.read_with(cx, |budget, _| budget.snapshot.items.iter().find(|item| item.code == code).unwrap().total_quantity.get()).unwrap()
}

/// The detail of a partida as it is filled in: measurements (added, then one removed through its
/// dialog), the yield, a crew row costed by it, the price changed on the inputs page and the
/// specifications; the direct cost follows each step.
#[gpui_kit::test]
fn the_detail_panel_measures_costs_and_describes_a_partida(cx: &mut TestAppContext) {
    let window = open_with(cx, "Vista detalle", "Item,Partida,Unidad,Metrado\n1,Obra,,\n1.1,Muro,m3,2\n");
    click(cx, window, "row-01.01", 1);

    // A measurement row: 2 × 3 × 0.5 = 3, next to the imported 2.
    update(cx, window, |budget, _, cx| {
        budget.detail.tab = Tab::Measurements;
        cx.notify();
    });
    draw(cx, window);
    update(cx, window, |budget, window, cx| budget.edit(Edit::Measurement(None), window, cx));
    assert_eq!(fields(cx, window), ["budget.description", "budget.times", "budget.count", "budget.length", "budget.width", "budget.height"]);
    type_in(cx, window, "budget.description", "Eje A");
    type_in(cx, window, "budget.count", "2");
    type_in(cx, window, "budget.length", "3");
    type_in(cx, window, "budget.width", "0.5");
    keys(cx, window, "enter");
    wait(cx, window);
    assert_eq!(quantity(cx, window, "01.01"), 5.);

    // The list takes the keys once clicked, as the sheet: arrows pick, Enter edits, Escape
    // gives the keys back to the list, and Supr removes the row once its dialog is accepted.
    let editing = |cx: &mut TestAppContext| {
        window
            .read_with(cx, |budget, _| {
                budget.editor.as_ref().and_then(|editor| match editor.kind {
                    Edit::Measurement(at) => at,
                    _ => None,
                })
            })
            .unwrap()
    };
    let picked = |cx: &mut TestAppContext| window.read_with(cx, |budget, _| budget.metrados.marks.rows.clone()).unwrap();
    click(cx, window, "measure-1", 1);
    assert_eq!(picked(cx), [1]);
    keys(cx, window, "up");
    assert_eq!(picked(cx), [0], "↑ picks the row above");
    keys(cx, window, "down enter");
    assert_eq!(editing(cx), Some(1), "Enter edits the row picked");
    keys(cx, window, "escape");
    assert_eq!(editing(cx), None);
    assert!(update(cx, window, |budget, window, _| budget.detail_focus.is_focused(window)), "the list takes the keys back");
    keys(cx, window, "delete");
    keys(cx, window, "enter");
    wait(cx, window);
    assert_eq!(quantity(cx, window, "01.01"), 2.);

    // Yield 10 m3 a day, then one worker for 8 h at 20: 1 × 8 / 10 × 20 = 16 per m3.
    update(cx, window, |budget, _, cx| {
        budget.detail.tab = Tab::Acu;
        cx.notify();
    });
    draw(cx, window);
    update(cx, window, |budget, window, cx| {
        let form = budget.acu.yield_form.as_ref().expect("a partida shows its yield");
        let productivity = form.productivity.clone();
        productivity.update(cx, |state, cx| state.set_value("10".to_owned(), window, cx));
        budget.save_yield(cx);
    });
    wait(cx, window);
    update(cx, window, |budget, window, cx| budget.open_acu_add(Some(RecordId::new("input_type", "labor")), window, cx));
    draw(cx, window);
    update(cx, window, |budget, window, cx| {
        let form = budget.acu.form.as_ref().expect("the add row is open");
        let (name, unit, crew, price) = (form.name.clone(), form.unit.clone(), form.crew.clone(), form.price.clone());
        for (input, text) in [(name, "Peón"), (unit, "hh"), (crew, "1"), (price, "20")] {
            input.update(cx, |state, cx| state.set_value(text.to_owned(), window, cx));
        }
        budget.add_acu_row(window, cx);
    });
    wait(cx, window);
    assert_eq!(item_named(cx, window, "Muro").1, 16.);
    draw(cx, window);

    // The ACU takes the same keys: ↓ picks the row, Enter edits its amounts, Ins adds a row.
    update(cx, window, |budget, window, cx| {
        budget.acu.adding = false;
        budget.acu.form = None;
        window.focus(&budget.detail_focus, cx);
        cx.notify();
    });
    draw(cx, window);
    keys(cx, window, "down");
    let row = window.read_with(cx, |budget, _| budget.acu.marks.rows.clone()).unwrap();
    assert_eq!(row.len(), 1, "↓ picks the ACU row");
    keys(cx, window, "enter");
    let edited = window.read_with(cx, |budget, _| budget.editor.as_ref().map(|editor| matches!(&editor.kind, Edit::Acu(id) if *id == row[0]))).unwrap();
    assert_eq!(edited, Some(true), "Enter edits the row picked");
    keys(cx, window, "escape");
    keys(cx, window, "insert");
    assert!(window.read_with(cx, |budget, _| budget.acu.adding).unwrap(), "Ins opens the add row");
    update(cx, window, |budget, _, cx| {
        budget.acu.adding = false;
        budget.acu.form = None;
        cx.notify();
    });
    draw(cx, window);

    // The price, changed on the inputs page, moves the partida and the direct cost.
    show(cx, window, Module::Inputs);
    let peon = window.read_with(cx, |budget, _| budget.snapshot.inputs.iter().find(|input| input.name == "Peón").unwrap().id.clone()).unwrap();
    update(cx, window, |budget, window, cx| budget.edit(Edit::Input(peon), window, cx));
    assert_eq!(fields(cx, window), ["budget.resource", "budget.unit", "budget.price", "formula.index"]);
    draw(cx, window);
    type_in(cx, window, "budget.price", "25");
    keys(cx, window, "enter");
    wait(cx, window);
    assert_eq!(item_named(cx, window, "Muro").1, 20.);
    assert_eq!(window.read_with(cx, |budget, _| budget.direct_cost()).unwrap(), 40., "20 × 2 m3");

    // Specifications, written in their tab.
    show(cx, window, Module::Items);
    click(cx, window, "row-01.01", 1);
    update(cx, window, |budget, _, cx| {
        budget.detail.tab = Tab::Specs;
        cx.notify();
    });
    draw(cx, window);
    update(cx, window, |budget, window, cx| {
        let text = budget.specs.form.as_ref().expect("a partida shows its specifications").text.clone();
        text.update(cx, |state, cx| state.set_value("Concreto f'c 175, juntas cada 3 m", window, cx));
        budget.save_specs(cx);
    });
    wait(cx, window);
    let specs = window.read_with(cx, |budget, _| budget.snapshot.items.iter().find(|item| item.code == "01.01").unwrap().specs.clone()).unwrap();
    assert_eq!(specs, "Concreto f'c 175, juntas cada 3 m");
    draw(cx, window);
}

/// Frames with about ten thousand rows: the sheet is virtual, so a frame must not grow with
/// the budget. `cargo test -p desktop ten_thousand_rows_draw -- --ignored --nocapture`.
#[gpui_kit::test]
#[ignore]
fn ten_thousand_rows_draw(cx: &mut TestAppContext) {
    use std::time::Instant;

    let mut csv = String::from("Item,Partida,Unidad,Metrado\n");
    for t in 1..=10 {
        csv.push_str(&format!("{t:02},Título {t},,\n"));
        for s in 1..=10 {
            csv.push_str(&format!("{t:02}.{s:02},Subtítulo {t}.{s},,\n"));
            for i in 1..=98 {
                csv.push_str(&format!("{t:02}.{s:02}.{i:02},Partida {t}.{s}.{i},m2,{i}.5\n"));
            }
        }
    }
    let window = open_with(cx, "Vista diez mil", &csv);
    let report = |label: &str, started: Instant| println!("  {label:<26} {:.1} ms", started.elapsed().as_secs_f64() * 1000.);
    println!("BENCH view rows=9910 (debug)");

    let started = Instant::now();
    draw(cx, window);
    report("first frame", started);
    let started = Instant::now();
    draw(cx, window);
    report("same frame", started);

    select_code(cx, window, "05.05.05");
    let started = Instant::now();
    draw(cx, window);
    report("selected partida", started);
    let title = select_code(cx, window, "05");
    let started = Instant::now();
    draw(cx, window);
    report("selected title", started);
    update(cx, window, |budget, _, _| budget.detail.tab = Tab::Specs);
    let started = Instant::now();
    draw(cx, window);
    report("title specs", started);
    update(cx, window, |budget, _, _| budget.detail.tab = Tab::Acu);

    let started = Instant::now();
    update(cx, window, |budget, _, cx| budget.toggle_collapse(title.clone(), cx));
    draw(cx, window);
    report("fold title", started);
    let started = Instant::now();
    update(cx, window, |budget, _, cx| budget.toggle_collapse(title.clone(), cx));
    draw(cx, window);
    report("unfold title", started);

    let partida = select_code(cx, window, "05.05.05");
    let started = Instant::now();
    update(cx, window, |budget, window, cx| budget.edit_item(partida.clone(), false, window, cx));
    draw(cx, window);
    report("open editor", started);
    let started = Instant::now();
    type_in(cx, window, "budget.description", "Partida editada");
    draw(cx, window);
    report("keystroke", started);
    let started = Instant::now();
    save(cx, window);
    draw(cx, window);
    report("save row, patched", started);

    for (label, module) in [("inputs page", Module::Inputs), ("overheads page", Module::Overheads)] {
        update(cx, window, |budget, _, _| budget.module = module);
        let started = Instant::now();
        draw(cx, window);
        report(label, started);
    }
}

#[gpui_kit::test]
fn the_pie_sits_under_the_detail_starting_with_only_the_direct_cost(cx: &mut TestAppContext) {
    let window = open(cx, "Vista pie");
    update(cx, window, |budget, _, cx| {
        budget.module = Module::Items;
        cx.notify();
    });
    draw(cx, window);
    let lines = window.read_with(cx, |budget, _| budget.snapshot.pie().lines.len()).unwrap();
    assert_eq!(lines, 0, "a new project has only CD");

    update(cx, window, |budget, window, cx| budget.add_footer(window, cx));
    assert_eq!(fields(cx, window), ["budget.description", "footer.variable", "footer.value", "footer.formula", "formula.index"]);
    let method = window.read_with(cx, |budget, _| budget.editor.as_ref().unwrap().footer_method).unwrap();
    assert_eq!(method, Some(FooterMethod::Percent), "a new line starts as a percentage");
    assert!(window.read_with(cx, |budget, _| matches!(budget.editor.as_ref().unwrap().kind, Edit::Footer { id: None, .. })).unwrap());
    draw(cx, window);
    type_in(cx, window, "budget.description", "Utilidad");
    type_in(cx, window, "footer.variable", "ut");
    type_in(cx, window, "footer.value", "10");
    save(cx, window);
    draw(cx, window);
    let (alias, method) = window
        .read_with(cx, |budget, _| {
            let line = &budget.snapshot.pie().lines[0];
            (line.row.alias.clone(), line.row.method())
        })
        .unwrap();
    assert_eq!((alias.as_str(), method), ("UT", FooterMethod::Percent), "stored upper case");

    // The other types change what the editor asks for.
    update(cx, window, |budget, window, cx| {
        budget.add_footer(window, cx);
        budget.editor.as_mut().unwrap().footer_method = Some(FooterMethod::Formula);
    });
    draw(cx, window);
    type_in(cx, window, "budget.description", "Total");
    type_in(cx, window, "footer.variable", "TOTAL");
    type_in(cx, window, "footer.formula", "CD + UT");
    save(cx, window);
    let lines = window.read_with(cx, |budget, _| budget.snapshot.pie().lines.len()).unwrap();
    assert_eq!(lines, 2);
    draw(cx, window);
}

/// Draws until the formula page has its data and its formula, or panics.
fn formula_ready(cx: &mut TestAppContext, window: View) {
    for _ in 0..2000 {
        draw(cx, window);
        cx.run_until_parked();
        let ready = window.read_with(cx, |budget, _| budget.polynomial().is_some() && !budget.status.busy).unwrap();
        if ready {
            draw(cx, window);
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("the formula page never got its data");
}

/// The fórmula polinómica as the user reaches it: each input's IU typed on Insumos, the INEI
/// file imported (its month asked), the area and base month chosen, an index moved. Nothing of
/// it is read before its page opens, and leaving the page drops it.
#[gpui_kit::test]
fn the_formula_page_follows_the_inputs_indices(cx: &mut TestAppContext) {
    use bix_core::presupuesto::formula::indices::parse_indices;

    let window = open_with(cx, "Vista FP", "Item,Partida,Unidad,Metrado\n1,Obra,,\n1.1,Muro,m3,10\n");
    let muro = select_code(cx, window, "01.01");
    for (kind, name, unit, price, quantity, crew) in [("labor", "Operario", "hh", 25., 0., 1.), ("material", "Cemento", "bls", 30., 2., 0.)] {
        let change =
            BudgetChange::AddAcu { item: muro.clone(), input: None, kind: RecordId::new("input_type", kind), name: name.into(), unit: unit.into(), price, quantity, crew, waste: 0., index: None };
        update(cx, window, |budget, _, cx| budget.run(Some(change), cx));
        wait(cx, window);
    }
    assert!(window.read_with(cx, |budget, _| budget.formula.page.is_none()).unwrap(), "nothing read before the page opens");

    // The IU of each input, typed in its row on Insumos; only the index changes.
    show(cx, window, Module::Inputs);
    for (name, index) in [("Operario", "47"), ("Cemento", "21")] {
        let id = window.read_with(cx, |budget, _| budget.snapshot.inputs.iter().find(|i| i.name == name).unwrap().id.clone()).unwrap();
        update(cx, window, |budget, window, cx| budget.edit(Edit::Input(id.clone()), window, cx));
        assert!(fields(cx, window).contains(&"formula.index"));
        draw(cx, window);
        type_in(cx, window, "formula.index", index);
        save(cx, window);
        let (stored, price) = window
            .read_with(cx, |budget, _| {
                let input = budget.snapshot.input(&id).unwrap();
                (input.index.clone(), input.price.get())
            })
            .unwrap();
        assert_eq!((stored.as_deref(), price), (Some(index), if name == "Operario" { 25. } else { 30. }));
    }
    // A code that is not an index is refused before anything is sent.
    let cemento = window.read_with(cx, |budget, _| budget.snapshot.inputs.iter().find(|i| i.name == "Cemento").unwrap().id.clone()).unwrap();
    update(cx, window, |budget, window, cx| budget.edit(Edit::Input(cemento.clone()), window, cx));
    type_in(cx, window, "formula.index", "abc");
    update(cx, window, |budget, _, cx| budget.save(cx));
    assert!(window.read_with(cx, |budget, _| budget.status.error && budget.editor.is_some()).unwrap());
    update(cx, window, |budget, _, cx| budget.cancel_edit(cx));

    // The page opens: its data is read and the formula computed from the budget on screen.
    show(cx, window, Module::Formula);
    formula_ready(cx, window);
    let monomials = window.read_with(cx, |budget, _| budget.polynomial().unwrap().1.monomials.len()).unwrap();
    assert_eq!(monomials, 2, "labor and cement, each its own monomial");

    // An INEI file without months: the page asks which month, Enter on the field imports it.
    let file = parse_indices("Código,Descripción,Área 1\n21,Cemento portland tipo I,400\n,Ducto sin código,\n47,Mano de obra,500\n").unwrap();
    update(cx, window, |budget, _, cx| budget.import_index_file(file, cx));
    draw(cx, window);
    let notice = window.read_with(cx, |budget, _| budget.formula.page.as_ref().unwrap().notice.clone()).unwrap();
    assert!(notice.is_some_and(|notice| notice.contains("Ducto sin código")), "the row left out is said on the page");
    update(cx, window, |budget, window, cx| {
        let (_, field) = budget.formula.page.as_ref().unwrap().pending.as_ref().unwrap();
        let (input, _) = field.as_ref().expect("the month field is on the page");
        input.update(cx, |state, cx| state.set_value("marzo 2025".to_owned(), window, cx));
    });
    update(cx, window, |budget, _, cx| budget.finish_index_import(cx));
    wait(cx, window);
    formula_ready(cx, window);
    let (indices, months) = window
        .read_with(cx, |budget, _| {
            let (data, _) = budget.polynomial().unwrap();
            (data.indices.len(), data.months.clone())
        })
        .unwrap();
    assert_eq!((indices, months), (2, vec!["2025-03".to_owned()]));

    // Area and base month, then the lighter index moved into the heavier one's monomial.
    update(cx, window, |budget, _, cx| budget.save_settings(Some(1), Some("2025-03".into()), cx));
    wait(cx, window);
    formula_ready(cx, window);
    let lighter = window.read_with(cx, |budget, _| budget.polynomial().unwrap().1.monomials[1].terms[0].code.clone()).unwrap();
    update(cx, window, |budget, _, cx| budget.move_index(&lighter, Some(0), cx));
    wait(cx, window);
    formula_ready(cx, window);
    let (grouped, automatic, warnings) = window
        .read_with(cx, |budget, _| {
            let (_, formula) = budget.polynomial().unwrap();
            (formula.monomials.iter().map(|m| m.terms.len()).collect::<Vec<_>>(), formula.automatic, formula.warnings.len())
        })
        .unwrap();
    assert_eq!((grouped, automatic, warnings), (vec![2], false, 0));

    // Another page drops all of it.
    update(cx, window, |budget, _, cx| {
        budget.module = Module::Items;
        budget.formula.page = None;
        cx.notify();
    });
    draw(cx, window);
}

/// The print dialog's preview as it is once nothing is on the way: page shown (from 0) and pages.
fn previewed(cx: &mut TestAppContext, dialog: &Entity<bix_app::impresion::PrintDialog>) -> (usize, usize) {
    for _ in 0..6000 {
        // The preview waits a moment after the last change: the test clock moves past it.
        cx.executor().advance_clock(Duration::from_millis(250));
        cx.run_until_parked();
        if let Some((page, pages, true)) = dialog.read_with(cx, |dialog, _| dialog.previewed()) {
            return (page, pages);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("the preview never came");
}

#[gpui_kit::test]
fn the_print_dialog_previews_each_page_on_the_paper_chosen(cx: &mut TestAppContext) {
    let mut csv = String::new();
    for title in 1..=2 {
        csv += &format!("{title},Título {title},,\n");
        for item in 1..=60 {
            csv += &format!("{title}.{item},Partida {title}.{item},m2,1\n");
        }
    }
    let window = open_with(cx, "Impresión", &csv);
    let dialog = update(cx, window, |budget, window, cx| budget.open_print(super::reportes::exchange::Report::Budget, window, cx)).unwrap();
    // Whatever was printed last on this computer, start from the usual sheet.
    dialog.update(cx, |dialog, cx| dialog.choose(|settings| settings.page = Default::default(), cx));
    draw(cx, window);
    let (page, pages) = previewed(cx, &dialog);
    assert_eq!(page, 0);
    assert!(pages >= 2, "122 rows on A4: {pages} pages");
    draw(cx, window);

    // The next page, and no further than the last one.
    dialog.update(cx, |dialog, cx| dialog.turn_to(1, cx));
    assert_eq!(previewed(cx, &dialog), (1, pages));
    dialog.update(cx, |dialog, cx| dialog.turn_to(pages + 5, cx));
    assert_eq!(previewed(cx, &dialog).0, pages - 1);
    draw(cx, window);

    // A schedule's sheet: everything fits on one, shown from its first page again.
    dialog.update(cx, |dialog, cx| {
        dialog.choose(
            |settings| {
                settings.page.paper = bix_reports::Paper::A0;
                settings.page.landscape = true;
            },
            cx,
        )
    });
    draw(cx, window);
    assert_eq!(previewed(cx, &dialog), (0, 1));
    draw(cx, window);

    // The usual sheet again, at half scale: more on each page. A scale out of range is brought in.
    dialog.update(cx, |dialog, cx| {
        dialog.choose(
            |settings| {
                settings.page = Default::default();
                settings.page.scale = 50;
            },
            cx,
        )
    });
    let (_, scaled) = previewed(cx, &dialog);
    assert!(scaled < pages, "50 %: {scaled} pages, 100 %: {pages}");
    dialog.update(cx, |dialog, cx| dialog.choose(|settings| settings.page.text_pt = 200, cx));
    assert_eq!(dialog.read_with(cx, |dialog, _| dialog.page().text_pt), 24);
    previewed(cx, &dialog);
    draw(cx, window);

    // Margins of any measure show their four fields; one too wide for the sheet is narrowed.
    dialog.update(cx, |dialog, cx| dialog.choose(|settings| settings.page.margins = bix_reports::Margins::Custom([200, 200, 10, 5]), cx));
    assert_eq!(dialog.read_with(cx, |dialog, _| dialog.page().margins.mm()), [89, 63, 10, 5]);
    draw(cx, window);
    previewed(cx, &dialog);
    draw(cx, window);
}

/// Each page's own tests, in its file.
mod acus;
mod footer;
mod inputs;
mod metrados;
mod overheads;
