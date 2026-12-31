//! Marking several rows of a list, the same way in every list of the app: Ctrl+click adds a
//! row or takes it out, and dragging with the button held marks the rows from where it went down
//! to the one under the pointer. Each list keeps its own marks and says in which order its rows
//! are drawn; a list that gains multiple selection uses these, never its own copy. A row is known
//! by its key: its record, or its place in a list that has no records (the rows of a metrado).
//!
//! The budget's sheet keeps its marks next to the row the detail shows, so it uses the functions;
//! every other list (the budget's pages, the catalogs) keeps a `Marks` and wires its rows with
//! `markable`, whatever entity draws them. With the keyboard (`Marks::key`, wired by `keyed`), as
//! on the sheet: ↑ ↓ Home End pick another row (Shift adds the rows on the way), Ctrl+A all, Esc
//! none, Enter or F2 edits the row picked, Supr deletes it (or every picked row), Ins adds one.
//! A step of the keys brings the row it picks into sight: a list that draws every row scrolls
//! as little as it takes when the row is drawn (`Marks::view`); a virtual list scrolls to its
//! index (`ListActions::reveal`).

use std::{cell::Cell, hash::Hash, rc::Rc};

use rustc_hash::FxHashSet;

use crate::estilo::row::hoverable;
use gpui_kit::{
    Bounds, ClickEvent, Context, Div, FocusHandle, InteractiveElement, IntoElement, KeyDownEvent, Keystroke, MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement, Pixels, ScrollHandle,
    Stateful, StatefulInteractiveElement, Styled, Window, canvas, component::ActiveTheme, div, prelude::FluentBuilder, px,
};

/// A drag over a list: the row the button went down on and the one the pointer was last over,
/// so moving inside a row works nothing out again.
pub type Drag<K> = Option<(K, K)>;

/// The button went down on `id`: a drag may start there, unless Ctrl is held (that is a click
/// that marks).
pub fn press<K: Clone>(drag: &mut Drag<K>, id: &K, ctrl: bool) {
    *drag = (!ctrl).then(|| (id.clone(), id.clone()));
}

/// The pointer is over `to` with the button held: the row the drag began on, the first time the
/// pointer reaches a row other than the last one.
pub fn reached<K: Clone + PartialEq>(drag: &mut Drag<K>, to: &K) -> Option<K> {
    let (from, last) = drag.as_mut()?;
    if last == to {
        return None;
    }
    *last = to.clone();
    Some(from.clone())
}

/// The rows of `order` (the list as drawn) from `from` to `to`, whichever comes first; none when
/// one of them is not in the list.
pub fn span<'a, K: Clone + PartialEq + 'a>(order: impl IntoIterator<Item = &'a K>, from: &K, to: &K) -> Vec<K> {
    let mut rows = Vec::new();
    for id in order {
        let end = id == from || id == to;
        if end || !rows.is_empty() {
            rows.push(id.clone());
        }
        if end && (rows.len() > 1 || from == to) {
            return rows;
        }
    }
    Vec::new()
}

/// Ctrl+click on `id`: it joins `marked` or leaves it.
pub fn toggle<K: Clone + PartialEq>(marked: &mut Vec<K>, id: &K) {
    match marked.iter().position(|row| row == id) {
        Some(at) => drop(marked.remove(at)),
        None => marked.push(id.clone()),
    }
}

/// What a key asks of a list (`Marks::key`).
#[derive(Debug, PartialEq)]
pub enum ListKey<K> {
    /// Other rows are picked: only to draw again.
    Picked,
    /// Enter or F2: edit this row.
    Edit(K),
    /// Supr: delete this row, or every picked row when it is one of several (`Marks::with`).
    Delete(K),
    /// Ins: a new row (after the one picked, where the list places new rows that way).
    Add,
}

/// The rows picked in a list: a click picks one, Ctrl+click adds or takes out another, dragging
/// picks all the rows on the way. What is done to one of several picked rows is done to all.
pub struct Marks<K> {
    pub rows: Vec<K>,
    /// O(1) membership index kept in sync with `rows` so `has()` never scans 10,000 rows per frame.
    set: FxHashSet<K>,
    /// While the left button is held on the rows.
    drag: Drag<K>,
    /// The scroll of a list that draws every row (`track_scroll` on its body): the row a step of
    /// the keys picks is brought into sight once drawn.
    pub view: ScrollHandle,
    /// A step of the keys picked a row not yet brought into sight.
    reveal: Rc<Cell<bool>>,
}

impl<K> Default for Marks<K> {
    fn default() -> Self {
        Self { rows: Vec::new(), set: FxHashSet::default(), drag: None, view: ScrollHandle::new(), reveal: Rc::default() }
    }
}

impl<K: Clone + Eq + Hash> Marks<K> {
    pub fn has(&self, id: &K) -> bool {
        self.set.contains(id)
    }

    /// The row picked last: where a new row goes.
    pub fn last(&self) -> Option<&K> {
        self.rows.last()
    }

    /// `id` alone is picked.
    pub fn only(&mut self, id: K) {
        self.set.clear();
        self.set.insert(id.clone());
        self.rows.clear();
        self.rows.push(id);
    }

    pub fn clear(&mut self) {
        self.rows.clear();
        self.set.clear();
    }

    /// Keeps only the picked rows for which `keep` returns true, keeping the O(1) index in sync.
    pub fn retain(&mut self, mut keep: impl FnMut(&K) -> bool) {
        self.rows.retain(|id| {
            let ok = keep(id);
            if !ok {
                self.set.remove(id);
            }
            ok
        });
    }

    fn set_rows(&mut self, rows: Vec<K>) {
        self.set.clear();
        self.set.reserve(rows.len());
        for id in &rows {
            self.set.insert(id.clone());
        }
        self.rows = rows;
    }

    /// A click on `id`: it alone is picked, or with Ctrl it joins the picked ones or leaves them.
    pub fn click(&mut self, id: &K, ctrl: bool) {
        match ctrl {
            true => {
                if self.set.remove(id) {
                    if let Some(at) = self.rows.iter().position(|row| row == id) {
                        self.rows.remove(at);
                    }
                } else {
                    self.set.insert(id.clone());
                    self.rows.push(id.clone());
                }
            }
            false => self.only(id.clone()),
        }
    }

    /// The button went down on `id` (`press`).
    pub fn press(&mut self, id: &K, ctrl: bool) {
        press(&mut self.drag, id, ctrl);
    }

    /// The pointer is over `to` with the button held: the rows of `order` from where the drag
    /// began to it are the picked ones. `order` is asked only when another row is reached; false
    /// when nothing changed.
    pub fn drag_to(&mut self, to: &K, order: impl FnOnce() -> Vec<K>) -> bool {
        let Some(from) = reached(&mut self.drag, to) else {
            return false;
        };
        let rows = span(&order(), &from, to);
        self.set_rows(rows);
        true
    }

    /// Whether `keystroke` is a key the list might handle (`Marks::key`). Checked before building
    /// `order` so unrelated keystrokes never allocate or clone the whole table's key list.
    pub fn handles_key(keystroke: &Keystroke) -> bool {
        let held = &keystroke.modifiers;
        if held.alt || held.platform {
            return false;
        }
        matches!((keystroke.key.as_str(), held.control), ("up" | "down" | "home" | "end" | "escape" | "insert" | "enter" | "f2" | "delete", false) | ("a", true))
    }

    /// A key pressed on the list, whose rows are `order` as drawn; none when the key is not one
    /// of the list's, so it goes on to whoever wants it.
    pub fn key(&mut self, keystroke: &Keystroke, order: &[K]) -> Option<ListKey<K>> {
        let held = &keystroke.modifiers;
        if held.alt || held.platform {
            return None;
        }
        let at = self.last().and_then(|key| order.iter().position(|row| row == key));
        let end = order.len().checked_sub(1);
        let to = match (keystroke.key.as_str(), held.control) {
            ("up", false) => at.map_or(end, |at| Some(at.saturating_sub(1))),
            ("down", false) => at.map_or(Some(0), |at| end.map(|end| (at + 1).min(end))),
            ("home", false) => end.map(|_| 0),
            ("end", false) => end,
            ("a", true) if !order.is_empty() => {
                self.set_rows(order.to_vec());
                return Some(ListKey::Picked);
            }
            ("escape", false) if !self.rows.is_empty() => {
                self.clear();
                return Some(ListKey::Picked);
            }
            ("insert", false) => return Some(ListKey::Add),
            ("enter" | "f2", false) => return self.last().cloned().map(ListKey::Edit),
            ("delete", false) => return self.last().cloned().map(ListKey::Delete),
            _ => return None,
        };
        let row = order.get(to?)?.clone();
        match held.shift {
            // The row joins the picked ones and stays the last: the next step goes on from it.
            true => {
                if !self.set.insert(row.clone()) {
                    self.rows.retain(|picked| *picked != row);
                }
                self.rows.push(row);
            }
            false => self.only(row),
        }
        self.reveal.set(true);
        Some(ListKey::Picked)
    }

    /// `key` is the row a step of the keys picked and not yet brought into sight.
    fn to_reveal(&self, key: &K) -> Option<(ScrollHandle, Rc<Cell<bool>>)> {
        (self.reveal.get() && self.last() == Some(key)).then(|| (self.view.clone(), self.reveal.clone()))
    }

    /// How many rows `with` would give, without copying them: rows drawn ask it every frame.
    pub fn count_with(&self, id: &K) -> usize {
        match self.rows.len() > 1 && self.has(id) {
            true => self.rows.len(),
            false => 1,
        }
    }

    /// The rows something done to `id` is about: every picked row when it is one of several,
    /// else itself.
    pub fn with(&self, id: &K) -> Vec<K> {
        match self.rows.len() > 1 && self.has(id) {
            true => self.rows.clone(),
            false => vec![id.clone()],
        }
    }
}

/// Who draws a list that takes the keys (`keyed`): the budget, the catalogs.
pub trait KeyedOwner: Sized + 'static {
    /// A row is being edited (in place or in a form): its fields keep the keys and the clicks.
    fn editing(&self) -> bool;
    /// Nothing may change now (saving, read-only, no rights): the keys only pick rows.
    fn locked(&self) -> bool;
    /// The list of `focus` took the keys with a click: where to give them back after an edit.
    fn took_keys(&mut self, _focus: &FocusHandle) {}
}

/// What the keys of a list do to its rows, the same as its double click, its menu and its
/// «add» button: `marks` and `order` (the rows as drawn) are the list's, `edit` is Enter,
/// `delete` Supr (given the row picked last; it deletes the picked ones when it is among them)
/// and `add` Ins. `reveal` scrolls a virtual list to the row a key picked (a list that draws
/// every row needs none: `Marks::view`).
pub struct ListActions<T, K> {
    pub marks: fn(&mut T) -> &mut Marks<K>,
    pub order: fn(&T) -> Vec<K>,
    pub edit: fn(&mut T, &K, &mut Window, &mut Context<T>),
    pub delete: fn(&mut T, &K, &mut Window, &mut Context<T>),
    pub add: fn(&mut T, &mut Window, &mut Context<T>),
    pub reveal: Option<fn(&T, &K)>,
}

// Only fn pointers: copied whatever `T` and `K` are (a derive would ask them to be `Copy`).
impl<T, K> Clone for ListActions<T, K> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T, K> Copy for ListActions<T, K> {}

/// A list's body that takes the keyboard once clicked (`Marks::key`), in a column as tall as it
/// is given (the list keeps its own scrolling). `focus` is the list's; while a row is edited its
/// fields keep the keys and the clicks.
pub fn keyed<T: KeyedOwner, K: Clone + Eq + Hash + 'static>(owner: &T, body: impl IntoElement, focus: fn(&T) -> &FocusHandle, actions: ListActions<T, K>, cx: &mut Context<T>) -> Div {
    let handle = focus(owner).clone();
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .track_focus(&handle)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                if !this.editing() {
                    let focus = focus(this).clone();
                    window.focus(&focus, cx);
                    this.took_keys(&focus);
                }
            }),
        )
        .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
            // A field inside the list (a row being edited) keeps its own keys.
            if this.editing() || !focus(this).is_focused(window) || !Marks::<K>::handles_key(&event.keystroke) {
                return;
            }
            let order = (actions.order)(this);
            let Some(key) = (actions.marks)(this).key(&event.keystroke, &order) else {
                return;
            };
            cx.stop_propagation();
            let locked = this.locked();
            match key {
                ListKey::Picked => {
                    if let (Some(reveal), Some(row)) = (actions.reveal, (actions.marks)(this).last().cloned()) {
                        reveal(this, &row);
                    }
                    cx.notify()
                }
                ListKey::Edit(row) if !locked => (actions.edit)(this, &row, window, cx),
                ListKey::Delete(row) if !locked => (actions.delete)(this, &row, window, cx),
                ListKey::Add if !locked => (actions.add)(this, window, cx),
                _ => {}
            }
        }))
        .child(body)
}

/// A row of a list that marks, known by `key`: shaded while `picked`, a click picks it (Ctrl adds
/// it or takes it out), dragging over the rows picks them and a double click runs `edit`. `now` are the
/// list's marks as drawn, `marks` the way to change them and `order` its rows as drawn, asked
/// when a drag reaches another row.
pub fn markable<T: 'static, K: Clone + Eq + Hash + 'static>(
    row: Stateful<Div>,
    key: &K,
    now: &Marks<K>,
    marks: fn(&mut T) -> &mut Marks<K>,
    order: impl Fn(&T) -> Vec<K> + 'static,
    edit: impl Fn(&mut T, &K, &mut Window, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let click = std::rc::Rc::new(key.clone());
    let down = click.clone();
    let over = click.clone();
    let picked = now.has(key);
    let reveal = now.to_reveal(key);
    hoverable(row.cursor_pointer(), picked, cx)
        .when_some(reveal, |row, (view, pending)| row.relative().child(canvas(move |bounds, window, _| bring_into_sight(bounds, view, &pending, window), |_, _, _, _| {}).absolute().size_full()))
        .when(picked, |row| row.bg(cx.theme().accent))
        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
            marks(this).click(&click, event.modifiers().control);
            if event.click_count() >= 2 {
                edit(this, &click, window, cx);
            }
            cx.notify();
        }))
        .on_mouse_down(MouseButton::Left, cx.listener(move |this, event: &MouseDownEvent, _, _| marks(this).press(&down, event.modifiers.control)))
        .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
            if event.pressed_button != Some(MouseButton::Left) {
                marks(this).drag = None;
                return;
            }
            // The list is read only if the drag reached another row (zero allocations when stationary).
            let Some(from) = reached(&mut marks(this).drag, &over) else {
                return;
            };
            let rows = span(&order(this), &from, &over);
            marks(this).set_rows(rows);
            cx.notify();
        }))
}

/// The row drawn at `bounds` comes into the sight of `view` scrolling as little as it takes, on
/// the next frame (the offset is the list's to set before it is drawn). Once: the wheel is free
/// afterwards.
fn bring_into_sight(bounds: Bounds<Pixels>, view: ScrollHandle, pending: &Cell<bool>, window: &mut Window) {
    pending.set(false);
    let sight = view.bounds();
    if sight.size.height <= px(0.) {
        return;
    }
    let mut offset = view.offset();
    if bounds.top() < sight.top() {
        offset.y += sight.top() - bounds.top();
    } else if bounds.bottom() > sight.bottom() {
        offset.y -= bounds.bottom() - sight.bottom();
    } else {
        return;
    }
    window.on_next_frame(move |window, _| {
        view.set_offset(offset);
        window.refresh();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(key: &str) -> String {
        key.to_string()
    }

    #[test]
    fn a_drag_marks_from_where_it_began_in_either_direction() {
        let order = [id("a"), id("b"), id("c"), id("d")];
        assert_eq!(span(&order, &id("b"), &id("d")), [id("b"), id("c"), id("d")]);
        assert_eq!(span(&order, &id("d"), &id("b")), [id("b"), id("c"), id("d")], "upwards too");
        assert_eq!(span(&order, &id("c"), &id("c")), [id("c")], "back where it began");
        assert!(span(&order, &id("b"), &id("x")).is_empty(), "a row that is not in the list");

        let mut drag = None;
        assert_eq!(reached(&mut drag, &id("b")), None, "no button held");
        press(&mut drag, &id("a"), false);
        assert_eq!(reached(&mut drag, &id("a")), None, "still on the row it began on");
        assert_eq!(reached(&mut drag, &id("c")), Some(id("a")));
        assert_eq!(reached(&mut drag, &id("c")), None, "moving inside the same row");
        press(&mut drag, &id("a"), true);
        assert_eq!(reached(&mut drag, &id("c")), None, "Ctrl+click is not a drag");

        let mut marked = vec![id("a")];
        toggle(&mut marked, &id("c"));
        toggle(&mut marked, &id("a"));
        assert_eq!(marked, [id("c")]);
    }

    /// The same for rows known by their place, as a list keeps them.
    #[test]
    fn a_list_keeps_what_is_picked_by_any_key() {
        let mut marks = Marks::<usize>::default();
        marks.click(&1, false);
        marks.click(&3, true);
        assert_eq!(marks.rows, [1, 3]);
        assert_eq!(marks.with(&3), [1, 3], "one of several: all of them");
        assert_eq!(marks.with(&0), [0], "another row: itself");
        marks.click(&1, true);
        assert_eq!((marks.rows.clone(), marks.last()), (vec![3], Some(&3)));

        marks.press(&0, false);
        assert!(!marks.drag_to(&0, || unreachable!("the list is not read on the row it began on")));
        assert!(marks.drag_to(&2, || (0..4).collect()));
        assert_eq!(marks.rows, [0, 1, 2]);
        assert!(marks.drag_to(&0, || (0..4).collect()));
        assert_eq!(marks.rows, [0]);
        marks.click(&2, false);
        assert_eq!(marks.rows, [2], "a plain click picks one");
    }

    #[test]
    fn a_list_answers_the_keys_of_a_spreadsheet() {
        let key = |text: &'static str| Keystroke::parse(text).unwrap();
        let order = [0, 1, 2, 3];
        let mut marks = Marks::<usize>::default();
        assert_eq!(marks.key(&key("down"), &order), Some(ListKey::Picked));
        assert_eq!(marks.rows, [0], "nothing picked: ↓ starts at the first");
        marks.key(&key("down"), &order);
        assert_eq!(marks.rows, [1]);
        assert!(marks.to_reveal(&1).is_some() && marks.to_reveal(&0).is_none(), "the row a step picks is brought into sight");
        marks.reveal.set(false);
        assert!(marks.to_reveal(&1).is_none(), "once: the wheel is free afterwards");
        marks.key(&key("end"), &order);
        marks.key(&key("down"), &order);
        assert_eq!(marks.rows, [3], "the last stays last");
        marks.key(&key("home"), &order);
        marks.key(&key("up"), &order);
        assert_eq!(marks.rows, [0], "the first stays first");
        marks.key(&key("shift-down"), &order);
        marks.key(&key("shift-down"), &order);
        assert_eq!(marks.rows, [0, 1, 2], "Shift adds the rows on the way");
        assert_eq!(marks.key(&key("delete"), &order), Some(ListKey::Delete(2)));
        assert_eq!(marks.with(&2), [0, 1, 2], "Supr deletes the picked rows together");
        assert_eq!(marks.key(&key("enter"), &order), Some(ListKey::Edit(2)));
        assert_eq!(marks.key(&key("f2"), &order), Some(ListKey::Edit(2)));
        assert_eq!(marks.key(&key("escape"), &order), Some(ListKey::Picked));
        assert!(marks.rows.is_empty());
        assert_eq!(marks.key(&key("escape"), &order), None, "Esc with nothing picked is not the list's");
        assert_eq!(marks.key(&key("enter"), &order), None, "nothing to edit");
        assert_eq!(marks.key(&key("ctrl-a"), &order), Some(ListKey::Picked));
        assert_eq!(marks.rows, order);
        assert_eq!(marks.key(&key("insert"), &order), Some(ListKey::Add));
        assert_eq!(marks.key(&key("alt-down"), &order), None, "Alt is not the list's");
        assert_eq!(marks.key(&key("x"), &order), None);
        let mut empty = Marks::<usize>::default();
        assert_eq!(empty.key(&key("down"), &[]), None, "an empty list has nothing to pick");
    }
}
