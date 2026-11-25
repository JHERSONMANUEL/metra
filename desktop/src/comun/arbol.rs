//! A budget's rows as a tree by code, as every list of partidas shows them (the sheet of the
//! budget, the cronograma): titles fold what they hold, a search shows what it found with all
//! a found title holds and the titles above, and the rows on screen follow from both. The rows
//! come in code order, so a title's subtree is the run of rows after it; one pass decides them.
//! The list that owns a `Tree` keeps the rows it worked out and drops them when a call here
//! says the tree changed.

use bix_core::comun::RecordId;
use bix_core::presupuesto::{BudgetItem, search};
use gpui_kit::{
    component::{
        Sizable,
        button::{Button, ButtonVariants},
        menu::{DropdownMenu, PopupMenuItem},
    },
    *,
};
use rust_i18n::t;
use rustc_hash::FxHashSet;

/// Where a search of the rows looks.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum SearchIn {
    /// The code, as stored (`01.02`) or as shown (`1.2`), from its start.
    Code,
    /// The name, anywhere in it, without case or accents.
    #[default]
    Name,
    /// A partida's unit, whole (`m3` does not find `m`).
    Unit,
}

impl SearchIn {
    pub(crate) const ALL: [Self; 3] = [Self::Code, Self::Name, Self::Unit];

    /// Its name, as the search's picker shows it.
    pub(crate) fn label(self) -> String {
        t!(match self {
            Self::Code => "search_in.code",
            Self::Name => "search_in.name",
            Self::Unit => "search_in.unit",
        })
        .to_string()
    }
}

/// The picker at the left of a search field: where it looks, the one in use (`now`) checked;
/// `pick` tells the list's owner the one chosen.
pub(crate) fn search_in_picker<T: 'static>(now: SearchIn, owner: WeakEntity<T>, pick: fn(&mut T, SearchIn, &mut Context<T>)) -> impl IntoElement + use<T> {
    Button::new("search-in").ghost().xsmall().label(now.label()).dropdown_caret(true).tooltip(t!("search_in.tip")).dropdown_menu_with_anchor(Anchor::TopLeft, move |mut menu, _, _| {
        for within in SearchIn::ALL {
            let owner = owner.clone();
            menu = menu.item(PopupMenuItem::new(within.label()).checked(within == now).on_click(move |_, _, cx| {
                let _ = owner.update(cx, |this, cx| pick(this, within, cx));
            }));
        }
        menu
    })
}

/// The folds and the search of a list of rows.
#[derive(Default)]
pub(crate) struct Tree {
    collapsed: FxHashSet<RecordId>,
    /// While searching: whether each row is shown (one per row, in order). Worked out when the
    /// text or the rows change, never per frame.
    shown: Option<Vec<bool>>,
}

impl Tree {
    pub(crate) fn is_folded(&self, id: &RecordId) -> bool {
        self.collapsed.contains(id)
    }

    /// Whether it was folded (the rows on screen change).
    pub(crate) fn unfold(&mut self, id: &RecordId) -> bool {
        self.collapsed.remove(id)
    }

    pub(crate) fn toggle(&mut self, id: RecordId) {
        if !self.collapsed.remove(&id) {
            self.collapsed.insert(id);
        }
    }

    /// Folds (or opens) every title: inside `within` and itself, or all of them.
    pub(crate) fn fold_all(&mut self, items: &[BudgetItem], within: Option<&BudgetItem>, fold: bool) {
        for item in items.iter().filter(|item| item.is_title()) {
            if within.is_some_and(|title| title.id != item.id && !title.contains(item)) {
                continue;
            }
            if fold {
                self.collapsed.insert(item.id.clone());
            } else {
                self.collapsed.remove(&item.id);
            }
        }
    }

    /// Shows what `typed` (in lower case; empty: everything) finds `within` the rows: the rows
    /// found, all that a title found holds, and the titles above each of them. `names` are the
    /// rows' names folded as `search::fold` folds them, one per row. Two passes over the rows.
    pub(crate) fn search(&mut self, items: &[BudgetItem], names: &[String], typed: &str, within: SearchIn) {
        if typed.is_empty() {
            self.shown = None;
            return;
        }
        let folded = search::fold(typed);
        let mut shown = vec![false; items.len()];
        let mut inside: Option<&BudgetItem> = None;
        for (at, item) in items.iter().enumerate() {
            if inside.is_some_and(|title| !title.contains(item)) {
                inside = None;
            }
            let hit = match within {
                SearchIn::Code => item.code.starts_with(typed) || shown_code_starts_with(&item.code, typed),
                SearchIn::Name => names.get(at).is_some_and(|name| name.contains(folded.as_str())),
                SearchIn::Unit => !item.is_title() && item.unit.trim().eq_ignore_ascii_case(typed),
            };
            shown[at] = hit || inside.is_some();
            if hit && item.is_title() && inside.is_none() {
                inside = Some(item);
            }
        }
        // A title's rows follow it: it shows when the nearest row shown after it is one of them.
        let mut next: Option<&BudgetItem> = None;
        for (at, item) in items.iter().enumerate().rev() {
            if !shown[at] && item.is_title() && next.is_some_and(|row| item.contains(row)) {
                shown[at] = true;
            }
            if shown[at] {
                next = Some(item);
            }
        }
        self.shown = Some(shown);
    }

    /// The positions of the rows on screen, in order. A search shows what it found wherever it
    /// is: folding waits until it is cleared.
    pub(crate) fn rows<'a>(&'a self, items: &'a [BudgetItem]) -> impl Iterator<Item = usize> + use<'a> {
        let found = self.shown.as_deref().filter(|shown| shown.len() == items.len());
        // Nothing folded (the usual case): no lookup per row.
        let folding = !self.collapsed.is_empty();
        let mut folded: Option<&BudgetItem> = None;
        items.iter().enumerate().filter_map(move |(at, item)| match found {
            Some(shown) => shown[at].then_some(at),
            None => {
                if folded.is_some_and(|title| title.contains(item)) {
                    return None;
                }
                folded = (folding && self.collapsed.contains(&item.id)).then_some(item);
                Some(at)
            }
        })
    }
}

/// Whether the code as shown (`display_code`: `01.02` → `1.2`) starts with `typed`, without
/// writing it: the search asks it of every row per keystroke.
fn shown_code_starts_with(code: &str, typed: &str) -> bool {
    let mut rest = typed.as_bytes();
    for (index, part) in code.split('.').enumerate() {
        if rest.is_empty() {
            return true;
        }
        if index > 0 {
            match rest.split_first() {
                Some((b'.', tail)) => rest = tail,
                _ => return false,
            }
        }
        let part = match part.trim_start_matches('0') {
            "" => "0",
            part => part,
        }
        .as_bytes();
        let shared = part.len().min(rest.len());
        if part[..shared] != rest[..shared] {
            return false;
        }
        if shared < part.len() {
            return true;
        }
        rest = &rest[shared..];
    }
    rest.is_empty()
}

#[cfg(test)]
mod tests {
    use bix_core::presupuesto::format::display_code;

    use super::shown_code_starts_with;

    #[test]
    fn a_code_as_shown_is_compared_without_writing_it() {
        for code in ["01.01.02", "10.01", "01", "00.03", "01.10.05"] {
            let shown = display_code(code);
            for typed in ["", "1", "1.", "1.1", "1.1.", "1.1.2", "1.1.2.", "10", "10.1", "0", "0.3", "1.10", "1.1.20", "2", ".", "x"] {
                assert_eq!(shown_code_starts_with(code, typed), shown.starts_with(typed), "{code} / {typed}");
            }
        }
    }
}
